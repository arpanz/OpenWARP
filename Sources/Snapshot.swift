import AppKit
import SwiftUI

/// `Splitwire --snapshot <dir>` renders the popover and Settings window in sample states,
/// light and dark, to PNGs, then exits. For checking the UI without touching the proxy
/// settings or the running copy. Not used in normal runs.
enum Snapshot {
    static func run(to dir: String) {
        NSApplication.shared.setActivationPolicy(.prohibited)
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)

        func r(_ h: String, _ v: Verdict, _ d: String) -> SiteResult { SiteResult(host: h, verdict: v, detail: d) }
        let mixed = [r("store.steampowered.com", .pass, "HTTP 200"), r("steamcommunity.com", .blocked, "connection reset after the TLS hello"),
                     r("epicgames.com", .pass, "HTTP 403"), r("gog.com", .pass, "HTTP 200"),
                     r("discord.com", .blocked, "no answer (timed out)"), r("www.reddit.com", .unreachable, "proxy could not connect (IP block or no network)")]
        let passing = mixed.map { r($0.host, .pass, "HTTP 200") }
        let t0 = Date().addingTimeInterval(-50)
        let keyDetail = "WARP's key only works with MASQUE; warp-cli tunnel rotate-keys: Failed to rotate keys: API request timed out"
        /// WARP installed, read, and off: the base most WARP states start from.
        func warpOff(_ m: AppModel) { m.phase = .off; m.warpLoaded = true; m.warpStatus = "Disconnected"; m.warpStatusReason = "Manual" }
        // (name, test sites open, "What does this mean?" open, setup)
        let states: [(String, Bool, Bool, (AppModel) -> Void)] = [
            // W23 and the test sites through WARP.
            ("warp-only", true, false, { m in m.phase = .off; m.warpLoaded = true; m.warpStatus = "Connected"; m.warpMode = "Warp"
                m.warpEndpoint = "188.114.97.1:854"; m.results = passing; m.lastCheck = Date(); m.lastCheckPath = .warp }),
            ("off", false, false, { m in warpOff(m); m.warpEndpoint = "188.114.97.1:854" }),                                  // W10
            ("update", false, false, { m in m.phase = .off; m.warpLoaded = true; m.warpStatus = "Connected"; m.warpMode = "Warp"
                m.update = AppUpdate(version: "0.4.0") }),
            ("checking", false, false, { m in m.phase = .off }),                                                               // W06
            ("not-responding", false, false, { m in m.phase = .off; m.warpLoaded = true }),                                     // W07
            ("no-warp", true, false, { m in m.phase = .on; m.activePort = 1080; m.results = mixed; m.lastCheck = Date(); m.warpInstalled = false }), // W01
            ("get-warp-downloading", false, false, { m in m.phase = .off; m.warpInstalled = false; m.warpGet = .downloading(42); m.hotspotTrip = true }), // W02
            ("get-warp-opened", false, false, { m in m.phase = .off; m.warpInstalled = false; m.warpGet = .opened }),           // W04
            ("get-warp-blocked", false, true, { m in m.phase = .off; m.warpInstalled = false                                    // W03
                m.warpProblem = .downloadBlocked(signIn: false, detail: "Couldn't download WARP: the request timed out") }),
            ("get-warp-signin", false, false, { m in m.phase = .off; m.warpInstalled = false
                m.warpProblem = .downloadBlocked(signIn: true, detail: "Couldn't download WARP: what came back isn't Cloudflare's installer") }),
            ("connecting", false, false, { m in warpOff(m); m.warpActivity = .connecting(saved: true, started: t0) }),         // W11
            ("trying-3-of-16", false, false, { m in warpOff(m); m.warpActivity = .trying(i: 3, n: 16, started: t0) }),         // W12
            ("trying-14-of-16", false, false, { m in warpOff(m); m.warpActivity = .trying(i: 14, n: 16, started: t0) }),
            ("looking", false, false, { m in warpOff(m); m.warpActivity = .trying(i: 0, n: 16, started: t0) }),
            ("finishing-setup", false, false, { m in warpOff(m); m.warpActivity = .finishingSetup }),                         // W15
            ("turning-off", false, false, { m in m.phase = .off; m.warpLoaded = true; m.warpStatus = "Connected"; m.warpActivity = .turningOff }), // W14
            ("hotspot", false, true, { m in warpOff(m); m.needsHotspot = true; m.needsHotspotFailures = 1; m.needsHotspotDetail = keyDetail }), // W16
            ("hotspot-again", false, false, { m in warpOff(m); m.needsHotspot = true; m.needsHotspotFailures = 3 }),
            ("hotspot-not-set-up", false, false, { m in m.phase = .off; m.warpLoaded = true; m.needsHotspot = true    // W08 beats W16
                m.warpStatus = "Unable"; m.warpStatusReason = "RegistrationMissing" }),
            ("hotspot-busy", false, false, { m in warpOff(m); m.needsHotspot = true; m.needsHotspotFailures = 1
                m.warpActivity = .finishingSetup }),
            ("hotspot-tall", true, true, { m in warpOff(m); m.needsHotspot = true; m.needsHotspotFailures = 2; m.needsHotspotDetail = keyDetail
                m.phase = .on; m.activePort = 1080; m.results = mixed; m.lastCheck = Date() }),
            ("setup-done", false, false, { m in warpOff(m); m.warpNotice = .setupDone; m.warpActivity = .trying(i: 3, n: 16, started: t0) }), // W17
            // W17 with WARP's real state: on (still on the hotspot), trying on its own, left off.
            ("setup-done-on", false, false, { m in m.phase = .off; m.warpLoaded = true; m.warpStatus = "Connected"; m.warpMode = "Warp"
                m.warpNotice = .setupDone; m.warpResume.arm() }),
            ("setup-done-connecting", false, false, { m in m.phase = .off; m.warpLoaded = true; m.warpStatus = "Connecting"
                m.warpNotice = .setupDone; m.warpResume.arm() }),
            ("setup-done-off", false, false, { m in warpOff(m); m.warpNotice = .setupDone; m.warpResume.arm(); m.warpResume.offByUs = true }),
            // Splitwire turning WARP on by itself back on the usual Wi-Fi (D1).
            ("resume-done", false, false, { m in m.phase = .off; m.warpLoaded = true; m.warpStatus = "Connecting"
                m.warpNotice = .setupDone; m.warpResume.arm(); m.warpResume.fired(); m.warpActivity = .trying(i: 2, n: 16, started: t0) }),
            ("resume-after-hotspot", false, false, { m in m.phase = .off; m.warpLoaded = true; m.warpStatus = "Connecting"
                m.warpNotice = .onAfterHotspot; m.warpResume.arm(); m.warpResume.fired(); m.warpActivity = .trying(i: 1, n: 16, started: t0) }),
            ("on-after-hotspot", false, false, { m in m.phase = .off; m.warpLoaded = true; m.warpStatus = "Connected"; m.warpNotice = .onAfterHotspot }), // W18
            ("no-address", false, false, { m in warpOff(m); m.warpProblem = .noAddress(tried: 16); m.noAddressCount = 1 }),   // W19
            ("no-address-3rd", false, false, { m in warpOff(m); m.phase = .on; m.activePort = 1080; m.warpProblem = .noAddress(tried: 16); m.noAddressCount = 3 }),
            ("reconnect-failed", false, false, { m in warpOff(m); m.warpProblem = .reconnectFailed }),                         // W20
            ("stopping", false, false, { m in warpOff(m); m.warpActivity = .stopping }),
            ("route", false, false, { m in warpOff(m); m.warpActivity = .route(i: 2, n: Warp.routeTries) }),
            ("route-failed", false, false, { m in warpOff(m); m.warpProblem = .routeFailed }),
            ("not-set-up", false, true, { m in warpOff(m); m.warpProblem = .notSetUp(detail: "Error: Registration Missing. Please accept the terms of service.") }), // W08
            ("not-set-up-status", false, false, { m in m.phase = .off; m.warpLoaded = true; m.warpStatus = "Unable"; m.warpStatusReason = "RegistrationMissing" }),
            ("refused", false, true, { m in warpOff(m); m.warpProblem = .refused(detail: "Error: Settings forbid connecting while on a trusted network.") }), // W09
            ("partly", true, false, { m in m.phase = .off; m.warpLoaded = true; m.warpStatus = "Connected"; m.warpMode = "DnsOverHttps" }), // W24
            ("warp-trying-own", false, false, { m in m.phase = .off; m.warpLoaded = true; m.warpStatus = "Connecting" }),     // W25
            ("starting", true, false, { m in m.phase = .starting; m.wantOn = true; m.pending = 1; warpOff(m); m.phase = .starting }),
            ("on-mixed", true, false, { m in warpOff(m); m.phase = .on; m.activePort = 1080; m.results = mixed; m.lastCheck = Date().addingTimeInterval(-40)
                m.checking = true; m.lastCheckPath = .bypass; m.warpEndpoint = "188.114.97.1:854" }),
            ("bypass-stopped", false, true, { m in m.phase = .failed("ciadpi exited (status 9): listen: Address already in use")  // W27
                m.bypassFailures = 2; m.warpLoaded = true; m.warpStatus = "Disconnected" }),
            ("vpn-note", false, false, { m in warpOff(m); m.phase = .on; m.activePort = 1080                                   // W28
                m.note = "Another VPN is on, so the bypass may not work. Turn that VPN off to use the bypass." }),
            ("many-sites", true, false, { m in m.phase = .on; m.activePort = 1080; m.lastCheck = Date()
                m.results = (mixed + mixed.map { r("x." + $0.host, .pass, "HTTP 200") } + mixed.prefix(3).map { r("y." + $0.host, .pass, "HTTP 200") })
                m.warpInstalled = false }),
        ]
        for (look, name) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            for (state, sitesOpen, explainOpen, setup) in states {
                let m = AppModel()
                m.warpInstalled = true
                setup(m)
                render(PopoverView(sitesOpenOverride: sitesOpen, explainOpen: explainOpen, fitsScreen: false).environmentObject(m),
                       size: nil, appearance: name, to: "\(dir)/popover-\(state)-\(look).png")
            }
            // The tallest card on a short screen: the panel scrolls instead of running off it.
            let tall = AppModel()
            tall.warpInstalled = true
            states.first { $0.0 == "hotspot-tall" }?.3(tall)
            render(PopoverView(sitesOpenOverride: true, explainOpen: true, maxHeightOverride: 820).environmentObject(tall),
                   size: nil, appearance: name, to: "\(dir)/popover-hotspot-tall-scroll-\(look).png")
            for pane in SettingsPane.allCases {
                let m = AppModel()
                m.loginEnabled = true
                if pane == .general {
                    m.flagsError = "ciadpi refused to start: invalid value: --tlsrec 1+x"
                    m.loginNote = .waitingApproval
                    m.warpEndpoint = "188.114.97.1:854"
                }
                render(pane.view(m), size: pane.size, appearance: name, to: "\(dir)/settings-\(pane.title)-\(look).png")
            }
        }
    }

    static func render<V: View>(_ view: V, size: NSSize?, appearance: NSAppearance.Name, to path: String) {
        let host = NSHostingView(rootView: view.background(Color(nsColor: .windowBackgroundColor)))
        host.appearance = NSAppearance(named: appearance)
        let s = size ?? host.fittingSize
        let w = NSWindow(contentRect: NSRect(origin: NSPoint(x: -10_000, y: -10_000), size: s),
                         styleMask: [.borderless], backing: .buffered, defer: false)
        w.appearance = NSAppearance(named: appearance)
        w.contentView = host
        host.frame = NSRect(origin: .zero, size: s)
        w.orderFrontRegardless()
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.4))
        // A view that sizes itself after its first layout (the scrolling panel): fit it again.
        if size == nil, host.fittingSize != s {
            let s2 = host.fittingSize
            w.setContentSize(s2)
            host.frame = NSRect(origin: .zero, size: s2)
            host.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        }
        guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { return }
        host.cacheDisplay(in: host.bounds, to: rep)
        try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
        w.orderOut(nil)
    }
}
