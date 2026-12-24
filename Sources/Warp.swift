import Foundation

/// Drives the Cloudflare WARP client through warp-cli.
///
/// On the network this was built on, WARP's default endpoints (162.159.192.0/24 ... and
/// engage.cloudflareclient.com) are blocked by IP over UDP and TCP, so WARP sits at
/// "Connecting" forever. Some addresses in 188.114.96.0/22 are not blocked, and WARP
/// connects over WireGuard when forced to one of them with `warp-cli tunnel endpoint set`.
/// (MASQUE did not connect there.) `findEndpoint` tries candidates until one connects.
enum Warp {
    /// Looked up each time: WARP can be installed (from the panel) while Splitwire runs.
    static var cli: String? {
        ["/usr/local/bin/warp-cli", "/opt/homebrew/bin/warp-cli"].first { FileManager.default.isExecutableFile(atPath: $0) }
    }

    static var installed: Bool { cli != nil }

    /// Cloudflare's direct link to the current WARP release for macOS (a .pkg).
    static let downloadURL = URL(string: "https://downloads.cloudflareclient.com/v1/download/macos/ga")!
    /// The signer `pkgutil --check-signature` prints for Cloudflare's package (team ID included).
    static let pkgSigner = "Developer ID Installer: Cloudflare Inc. (68WVV388M8)"
    /// The package at `path` has a valid Developer ID signature from Cloudflare's team.
    static func signedByCloudflare(pkg path: String) -> Bool {
        let sig = run("/usr/sbin/pkgutil", ["--check-signature", path])
        let ok = sig.status == 0
            && sig.out.contains("Status: signed by a developer certificate issued by Apple")
            && sig.out.contains(pkgSigner)
        if !ok { Log.write("WARP download: not a package signed by Cloudflare (pkgutil: \(sig.out.prefix(300)))") }
        return ok
    }

    /// Where "Get Cloudflare WARP" keeps the installer it downloaded.
    static var cachedInstaller: URL {
        let fm = FileManager.default
        return (fm.urls(for: .cachesDirectory, in: .userDomainMask).first ?? fm.temporaryDirectory)
            .appendingPathComponent(Bundle.main.bundleIdentifier ?? "io.github.arpanz.splitwire", isDirectory: true)
            .appendingPathComponent("Cloudflare_WARP.pkg")
    }

    /// Cloudflare's WARP app, for "Open WARP".
    static let appPath = "/Applications/Cloudflare WARP.app"
    static let appBundleID = "com.cloudflare.1dot1dot1dot1.macos"

    /// The most seconds a try waits for "Connected" (the first try and each address in the
    /// search). 18: on a blocking campus network a round trip takes about 1.3 s, and a working
    /// address can need most of that wait before WARP says "Connected". An address that stays
    /// silent gets less (`Link.quick`).
    static let tryTimeout: TimeInterval = 18
    /// Seconds each try takes on top of its wait (disconnect, endpoint set, connect), for the
    /// time estimates. Tune it from the "try took" lines in the log.
    static let tryOverhead: TimeInterval = 2
    /// Most addresses one search tries.
    static let maxTries = 16
    /// How many of them get a second, patient try (`tryTimeout`) when none connected.
    static let patientTries = 3
    /// The least WARP gets over MASQUE (on its own addresses) before a search: it may first have
    /// to fall back from UDP to TCP, which takes it several seconds.
    static let masqueMin: TimeInterval = 12
    /// The least the first address gets, which worked before (or are WARP's own): WireGuard asks
    /// again after 5 s when its first packet got lost. In a search a lost packet hardly matters:
    /// the next address is as good.
    static let firstMin: TimeInterval = 7
    /// How long WARP must read turned off, in a connect of ours, to count as turned off by someone.
    static let offFor: TimeInterval = 0.8
    /// Addresses one search tries: `maxTries`, or fewer if there aren't that many.
    static var searchTries: Int { min(maxTries, Endpoints.candidates.count) }

    /// The most a search takes from try `i` (1-based) on: `tries` addresses that get `quick`
    /// each, then `patient` ones that get the full time.
    static func timeLeft(i: Int, tries: Int, patient: Int = patientTries, quick: TimeInterval = Link.quickUnknown) -> TimeInterval {
        let done = max(i, 1) - 1
        return TimeInterval(max(tries - done, 0)) * (quick + tryOverhead)
            + TimeInterval(min(patient, max(tries + patient - done, 0))) * (tryTimeout + tryOverhead)
    }

    /// Runs warp-cli. They answer in well under a second, unless WARP's service hangs; getting a
    /// new key goes to Cloudflare's API, which can be slow to fail.
    @discardableResult
    static func cmd(_ args: [String]) -> (status: Int32, out: String) {
        guard let cli else { return (-1, "warp-cli not found") }
        return run(cli, args, limit: args.contains("rotate-keys") ? 60 : 10)
    }

    /// "Connected", "Disconnected", "Connecting", ... (nil if warp-cli is missing or not answering).
    static func status() -> String? { statusAndReason()?.status }

    /// The status and its "reason" ("Manual", ...). nil if warp-cli is missing or not answering.
    static func statusAndReason() -> (status: String, reason: String?)? {
        let r = cmd(["-j", "status"])
        return parseStatus(exit: r.status, out: r.out)
    }

    /// How far WARP has got while it reads "Connecting", from the reason it gives.
    enum Stage: Equatable {
        /// Still waiting for the address to answer (or not even dialing yet).
        case waiting
        /// The address answered: WARP is setting up the tunnel, routes, firewall and DNS.
        case answered
        /// No reason given (older versions), or one we don't know.
        case unknown

        /// The steps between Disconnected and Connected, in order, are in Cloudflare's docs
        /// ("Client connectivity status"). "Happy Eyeballs" is WARP looking for an address that
        /// answers; everything after it means one did. Same as `Stage` in windows/core/src/warp.rs.
        static func of(_ reason: String?) -> Stage {
            let r = (reason ?? "").lowercased().filter { $0.isASCII && ($0.isLetter || $0.isNumber) }
            let waiting = ["initializingsettings", "checkingnetwork", "happyeyeballs", "nonetwork"]
            let answered = [
                "establishingconnection", "initializingtunnelinterface", "startingpackettunnel", "connectingpackettunnel",
                "configuringinitialfirewall", "settingroutes", "configuringfirewallrules", "checkingforroutetodnsendpoint",
                "configuringlocalsockets", "configuringlocaldnsproxy", "applyingdnssettings", "configuringforwardproxy",
                "performingconnectivitychecks", "validating", "ensuringmtlsidentity",
            ]
            if waiting.contains(where: r.contains) { return .waiting }
            return answered.contains(where: r.contains) ? .answered : .unknown
        }
    }

    /// "Disconnected" because someone (or Splitwire) turned WARP off. WARP also reads that for a
    /// moment by itself ("Settings changed").
    static func turnedOff(_ st: (status: String, reason: String?)?) -> Bool {
        guard let st, st.status == "Disconnected" else { return false }
        return st.reason?.range(of: "manual", options: .caseInsensitive) != nil || st.reason == nil
    }

    /// `warp-cli -j status` output to (status, reason). A WARP whose setup isn't done may not
    /// print JSON at all; when its words mention the registration, that is kept as the reason so
    /// the panel can say "Finish WARP's setup first" (not "WARP isn't responding").
    static func parseStatus(exit: Int32, out: String) -> (status: String, reason: String?)? {
        if exit == 0, let start = out.firstIndex(of: "{"), let end = out.lastIndex(of: "}"), start < end,
           let obj = try? JSONSerialization.jsonObject(with: Data(out[start...end].utf8)) as? [String: Any],
           let st = obj["status"] as? String {
            let reason: String?
            switch obj["reason"] {
            case let r as String: reason = r
            case let r?: reason = "\(r)"
            case nil: reason = nil
            }
            return (st, reason)
        }
        let words = out.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        if words.range(of: "registration", options: .caseInsensitive) != nil {
            return ("Unregistered", String(words.prefix(160)))
        }
        return nil
    }

    /// WARP's first-time setup (its terms) isn't done: the status isn't one of the usual three
    /// and mentions the registration. Unverified on a fresh install; a miss only means the
    /// refusal after a click says it instead.
    static func needsSetup(status: String?, reason: String?) -> Bool {
        guard let status, !["Connected", "Connecting", "Disconnected"].contains(status) else { return false }
        return "\(status) \(reason ?? "")".range(of: "registration", options: .caseInsensitive) != nil
    }

    static func endpointOverride() -> String? { endpointOverride(in: cmd(["settings"]).out) }

    /// The "Override WARP endpoint:" of `warp-cli settings`.
    static func endpointOverride(in settings: String) -> String? {
        for line in settings.split(separator: "\n") where line.contains("Override WARP endpoint:") {
            let v = line.components(separatedBy: "Override WARP endpoint:").last?.trimmingCharacters(in: .whitespaces) ?? ""
            return v.isEmpty ? nil : v
        }
        return nil
    }

    /// The "Mode:" of `warp-cli settings`: "Warp", "WarpWithDnsOverHttps", "DnsOverHttps",
    /// "WarpProxy on port 40000", "TunnelOnly"... (not the "Exclude mode" list header).
    static func mode(in settings: String) -> String? {
        guard let line = settings.components(separatedBy: .newlines).first(where: { $0.contains("Mode:") && !$0.contains("mode:") }),
              let value = line.components(separatedBy: "Mode:").dropFirst().first?.trimmingCharacters(in: .whitespaces),
              !value.isEmpty else { return nil }
        return value
    }

    /// Whether the mode carries all traffic through WARP: not the DNS-only modes or the local
    /// proxy mode. nil when the mode is unknown.
    static func fullTunnel(_ mode: String?) -> Bool? {
        guard let m = mode else { return nil }
        return (m.hasPrefix("Warp") && !m.hasPrefix("WarpProxy")) || m.hasPrefix("TunnelOnly")
    }

    /// The status, and what WARP is set to (`settingsInfo`) if `settings` or if it is connected.
    /// With no answer, no settings either: they are as they were.
    static func look(settings: Bool) -> (status: (status: String, reason: String?)?, info: (endpoint: String?, mode: String?)?) {
        if settings {
            let (st, info) = both({ Warp.statusAndReason() }, { settingsInfo() })
            return (st, st == nil ? nil : info)
        }
        let st = statusAndReason()
        return (st, st?.status == "Connected" ? settingsInfo() : nil)
    }

    /// What WARP is set to, read once for a whole connect: `warp-cli settings` and
    /// `warp-cli registration show`.
    struct Setup {
        /// The endpoint override ("188.114.97.1:854").
        var endpoint: String?
        var onWireGuard = false
        var key: KeyKind?

        /// On WireGuard with a MASQUE key, WARP dials MASQUE: it needs a new key first.
        var needsKey: Bool { onWireGuard && key == .masque }
        /// On WireGuard with a key for it: `setupRekeyNeeded` would find nothing to do.
        var settled: Bool { onWireGuard && key != .masque }
    }

    /// Asks WARP to connect and reads what it is set to at the same time, so a connect starts
    /// with the click. (With a key that can't work, `ensureWireGuardKey` turns it off again.)
    static func connectAndRead() -> (refused: Failure?, setup: Setup) {
        let (refused, setup) = both({ Warp.connect() }, { () -> Setup in
            let (key, settings) = both({ Warp.keyKind() }, { cmd(["settings"]).out })
            let wireGuard = protocolName(in: settings)?.caseInsensitiveCompare("WireGuard") == .orderedSame
            return Setup(endpoint: endpointOverride(in: settings), onWireGuard: wireGuard, key: key)
        })
        return (refused, setup)
    }

    /// The endpoint override and the mode, from one `warp-cli settings`.
    static func settingsInfo() -> (endpoint: String?, mode: String?) {
        let out = cmd(["settings"]).out
        return (endpointOverride(in: out), mode(in: out))
    }

    // MARK: The registration's key
    //
    // A WARP registration made while MASQUE was the default (new installs since late 2025) holds
    // an ECDSA P-256 key, which only MASQUE uses. Set to WireGuard, such a WARP still dials MASQUE,
    // and on a network that only lets WireGuard through it never connects (seen 2026-12-01 on
    // Windows, WARP 2026.9.3927). `warp-cli tunnel rotate-keys` with the protocol on WireGuard gets
    // it a WireGuard (Curve25519) key, but that needs Cloudflare's API, which such networks often block.

    enum KeyKind: Equatable {
        /// 32-byte Curve25519 key, printed as 64 hex digits.
        case wireGuard
        /// DER-encoded ECDSA P-256 public key ("3059301306072a8648ce3d0201…").
        case masque
    }

    /// The kind of the "Public key:" in `warp-cli registration show`; nil when missing or unfamiliar.
    static func keyKind(in out: String) -> KeyKind? {
        guard let line = out.components(separatedBy: .newlines).first(where: { $0.lowercased().contains("public key:") }),
              let range = line.range(of: "public key:", options: .caseInsensitive) else { return nil }
        let key = line[range.upperBound...].trimmingCharacters(in: .whitespaces)
        guard !key.isEmpty, key.allSatisfy({ $0.isASCII && $0.isHexDigit }) else { return nil }
        if key.count == 64 { return .wireGuard }
        // Only an exact P-256 key counts as MASQUE: that verdict disconnects and re-keys WARP, so
        // an unfamiliar format must not trigger it.
        if key.count == 182, key.lowercased().hasPrefix("3059301306072a8648ce3d020106082a8648ce3d030107034200") { return .masque }
        return nil
    }

    static func keyKind() -> KeyKind? {
        let r = cmd(["registration", "show"])
        return r.status == 0 ? keyKind(in: r.out) : nil
    }

    /// Splitwire may change WARP's address by itself: a free WARP with a WireGuard key. A managed
    /// one (Zero Trust) is its administrator's.
    static func mayHeal() -> Bool {
        let r = cmd(["registration", "show"])
        return r.status == 0 && isFreeAccount(r.out) && keyKind(in: r.out) == .wireGuard
    }

    /// The "WARP tunnel protocol:" of `warp-cli settings`: "WireGuard", "MASQUE".
    static var protocolName: String? { protocolName(in: cmd(["settings"]).out) }

    static func protocolName(in settings: String) -> String? {
        for line in settings.components(separatedBy: .newlines) where line.contains("WARP tunnel protocol:") {
            let value = line.components(separatedBy: "WARP tunnel protocol:").last?.trimmingCharacters(in: .whitespaces) ?? ""
            return value.isEmpty ? nil : value
        }
        return nil
    }

    /// True if `warp-cli settings` says the tunnel protocol is WireGuard.
    static var protocolIsWireGuard: Bool {
        protocolName?.caseInsensitiveCompare("WireGuard") == .orderedSame
    }

    /// What `ensureWireGuardKey` did.
    enum KeyStep: Equatable {
        /// No MASQUE key, the key can't be read, or WARP refused WireGuard (a managed profile).
        case notNeeded
        /// WARP has a WireGuard key now.
        case rekeyed
        /// WARP kept its MASQUE key: Cloudflare's API can't be reached here. Why, for the log
        /// and "Technical details".
        case failed(detail: String)
    }

    /// Makes sure WARP has a WireGuard key, re-keying (protocol set to WireGuard first) if it has
    /// a MASQUE one. Leaves WARP disconnected when it re-keys. Only ever called when WARP is
    /// (about to be) set to WireGuard, where a MASQUE key is the broken state.
    static func ensureWireGuardKey(progress: (WarpActivity) -> Void) -> KeyStep {
        guard keyKind() == .masque else { return .notNeeded }
        Log.write("WARP's key is for MASQUE; getting a WireGuard key")
        progress(.finishingSetup)
        cmd(["disconnect"])
        let set = cmd(["tunnel", "protocol", "set", "WireGuard"])
        if set.status != 0 { Log.write("warp-cli tunnel protocol set WireGuard failed: \(set.out.trimmingCharacters(in: .whitespacesAndNewlines))") }
        guard protocolIsWireGuard else {
            Log.write("WARP did not switch to WireGuard; not re-keying")
            return .notNeeded
        }
        // Its exit status isn't trusted: the key itself says whether it worked (read a few
        // times, in case the new key takes a moment to show).
        let r = cmd(["tunnel", "rotate-keys"])
        var kind = keyKind()
        for _ in 0..<4 where kind == .masque {
            usleep(500_000)
            kind = keyKind()
        }
        if kind != .masque {
            Log.write("WARP re-keyed; its key now reads \(kind.map { "\($0)" } ?? "unknown")")
            return .rekeyed
        }
        var why = r.out.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        if why.hasPrefix("Error:") { why = String(why.dropFirst(6)) }
        why = why.trimmingCharacters(in: .whitespaces)
        while why.hasSuffix(".") { why.removeLast() }
        if r.status == 0 || why.isEmpty { why = r.status == 0 ? "WARP kept its MASQUE key" : "warp-cli exit status \(r.status)" }
        if why.count > 120 { why = why.prefix(117) + "…" }
        Log.write("WARP could not get a WireGuard key: \(r.out.trimmingCharacters(in: .whitespacesAndNewlines)) (exit \(r.status))")
        return .failed(detail: "WARP's key only works with MASQUE; warp-cli tunnel rotate-keys: \(why)")
    }

    /// Why the hotspot card (`needsHotspot`) no longer applies, or nil to keep it: the key now
    /// reads as WireGuard, the protocol isn't WireGuard any more (the user reset it), or WARP has
    /// a new registration. A key that can't be read keeps it.
    static func hotspotSettled(key: KeyKind?, protocolName: String?, deviceID: String?, savedDeviceID: String?) -> String? {
        if key == .wireGuard { return "its key is a WireGuard key now" }
        if let p = protocolName, p.caseInsensitiveCompare("WireGuard") != .orderedSame { return "its protocol is \(p) now" }
        if let id = deviceID, let saved = savedDeviceID, id != saved { return "it has a new registration" }
        return nil
    }

    // MARK: The WireGuard key at setup
    //
    // Re-keying needs Cloudflare's API, which a network that blocks WARP often blocks too. A fresh
    // WARP is registered on a network that reaches Cloudflare (registration needs the API as
    // well), so the first time Splitwire sees it connected is the moment to get it a WireGuard
    // key: later, on the blocked network, it would need another trip to a hotspot.
    //
    // Only for a free WARP whose protocol is still Cloudflare's default (not one the user chose
    // with warp-cli, nor a Zero Trust one), at most `setupTries` times per registration. The
    // protocol has to stay WireGuard afterwards: on MASQUE, WARP replaces the key with a P-256
    // one by itself (seen 2026-12-01: a 64-hex key became `3059…` after `protocol reset` +
    // connect). If WireGuard then can't connect where MASQUE did, the controller puts MASQUE
    // back (`undoSetupRekey`).

    private static let setupTries = 3
    /// Device ID -> tries so far; `settled` once done for good.
    private static let keyedDefaultsKey = "warpKeyedRegistrations"
    private static let settled = 1_000

    /// The "Device ID:" of `warp-cli registration show`.
    static func deviceID(in out: String) -> String? {
        guard let line = out.components(separatedBy: .newlines).first(where: { $0.lowercased().contains("device id:") }),
              let range = line.range(of: "device id:", options: .caseInsensitive) else { return nil }
        let id = line[range.upperBound...].trimmingCharacters(in: .whitespaces)
        return id.isEmpty ? nil : id
    }

    /// `warp-cli registration show` says "Account type: Free".
    static func isFreeAccount(_ out: String) -> Bool {
        out.components(separatedBy: .newlines).contains { line in
            guard let r = line.range(of: "account type:", options: .caseInsensitive) else { return false }
            return line[r.upperBound...].trimmingCharacters(in: .whitespaces).caseInsensitiveCompare("free") == .orderedSame
        }
    }

    /// The protocol line of `warp-cli settings` shows a value someone chose ("(user set)",
    /// "(consumer overrides)"), not Cloudflare's default.
    static func protocolChosen(_ settings: String) -> Bool {
        guard let line = settings.components(separatedBy: .newlines).first(where: { $0.contains("WARP tunnel protocol:") }) else { return false }
        let l = line.trimmingCharacters(in: .whitespaces).lowercased()
        return l.hasPrefix("(user set)") || l.hasPrefix("(consumer overrides)")
    }

    private static func keyedTries(_ id: String) -> Int {
        (UserDefaults.standard.dictionary(forKey: keyedDefaultsKey) as? [String: Int])?[id] ?? 0
    }

    private static func setKeyedTries(_ id: String, _ n: Int) {
        var all = (UserDefaults.standard.dictionary(forKey: keyedDefaultsKey) as? [String: Int]) ?? [:]
        all[id] = n
        UserDefaults.standard.set(all, forKey: keyedDefaultsKey)
    }

    /// With WARP connected: the device ID if this is a free WARP on Cloudflare's default
    /// protocol with a MASQUE key, and Splitwire may still try to get it a WireGuard key. nil
    /// otherwise (also when it can't tell).
    static func setupRekeyNeeded() -> String? {
        let r = cmd(["registration", "show"])
        guard r.status == 0, isFreeAccount(r.out), keyKind(in: r.out) == .masque, let id = deviceID(in: r.out) else { return nil }
        let settings = cmd(["settings"]).out
        if protocolChosen(settings), !protocolIsWireGuard { return nil } // MASQUE chosen on purpose: leave it
        return keyedTries(id) < setupTries ? id : nil
    }

    /// Gets the registration `id` a WireGuard key now (protocol set to WireGuard). The protocol it
    /// had if it re-keyed, for `undoSetupRekey`; nil if not, and then the protocol is as it was.
    /// Leaves WARP disconnected (unless there was nothing to do).
    static func setupRekey(_ id: String, progress: (WarpActivity) -> Void) -> String? {
        let tries = keyedTries(id)
        setKeyedTries(id, tries + 1) // first: a failure isn't retried forever
        // The key was a MASQUE one, so MASQUE is what to go back to if the setting can't be read.
        let before = protocolName ?? "MASQUE"
        if case .failed = ensureWireGuardKey(progress: progress) {
            restoreProtocol(before)
            Log.write("WARP keeps its MASQUE key for now (protocol back to \(before))")
            return nil
        }
        // Re-keyed, or nothing to do / WireGuard refused (managed): settled either way.
        setKeyedTries(id, settled)
        return keyKind() == .masque ? nil : before
    }

    /// Back to the protocol WARP had before `setupRekey`: Cloudflare's default (`reset`, so it
    /// isn't then taken for a choice the user made), or WireGuard as it was.
    private static func restoreProtocol(_ before: String) {
        if before.caseInsensitiveCompare("WireGuard") != .orderedSame { cmd(["tunnel", "protocol", "reset"]) }
    }

    /// WireGuard didn't connect after `setupRekey` where MASQUE had: back to the protocol it had
    /// (`before`), with a key for it (Cloudflare was reachable a moment ago). Nothing to undo if
    /// it was on WireGuard already. Leaves WARP disconnected.
    static func undoSetupRekey(_ before: String) {
        guard before.caseInsensitiveCompare("WireGuard") != .orderedSame else { return }
        Log.write("WARP: WireGuard doesn't get through here; back to Cloudflare's default protocol")
        cmd(["disconnect"])
        restoreProtocol(before)
        // A fixed endpoint only answers WireGuard: on MASQUE it would never connect anywhere.
        cmd(["tunnel", "endpoint", "reset"])
        cmd(["tunnel", "rotate-keys"])
        Log.write("WARP's key after going back: \(keyKind().map { "\($0)" } ?? "unknown")")
    }

    /// How a WARP job ended, when it didn't end connected.
    enum Failure: Error, Equatable {
        /// The search tried `tried` addresses and none connected.
        case noEndpoint(tried: Int)
        /// warp-cli refused to connect; its own words (empty if it said nothing).
        case refused(String)
        /// Stop was clicked, or WARP was turned off elsewhere while Splitwire was healing it (or
        /// Splitwire is quitting).
        case stopped
        /// WARP has a MASQUE key and couldn't get another here: the hotspot card.
        case noKey(String)
        /// WARP didn't come back on after the setup step.
        case reconnectFailed
        /// WARP didn't come back on when reconnected for a faster route.
        case routeFailed

        /// What the card shows; nil for `noKey`, which is the hotspot card (`needsHotspot`).
        var problem: WarpProblem? {
            switch self {
            case .noEndpoint(let n): return .noAddress(tried: n)
            case .refused(let out): return Warp.classifyRefusal(out)
            case .noKey, .stopped: return nil
            case .reconnectFailed: return .reconnectFailed
            case .routeFailed: return .routeFailed
            }
        }
    }

    /// A refusal that mentions WARP's registration or terms means its setup isn't done;
    /// anything else is a plain refusal. Either way its words only go under "Technical details".
    static func classifyRefusal(_ out: String) -> WarpProblem {
        let why = out.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        if why.isEmpty { return .refused(detail: nil) }
        if why.range(of: "registration", options: .caseInsensitive) != nil
            || why.range(of: "terms", options: .caseInsensitive) != nil {
            return .notSetUp(detail: why)
        }
        return .refused(detail: why)
    }

    /// Asks WARP to connect. nil if it accepted.
    static func connect() -> Failure? {
        let r = cmd(["connect"])
        guard r.status != 0 else { return nil }
        return refused(r.out)
    }

    private static func refused(_ out: String) -> Failure {
        let why = out.trimmingCharacters(in: .whitespacesAndNewlines)
        Log.write("warp-cli connect failed: \(why.isEmpty ? "(no output)" : why)")
        return .refused(why)
    }

    /// Disconnects and waits up to `seconds` for WARP to say so; asks once more if it doesn't.
    /// False if it still answers, but not "Disconnected".
    @discardableResult
    static func disconnect(wait seconds: TimeInterval = 5) -> Bool {
        for attempt in 0..<2 {
            cmd(["disconnect"])
            let started = Clock.now
            while Clock.now - started < seconds {
                guard let st = status(), st != "Disconnected" else { return true }
                pause(Clock.now - started)
            }
            if attempt == 0 { Log.write("WARP still not disconnected after \(Int(seconds)) s; asking again") }
        }
        return false
    }

    /// Whether this Mac has an IPv4 route to WARP's addresses (a hotspot on an IPv6-only mobile
    /// network has none). Connects a UDP socket, which sends nothing. Only "network unreachable"
    /// (or "no route to host") counts as no route; anything inconclusive counts as a route.
    static func hasIPv4Route(to ip: String = "188.114.97.1", port: UInt16 = 854) -> Bool { ipv4Way(to: ip, port: port).route }

    /// This Mac's own address on the way to WARP's: it changes with the network. nil without one.
    static func localIPv4() -> String? { ipv4Way(to: "188.114.97.1", port: 854).local }

    private static func ipv4Way(to ip: String, port: UInt16) -> (route: Bool, local: String?) {
        let fd = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP)
        guard fd >= 0 else { return (true, nil) }
        defer { close(fd) }
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = port.bigEndian
        guard inet_pton(AF_INET, ip, &addr.sin_addr) == 1 else { return (true, nil) }
        let r = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) }
        }
        guard r == 0 else {
            let e = errno
            return (e != ENETUNREACH && e != EHOSTUNREACH, nil)
        }
        var own = sockaddr_in()
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        let named = withUnsafeMutablePointer(to: &own) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(fd, $0, &len) }
        }
        var text = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
        guard named == 0, inet_ntop(AF_INET, &own.sin_addr, &text, socklen_t(text.count)) != nil else { return (true, nil) }
        return (true, String(cString: text))
    }

    /// Between two status reads, `waited` into a wait: short at first, when the answer is likely
    /// any moment, then easier on the computer.
    private static func pause(_ waited: TimeInterval) {
        usleep(waited < 2 ? 50_000 : waited < 6 ? 120_000 : 250_000)
    }

    /// How a wait for "Connected" ended.
    enum Waited: Equatable {
        case connected
        /// The address never answered, as far as WARP says.
        case silent
        /// It answered, but WARP didn't get to Connected.
        case answered
        /// Not connected, and this WARP doesn't say how far it got.
        case unsure
        /// `stop()` turned true.
        case stopped
        /// Someone else turned WARP off (`yields`).
        case turnedOff
    }

    /// Waits for "Connected": `full` seconds once the address answered, `quick` while it stays
    /// silent. Bound by the clock, not a count of reads: each status read itself takes time.
    /// `yields`: Splitwire connects by itself, not for a click. When WARP is turned off meanwhile
    /// (in Cloudflare's app, say), that is what the user wants, and the wait ends.
    static func wait(quick: () -> TimeInterval, full: TimeInterval = tryTimeout, yields: Bool = false, stop: () -> Bool) -> Waited {
        let started = Clock.now
        var far = Stage.unknown
        var offSince: TimeInterval?
        while true {
            if stop() { return .stopped }
            // The time before the read: a connection that came up while the last status was being
            // read counts (else the caller tears down a tunnel that just worked).
            let waited = Clock.now - started
            let st = statusAndReason()
            if st?.status == "Connected" { return .connected }
            if turnedOff(st) {
                let since = offSince ?? waited
                offSince = since
                if yields, waited - since >= offFor { return .turnedOff }
            } else {
                offSince = nil
                let stage = Stage.of(st?.reason)
                if far != .answered, stage != .unknown { far = stage }
            }
            if waited >= (far == .answered ? full : min(quick(), full)) {
                if yields, offSince != nil { return .turnedOff }
                switch far {
                case .answered: return .answered
                case .waiting: return .silent
                case .unknown: return .unsure
                }
            }
            pause(waited)
        }
    }

    /// Waits up to `seconds` for "Connected".
    static func waitConnected(_ seconds: TimeInterval, stop: () -> Bool) -> Bool {
        wait(quick: { seconds }, full: seconds, stop: stop) == .connected
    }

    /// The first try of a connect, while `link` is being measured: up to `tryTimeout`, less if the
    /// address stays silent. `wireGuard`: WARP is on WireGuard (else it may take its time to fall
    /// back to another protocol).
    static func waitFirstTry(wireGuard: Bool, link: Link.Measuring, stop: () -> Bool) -> Bool {
        let least = wireGuard ? firstMin : masqueMin
        // Not measured yet: the most, until it is.
        return wait(quick: { max(link.result?.quick ?? tryTimeout, least) }, stop: stop) == .connected
    }

    // MARK: The route WARP lands on
    //
    // On the network this was built on, WARP's traffic takes one of two routes: Cloudflare in
    // Singapore (about 85 ms round trips) or in Marseille (about 140 ms, and much further from
    // Asian game and web servers). The upstream picks the link from the packets' addresses and
    // ports, so the route is fixed for one local port and endpoint. WARP keeps its local port
    // across reconnects to the same endpoint, so a plain reconnect lands on the same route; a
    // change to the endpoint setting gets it a new port (measured 2026-12-03). So after
    // connecting, Splitwire times the tunnel, and while the route is slower than one it has seen,
    // switches the endpoint away and back and reconnects (`reroll`). The user's endpoint stays.
    // Same rules as `settle_route` in windows/core/src/warp.rs.

    /// The tunnel's round trip (the fastest of a few TCP connects to Cloudflare's edge through
    /// it: WARP answers TCP at the Cloudflare city it exits in) and that city's code ("SIN").
    struct Route: Equatable {
        let ms: Int
        let colo: String?
        var text: String { "\(ms) ms via \(colo ?? "an unknown city")" }
    }

    /// Connects WARP makes at most to find a fast route (the first included).
    static let routeTries = 8
    /// Connects before a route can be kept while only one city is known: three alike say a little
    /// (all slow 1 time in 8 where two routes are equally likely), two say less. Connects of
    /// earlier runs count (`Seen.draws`): on a network with one route, only the first reconnects.
    static let routeSamples = 3
    /// A route this fast is kept at once: the nearest Cloudflare city, nothing to gain.
    static let nearMS = 50
    /// No reconnect starts after this, so the switch isn't held for long where connects are slow.
    static let routeBudget: TimeInterval = 30
    /// How long the cities seen are remembered: a fresh draw knows at once whether it landed on
    /// the fast one.
    static let routeMemory: TimeInterval = 24 * 3600
    private static let routesDefaultsKey = "warpRoutes"
    private static let routesSavedDefaultsKey = "warpRoutesSaved"
    private static let routesMissedDefaultsKey = "warpRoutesMissed"
    private static let routesDrawsDefaultsKey = "warpRoutesDraws"

    /// The city in a Cloudflare reply: the suffix of its "CF-RAY: a644195988a3dc97-SIN" header
    /// (plain HTTP to 1.1.1.1 gets a redirect, which carries one too), else a "colo=" line.
    static func colo(in reply: String) -> String? {
        let lines = reply.components(separatedBy: .newlines)
        var found: String?
        for l in lines {
            guard let colon = l.firstIndex(of: ":") else { continue }
            guard l[..<colon].trimmingCharacters(in: .whitespaces).caseInsensitiveCompare("cf-ray") == .orderedSame else { continue }
            let value = l[l.index(after: colon)...].trimmingCharacters(in: .whitespaces)
            if let dash = value.lastIndex(of: "-") { found = String(value[value.index(after: dash)...]) }
            break
        }
        if found == nil {
            found = lines.first(where: { $0.hasPrefix("colo=") }).map { String($0.dropFirst(5)).trimmingCharacters(in: .whitespaces) }
        }
        guard let c = found, !c.isEmpty, c.count <= 5, c.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber) }) else { return nil }
        return c
    }

    /// As good as the best route seen: within 15 % (and 10 ms, for noise) of its round trip.
    static func asGood(_ ms: Int, _ best: Int) -> Bool { ms <= best * 115 / 100 + 10 }

    /// Connects in a row after which a city never reached counts as gone (another network, say):
    /// with two routes equally likely, a city still there is missed 1 time in 32.
    static let forgetAfter = 5

    /// The cities seen, each with its fastest round trip (one timing can be noisy: a route
    /// measured 84 ms on one connect and 177 ms on another), from this run and remembered ones.
    struct Seen: Equatable {
        var cities: [String: Int] = [:]
        /// Connects since WARP last landed on each city.
        var missed: [String: Int] = [:]
        /// Connects timed, in all.
        var draws = 0
        /// The fastest timing with no city known.
        var unknown: Int?

        mutating func add(_ r: Route) {
            draws += 1
            guard let c = r.colo else { unknown = min(unknown ?? r.ms, r.ms); return }
            for k in cities.keys { missed[k, default: 0] += 1 }
            cities[c] = min(cities[c] ?? r.ms, r.ms)
            missed[c] = 0
        }

        var best: Int? { (Array(cities.values) + (unknown.map { [$0] } ?? [])).min() }

        /// How fast `r`'s route is: its city's best, or its own timing if the city is unknown.
        func speed(_ r: Route) -> Int { r.colo.flatMap { cities[$0] } ?? r.ms }

        /// Forget the cities the last `forgetAfter` connects never reached: another network, or
        /// routes gone. (Called when a run ends without the fastest one.)
        mutating func dropUnreached() {
            cities = cities.filter { (missed[$0.key] ?? 0) < Warp.forgetAfter }
            missed = missed.filter { cities[$0.key] != nil }
        }

        /// What was remembered, unless saved more than `routeMemory` ago (or in the future).
        /// (Splitwire 0.5.0 and older saved only the cities.)
        static func remembered(_ cities: [String: Int]?, missed: [String: Int]? = nil, draws: Int = 0, saved: Date?, now: Date = Date()) -> Seen {
            guard let cities, let saved, saved <= now, now.timeIntervalSince(saved) <= Warp.routeMemory else { return Seen() }
            let good = cities.filter { k, _ in !k.isEmpty && k.count <= 5 && k.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber) } }
            return Seen(cities: good, missed: (missed ?? [:]).filter { good[$0.key] != nil }, draws: max(draws, 0))
        }

        static func load() -> Seen {
            let d = UserDefaults.standard
            return remembered(d.dictionary(forKey: Warp.routesDefaultsKey) as? [String: Int],
                              missed: d.dictionary(forKey: Warp.routesMissedDefaultsKey) as? [String: Int],
                              draws: d.integer(forKey: Warp.routesDrawsDefaultsKey),
                              saved: d.object(forKey: Warp.routesSavedDefaultsKey) as? Date)
        }

        func save() {
            let d = UserDefaults.standard
            d.set(cities, forKey: Warp.routesDefaultsKey)
            d.set(missed, forKey: Warp.routesMissedDefaultsKey)
            d.set(draws, forKey: Warp.routesDrawsDefaultsKey)
            d.set(Date(), forKey: Warp.routesSavedDefaultsKey)
        }
    }

    /// Keep the route `r`, already added to `seen`? When its city is as good as the best seen,
    /// and either two cities are known (so it is the faster one) or `routeSamples` connects were
    /// timed. With no city known: when it is a fifth faster than every timing before
    /// (`bestBefore`), or from the `routeSamples`th connect on, as good as the best.
    static func keepRoute(_ r: Route, seen: Seen, bestBefore: Int?) -> Bool {
        let good = asGood(seen.speed(r), seen.best ?? r.ms)
        if r.colo == nil {
            return bestBefore.map { r.ms * 100 <= $0 * 80 } == true || (seen.draws >= routeSamples && good)
        }
        return good && (seen.cities.count >= 2 || seen.draws >= routeSamples)
    }

    /// One of `measureRoute`'s connects.
    private struct Dial {
        let fd: Int32
        let started: TimeInterval
        /// Asks for the city once connected.
        let asks: Bool
        var up = false
        var reply = [UInt8]()
    }

    /// Times the route WARP is on now: nil if Cloudflare's edge can't be reached through it.
    /// The connects overlap, so this takes about half a second, whatever the round trip.
    static func measureRoute(at ip: String = "1.1.1.1", port: UInt16 = 80) -> Route? {
        // The first connects after WARP comes up are often slow (up to about 1 s): they start
        // over 0.8 s, and the fastest counts.
        let connects = 9, every = 0.1
        let request = Array("GET /cdn-cgi/trace HTTP/1.1\r\nHost: 1.1.1.1\r\nConnection: close\r\n\r\n".utf8)
        let began = Clock.now
        var open: [Dial] = []
        defer { open.forEach { close($0.fd) } }
        var times: [TimeInterval] = []
        var colo: String?
        var launched = 0
        while true {
            if launched < connects, Clock.now - began >= Double(launched) * every {
                let asks = colo == nil && launched % 3 == 0
                if let fd = TCP.dial(ip, port) { open.append(Dial(fd: fd, started: Clock.now, asks: asks)) }
                launched += 1
            }
            // Four, and another one as fast as the fastest: that is the route, not a slow start.
            let best = times.min()
            let steady = best.map { b in times.count >= 4 && times.filter { $0 <= b * 1.125 + 0.003 }.count >= 2 } ?? false
            let asking = open.contains { $0.asks }
            if steady || times.count == connects, colo != nil || (launched > 6 && !asking) { break }
            // 1.5 s after the last connect started, whatever is missing stays missing (3 s while
            // nothing has answered).
            let limit = Double(connects) * every + (times.isEmpty ? 3 : 1.5)
            let now = Clock.now - began
            if now >= limit || (launched == connects && open.isEmpty) { break }
            let next = launched < connects ? Double(launched) * every : limit
            var fds = open.map { pollfd(fd: $0.fd, events: Int16($0.up ? POLLIN : POLLOUT), revents: 0) }
            poll(&fds, nfds_t(fds.count), Int32(max(1, min((next - now) * 1000, 3000))))
            for (i, p) in fds.enumerated().reversed() where p.revents != 0 {
                if !open[i].up {
                    guard TCP.connected(open[i].fd) else { close(open.remove(at: i).fd); continue }
                    times.append(Clock.now - open[i].started)
                    open[i].up = true
                    let fd = open[i].fd
                    if !open[i].asks || request.withUnsafeBytes({ write(fd, $0.baseAddress, $0.count) }) != request.count {
                        close(open.remove(at: i).fd)
                    }
                } else {
                    // What arrived counts even if the connection then ends (or is kept alive).
                    var buf = [UInt8](repeating: 0, count: 2048)
                    let fd = open[i].fd
                    let n = buf.withUnsafeMutableBytes { read(fd, $0.baseAddress, $0.count) }
                    if n > 0 { open[i].reply.append(contentsOf: buf[0..<n]) }
                    let text = String(decoding: open[i].reply, as: UTF8.self)
                    if n <= 0 || text.contains("\r\n\r\n") || open[i].reply.count >= 8192 {
                        colo = colo ?? Warp.colo(in: text)
                        close(open.remove(at: i).fd)
                    }
                }
            }
        }
        return times.min().map { Route(ms: Int(($0 * 1000).rounded()), colo: colo) }
    }

    /// Reconnects WARP on a new route: off, the endpoint setting changed to another candidate
    /// and straight back to `endpoint` (WARP then takes a new local port), on. nil if WARP
    /// refused to connect, or its endpoint didn't go back (then it stays off: not left on an
    /// address the user didn't choose); else whether it connected.
    private static func reroll(_ endpoint: String, stop: () -> Bool) -> Waited? {
        disconnect()
        cmd(["tunnel", "endpoint", "set", Endpoints.candidates.first { $0 != endpoint } ?? Endpoints.candidates[0]])
        var back: String?
        for _ in 0..<2 where back != endpoint {
            cmd(["tunnel", "endpoint", "set", endpoint])
            back = endpointOverride()
        }
        guard back == endpoint else {
            Log.write("WARP route: the endpoint reads \(back ?? "none") after putting back \(endpoint)")
            return nil
        }
        if connect() != nil { return nil }
        return wait(quick: { 30 }, full: 30, yields: true, stop: stop)
    }

    /// A route that is worth reconnecting for: what `checkRoute` found, for `settleRoute`.
    struct Slow {
        let endpoint: String
        let route: Route
        let seen: Seen
    }

    /// WARP has connected: times its route. nil if that one stays: it is near (`nearMS`),
    /// `keepRoute` takes it, or there is nothing to choose (or to measure). Changes nothing about
    /// WARP, so it runs while WARP is already in use.
    static func checkRoute() -> Slow? {
        let (st, info) = both({ Warp.status() }, { settingsInfo() })
        // Rerolling sets the endpoint, so only where it is already set (by the search: a network
        // that blocks WARP's own addresses). On WARP's own addresses (an open network, often over
        // MASQUE) the route is left as it is.
        guard st == "Connected", fullTunnel(info.mode) == true, let endpoint = info.endpoint else { return nil }
        guard let route = measureRoute() else {
            Log.write("WARP route: Cloudflare's edge didn't answer through the tunnel; not measured")
            return nil
        }
        if route.ms <= nearMS {
            Log.write("WARP route: \(route.text) (near; keeping it)")
            return nil
        }
        var seen = Seen.load()
        if !seen.cities.isEmpty {
            Log.write("WARP route: remembered " + seen.cities.sorted { $0.value < $1.value }.map { "\($0.key) \($0.value) ms" }.joined(separator: ", ")
                + " (\(seen.draws) connects)")
        }
        let before = seen.best
        seen.add(route)
        let kept = keepRoute(route, seen: seen, bestBefore: before)
        logRoute(1, route, seen, kept: kept)
        if kept {
            seen.save()
            return nil
        }
        return Slow(endpoint: endpoint, route: route, seen: seen)
    }

    private static func logRoute(_ i: Int, _ now: Route, _ seen: Seen, kept: Bool) {
        let slower = !asGood(seen.speed(now), seen.best ?? now.ms)
        Log.write("WARP route: \(now.text) (connect \(i) of \(routeTries))" +
            (kept ? "; keeping it" : slower ? "; slower than one seen, trying again" : "; trying another"))
    }

    /// `checkRoute` found a slow (or unproven) route: reroll and look again until `keepRoute`
    /// takes one, at most `routeTries` connects and `routeBudget` in all. The cities seen are
    /// remembered for the next time. `progress(i, n)` before each reconnect. nil when WARP ends
    /// connected (or was turned off meanwhile), else `.routeFailed`.
    static func settleRoute(_ slow: Slow, progress: (Int, Int) -> Void, stop: () -> Bool) -> Failure? {
        // Turned off (or changed) since the check: then nothing here turns it on again.
        let (st, endpoint) = both({ Warp.status() }, { endpointOverride() })
        guard st == "Connected", endpoint == slow.endpoint else {
            Log.write("WARP route: WARP changed since the check; leaving it")
            return nil
        }
        var (now, seen) = (slow.route, slow.seen)
        let started = Clock.now
        var kept = false
        var i = 1
        while i < routeTries, !kept, !stop() {
            if Clock.now - started > routeBudget {
                Log.write("WARP route: out of time after \(i) connects")
                break
            }
            i += 1
            progress(i, routeTries)
            // It was connected a moment ago: a reconnect that doesn't come up gets a second go
            // rather than leaving WARP off.
            var up = false
            for _ in 0..<2 where !up {
                guard let waited = reroll(slow.endpoint, stop: stop) else { return .routeFailed }
                if waited == .stopped { return .stopped }
                if waited == .turnedOff {
                    Log.write("WARP route: WARP was turned off meanwhile; leaving it off")
                    seen.save()
                    return nil
                }
                up = waited == .connected
                if !up { Log.write("WARP route: reconnect \(i) did not come up; once more") }
            }
            guard up else { return .routeFailed }
            guard let r = measureRoute() else {
                Log.write("WARP route: not measured on connect \(i); keeping it")
                seen.save()
                return nil
            }
            now = r
            let before = seen.best
            seen.add(now)
            kept = now.ms <= nearMS || keepRoute(now, seen: seen, bestBefore: before)
            logRoute(i, now, seen, kept: kept)
        }
        if !kept {
            Log.write("WARP route: keeping \(now.text) without a faster one")
            seen.dropUnreached()
        }
        seen.save()
        return nil
    }

    /// Where a search is, for the panel: trying address `i` (1-based) of `n`; `left`: the most
    /// seconds the rest can take, this try included.
    struct SearchStep: Equatable {
        let i: Int
        let n: Int
        let left: TimeInterval
    }

    /// Tries addresses over WireGuard until WARP connects. Leaves WARP connected on the winner
    /// (and remembers it). If none works, disconnects and puts back the override it started with
    /// (an endpoint that worked before), or removes the override if there was none.
    ///
    /// Two passes: each address gets the time one that works needs on this link (`Link.quick`),
    /// and the full `tryTimeout` once it answers. If none connects, the best few get the full time.
    ///
    /// `link`: this network, if it was measured already. `justFailed`: WARP was on its saved
    /// address a moment ago and didn't connect, so that one isn't tried first again. `yields`:
    /// nobody asked for this search, so it ends when someone turns WARP off meanwhile. `progress`
    /// is called (on the calling thread) before each try; once `stop()` is true the search ends as
    /// if nothing worked. Same as `find_endpoint` in windows/core/src/warp.rs.
    static func findEndpoint(maxTries: Int = Warp.maxTries, link: Link? = nil, justFailed: Bool = false, yields: Bool = false,
                             progress: (SearchStep) -> Void, stop: () -> Bool) -> Result<String, Failure> {
        // Put back afterwards if nothing better is found: an endpoint that worked before may just
        // have been slow this time, and without it the next connect starts on WARP's own
        // addresses, which a network like this blocks.
        let prior = endpointOverride()
        disconnect() // before measuring the network, which must not go through WARP
        let link = link ?? Link.measure()
        cmd(["tunnel", "protocol", "set", "WireGuard"])

        let order = Endpoints.searchOrder(remembered: Endpoints.remembered, silent: link.silent,
                                          justFailed: justFailed ? prior : nil, max: maxTries)
        // The saved address first: it worked before, and may only have been too slow. None when
        // the first pass gives (almost) the full time anyway.
        var second = (prior.map { [$0] } ?? []) + order.filter { $0 != prior }
        second = link.quick + 3 >= tryTimeout ? [] : Array(second.prefix(patientTries))
        let tries = order.map { ($0, link.quick) } + second.map { ($0, tryTimeout) }

        var tried = 0
        var allSilent = true // as far as WARP says
        var end: Failure?
        for (i, (ep, patience)) in tries.enumerated() {
            if stop() { break }
            if i == order.count { Log.write("no address connected; the best ones get more time") }
            // On a fast network where WARP says that no address answered, more time hardly helps:
            // one address gets it, to be sure, not all of them.
            if i > order.count, allSilent, link.fast { break }
            progress(SearchStep(i: i + 1, n: i < order.count ? order.count : tries.count,
                              left: timeLeft(i: i + 1, tries: order.count, patient: second.count, quick: link.quick)))
            tried = max(tried, min(i + 1, order.count))
            let tryStarted = Clock.now
            Log.write("WARP: trying \(ep) (\(i + 1) of \(tries.count))")
            if i > 0 { disconnect() }
            cmd(["tunnel", "endpoint", "set", ep])
            let r = cmd(["connect"])
            if r.status != 0 {
                // WARP itself refused (not set up, or another problem): no endpoint will help.
                end = refused(r.out)
                break
            }
            let started = Clock.now
            let waited = wait(quick: { patience }, yields: yields, stop: stop)
            let took = String(format: "%.1f", Clock.now - tryStarted)
            if waited == .connected {
                Log.write("WARP connected via \(ep) after \(String(format: "%.1f", Clock.now - started)) s (try took \(took) s)")
                Endpoints.remember(ep)
                return .success(ep)
            }
            if waited == .stopped { break }
            if waited == .turnedOff {
                Log.write("WARP was turned off during the search; leaving it off")
                end = .stopped
                break
            }
            if waited != .silent { allSilent = false }
            Log.write("WARP endpoint \(ep) did not connect: \(waited) (try took \(took) s)")
        }
        cmd(["disconnect"])
        if let prior, !prior.isEmpty {
            Log.write("WARP endpoint search found nothing new; keeping \(prior)")
            cmd(["tunnel", "endpoint", "set", prior])
        } else {
            cmd(["tunnel", "endpoint", "reset"])
        }
        return .failure(end ?? (stop() ? .stopped : .noEndpoint(tried: tried)))
    }
}
