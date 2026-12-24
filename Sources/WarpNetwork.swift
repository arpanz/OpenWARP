import Foundation
import Darwin

/// Which WARP addresses to try, and in what order: the ones that worked on this Mac before, the
/// two known to work on the network Splitwire was built on, then others that change both the
/// address and the port at every step. Same as windows/core/src/endpoints.rs.
///
/// The order is what makes a search short. A network that blocks WARP blocks it by address, by
/// port, or both; trying four addresses on one port and then the next port (as Splitwire did
/// before 0.6) spent 16 tries on 4 ports. Changing both each time, 16 tries cover 16 ports and
/// every address four times.
enum Endpoints {
    /// Worked on the network Splitwire was built on (2026-11-30).
    static let knownGood = ["188.114.97.1:854", "188.114.98.1:500"]
    /// One address in each /24 of 188.114.96.0/22, which carries ordinary Cloudflare traffic too.
    static let ips = ["188.114.97.1", "188.114.98.1", "188.114.99.1", "188.114.96.1"]
    /// UDP ports Cloudflare serves WireGuard on; the ones most often open first.
    static let ports = [854, 500, 2408, 1701, 4500, 880, 894, 908, 939, 987, 1018, 1074, 2371, 3138, 4177, 5279, 7103, 8742]

    /// Addresses remembered at most, and how many of them a search starts with.
    private static let remember = 8
    private static let rememberedFirst = 4
    private static let defaultsKey = "warpEndpoints"

    /// Every address Splitwire knows, best first: each step changes the port and the address.
    static let candidates: [String] = {
        var list = knownGood
        for round in 0..<ips.count {
            for (p, port) in ports.enumerated() {
                let ep = "\(ips[(p + round) % ips.count]):\(port)"
                if !list.contains(ep) { list.append(ep) }
            }
        }
        return list
    }()

    /// "188.114.97.1" of "188.114.97.1:854".
    static func ip(of endpoint: String) -> String {
        endpoint.lastIndex(of: ":").map { String(endpoint[..<$0]) } ?? endpoint
    }

    /// The addresses one search tries, `max` at most: `remembered` ones first, then
    /// `candidates`. `silent` are addresses that didn't answer plain TCP where others did, so
    /// this network probably blocks them whatever the port: they go last (not out: a guess).
    /// `justFailed`, the address WARP was on when the search started, is left out.
    static func searchOrder(remembered: [String], silent: [String] = [], justFailed: String? = nil, max: Int) -> [String] {
        var list: [String] = []
        for ep in remembered.prefix(rememberedFirst) + candidates where ep != justFailed && !list.contains(ep) {
            list.append(ep)
        }
        let blocked = list.filter { silent.contains(ip(of: $0)) }
        return Array((list.filter { !blocked.contains($0) } + blocked).prefix(max))
    }

    /// An "IPv4:port", so nothing else that was saved reaches warp-cli's command line.
    static func isEndpoint(_ s: String) -> Bool {
        let parts = s.split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count == 2, let port = UInt16(parts[1]), port > 0 else { return false }
        var addr = in_addr()
        return inet_pton(AF_INET, String(parts[0]), &addr) == 1
    }

    /// `list` with `endpoint` first.
    static func adding(_ endpoint: String, to list: [String]) -> [String] {
        guard isEndpoint(endpoint) else { return list }
        return Array(([endpoint] + list.filter { $0 != endpoint }).prefix(remember))
    }

    /// The addresses WARP connected through on this Mac, the last one first.
    static var remembered: [String] {
        (UserDefaults.standard.stringArray(forKey: defaultsKey) ?? []).filter(isEndpoint)
    }

    /// WARP connected through `endpoint`: the first one to try next time.
    static func remember(_ endpoint: String) {
        let old = remembered
        let new = adding(endpoint, to: old)
        if new != old { UserDefaults.standard.set(new, forKey: defaultsKey) }
    }
}

/// How slow this network is, and which of WARP's addresses it lets through at all, from plain
/// TCP connects to them (port 443: they serve ordinary HTTPS too). Tells a connect how long an
/// address is worth waiting for: a working one answers within a few round trips, so on a 50 ms
/// link a silent address is given up on in 5 s, not 18; on a link with 1.3 s round trips it
/// still gets the time it needs. Same as windows/core/src/link.rs.
struct Link: Equatable {
    /// The middle one of the answers' round trips; nil if nothing answered.
    var rtt: TimeInterval?
    /// WARP addresses that didn't answer although others did.
    var silent: [String] = []

    /// What an address that doesn't answer is given while the round trip isn't known.
    static let quickUnknown: TimeInterval = 10
    /// A connect that takes longer than this counts as no answer.
    private static let connectLimit: TimeInterval = 2.5

    /// How long an address may stay silent before it is given up on: 4 s and ten round trips
    /// (5 s at least, 18 s at most).
    var quick: TimeInterval { rtt.map { min(max(4 + 10 * $0, 5), 18) } ?? Self.quickUnknown }

    /// Fast enough that an address silent for all of `quick` hardly answers later either.
    var fast: Bool { rtt.map { $0 <= 0.25 } ?? false }

    static func from(_ answers: [(ip: String, rtt: TimeInterval?)]) -> Link {
        let times = answers.compactMap { $0.rtt }.sorted()
        guard !times.isEmpty else { return Link() }
        let silent = answers.filter { $0.rtt == nil && Endpoints.ips.contains($0.ip) }.map { $0.ip }
        // All of WARP's silent and only the reference answering says nothing about which to try.
        return Link(rtt: times[times.count / 2], silent: silent.count == Endpoints.ips.count ? [] : silent)
    }

    /// Measures this network (one round trip, usually; 3 s at most). With WARP off, or not on
    /// yet: with WARP on, the connects would go through it.
    static func measure() -> Link {
        // 1.1.1.1 is only the reference for the round trip, where all of WARP's are blocked.
        let link = measure((Endpoints.ips + ["1.1.1.1"]).map { ($0, 443) })
        Log.write("network: round trip " + (link.rtt.map { "\(Int($0 * 1000)) ms" } ?? "unknown (no answer)")
            + (link.silent.isEmpty ? "" : ", no answer from \(link.silent.joined(separator: ", "))")
            + "; an address gets \(Int(link.quick)) s to answer")
        return link
    }

    /// Connects to all at once. Waits for the first answer, then a moment more for the rest: a
    /// blocked address doesn't hold up the result.
    static func measure(_ targets: [(ip: String, port: UInt16)]) -> Link {
        let started = Clock.now
        var open = targets.compactMap { t in TCP.dial(t.ip, t.port).map { (ip: t.ip, fd: $0, at: Clock.now) } }
        defer { open.forEach { close($0.fd) } }
        var took: [String: TimeInterval] = [:]
        var until = started + connectLimit
        while !open.isEmpty, Clock.now < until {
            var fds = open.map { pollfd(fd: $0.fd, events: Int16(POLLOUT), revents: 0) }
            poll(&fds, nfds_t(fds.count), Int32(max(1, (until - Clock.now) * 1000)))
            for (i, p) in fds.enumerated().reversed() where p.revents != 0 {
                let c = open.remove(at: i)
                if TCP.connected(c.fd) {
                    let rtt = Clock.now - c.at
                    took[c.ip] = rtt
                    until = min(until, Clock.now + rtt * 2 + 0.3)
                }
                close(c.fd)
            }
        }
        return from(targets.map { ($0.ip, took[$0.ip]) })
    }

    /// A measurement running next to something else.
    final class Measuring {
        private let lock = NSLock()
        private var link: Link?

        init() {
            DispatchQueue.global(qos: .userInitiated).async {
                let link = Link.measure()
                self.lock.lock()
                self.link = link
                self.lock.unlock()
            }
        }

        /// The result, or nil while it runs.
        var result: Link? {
            lock.lock()
            defer { lock.unlock() }
            return link
        }
    }
}

/// Seconds that only go forward (the wall clock can jump).
enum Clock {
    static var now: TimeInterval { ProcessInfo.processInfo.systemUptime }
}

/// Bare TCP connects, for timing: started without waiting, watched with poll().
enum TCP {
    /// Starts connecting to `ip:port`; nil if that fails at once (no network). The caller closes it.
    static func dial(_ ip: String, _ port: UInt16) -> Int32? {
        let fd = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP)
        guard fd >= 0 else { return nil }
        var one: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, socklen_t(MemoryLayout<Int32>.size))
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = port.bigEndian
        guard inet_pton(AF_INET, ip, &addr.sin_addr) == 1, fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK) == 0 else {
            close(fd)
            return nil
        }
        let r = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) }
        }
        guard r == 0 || errno == EINPROGRESS else {
            close(fd)
            return nil
        }
        return fd
    }

    /// Whether the connect that poll() reported on ended well.
    static func connected(_ fd: Int32) -> Bool {
        var err: Int32 = 0
        var len = socklen_t(MemoryLayout<Int32>.size)
        return getsockopt(fd, SOL_SOCKET, SO_ERROR, &err, &len) == 0 && err == 0
    }
}

private final class Box<T> { var value: T? }

/// Runs both at the same time, for two questions that don't depend on each other.
func both<A, B>(_ a: @escaping () -> A, _ b: () -> B) -> (A, B) {
    let box = Box<A>()
    let group = DispatchGroup()
    DispatchQueue.global(qos: .userInitiated).async(group: group) { box.value = a() }
    let rb = b()
    group.wait()
    return (box.value!, rb)
}
