import Foundation
import Darwin

// MARK: - Log

/// Appends timestamped lines to ~/Library/Logs/Splitwire.log (trimmed at launch).
enum Log {
    static let url = FileManager.default.homeDirectoryForCurrentUser
        .appendingPathComponent("Library/Logs/Splitwire.log")
    private static let queue = DispatchQueue(label: "log")
    private static var handle: FileHandle?
    private static let stamp: DateFormatter = {
        let f = DateFormatter()
        f.dateFormat = "yyyy-MM-dd HH:mm:ss"
        return f
    }()

    static func open() {
        let fm = FileManager.default
        try? fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        if let size = (try? fm.attributesOfItem(atPath: url.path))?[.size] as? Int, size > 1_000_000 {
            try? fm.removeItem(at: url)
        }
        if !fm.fileExists(atPath: url.path) { fm.createFile(atPath: url.path, contents: nil) }
        handle = try? FileHandle(forWritingTo: url)
        _ = try? handle?.seekToEnd()
    }

    static func write(_ line: String) {
        let text = "\(stamp.string(from: Date()))  \(line)\n"
        queue.async { try? handle?.write(contentsOf: Data(text.utf8)) }
    }
}

// MARK: - Processes

/// Runs a command to completion and returns (exit status, stdout+stderr). Ended after `limit`
/// seconds (status -1): a program whose service hangs (warp-cli waits on WARP's) must not hold up
/// whoever asked, or nothing would be read again until Splitwire restarts.
@discardableResult
func run(_ path: String, _ args: [String], limit: TimeInterval = 120) -> (status: Int32, out: String) {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: path)
    p.arguments = args
    let pipe = Pipe()
    p.standardInput = FileHandle.nullDevice
    p.standardOutput = pipe
    p.standardError = pipe
    // Not waitUntilExit(): it spins the run loop, so queued main-queue blocks and timers
    // would run in the middle of whatever called us.
    let done = DispatchSemaphore(value: 0)
    p.terminationHandler = { _ in done.signal() }
    do { try p.run() } catch { return (-1, "\(error)") }
    // Weak: the queue keeps this block until the limit, also when it is cancelled.
    let killer = DispatchWorkItem { [weak p] in if let p, p.isRunning { kill(p.processIdentifier, SIGKILL) } }
    let started = Clock.now
    DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + limit, execute: killer)
    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    done.wait()
    killer.cancel()
    if p.terminationReason == .uncaughtSignal, Clock.now - started >= limit {
        return (-1, "no answer within \(Int(limit)) s")
    }
    return (p.terminationStatus, String(decoding: data, as: UTF8.self))
}

/// Flags that would move ciadpi off 127.0.0.1:<our port> or detach it from the app.
let forbiddenFlags: Set<String> = ["-i", "--ip", "-p", "--port", "-D", "--daemon", "-w", "--pidfile"]

func forbiddenFlag(in flags: String) -> String? {
    tokenize(flags).first { tok in
        forbiddenFlags.contains(tok) || forbiddenFlags.contains(where: { $0.hasPrefix("--") && tok.hasPrefix($0 + "=") })
    }
}

/// Splits a flag string on whitespace, honouring double quotes.
func tokenize(_ s: String) -> [String] {
    var out: [String] = []
    var cur = ""
    var inQuote = false
    var has = false
    for c in s {
        if c == "\"" { inQuote.toggle(); has = true }
        else if c.isWhitespace && !inQuote { if has { out.append(cur); cur = ""; has = false } }
        else { cur.append(c); has = true }
    }
    if has { out.append(cur) }
    return out
}

/// True if nothing is listening on 127.0.0.1:port (we can bind it).
func portIsFree(_ port: Int) -> Bool {
    let fd = socket(AF_INET, SOCK_STREAM, 0)
    guard fd >= 0 else { return false }
    defer { close(fd) }
    // Like ciadpi itself, allow a port whose last connections are still in TIME_WAIT.
    var one: Int32 = 1
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, socklen_t(MemoryLayout<Int32>.size))
    var addr = sockaddr_in()
    addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
    addr.sin_family = sa_family_t(AF_INET)
    addr.sin_port = in_port_t(UInt16(port).bigEndian)
    addr.sin_addr.s_addr = inet_addr("127.0.0.1")
    let rc = withUnsafePointer(to: &addr) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) }
    }
    return rc == 0
}

/// True if something accepts TCP connections on 127.0.0.1:port.
func portListening(_ port: Int) -> Bool {
    let fd = socket(AF_INET, SOCK_STREAM, 0)
    guard fd >= 0 else { return false }
    defer { close(fd) }
    var addr = sockaddr_in()
    addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
    addr.sin_family = sa_family_t(AF_INET)
    addr.sin_port = in_port_t(UInt16(port).bigEndian)
    addr.sin_addr.s_addr = inet_addr("127.0.0.1")
    let rc = withUnsafePointer(to: &addr) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) }
    }
    return rc == 0
}

func freePort(from start: Int, excluding: Set<Int> = []) -> Int {
    var p = start
    while p < start + 200 {
        if !excluding.contains(p) && portIsFree(p) { return p }
        p += 1
    }
    return start
}

// MARK: - ciadpi

/// One ciadpi child process, bound to 127.0.0.1 only. ciadpi ignores SIGTERM/SIGINT
/// on macOS (its handler can't wake the kqueue loop), so it is stopped with SIGKILL.
///
/// Not thread-safe: call it only on `queue`, which is also where `onUnexpectedExit` runs.
/// start() and stop() block for up to a few hundred ms (3 s worst case), so `queue` must
/// never be the main queue.
final class Engine {
    let binary: String
    let queue: DispatchQueue
    private(set) var process: Process?
    private(set) var port = 0
    private(set) var flags = ""
    private var stopping = false
    private var exitSignal: DispatchSemaphore?
    private let recentLock = NSLock()
    private var recent: [String] = []
    private func remember(_ l: String) {
        recentLock.lock(); recent.append(l); if recent.count > 20 { recent.removeFirst() }; recentLock.unlock()
    }
    private func recentTail(_ n: Int) -> [String] {
        recentLock.lock(); defer { recentLock.unlock() }; return Array(recent.suffix(n))
    }
    /// Called on `queue` if the child exits without stop() being called.
    var onUnexpectedExit: ((String) -> Void)?
    var logLines = true

    init(binary: String, queue: DispatchQueue) { self.binary = binary; self.queue = queue }

    var isRunning: Bool { process?.isRunning ?? false }

    /// Starts ciadpi; throws with its own error text if it exits within 400 ms
    /// (bad flags, port taken...).
    func start(flags: String, port: Int) throws {
        stop()
        if let bad = forbiddenFlag(in: flags) {
            throw NSError(domain: "Splitwire", code: 2, userInfo: [NSLocalizedDescriptionKey:
                "\(bad) is not allowed: the app sets the listen address and port itself"])
        }
        self.port = port
        self.flags = flags
        stopping = false
        recentLock.lock(); recent = []; recentLock.unlock()
        let p = Process()
        p.executableURL = URL(fileURLWithPath: binary)
        p.arguments = ["-i", "127.0.0.1", "-p", String(port)] + tokenize(flags)
        let pipe = Pipe()
        p.standardOutput = pipe
        p.standardError = pipe
        pipe.fileHandleForReading.readabilityHandler = { [weak self] h in
            let data = h.availableData
            guard !data.isEmpty else { h.readabilityHandler = nil; return }
            for line in String(decoding: data, as: UTF8.self).split(separator: "\n") {
                let l = String(line)
                self?.remember(l)
                if self?.logLines ?? false { Log.write("ciadpi: \(l)") }
            }
        }
        let exited = DispatchSemaphore(value: 0)
        exitSignal = exited
        p.terminationHandler = { [weak self] proc in
            exited.signal()
            self?.queue.async {
                guard let self, self.process === proc else { return }
                self.process = nil
                if !self.stopping {
                    let tail = self.recentTail(3).joined(separator: " | ")
                    self.onUnexpectedExit?("ciadpi exited (status \(proc.terminationStatus))\(tail.isEmpty ? "" : ": \(tail)")")
                }
            }
        }
        try p.run()
        process = p
        // Give it a moment to reject bad flags or a busy port. It parses its flags before
        // it binds, so once the port answers the flags were accepted.
        for _ in 0..<16 {
            usleep(25_000)
            if !p.isRunning || portListening(port) { break }
        }
        if !p.isRunning {
            stopping = true
            process = nil
            usleep(100_000)   // let the reader drain the error text
            let msg = recentTail(5).joined(separator: " ").trimmingCharacters(in: .whitespacesAndNewlines)
            throw NSError(domain: "Splitwire", code: 1, userInfo: [NSLocalizedDescriptionKey:
                "ciadpi refused to start\(msg.isEmpty ? "" : ": \(msg)")"])
        }
    }

    func stop() {
        guard let p = process else { return }
        stopping = true
        process = nil
        if p.isRunning {
            kill(p.processIdentifier, SIGKILL)
            // Semaphore, not waitUntilExit(), so no other main-queue work runs meanwhile.
            _ = exitSignal?.wait(timeout: .now() + 3)
        }
        exitSignal = nil
    }

    /// Kills ciadpi processes left behind by an earlier crash of this app.
    static func killOrphans(binary: String) {
        let r = run("/usr/bin/pgrep", ["-f", binary])
        for pid in r.out.split(separator: "\n").compactMap({ Int32($0.trimmingCharacters(in: .whitespaces)) }) {
            kill(pid, SIGKILL)
            Log.write("killed leftover ciadpi (PID \(pid))")
        }
    }
}

// MARK: - Probe

enum Verdict { case pass, blocked, unreachable }

struct SiteResult {
    let host: String
    let verdict: Verdict
    let detail: String
}

/// Normalises "https://store.steampowered.com/app/1" -> "store.steampowered.com".
func normalizeHost(_ raw: String) -> String? {
    var s = raw.trimmingCharacters(in: .whitespaces)
    if let r = s.range(of: "://") { s = String(s[r.upperBound...]) }
    s = String(s.split(whereSeparator: { "/?#".contains($0) }).first ?? "")
    s = String(s.split(separator: "@").last ?? "")
    s = String(s.split(separator: ":").first ?? "")
    s = s.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: "."))
    let allowed = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyz0123456789.-")
    guard s.contains("."), s.unicodeScalars.allSatisfy({ allowed.contains($0) }) else { return nil }
    return s
}

/// Opens https://host with curl, through the SOCKS port if given, and sorts the result:
/// any HTTP answer = pass (also when the rest of it then took too long, on a slow link);
/// reset/timeout after the TLS hello = blocked;
/// DNS or TCP failure = unreachable (an IP block or no network, which splitting can't fix).
/// Only its headers are asked for (HEAD): that is all the verdict needs, and on a slow link the
/// whole front page of six sites at once is a lot. A server that drops HEAD requests gets a GET.
func probe(_ host: String, socksPort: Int?) -> SiteResult {
    var r = openSite(host, socksPort: socksPort, head: true)
    if r.status == 52 { r = openSite(host, socksPort: socksPort, head: false) }
    return classify(host, status: r.status, out: r.out)
}

/// curl's (exit status, HTTP status) for https://host/.
private func openSite(_ host: String, socksPort: Int?, head: Bool) -> (status: Int32, out: String) {
    var args = ["-s", "-o", "/dev/null", "-w", "%{http_code}", "--connect-timeout", "5", "--max-time", "10"]
    if let p = socksPort { args += ["--socks5-hostname", "127.0.0.1:\(p)"] }
    if head { args.append("--head") }
    args.append("https://\(host)/")
    return run("/usr/bin/curl", args)
}

private func classify(_ host: String, status: Int32, out: String) -> SiteResult {
    let answered = (Int(out.trimmingCharacters(in: .whitespacesAndNewlines)) ?? 0) >= 100
    switch status {
    case 0: return SiteResult(host: host, verdict: .pass, detail: "HTTP \(out)")
    case 28 where answered: return SiteResult(host: host, verdict: .pass, detail: "HTTP \(out) (slow)")
    case 35, 56: return SiteResult(host: host, verdict: .blocked, detail: "connection reset after the TLS hello")
    case 28: return SiteResult(host: host, verdict: .blocked, detail: "no answer (timed out)")
    case 52: return SiteResult(host: host, verdict: .blocked, detail: "empty reply")
    case 6: return SiteResult(host: host, verdict: .unreachable, detail: "DNS lookup failed")
    case 7: return SiteResult(host: host, verdict: .unreachable, detail: "could not connect")
    case 97: return SiteResult(host: host, verdict: .unreachable, detail: "proxy could not connect (IP block or no network)")
    case 60: return SiteResult(host: host, verdict: .pass, detail: "server reached (certificate problem)")
    default: return SiteResult(host: host, verdict: .blocked, detail: "curl error \(status)")
    }
}

/// Probes all hosts in parallel; keeps input order.
func probeAll(_ hosts: [String], socksPort: Int?) -> [SiteResult] {
    var results = [SiteResult?](repeating: nil, count: hosts.count)
    let lock = NSLock()
    DispatchQueue.concurrentPerform(iterations: hosts.count) { i in
        let r = probe(hosts[i], socksPort: socksPort)
        lock.lock(); results[i] = r; lock.unlock()
    }
    return results.compactMap { $0 }
}
