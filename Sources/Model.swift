import AppKit
import ServiceManagement

// MARK: - Settings

enum Defaults {
    /// Record splitting first; on a reset or bad TLS reply ciadpi retries the connection
    /// with the next group and remembers per IP which one worked. (macOS builds of ciadpi
    /// have no decoy/-f support, so splitting is all there is.)
    static let flags = "--tlsrec 1+s -A torst,ssl_err --tlsrec 1:30:1+s -A torst,ssl_err --tlsrec 1+s -d 1+s"
    /// Checked through the bypass every 90 s. Keep it short: each is one HTTPS request.
    static let sites = ["store.steampowered.com", "steamcommunity.com", "epicgames.com", "gog.com",
                        "discord.com", "www.reddit.com"]
    /// Used only with "Only listed domains". Subdomains are included.
    static let routed = [
        // Steam
        "steampowered.com", "steamcommunity.com", "steamstatic.com", "steamserver.net",
        "steamcontent.com", "steamusercontent.com", "valvesoftware.com", "steam-chat.com",
        // Epic
        "epicgames.com", "epicgames.dev", "epicgamescdn.com", "unrealengine.com", "fortnite.com",
        // GOG
        "gog.com", "gogalaxy.com", "gog-statics.com",
        // Other stores and launchers
        "ea.com", "origin.com", "ubisoft.com", "ubi.com", "battle.net", "blizzard.com",
        "riotgames.com", "leagueoflegends.com", "rockstargames.com", "itch.io", "itch.zone",
        "humblebundle.com", "xbox.com", "playstation.com",
        // Mods
        "nexusmods.com", "moddb.com",
        // Chat and communities
        "discord.com", "discord.gg", "discordapp.com", "discordapp.net", "discord.media",
        "reddit.com", "redd.it", "redditmedia.com", "redditstatic.com",
        "telegram.org", "t.me", "twitch.tv", "ttvnw.net",
    ]
    static let socksPort = 1080
    /// Not 19580, which the app used under its earlier name, so both can't fight over it.
    static let pacPort = 19590
}

/// UserDefaults-backed settings. UserDefaults is thread-safe; `owned` is only ever
/// read-modified-written on the controller's work queue.
final class Settings {
    private let d = UserDefaults.standard
    var flags: String {
        get { d.string(forKey: "flags") ?? Defaults.flags }
        set { d.set(newValue, forKey: "flags") }
    }
    var sites: [String] {
        get { d.stringArray(forKey: "sites") ?? Defaults.sites }
        set { d.set(newValue, forKey: "sites") }
    }
    var routed: [String] {
        get { d.stringArray(forKey: "routed") ?? Defaults.routed }
        set { d.set(newValue, forKey: "routed") }
    }
    var onlyRouted: Bool {
        get { d.bool(forKey: "onlyRouted") }
        set { d.set(newValue, forKey: "onlyRouted") }
    }
    /// Whether the bypass should be on (restored at next launch).
    var wantOn: Bool {
        get { d.bool(forKey: "wantOn") }
        set { d.set(newValue, forKey: "wantOn") }
    }
    /// WARP needs its one-time setup on a phone's hotspot (the hotspot card). Kept across
    /// restarts: the card stays until the setup is done. Only the controller reads and writes
    /// these, never `AppModel`, so snapshot runs can't touch the real app's settings.
    var needsHotspot: Bool {
        get { d.bool(forKey: "warpNeedsHotspot") }
        set { d.set(newValue, forKey: "warpNeedsHotspot") }
    }
    /// How many times in a row the setup step failed while the hotspot card was up.
    var needsHotspotFailures: Int {
        get { d.integer(forKey: "warpNeedsHotspotFailures") }
        set { d.set(newValue, forKey: "warpNeedsHotspotFailures") }
    }
    /// The WARP registration ("Device ID") the card is about: a new one clears it.
    var needsHotspotDevice: String? {
        get { d.string(forKey: "warpNeedsHotspotDevice") }
        set { if let newValue { d.set(newValue, forKey: "warpNeedsHotspotDevice") } else { d.removeObject(forKey: "warpNeedsHotspotDevice") } }
    }
    /// "Check for updates": once a day, ask GitHub for the newest release (see `Updates`).
    var updateChecks: Bool {
        get { d.object(forKey: "updateChecks") as? Bool ?? true }
        set { d.set(newValue, forKey: "updateChecks") }
    }
    /// When the last check reached GitHub, and when the last one was tried.
    var updateCheckedAt: Date? {
        get { d.object(forKey: "updateCheckedAt") as? Date }
        set { d.set(newValue, forKey: "updateCheckedAt") }
    }
    var updateTriedAt: Date? {
        get { d.object(forKey: "updateTriedAt") as? Date }
        set { d.set(newValue, forKey: "updateTriedAt") }
    }
    /// The newest release GitHub reported ("0.4.0"), kept between checks.
    var latestVersion: String? {
        get { d.string(forKey: "latestVersion") }
        set { d.set(newValue, forKey: "latestVersion") }
    }
    /// The release whose banner the user closed.
    var dismissedVersion: String? {
        get { d.string(forKey: "dismissedVersion") }
        set { d.set(newValue, forKey: "dismissedVersion") }
    }
    /// Services whose auto-proxy setting we changed, with what they were before.
    /// Written *before* touching any setting so a crash can always be undone.
    var owned: [String: AutoProxyState] {
        get {
            guard let data = d.data(forKey: "owned") else { return [:] }
            return (try? JSONDecoder().decode([String: AutoProxyState].self, from: data)) ?? [:]
        }
        set {
            if newValue.isEmpty { d.removeObject(forKey: "owned") }
            else { d.set(try? JSONEncoder().encode(newValue), forKey: "owned") }
            d.synchronize()
        }
    }
}

/// One line, single spaces; empty means the default. A Return in the flags box
/// shouldn't end up in the stored flags.
func normalizeFlags(_ text: String) -> String {
    let t = text.split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
    return t.isEmpty ? Defaults.flags : t
}

// MARK: - UI state

enum Phase: Equatable {
    case off, starting, stopping, on, failed(String)
    var isFailed: Bool { if case .failed = self { return true } else { return false } }
}

enum WarpGet: Equatable {
    case idle
    /// Percent done.
    case downloading(Int)
    /// Cloudflare's installer is open; Splitwire notices when warp-cli appears.
    case opened
}

/// What a WARP job is doing right now. The switch is locked while there is one; Stop ends one
/// that is `stoppable`.
enum WarpActivity: Equatable {
    /// The first try (up to `Warp.tryTimeout` s), on the saved address or WARP's own ones.
    case connecting(saved: Bool, started: Date)
    /// Address `i` of `n` in the search; `i` is 0 before the first one ("Looking for…").
    /// `left`: the most seconds the rest can take, once the network was measured.
    case trying(i: Int, n: Int, started: Date, left: TimeInterval? = nil)
    /// Getting WARP the key it needs on networks that block it ("Finishing WARP's setup…").
    case finishingSetup
    /// Turning WARP back on after that step.
    case reconnecting
    /// WARP is on; reconnecting it (connect `i` of `n`) for a faster route (`Warp.settleRoute`).
    case route(i: Int, n: Int)
    /// Putting Cloudflare's own setting back when the new one doesn't connect here.
    case restoringSettings
    case turningOff
    /// Stop was clicked; WARP ends off.
    case stopping

    /// Stop is offered (and works) only while trying addresses, never while WARP's setup is being
    /// changed.
    var stoppable: Bool {
        switch self {
        case .connecting, .trying: return true
        default: return false
        }
    }
}

/// Why WARP isn't on, for the card. Two cases are not here: "isn't responding" comes from
/// `warpStatus == nil`, and the hotspot card from `needsHotspot`.
enum WarpProblem: Equatable {
    /// The "Get Cloudflare WARP" download failed. `signIn`: something other than Cloudflare's
    /// installer came back (a sign-in or block page).
    case downloadBlocked(signIn: Bool, detail: String)
    /// WARP's own first-time setup (its terms) isn't done.
    case notSetUp(detail: String)
    /// WARP refused to connect for another reason; its own words, if any.
    case refused(detail: String?)
    /// The search tried `tried` addresses and none connected.
    case noAddress(tried: Int)
    /// WARP didn't come back on after the setup step.
    case reconnectFailed
    /// WARP didn't come back on when Splitwire reconnected it for a faster route.
    case routeFailed
}

/// Good news that stays until the user clicks OK (or starts another WARP action).
enum WarpNotice: Equatable {
    /// The one-time setup worked on the hotspot.
    case setupDone
    /// WARP came on after a trip to the hotspot (for the download or WARP's terms).
    case onAfterHotspot
}

/// Turning WARP on again by itself after the one-time hotspot step. Back on the usual Wi-Fi, WARP
/// has no address that gets through saved yet, so it sits at "Connecting": Splitwire then runs
/// the address search for it, at most `attempts` times. In memory only (a restart forgets it).
/// Armed when "Done. WARP is set up." or "WARP is on" after a hotspot trip shows; disarmed by
/// any WARP action the user starts, once an attempt ends for good, when WARP stays turned off
/// some other way (`userOff`), and an hour after it was armed (`expiry`).
struct WarpResume: Equatable {
    static let attempts = 2
    /// How long WARP must have been not connected before an attempt.
    static let wait: TimeInterval = 30
    /// How long a plain "Disconnected" (not Splitwire's doing) lasts before Splitwire gives up
    /// turning WARP on by itself: the user turned it off in WARP's own app or menu.
    static let userOff: TimeInterval = 30
    /// How long after arming Splitwire stops turning WARP on by itself.
    static let expiry: TimeInterval = 60 * 60

    /// Attempts left; 0: not armed.
    var left = 0
    /// Splitwire left WARP off (a job after "Done" or an attempt failed), so "Disconnected" is
    /// ours to fix. Otherwise "Disconnected" means the user turned WARP off: never undone.
    var offByUs = false
    /// When WARP was first seen not connected, while armed and with nothing running.
    var notConnectedSince: Date?
    /// When WARP was first seen plainly "Disconnected" (not `offByUs`), while armed and with
    /// nothing running.
    var userOffSince: Date?
    /// When it was armed, for `expiry`.
    var armedAt: Date?
    /// Armed after the user went to a hotspot for WARP's key ("Done", or WARP on after the
    /// blocked download or after Turn WARP on said WARP isn't set up): a new WireGuard key is
    /// kept even where it doesn't connect (`AppModel.keepsSetupKey`). Not after a trip that
    /// only a terms status seen by the poll started.
    var keepsKey = false

    var armed: Bool { left > 0 }

    mutating func arm(keepsKey: Bool = false, now: Date = Date()) {
        self = WarpResume(left: Self.attempts, armedAt: now, keepsKey: keepsKey)
    }
    mutating func disarm() { self = WarpResume() }

    /// Why Splitwire stops turning WARP on by itself, from a status read.
    enum Lapse: Equatable {
        /// WARP stayed plainly "Disconnected" for `userOff`: turned off some other way.
        case turnedOff
        /// `expiry` passed since it was armed.
        case expired
    }

    /// One status read, before `due`. Disarms and says why when the resume should stop. Only
    /// while nothing runs (an attempt in progress ends first). `busy` as for `due`.
    mutating func lapse(status: String?, busy: Bool, now: Date) -> Lapse? {
        guard armed, !busy else { userOffSince = nil; return nil }
        if let armedAt, now.timeIntervalSince(armedAt) >= Self.expiry { disarm(); return .expired }
        guard status == "Disconnected", !offByUs else { userOffSince = nil; return nil }
        let since = userOffSince ?? now
        userOffSince = since
        guard now.timeIntervalSince(since) >= Self.userOff else { return nil }
        disarm()
        return .turnedOff
    }

    /// One status read. True when an attempt is due (the caller still checks for an IPv4 route).
    /// `busy`: a WARP job or the WARP download runs.
    mutating func due(status: String?, busy: Bool, now: Date) -> Bool {
        if status == "Connected" { offByUs = false } // off after this is the user's doing
        guard armed, !busy, status != "Connected" else { notConnectedSince = nil; return false }
        let since = notConnectedSince ?? now
        notConnectedSince = since
        guard now.timeIntervalSince(since) >= Self.wait else { return false }
        return status == "Connecting" || (status == "Disconnected" && offByUs)
    }

    /// An attempt starts.
    mutating func fired() {
        left -= 1
        notConnectedSince = nil
    }

    enum Outcome: Equatable {
        /// WARP is on: done.
        case succeeded
        /// Didn't connect; tries again later, nothing shown.
        case later
        /// Didn't connect, and that was the last attempt: show the problem.
        case gaveUp
        /// WARP has no WireGuard key after all: the hotspot card.
        case noKey
    }

    /// An attempt ended (`failure` nil: WARP connected).
    mutating func ended(_ failure: Warp.Failure?) -> Outcome {
        guard let failure else { disarm(); return .succeeded }
        if case .noKey = failure { disarm(); return .noKey }
        guard left > 0 else { disarm(); return .gaveUp }
        offByUs = true
        notConnectedSince = nil
        return .later
    }
}

/// Getting a WARP unstuck that is meant to be on but sits at "Connecting": the network changed, or
/// began to block the address it is on. WARP alone redials that address for good; Splitwire then
/// looks for one that works, as the user could with "Try other addresses". Only for a WARP that
/// Splitwire turned on or gave its address, that is not meant to be off, and not while
/// `WarpResume` is armed (it does the same job then). In memory only. Same as `heal_tick` in windows/core/src/controller.rs.
struct WarpHeal: Equatable {
    /// How long WARP must read "Connecting" in a row before a search: the first time, then after
    /// each search that found nothing. (A working address can take more than 14 s on a slow link.)
    static let waits: [TimeInterval] = [25, 2 * 60, 5 * 60, 15 * 60]

    /// Splitwire turned WARP on, and it hasn't been turned off since.
    var ours = false
    /// WARP was to be turned off (the switch, Stop) but didn't say that it is: what reads
    /// "Connecting" now is what the user wanted gone.
    var off = false
    /// Since when WARP has read "Connecting", with nothing of ours running.
    var since: Date?
    /// Searches started since WARP was last on, or the network last changed.
    var tries = 0
    /// This Mac's address on the network then.
    var net: String?

    /// One status read. True when a search is due (it counts in `tries` once it starts). `net`: this Mac's IPv4 address, nil without a
    /// network. `blocked`: something else comes first (a WARP job, the download, the resume, the
    /// hotspot card), or WARP isn't set to carry all traffic.
    mutating func due(status: String?, endpoint: String?, net: String?, blocked: Bool, now: Date) -> Bool {
        if blocked { since = nil; return false }
        if status == "Connected" { since = nil; tries = 0 }
        if status == "Disconnected" { self = WarpHeal() } // off is off
        // An address of ours: WARP may have been started with it before Splitwire was.
        let mine = ours || endpoint.map(Endpoints.candidates.contains) == true
        guard status == "Connecting", let net, mine, !off else { since = nil; return false }
        if net != self.net { self.net = net; since = nil; tries = 0 }
        let from = since ?? now
        since = from
        guard now.timeIntervalSince(from) >= Self.waits[min(tries, Self.waits.count - 1)] else { return false }
        since = nil
        return true
    }
}

/// Which way the last test-site check went.
enum CheckPath: Equatable { case bypass, warp }

/// Open at Login needs attention.
enum LoginNote: Equatable { case waitingApproval, failed }

/// Everything the popover and Settings window show. Main thread only. The views call the
/// intent methods at the bottom, which forward to the controller (nil in snapshot mode).
final class AppModel: ObservableObject {
    @Published var phase: Phase = .off
    /// What the user asked for; the switch shows this while a change is being applied.
    @Published var wantOn = false
    /// Number of on/off/apply jobs queued or running.
    @Published var pending = 0
    /// SOCKS port of the running ciadpi, when on.
    @Published var activePort: Int?
    /// Bumped each time the bypass comes on, so a late check from an earlier session is ignored.
    var session = 0
    @Published var results: [SiteResult] = []
    @Published var lastCheck: Date?
    @Published var lastCheckPath: CheckPath = .bypass
    @Published var checking = false
    @Published var note: String?
    /// Times the bypass stopped since launch ("If it keeps stopping…").
    @Published var bypassFailures = 0

    @Published var warpInstalled = Warp.installed
    @Published var warpStatus: String?
    /// The "reason" next to the status ("Manual", ...), used to spot an unfinished setup.
    @Published var warpStatusReason: String?
    @Published var warpEndpoint: String?
    /// WARP's mode ("Warp", "DnsOverHttps", ...); nil until read.
    @Published var warpMode: String?
    @Published var warpLoaded = false
    @Published var warpActivity: WarpActivity?
    @Published var warpProblem: WarpProblem?
    @Published var warpNotice: WarpNotice?
    /// The hotspot card is up (mirrors `Settings.needsHotspot`).
    @Published var needsHotspot = false
    @Published var needsHotspotFailures = 0
    /// Why the setup step failed last, for "Technical details" (this session only).
    @Published var needsHotspotDetail: String?
    /// The user was sent to a hotspot (for the download or WARP's terms): say when to go back.
    @Published var hotspotTrip = false
    /// Splitwire sent the user to a hotspot (the download was blocked, or Turn WARP on said
    /// WARP isn't set up): a new WireGuard key got there is kept (`keepsSetupKey`). Cleared with
    /// `hotspotTrip`.
    @Published var sentToHotspot = false
    /// Turning WARP on again by itself after the hotspot step (the controller runs it).
    @Published var warpResume = WarpResume()
    /// Getting WARP unstuck by itself (`WarpHeal`).
    var warpHeal = WarpHeal()
    /// Searches in a row this session that found no address; reset when WARP connects.
    @Published var noAddressCount = 0
    /// "Get Cloudflare WARP": downloading its installer, or the installer was opened.
    @Published var warpGet: WarpGet = .idle

    @Published var flags = Defaults.flags
    @Published var sites = Defaults.sites
    @Published var routed = Defaults.routed
    @Published var onlyRouted = false
    @Published var loginEnabled = false
    @Published var loginNote: LoginNote?
    @Published var validatingFlags = false
    @Published var flagsError: String?
    /// "Check for updates" is on (mirrors `Settings.updateChecks`).
    @Published var updateChecks = true
    /// A newer Splitwire is on GitHub (and its banner wasn't closed).
    @Published var update: AppUpdate?

    weak var controller: Controller?

    var busy: Bool { pending > 0 }
    var passCount: Int { results.filter { $0.verdict == .pass }.count }

    /// WARP is connected (warp-cli says so).
    var warpOn: Bool { warpStatus == "Connected" }
    /// Connected in a mode that doesn't carry all traffic (DNS only, local proxy).
    var warpPartly: Bool { warpOn && Warp.fullTunnel(warpMode) == false }
    /// Connected and carrying all of this Mac's traffic (an unknown mode counts as yes).
    var warpTunnels: Bool { warpOn && !warpPartly }
    /// WARP's switch position: on while connected, connecting, or a connect job runs.
    var warpWanted: Bool {
        if let a = warpActivity { return a != .turningOff && a != .stopping }
        return warpStatus == "Connected" || warpStatus == "Connecting"
    }
    /// A WireGuard key got at setup is kept even when WireGuard doesn't connect on this network:
    /// the user was sent to a hotspot for it (the hotspot card, the blocked download, or Turn
    /// WARP on refused because WARP isn't set up: on a blocking network a fresh WARP can't
    /// finish its setup, and that card sends the user to the hotspot), also while Splitwire may
    /// still turn WARP on by itself after that trip. A terms status seen by the poll doesn't
    /// count (it can come on any network, and there MASQUE goes back). Read when a WARP job starts.
    var keepsSetupKey: Bool { needsHotspot || sentToHotspot || warpResume.keepsKey }
    /// The WARP switch (and ⌘T) can be used: locked while a job runs (Stop gives up), and while
    /// WARP doesn't answer.
    var warpSwitchEnabled: Bool { warpInstalled && warpLoaded && warpActivity == nil && warpStatus != nil }
    /// Test sites are checked through the bypass when it's on, else directly while WARP carries
    /// all traffic, with no job running that may reconnect it (never in the clear: see
    /// `Controller.check`).
    var checkable: Bool { phase == .on || (warpTunnels && warpActivity == nil) }

    // Intents
    func setOn(_ on: Bool) { controller?.setWanted(on) }
    func toggle() { setOn(!(phase == .on || phase == .starting)) }
    func retry() { controller?.setWanted(true) }
    func checkNow() { controller?.check() }
    func setWarp(_ on: Bool) { on ? controller?.warpConnect() : controller?.warpDisconnect() }
    /// ⌘T and the menu item: also gives up ("Stop connecting") while Splitwire tries addresses.
    func toggleWarp() {
        if let a = warpActivity { if a.stoppable { stopWarp() } } else { setWarp(!warpWanted) }
    }
    func stopWarp() { controller?.warpStopNow() }
    func getWarp() { controller?.getWarp() }
    func warpFind() { controller?.warpFind() }
    func openWarp() { controller?.openWarpApp() }
    func openHelp() { controller?.openHelp() }
    func openLoginItems() { controller?.openLoginItems() }
    func dismissNotice() { warpNotice = nil }
    func perform(_ a: WarpCard.Action) {
        switch a {
        case .getWarp: getWarp()
        case .openWarp: openWarp()
        case .connect: setWarp(true)
        case .find: warpFind()
        case .stop: stopWarp()
        case .bypassOn: setOn(true)
        case .dismissNotice: dismissNotice()
        }
    }
    func saveFlags(_ text: String) { controller?.saveFlags(text) }
    func saveSites(_ text: String) { controller?.saveSites(text) }
    func saveRouted(_ text: String) { controller?.saveRouted(text) }
    func setOnlyRouted(_ on: Bool) { controller?.setOnlyRouted(on) }
    func setLogin(_ on: Bool) { controller?.setLogin(on) }
    func setUpdateChecks(_ on: Bool) { controller?.setUpdateChecks(on) }
    func dismissUpdate() { controller?.dismissUpdate() }
    func openRelease() { if let u = update { NSWorkspace.shared.open(u.url) } }
    func openSettings() { controller?.openSettings?() }
    func showLog() { controller?.showLog() }
    func quit() { controller?.quit() }
}
