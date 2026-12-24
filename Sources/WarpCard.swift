import Foundation

/// What the WARP card in the panel shows: one situation at a time, worked out from the model by
/// `AppModel.warpCard`. Plain data, so the views stay simple and the choice can be tested.
/// The `situation` ids match the UX spec (W01 ...).
struct WarpCard: Equatable {
    enum Tone: Equatable {
        /// Off, checking, turning off.
        case plain
        /// A WARP job runs, or WARP is trying on its own.
        case busy
        case on
        /// On, but in a mode that doesn't carry all traffic.
        case partly
        /// Something for the user to do.
        case problem
        /// A success notice (green panel).
        case good
    }
    enum Action: Equatable { case getWarp, openWarp, connect, find, stop, bypassOn, dismissNotice }
    struct Button: Equatable {
        var title: String
        var action: Action
        var enabled = true
        var help: String?
    }
    enum Bar: Equatable {
        case indeterminate
        case fraction(Double)
    }
    enum Picture: Equatable {
        /// Full card width (at most 300 pt).
        case full
        /// Small, under the last step.
        case small
    }

    var situation: String
    var title: String
    var body = ""
    /// A second paragraph ("Already on your phone's hotspot? …").
    var extra: String?
    var steps: [String] = []
    /// 1-based: the step happening now (the hotspot card while a job runs).
    var activeStep: Int?
    /// What the job is doing, under the active step.
    var activity: String?
    var bar: Bar?
    var picture: Picture?
    var primary: Button?
    var secondary: Button?
    /// "What does this mean?": a plain explanation, an extra plain line, then the raw detail.
    var explain: String?
    var explainMore: String?
    var detail: String?
    var tone: Tone = .plain
    var symbol = "shield.slash"
    /// The orb's look when it isn't the card's `tone`: a notice (green panel) drawn with WARP's
    /// real state, so the orb is only green while WARP is on.
    var orb: Tone?

    var hasExplainer: Bool { explain != nil || detail != nil }
}

/// Times for the text, computed from the code's own constants (never hand-written).
enum WarpTiming {
    static func minutes(_ seconds: Int) -> Int { max(1, (seconds + 59) / 60) }
    static func minutesText(_ m: Int) -> String { m == 1 ? "1 minute" : "\(m) minutes" }
    /// About the longest a connect takes: one try, then a full search. "up to 5 minutes".
    static func connectUpTo(n: Int = Warp.searchTries) -> String {
        "up to " + minutesText(minutes(Int(Warp.tryTimeout + Warp.tryOverhead + Warp.timeLeft(i: 0, tries: n))))
    }

    /// Time left in a search at address `i` of `n` (`i` 0: before the first). `left`: from the
    /// search itself, once it has measured the network; else an estimate.
    static func left(i: Int, n: Int, left: TimeInterval? = nil) -> String {
        let s = Int(left ?? Warp.timeLeft(i: i, tries: n))
        return s <= 60 ? "Less than a minute left" : "Up to \(minutesText(minutes(s))) left"
    }

    /// A search on its own (the "Try other addresses" button). "Up to 5 minutes".
    static func searchUpTo(n: Int = Warp.searchTries) -> String {
        "Up to " + minutesText(minutes(Int(Warp.timeLeft(i: 0, tries: n))))
    }
}

extension WarpActivity {
    /// Headline, the line under it, and the bar.
    var text: (title: String, body: String, bar: WarpCard.Bar?) {
        let slow = "Slow is normal on a network that blocks WARP. You can close this panel."
        switch self {
        case .connecting(let saved, _):
            let first = saved ? "Trying the address that worked last time." : "Trying WARP's own addresses."
            return ("Connecting…", "\(first) On a network that blocks WARP this can take \(WarpTiming.connectUpTo()). You can close this panel.", .indeterminate)
        case .trying(let i, let n, _, let left) where i < 1:
            return ("Connecting…", "Looking for an address that works… \(WarpTiming.left(i: i, n: n, left: left)). \(slow)", .indeterminate)
        case .trying(let i, let n, _, let left):
            return ("Connecting…", "Trying other addresses: \(i) of \(n). \(WarpTiming.left(i: i, n: n, left: left)). \(slow)",
                    .fraction(n > 0 ? Double(i) / Double(n) : 0))
        case .finishingSetup:
            return ("Finishing WARP's setup…", "A one-time step so WARP also works on networks that block it. It can take up to a minute, and WARP may turn off and on.", .indeterminate)
        case .reconnecting:
            return ("Finishing WARP's setup…", "Turning WARP back on…", .indeterminate)
        case .route(let i, let n):
            return ("Finding a faster route…", "WARP works. Splitwire reconnects it to find a faster route: \(i) of up to \(n). A second or two each.", .indeterminate)
        case .restoringSettings:
            return ("Finishing WARP's setup…", "Putting WARP's own settings back…", .indeterminate)
        case .turningOff:
            return ("Turning off…", "", nil)
        case .stopping:
            return ("Stopping…", "WARP will stay off.", nil)
        }
    }

    /// The short line under the active step (the hotspot card, the "Done" card).
    var stepLine: String {
        switch self {
        case .connecting: return "Connecting…"
        case .trying(let i, _, _, _) where i < 1: return "Looking for an address that works…"
        case .trying(let i, let n, _, let left): return "Connecting… Trying other addresses: \(i) of \(n). \(WarpTiming.left(i: i, n: n, left: left))."
        case .finishingSetup: return "Finishing WARP's setup…"
        case .turningOff: return "Turning off…"
        case .stopping: return "Stopping…"
        default: return text.body
        }
    }

    /// Gives up, on the cards of a job that can.
    var stopButton: WarpCard.Button? {
        stoppable ? .init(title: "Stop", action: .stop, help: "Stop trying addresses. WARP will stay off.") : nil
    }
}

extension AppModel {
    var bypassIsOn: Bool { phase == .on || phase == .starting }

    /// The one card the WARP section shows, in order of what matters most.
    var warpCard: WarpCard {
        // Not installed: get it.
        if !warpInstalled {
            if case .downloadBlocked(let signIn, let detail)? = warpProblem, warpGet == .idle {
                return WarpCard(
                    situation: "W03", title: "WARP didn't download",
                    body: signIn
                        ? "This network sent a sign-in or block page instead of WARP. If this Wi-Fi has a sign-in page, sign in first and click Try again. Otherwise, use your phone's hotspot."
                        : "This network may block Cloudflare. You only need to do this once: use your phone's hotspot for the download, and stay on it until WARP is on.",
                    steps: [
                        "Turn on your phone's hotspot and connect this computer to it.",
                        "Click Try again. The download uses about 180\u{00A0}MB of phone data.",
                        "Still on the hotspot: install WARP, open the Cloudflare WARP app and accept its terms, then turn WARP on here. Wait until it says \"WARP is on\" or \"Done. WARP is set up.\"",
                        "Go back to your usual Wi-Fi. WARP turns on by itself in a minute or two.",
                    ],
                    picture: .full,
                    primary: .init(title: "Try again", action: .getWarp),
                    explain: "Splitwire downloads WARP from Cloudflare. This network blocks Cloudflare, or wants you to sign in first. A phone hotspot is a different network, so the download works there.",
                    explainMore: "You can also download WARP from one.one.one.one.",
                    detail: detail, tone: .problem, symbol: "exclamationmark.icloud")
            }
            switch warpGet {
            case .idle:
                return WarpCard(
                    situation: "W01", title: "Get Cloudflare WARP first",
                    body: "WARP is a free app from Cloudflare. Splitwire turns it on for you and finds a way past the block. The download is about 180\u{00A0}MB. The bypass below works without it.",
                    primary: .init(title: "Get Cloudflare WARP", action: .getWarp))
            case .downloading(let percent):
                return WarpCard(
                    situation: "W02", title: "Downloading Cloudflare WARP…",
                    body: "The installer opens by itself when it's done. You can close this panel. If the download stops moving for a minute, this network may block Cloudflare.",
                    extra: hotspotTrip ? "Stay on your phone's hotspot until WARP is on." : nil,
                    primary: .init(title: "Downloading… \(percent)%", action: .getWarp, enabled: false),
                    tone: .busy, symbol: "arrow.down.circle")
            case .opened:
                return WarpCard(
                    situation: "W04", title: "Install Cloudflare WARP",
                    body: "Splitwire notices by itself when WARP is ready.",
                    steps: [
                        "Finish Cloudflare's installer. It asks for your Mac's password.",
                        "Open the Cloudflare WARP app and accept its terms. (The cloud icon in the menu bar, or Applications.)",
                        "Come back here and turn WARP on. Wait until it says \"WARP is on\".",
                        "If step 2 or 3 doesn't work on this network, do them once on your phone's hotspot.",
                    ],
                    primary: .init(title: "Open the installer again", action: .getWarp))
            }
        }
        if !warpLoaded {
            return WarpCard(situation: "W06", title: "Checking WARP…", body: "One moment.", symbol: "shield")
        }

        // Good news stays until OK, even while the same job goes on (or Splitwire turns WARP on
        // again by itself). The orb shows WARP's real state, and the job's progress line shows
        // under step 2.
        switch warpNotice {
        case .setupDone?:
            var c = WarpCard(
                situation: "W17", title: "Done. WARP is set up.",
                body: "Go back to your usual Wi-Fi now. You don't need to wait here.",
                steps: [
                    "Connect this computer to your usual Wi-Fi.",
                    "WARP turns on by itself. On a network that blocks WARP this takes a minute or two.",
                ],
                primary: .init(title: "OK", action: .dismissNotice), tone: .good, symbol: "checkmark.circle.fill")
            if let a = warpActivity {
                c.activeStep = 2
                // No time left here: step 2 already says how long.
                if case .trying(let i, let n, _, _) = a, i >= 1 {
                    c.activity = "Connecting… Trying other addresses: \(i) of \(n)."
                } else {
                    c.activity = a.stepLine
                }
                c.bar = a.text.bar
                c.orb = .busy
                c.symbol = "shield"
            } else if !warpOn {
                c.orb = warpStatus == "Connecting" ? .busy : .plain
                c.symbol = warpStatus == "Connecting" ? "shield" : "shield.slash"
            }
            return c
        case .onAfterHotspot? where warpOn && warpActivity == nil:
            // Only while WARP is on and Splitwire isn't working on it: else the cards below say
            // what WARP is doing (the notice stays while Splitwire may still turn WARP on).
            return WarpCard(
                situation: "W18", title: "WARP is on",
                body: "If you're on your phone's hotspot, you can go back to your usual Wi-Fi now. WARP turns on again by itself.",
                primary: .init(title: "OK", action: .dismissNotice), tone: .good, symbol: "checkmark.circle.fill")
        case .onAfterHotspot?, nil: break
        }

        if warpActivity == .turningOff {
            return WarpCard(situation: "W14", title: "Turning off…", tone: .busy, symbol: "shield")
        }

        // WARP's own setup (its terms) isn't done: that comes first, the hotspot step can't
        // finish before it. (WARP not answering at all is the card further down.)
        if warpActivity == nil, warpStatus != nil {
            if case .notSetUp(let detail)? = warpProblem { return notSetUpCard(detail) }
            if Warp.needsSetup(status: warpStatus, reason: warpStatusReason) {
                return notSetUpCard([warpStatus, warpStatusReason].compactMap { $0 }.joined(separator: " "))
            }
        }

        // The one-time hotspot step: stays up through the job it starts.
        if needsHotspot, !warpOn, warpActivity != nil || warpStatus != nil {
            var c = WarpCard(
                situation: "W16", title: "One-time setup: use your phone's hotspot",
                body: "This network blocks a step WARP needs to finish its setup. Do it once on your phone's hotspot. It takes a few seconds.",
                // From the 3rd failure: the first two are often clicks before going to the hotspot.
                extra: needsHotspotFailures >= 3
                    ? "Already on your phone's hotspot? Some mobile networks block this step too. Try another network, like a friend's hotspot or home Wi-Fi."
                    : nil,
                steps: [
                    "Turn on your phone's hotspot and connect this computer to it.",
                    "Click Turn WARP on below. Wait until this card says \"Done. WARP is set up.\"",
                    "Go back to your usual Wi-Fi. WARP turns on by itself in a minute or two.",
                ],
                picture: .full,
                primary: .init(title: "Turn WARP on", action: .connect),
                explain: "WARP must get one thing from Cloudflare's servers before it can connect on this network, and this network blocks those servers. On your phone's hotspot it takes a few seconds. You only do this once.",
                detail: needsHotspotDetail, tone: .problem, symbol: "exclamationmark.shield")
            if let a = warpActivity {
                c.activeStep = 2
                c.activity = a.stepLine
                c.bar = a.text.bar
                c.primary = nil
                c.secondary = a.stopButton
                c.tone = .busy
                c.symbol = "shield"
            }
            return c
        }

        if let a = warpActivity {
            let t = a.text
            return WarpCard(situation: a.situation, title: t.title, body: t.body, bar: t.bar, secondary: a.stopButton, tone: .busy, symbol: "shield")
        }

        guard warpStatus != nil else {
            return WarpCard(
                situation: "W07", title: "WARP isn't responding",
                body: "The Cloudflare WARP app isn't running, or doesn't answer. This card updates by itself.",
                steps: ["Open the Cloudflare WARP app (Applications).", "Wait a few seconds.", "Still here? Restart your computer."],
                primary: .init(title: "Open WARP", action: .openWarp), tone: .problem, symbol: "exclamationmark.icloud")
        }

        if let p = warpProblem {
            switch p {
            case .notSetUp(let detail): return notSetUpCard(detail)
            case .refused(let detail):
                return WarpCard(
                    situation: "W09", title: "WARP didn't turn on",
                    body: "The Cloudflare WARP app didn't start the connection. Open it and check whether it shows a message, then try again.",
                    primary: .init(title: "Try again", action: .connect),
                    secondary: .init(title: "Open WARP", action: .openWarp),
                    detail: detail ?? "warp-cli connect failed.", tone: .problem, symbol: "exclamationmark.shield")
            case .noAddress(let tried):
                let addresses = tried == 1 ? "1 address" : "\(tried) addresses"
                let blockedOutright = noAddressCount >= 3
                return WarpCard(
                    situation: "W19", title: "WARP couldn't get through on this network",
                    body: "Splitwire tried \(addresses) and none got through. "
                        + (blockedOutright ? "This network seems to block WARP completely." : "On some networks it works on the 2nd or 3rd try."),
                    // After 3 in a row, another wait isn't the first thing to suggest.
                    steps: blockedOutright ? [
                        (bypassIsOn ? "The bypass is on." : "Turn on the bypass.") + " It opens many websites this network blocks by name, but not apps or games.",
                        "Or use another network, like your phone's hotspot.",
                        "Or click Try again. It can take \(WarpTiming.connectUpTo()).",
                    ] : [
                        "Click Try again. It can take \(WarpTiming.connectUpTo()).",
                        "Still blocked? " + (bypassIsOn ? "The bypass is on." : "Turn on the bypass.") + " It opens many websites this network blocks by name, but not apps or games.",
                        "Or use another network, like your phone's hotspot.",
                    ],
                    primary: .init(title: "Try again", action: .connect),
                    secondary: bypassIsOn ? nil : .init(title: "Turn on the bypass", action: .bypassOn),
                    tone: .problem, symbol: "exclamationmark.shield")
            case .reconnectFailed:
                return WarpCard(
                    situation: "W20", title: "WARP didn't come back on",
                    body: "Splitwire was finishing WARP's setup, and WARP didn't reconnect. Turn it on again.",
                    primary: .init(title: "Turn WARP on", action: .connect), tone: .problem, symbol: "exclamationmark.shield")
            case .routeFailed:
                return WarpCard(
                    situation: "W20", title: "WARP didn't come back on",
                    body: "Splitwire reconnected WARP to find a faster route, and WARP didn't reconnect. Turn it on again.",
                    primary: .init(title: "Turn WARP on", action: .connect), tone: .problem, symbol: "exclamationmark.shield")
            case .downloadBlocked: break // only while WARP isn't installed
            }
        }

        switch warpStatus {
        case "Connected"? where warpPartly:
            return WarpCard(
                situation: "W24", title: "WARP is on, but only partly",
                body: "The Cloudflare WARP app is in a mode that doesn't carry all your internet, so blocked sites may stay blocked.",
                steps: ["Open the Cloudflare WARP app.", "In its settings, choose the mode named WARP, not \"1.1.1.1\" only.", "Come back here. This card updates by itself."],
                primary: .init(title: "Open WARP", action: .openWarp),
                detail: warpMode.map { "WARP's mode: \($0)" }, tone: .partly, symbol: "exclamationmark.shield")
        case "Connected"?:
            return WarpCard(situation: "W23", title: "WARP is on", body: "Blocked sites and apps should work now.",
                            tone: .on, symbol: "checkmark.shield.fill")
        case "Connecting"?:
            return WarpCard(
                situation: "W25", title: "WARP is trying to connect",
                body: "If it doesn't get through soon, Splitwire looks for another address by itself. You can also start that now.",
                bar: .indeterminate,
                secondary: .init(title: "Try other addresses", action: .find,
                                 help: "Looks for an address this network lets through. \(WarpTiming.searchUpTo())."),
                tone: .busy, symbol: "shield")
        default:
            return WarpCard(
                situation: "W10", title: "WARP is off",
                body: phase == .on ? "The bypass is on for websites blocked by name." : "Turn it on to open sites and apps this network blocks.")
        }
    }

    private func notSetUpCard(_ detail: String) -> WarpCard {
        WarpCard(
            situation: "W08", title: "Finish WARP's setup first",
            body: "WARP needs a one-time setup in its own app.",
            steps: [
                "Open the Cloudflare WARP app and accept its terms.",
                "Come back here and turn WARP on. Wait until it says \"WARP is on\".",
                "If the WARP app can't finish its setup on this network: connect to your phone's hotspot, do steps 1 and 2 there, then go back to your usual Wi-Fi.",
            ],
            picture: .small,
            primary: .init(title: "Open WARP", action: .openWarp),
            secondary: .init(title: "Try again", action: .connect),
            detail: detail.isEmpty ? nil : detail, tone: .problem, symbol: "exclamationmark.shield")
    }

    /// Menu bar tooltip: "Splitwire: WARP is on, bypass is on, 4 of 6 test sites open".
    var tooltip: String {
        var warp: String
        if !warpInstalled { warp = "WARP is off" }
        else if let a = warpActivity {
            switch a {
            case .trying(let i, let n, _, _) where i >= 1: warp = "WARP connecting (address \(i) of \(n))"
            case .finishingSetup, .reconnecting, .restoringSettings: warp = "finishing WARP's setup"
            case .route(let i, let n): warp = "WARP finding a faster route (\(i) of \(n))"
            case .turningOff: warp = "WARP turning off"
            case .stopping: warp = "WARP is stopping"
            default: warp = "WARP connecting"
            }
        }
        else if needsHotspot && !warpOn { warp = "WARP needs a one-time setup on a hotspot" }
        else if warpPartly { warp = "WARP is on, but only partly" }
        else if warpOn { warp = "WARP is on" }
        else if warpStatus == "Connecting" { warp = "WARP connecting" }
        else { warp = "WARP is off" }
        switch phase {
        case .on where !results.isEmpty: warp += ", bypass is on, \(passCount) of \(results.count) test sites open"
        case .on: warp += ", bypass is on"
        case .failed: warp += ", the bypass stopped"
        default: break
        }
        return "Splitwire: \(warp)"
    }

    /// The right-click menu's WARP item: its title, and whether it can be clicked.
    var warpMenuItem: (title: String, enabled: Bool) {
        if !warpInstalled {
            if case .downloading = warpGet { return ("Downloading Cloudflare WARP…", false) }
            return ("Get Cloudflare WARP…", true)
        }
        if let a = warpActivity {
            switch a {
            case .turningOff: return ("Turning WARP off…", false)
            case .stopping: return ("Stopping…", false)
            case .finishingSetup, .reconnecting, .restoringSettings: return ("Finishing WARP's setup…", false)
            case .route: return ("Finding a faster route…", false)
            case .connecting, .trying: return ("Stop connecting", true)
            }
        }
        return (warpWanted ? "Turn WARP off" : "Turn WARP on", warpSwitchEnabled)
    }
}

extension WarpActivity {
    /// The spec's id for the card this activity shows.
    var situation: String {
        switch self {
        case .connecting: return "W11"
        case .trying: return "W12"
        case .finishingSetup, .reconnecting, .restoringSettings: return "W15"
        case .route: return "W11"
        case .turningOff, .stopping: return "W14"
        }
    }
}
