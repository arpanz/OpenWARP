import AppKit
import ServiceManagement

/// Owns ciadpi, the PAC server and the system proxy settings.
///
/// Threading: every step that touches ciadpi or `networksetup` runs on the serial `work`
/// queue, so the main thread (and the UI) never waits on them. Jobs on `work` don't
/// remember what the user clicked; they read `settings.wantOn` when they run and bring
/// the system to that state ("reconcile"), so fast toggling always settles correctly.
/// Results go back to the model with `DispatchQueue.main.async`, in queue order.
/// `work` never waits on main, so main may `work.sync` (only done at quit).
///
/// The two safety orderings live inside single jobs: `owned` is written before any
/// proxy setting changes, and shutdown is PAC to DIRECT, then restore, then stop ciadpi.
final class Controller {
    let model: AppModel
    let settings = Settings()
    let pac = PACServer()
    let work = DispatchQueue(label: "splitwire.work", qos: .userInitiated)
    let engine: Engine
    let ciadpiPath: String
    /// Set by the app delegate.
    var openSettings: (() -> Void)?

    /// Set on main at quit, before waiting on `work`, so queued jobs skip their work.
    private let termLock = NSLock()
    private var _terminating = false
    private var terminating: Bool {
        get { termLock.lock(); defer { termLock.unlock() }; return _terminating }
        set { termLock.lock(); _terminating = newValue; termLock.unlock() }
    }

    // main only
    private var checkTimer: Timer?
    private var warpTimer: Timer?
    private var warpBackgroundTimer: Timer?
    private var updateTimer: Timer?
    private var updateRunning = false
    private var warpRefreshing = false
    /// A read is coming soon, because WARP is trying to connect.
    private var warpReadSoon = false
    /// Bumped when a WARP job starts and ends, so a status read from before that doesn't
    /// clear what the job reported.
    private var warpJobSerial = 0
    /// The running WARP job, if it can be told to stop (not turning WARP off).
    private var warpJob: WarpJob?
    /// What WARP is set to (`warpMode`, `warpEndpoint`) was read at least once.
    private var warpSettingsRead = false

    init(model: AppModel) {
        self.model = model
        ciadpiPath = Bundle.main.resourceURL!.appendingPathComponent("ciadpi").path
        engine = Engine(binary: ciadpiPath, queue: work)
        model.controller = self
    }

    // MARK: Launch / quit (main)

    func launch() {
        engine.onUnexpectedExit = { [weak self] msg in self?.engineDied(msg) }
        pac.onFailure = { [weak self] msg in self?.work.async { self?.pacFailed(msg) } }
        do { try pac.start(preferredPort: Defaults.pacPort) }
        catch {
            Log.write("PAC server failed: \(error)")
            pac.recordFailure("the proxy auto-config server could not start: \(error.localizedDescription)")
        }
        pac.update(socksPort: nil, domains: [])

        model.flags = settings.flags
        model.sites = settings.sites
        model.routed = settings.routed
        model.onlyRouted = settings.onlyRouted
        model.needsHotspot = settings.needsHotspot
        model.needsHotspotFailures = settings.needsHotspotFailures
        model.updateChecks = settings.updateChecks
        refreshLogin()
        publishUpdate()
        checkForUpdate()
        // Looks every 10 minutes whether a check is due (`Updates.every`, `Updates.retry`).
        updateTimer = Timer.scheduledTimer(withTimeInterval: 10 * 60, repeats: true) { [weak self] _ in self?.checkForUpdate() }

        work.async { self.recoverFromCrash() }
        if settings.wantOn { setWanted(true) }

        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) { [weak self] _ in
            DispatchQueue.main.asyncAfter(deadline: .now() + 8) { self?.check() }
        }
        checkTimer = Timer.scheduledTimer(withTimeInterval: 90, repeats: true) { [weak self] _ in
            self?.check()
        }
        // WARP is the main switch, so the menu bar icon follows it even with the panel closed.
        warpBackgroundTimer = Timer.scheduledTimer(withTimeInterval: 10, repeats: true) { [weak self] _ in
            self?.refreshWarp(endpoint: false)
        }
        refreshWarp()
        // The installer "Get Cloudflare WARP" downloaded (about 180 MB) isn't needed once WARP is there.
        if model.warpInstalled { try? FileManager.default.removeItem(at: Warp.cachedInstaller) }
        if model.needsHotspot && !model.warpInstalled { setNeedsHotspot(false, why: "WARP isn't installed") }
        recheckHotspot()
    }

    /// Restores everything before the app exits. Blocks until queued work is done.
    func terminate() {
        terminating = true
        let job = warpJob
        let leaveOn = job?.leavesOn == true && model.warpActivity != .stopping
        job?.stop()
        work.sync { shutdownBypass() }
        guard let job else { return }
        // A connect or search of ours dies with the app, possibly with WARP set to an address that
        // doesn't answer. It has been told to stop: give it a moment to put WARP's own address
        // back, then leave WARP off unless it got through. A connection that is up stays up (WARP
        // is its own app), and a WARP that was on before the job (`leavesOn`) stays on.
        _ = job.ended.wait(timeout: .now() + 2)
        guard Warp.status() != "Connected" else { return }
        Log.write("quitting during a WARP job: \(leaveOn ? "leaving WARP on" : "turning WARP off")")
        if leaveOn { _ = Warp.connect() } else { Warp.cmd(["disconnect"]) }
    }

    // MARK: On / off

    /// Main. Records what the user wants and queues a job to make it so.
    func setWanted(_ on: Bool) {
        settings.wantOn = on
        model.wantOn = on
        if on {
            model.phase = .starting
            model.note = nil
            model.results = []
        } else {
            model.phase = .stopping
        }
        enqueue { self.reconcile() }
    }

    /// Main. Runs `job` on `work`, keeping `model.pending` up to date for the spinner.
    private func enqueue(_ job: @escaping () -> Void) {
        model.pending += 1
        work.async {
            job()
            DispatchQueue.main.async { self.model.pending -= 1 }
        }
    }

    /// Work. Brings ciadpi and the proxy settings to `settings.wantOn`.
    private func reconcile() {
        guard !terminating else { return }
        if settings.wantOn {
            if !engine.isRunning { startBypass() }
            else if engine.flags != settings.flags { restartInPlace() }
            else { publish(.on, note: vpnNote()) }
        } else {
            shutdownBypass()
            publish(.off)
        }
    }

    /// Work. Undo whatever an earlier run left behind if it was killed or crashed.
    private func recoverFromCrash() {
        Engine.killOrphans(binary: ciadpiPath)
        guard !settings.owned.isEmpty else { return }
        Log.write("restoring proxy settings left by an earlier run")
        restoreOwned()
    }

    /// Work.
    private func startBypass() {
        let port = freePort(from: Defaults.socksPort, excluding: [pac.port])
        do {
            try engine.start(flags: settings.flags, port: port)
        } catch {
            fail(error.localizedDescription)
            return
        }
        Log.write("ciadpi started on 127.0.0.1:\(port) with: \(settings.flags)")
        if let f = pac.failure { fail(f); return }
        applyPAC(socksPort: port)

        // Point every hardware network service at our PAC URL; remember what was there
        // (never our own URL: that would make "restore" re-enable us).
        var owned = settings.owned
        let services = SystemProxy.hardwareServices()
        for s in services where owned[s] == nil {
            var prev = SystemProxy.get(s)
            if PACServer.isOurs(prev.url) { prev = AutoProxyState(url: nil, enabled: false) }
            owned[s] = prev
        }
        settings.owned = owned
        let url = pac.url
        var failedServices: [String] = []
        for s in services where !terminating && !SystemProxy.set(s, url: url) { failedServices.append(s) }
        if !failedServices.isEmpty { Log.write("could not set proxy on: \(failedServices.joined(separator: ", "))") }
        Log.write("proxy auto-config set on: \(services.joined(separator: ", "))")

        // ciadpi may have died while the settings were being changed.
        guard engine.isRunning else { fail("ciadpi stopped while starting"); return }
        publish(.on, note: vpnNote())
    }

    /// Work. New flags on the running bypass: restart ciadpi on the same port, keeping the
    /// proxy settings. Earlier check results describe the old flags, so they are dropped.
    private func restartInPlace() {
        let port = engine.port
        do {
            try engine.start(flags: settings.flags, port: port)
            Log.write("ciadpi restarted with: \(settings.flags)")
            applyPAC(socksPort: port)
            publish(.on, note: vpnNote(), fresh: true)
        } catch { fail(error.localizedDescription) }
    }

    /// Work. Another VPN carries all traffic. Not WARP's own tunnel: WARP and the bypass
    /// together are Splitwire's normal setup.
    private func vpnNote() -> String? {
        guard let iface = SystemProxy.defaultInterface(), iface.hasPrefix("utun") else { return nil }
        if Warp.status() == "Connected" { return nil }
        Log.write("another VPN carries all traffic (\(iface))")
        return "Another VPN is on, so the bypass may not work. Turn that VPN off to use the bypass."
    }

    /// Work. PAC to DIRECT first, then settings back, then the engine: never a moment where
    /// macOS is pointed at a dead proxy.
    private func shutdownBypass() {
        pac.update(socksPort: nil, domains: [])
        restoreOwned()
        let wasRunning = engine.isRunning
        engine.stop()   // also when ciadpi already died, so its exit isn't reported as a failure
        if wasRunning { Log.write("ciadpi stopped") }
    }

    /// Work. Puts every service we changed back; keeps the ones that failed for next time.
    private func restoreOwned() {
        var owned = settings.owned
        guard !owned.isEmpty else { return }
        for (service, prev) in owned {
            if SystemProxy.restore(service, to: prev) {
                owned[service] = nil
                Log.write("proxy settings restored on \(service)")
            } else {
                Log.write("could not restore proxy settings on \(service); will retry")
            }
        }
        settings.owned = owned
    }

    /// Work. Updates the PAC script; when it changed and the bypass is on, points the
    /// services at the new versioned URL so nothing keeps using a cached copy.
    private func applyPAC(socksPort: Int?) {
        let domains = settings.onlyRouted ? settings.routed : []
        guard pac.update(socksPort: socksPort, domains: domains), socksPort != nil else { return }
        let url = pac.url
        for s in settings.owned.keys where !SystemProxy.set(s, url: url) {
            Log.write("could not update proxy auto-config on \(s)")
        }
    }

    /// Work.
    private func fail(_ msg: String) {
        Log.write("error: \(msg)")
        shutdownBypass()
        publish(.failed(msg))
    }

    /// Work (Engine calls it there).
    private func engineDied(_ msg: String) {
        guard !terminating else { return }
        Log.write(msg)
        fail(msg)
    }

    /// Work.
    private func pacFailed(_ msg: String) {
        guard !terminating, engine.isRunning else { Log.write(msg); return }
        fail(msg)
    }

    /// Work. Sends the new phase to the UI; starts a check when it's on. `fresh` means
    /// ciadpi was restarted, so earlier results (and any check in flight) no longer apply.
    private func publish(_ phase: Phase, note: String? = nil, fresh: Bool = false) {
        let port = phase == .on ? engine.port : nil
        DispatchQueue.main.async {
            let m = self.model
            let wasOn = m.phase == .on
            if phase == .on && (fresh || !wasOn || m.activePort != port) {
                m.session += 1
                m.results = []
            }
            if phase.isFailed && !m.phase.isFailed { m.bypassFailures += 1 }
            m.phase = phase
            m.activePort = port
            if phase == .on {
                m.note = note
                if m.results.isEmpty { self.check() }
            } else {
                if phase == .off { m.note = nil }
                // The bypass's results no longer apply; with WARP on, check through WARP instead.
                if wasOn || !m.warpOn { self.resetChecks() }
            }
        }
    }

    // MARK: Health check (main)

    /// Main. Drops the results (a new session) and checks again if anything is on.
    private func resetChecks() {
        let m = model
        m.session += 1
        m.results = []
        m.lastCheck = nil
        check()
    }

    /// Probes the test sites through the bypass when it's on, otherwise directly while WARP
    /// is connected in a mode that carries all traffic (then this Mac's traffic goes through
    /// WARP). Never directly *as well*, nor while WARP is only partly on, or while a job may
    /// reconnect it:
    /// a blocked hello sent in the clear makes some filters block that server for a while,
    /// which broke the bypass's own probes and real traffic to it.
    func check() {
        let m = model
        guard m.checkable, !m.checking else { return }
        let port = m.phase == .on ? m.activePort : nil
        if m.phase == .on && port == nil { return }
        m.checking = true
        let session = m.session
        let sites = settings.sites
        let pacURL = pac.url
        DispatchQueue.global(qos: .userInitiated).async {
            // Is macOS actually being told to use the proxy? (Fetch the PAC as macOS would.)
            let pacOK = port.map { run("/usr/bin/curl", ["-s", "--max-time", "3", pacURL]).out.contains("127.0.0.1:\($0)") } ?? true
            let via = probeAll(sites, socksPort: port)
            DispatchQueue.main.async {
                m.checking = false
                // A check from an earlier session says nothing about this one.
                guard m.checkable, m.session == session else {
                    if m.checkable, m.results.isEmpty { self.check() }
                    return
                }
                if let port, !pacOK {
                    self.work.async {
                        guard !self.terminating, self.engine.isRunning, self.engine.port == port else { return }
                        // Look again here: an off/on since the check makes the first look stale.
                        let url = self.pac.url
                        if run("/usr/bin/curl", ["-s", "--max-time", "3", url]).out.contains("127.0.0.1:\(port)") { return }
                        self.fail("the proxy auto-config file is not being served")
                    }
                    return
                }
                m.results = via
                m.lastCheck = Date()
                m.lastCheckPath = port == nil ? .warp : .bypass
                Log.write("check: " + via.map { "\($0.host)=\($0.verdict)" }.joined(separator: " "))
            }
        }
    }

    // MARK: Settings (main)

    func saveFlags(_ text: String) {
        let flags = normalizeFlags(text)
        model.flagsError = nil
        model.validatingFlags = true
        // Validate with a throwaway ciadpi, never the running one. On `work`, so picking
        // its port can't race a turn-on.
        work.async {
            let test = Engine(binary: self.ciadpiPath, queue: self.work)
            test.logLines = false
            var error: String?
            do {
                let busy: Set<Int> = self.engine.isRunning ? [self.engine.port, self.pac.port] : [self.pac.port]
                try test.start(flags: flags, port: freePort(from: 19600, excluding: busy))
                test.stop()
            } catch let e { error = e.localizedDescription }
            // Stored here, on `work`, so any turn-on queued behind this job already uses them.
            if error == nil { self.settings.flags = flags }
            DispatchQueue.main.async {
                self.model.validatingFlags = false
                if let error { self.model.flagsError = error; return }
                self.model.flags = flags
                self.restartEngine()
            }
        }
    }

    func saveSites(_ text: String) {
        let list = parseHosts(text)
        settings.sites = list.isEmpty ? Defaults.sites : list
        model.sites = settings.sites
        resetChecks()   // a check in flight was for the old list
    }

    func saveRouted(_ text: String) {
        let list = parseHosts(text)
        settings.routed = list.isEmpty ? Defaults.routed : list
        model.routed = settings.routed
        updateRouting()
    }

    func setOnlyRouted(_ on: Bool) {
        settings.onlyRouted = on
        model.onlyRouted = on
        updateRouting()
    }

    private func parseHosts(_ text: String) -> [String] {
        var seen = Set<String>()
        return text.split(whereSeparator: { $0 == "\n" || $0 == "," || $0 == " " })
            .compactMap { normalizeHost(String($0)) }
            .filter { seen.insert($0).inserted }
    }

    private func updateRouting() {
        enqueue {
            guard self.engine.isRunning else { return }
            self.applyPAC(socksPort: self.engine.port)
        }
    }

    /// New flags: reconcile restarts ciadpi in place when it runs with other flags (or turns
    /// on after a failure).
    private func restartEngine() {
        guard model.wantOn else { return }
        if model.phase != .on { setWanted(true); return }
        enqueue { self.reconcile() }
    }

    // MARK: Open at Login (main)

    func refreshLogin() {
        model.loginEnabled = SMAppService.mainApp.status == .enabled
        if SMAppService.mainApp.status == .requiresApproval {
            model.loginNote = .waitingApproval
        } else if model.loginNote == .waitingApproval {
            model.loginNote = nil
        }
    }

    func openLoginItems() { SMAppService.openSystemSettingsLoginItems() }

    func setLogin(_ on: Bool) {
        let svc = SMAppService.mainApp
        model.loginNote = nil
        do {
            if on {
                try svc.register()
                if svc.status == .requiresApproval { SMAppService.openSystemSettingsLoginItems() }
            } else {
                try svc.unregister()
            }
        } catch {
            Log.write("Open at Login: could not change it: \(error.localizedDescription)")
            model.loginNote = .failed
        }
        refreshLogin()
    }

    // MARK: Getting WARP

    private var warpDownload: URLSessionDownloadTask?
    private var warpDownloadProgress: NSKeyValueObservation?
    /// The downloaded installer, so "Open the installer again" doesn't download it twice.
    private var warpPkg: URL?

    /// "Get Cloudflare WARP": downloads Cloudflare's installer, checks it is signed by
    /// Cloudflare, keeps it in Splitwire's caches folder (not Downloads, which would make macOS
    /// ask for access), and opens it. The installer asks for the password; WARP then asks
    /// the user to accept its terms in its own app (Splitwire never does that for them). If the
    /// download fails (Cloudflare's sites may be blocked here), the card says to use a hotspot.
    /// Nothing opens in the browser by itself.
    func getWarp() {
        guard !model.warpInstalled, warpDownload == nil else { return }
        model.warpProblem = nil
        disarmResume("Get Cloudflare WARP")
        if model.warpGet == .opened, let pkg = warpPkg, FileManager.default.fileExists(atPath: pkg.path) {
            NSWorkspace.shared.open(pkg)
            return
        }
        model.warpGet = .downloading(0)
        Log.write("downloading Cloudflare WARP from \(Warp.downloadURL.absoluteString)")
        let task = URLSession.shared.downloadTask(with: Warp.downloadURL) { [weak self] tmp, response, error in
            // The temporary file is deleted when this returns: move it now, off the main thread.
            let result = Controller.keepWarpInstaller(tmp, response, error)
            DispatchQueue.main.async { self?.warpDownloaded(result) }
        }
        warpDownloadProgress = task.progress.observe(\.fractionCompleted) { [weak self] progress, _ in
            let percent = Int(progress.fractionCompleted * 100)
            DispatchQueue.main.async {
                guard let self, self.warpDownload != nil, self.model.warpGet != .downloading(percent) else { return }
                self.model.warpGet = .downloading(percent)
            }
        }
        warpDownload = task
        task.resume()
    }

    /// The checked installer in the caches folder, or why not.
    private static func keepWarpInstaller(_ tmp: URL?, _ response: URLResponse?, _ error: Error?) -> Result<URL, WarpGetError> {
        if let error { return .failure(WarpGetError(error.localizedDescription)) }
        guard let tmp, let http = response as? HTTPURLResponse else { return .failure(WarpGetError("no answer")) }
        guard http.statusCode == 200 else { return .failure(WarpGetError("HTTP \(http.statusCode)")) }
        // A network's block page or captive portal also answers 200: only keep what Cloudflare
        // signed. Checked before anything is moved or replaced.
        guard Warp.signedByCloudflare(pkg: tmp.path) else {
            return .failure(WarpGetError("what came back isn't Cloudflare's installer; the network may have replaced it", notCloudflare: true))
        }
        let fm = FileManager.default
        let dest = Warp.cachedInstaller
        do {
            try fm.createDirectory(at: dest.deletingLastPathComponent(), withIntermediateDirectories: true)
            try? fm.removeItem(at: dest)
            try fm.moveItem(at: tmp, to: dest)
        } catch {
            return .failure(WarpGetError("could not save it: \(error.localizedDescription)"))
        }
        return .success(dest)
    }

    private func warpDownloaded(_ result: Result<URL, WarpGetError>) {
        warpDownload = nil
        warpDownloadProgress = nil
        // WARP turned up another way while this downloaded: nothing to open or report.
        guard !model.warpInstalled else { return }
        switch result {
        case .success(let pkg):
            Log.write("WARP installer saved to \(pkg.path); opening it")
            warpPkg = pkg
            model.warpGet = .opened
            NSWorkspace.shared.open(pkg)
        case .failure(let why):
            Log.write("WARP download failed: \(why.text)")
            model.warpGet = .idle
            model.warpProblem = .downloadBlocked(signIn: why.notCloudflare, detail: "Couldn't download WARP: \(why.text)")
            model.hotspotTrip = true
            model.sentToHotspot = true
        }
    }

    // MARK: WARP (main; jobs on a global queue, never on `work`)

    /// Reads WARP's state off the main thread. The endpoint override only changes when we
    /// change it (or the user does in a terminal), so it is read on open and after actions; the
    /// settings are also read while WARP is connected, for its mode.
    func refreshWarp(endpoint: Bool = true) {
        if !model.warpInstalled {
            // It may have been installed since (for example from the panel's button).
            guard Warp.installed else { return }
            Log.write("Cloudflare WARP found")
            warpDownload?.cancel()
            model.warpInstalled = true
            model.warpGet = .idle
            model.warpProblem = nil
        } else if !Warp.installed, model.warpActivity == nil {
            Log.write("Cloudflare WARP is gone")
            model.warpInstalled = false
            model.warpStatus = nil
            model.warpStatusReason = nil
            model.warpProblem = nil
            model.warpNotice = nil
            disarmResume("WARP is gone")
            setNeedsHotspot(false, why: "WARP isn't installed")
            return
        }
        guard !warpRefreshing else { return }
        warpRefreshing = true
        let serial = warpJobSerial
        // WARP may not have answered when they were first asked for (it starts with the Mac too).
        let endpoint = endpoint || !warpSettingsRead
        DispatchQueue.global(qos: .userInitiated).async {
            let (st, info) = Warp.look(settings: endpoint)
            let net = st?.status == "Connecting" ? Warp.localIPv4() : nil
            DispatchQueue.main.async {
                let m = self.model
                self.warpRefreshing = false
                let wasCheckable = m.checkable
                let wasConnected = m.warpStatus == "Connected"
                m.warpStatus = st?.status
                m.warpStatusReason = st?.reason
                if let info {
                    self.warpSettingsRead = info.mode != nil
                    m.warpEndpoint = info.endpoint
                    m.warpMode = info.mode
                }
                m.warpLoaded = true
                // Without the bypass, the checks go through WARP: start over when it comes or goes.
                let recheck = m.checkable != wasCheckable
                if Warp.needsSetup(status: st?.status, reason: st?.reason) { m.hotspotTrip = true }
                // "WARP is on" after a hotspot trip goes once WARP isn't on (it redials elsewhere),
                // unless Splitwire may still turn it on again by itself.
                if st?.status != "Connected", m.warpNotice == .onAfterHotspot, m.warpActivity == nil, serial == self.warpJobSerial,
                   !m.warpResume.armed {
                    m.warpNotice = nil
                }
                // Only from a status read while no job ran (one from before a job ended is stale).
                if st?.status == "Connected", m.warpActivity == nil, serial == self.warpJobSerial {
                    m.noAddressCount = 0
                    if m.warpProblem != nil { m.warpProblem = nil }
                    if m.hotspotTrip { self.cameOnAfterTrip() }
                }
                if serial == self.warpJobSerial {
                    self.considerResume(st?.status)
                    self.considerHeal(st?.status, net: net)
                }
                // WARP is trying to connect: soon again, also with the panel closed.
                if st?.status == "Connecting", self.warpTimer == nil, !self.warpReadSoon {
                    self.warpReadSoon = true
                    DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
                        self.warpReadSoon = false
                        self.refreshWarp(endpoint: false)
                    }
                }
                // Connected, so Cloudflare is reachable: the time to get a fresh WARP a WireGuard key.
                if st?.status == "Connected", !wasConnected, m.warpActivity == nil {
                    DispatchQueue.global(qos: .utility).async {
                        let rekey = Warp.setupRekeyNeeded() != nil
                        DispatchQueue.main.async {
                            if rekey {
                                // Reconnects WARP; the test sites are checked after it.
                                self.runWarp(.finishingSetup, user: false) { job in self.rekeyIfFresh(job) }
                            } else if recheck {
                                self.resetChecks()
                            }
                        }
                    }
                } else if recheck {
                    self.resetChecks()
                }
            }
        }
    }

    /// Polls WARP while the popover is open so its state is live.
    func popoverVisible(_ visible: Bool) {
        warpTimer?.invalidate()
        warpTimer = nil
        refreshLogin()
        guard visible else { return }
        refreshWarp()
        warpTimer = Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { [weak self] _ in self?.refreshWarp(endpoint: false) }
    }

    /// Main. WARP is on (a status read while no job ran) after the user was sent to a hotspot:
    /// "WARP is on" says when to go back, and Splitwire may turn WARP on again by itself. The
    /// re-key that may follow at once keeps a new key only if Splitwire sent the user there (the
    /// blocked download, or Turn WARP on said WARP isn't set up), not for a terms status the
    /// poll saw.
    func cameOnAfterTrip() {
        let m = model
        let forKey = m.sentToHotspot
        m.hotspotTrip = false
        m.sentToHotspot = false
        guard m.warpNotice == nil else { return }
        m.warpNotice = .onAfterHotspot
        armResume("WARP came on after a trip to the hotspot\(forKey ? ", where Splitwire sent the user" : "")", keepsKey: forKey)
    }

    // MARK: Turning WARP on again by itself (main)

    /// The status read is running the IPv4 route check for an attempt.
    private var resumeRouteChecking = false
    /// "No IPv4 route" is logged once per wait, not on every poll.
    private var resumeNoRouteLogged = false

    private func armResume(_ why: String, keepsKey: Bool) {
        model.warpResume.arm(keepsKey: keepsKey)
        resumeNoRouteLogged = false
        Log.write("WARP auto-resume: armed, \(WarpResume.attempts) attempts (\(why))")
    }

    private func disarmResume(_ why: String) {
        guard model.warpResume.armed else { return }
        model.warpResume.disarm()
        Log.write("WARP auto-resume: off (\(why))")
    }

    /// Main, after each status read that no job made stale: stops for good when WARP was turned
    /// off some other way or the hour is up (`WarpResume.lapse`); else starts an attempt when
    /// it's due (`WarpResume.due`) and this Mac has an IPv4 route (none on an IPv6-only
    /// hotspot: wait).
    func considerResume(_ status: String?, now: Date = Date()) {
        let m = model
        let busy = m.warpActivity != nil || warpDownload != nil
        if let lapse = m.warpResume.lapse(status: status, busy: busy, now: now) {
            resumeLapsed(lapse)
            return
        }
        guard m.warpResume.due(status: status, busy: busy, now: now), !resumeRouteChecking else { return }
        resumeRouteChecking = true
        DispatchQueue.global(qos: .utility).async {
            let route = Warp.hasIPv4Route()
            DispatchQueue.main.async {
                self.resumeRouteChecking = false
                guard route else {
                    if !self.resumeNoRouteLogged { Log.write("WARP auto-resume: waiting, no IPv4 route on this network") }
                    self.resumeNoRouteLogged = true
                    return
                }
                self.resumeNoRouteLogged = false
                guard m.warpResume.armed, m.warpActivity == nil, self.warpDownload == nil else { return }
                m.warpResume.fired()
                Log.write("WARP auto-resume: WARP is \(status ?? "not answering") after the one-time setup; searching (attempt \(WarpResume.attempts - m.warpResume.left) of \(WarpResume.attempts))")
                self.runWarp(.trying(i: 0, n: Warp.searchTries, started: Date()), user: false, resume: true, turnsOn: true) { job in self.search(job) }
            }
        }
    }

    /// Main, after each status read that no job made stale: WARP is stuck at "Connecting"
    /// (`WarpHeal.due`): search for an address that works, if this network reaches the internet
    /// at all and WARP is a free one with a WireGuard key. If the search finds nothing, WARP goes
    /// back to trying by itself, as it was, and no problem is shown. If the user turns WARP off
    /// meanwhile, in Cloudflare's app say, it stays off.
    func considerHeal(_ status: String?, net: String?, now: Date = Date()) {
        let m = model
        let blocked = m.warpActivity != nil || warpDownload != nil || m.warpResume.armed || m.needsHotspot || Warp.fullTunnel(m.warpMode) != true
        guard m.warpHeal.due(status: status, endpoint: m.warpEndpoint, net: net, blocked: blocked, now: now) else { return }
        DispatchQueue.global(qos: .utility).async {
            let link = Link.measure()
            guard link.rtt != nil else {
                Log.write("WARP is stuck at Connecting, but nothing answers on this network (no internet, or a sign-in page); looking again later")
                return
            }
            guard Warp.mayHeal() else {
                Log.write("WARP is stuck at Connecting, but it is managed or its key isn't a WireGuard one; leaving it")
                DispatchQueue.main.async { m.warpHeal.tries += 1 }
                return
            }
            // Measuring took a moment: it may have come on, or been turned off, meanwhile.
            guard Warp.status() == "Connecting" else { return }
            DispatchQueue.main.async {
                guard m.warpStatus == "Connecting", m.warpActivity == nil, self.warpDownload == nil else { return }
                Log.write("WARP is stuck at Connecting; looking for an address that works")
                m.warpHeal.tries += 1
                self.runWarp(.trying(i: 0, n: Warp.searchTries, started: Date()), user: false, turnsOn: true, leavesOn: true) { job in
                    guard let failure = self.search(job, link: link, justFailed: true, yields: true) else { return nil }
                    if failure == .stopped { return failure }
                    Log.write("no address works on this network now (\(failure)); WARP keeps trying by itself")
                    return Warp.connect()
                }
            }
        }
    }

    /// Main. WARP has just been turned on: look whether its route is a slow one, while it is
    /// already in use. Only if a faster one is likely does WARP reconnect. `recheck`: check the
    /// test sites once WARP stays up; asked for while it reconnects, they would go out in the clear.
    private func fasterRoute(recheck: Bool) {
        DispatchQueue.global(qos: .userInitiated).async {
            let slow = Warp.checkRoute()
            DispatchQueue.main.async {
                guard let slow else {
                    if recheck { self.resetChecks() }
                    return
                }
                // (This job's end checks them.)
                self.runWarp(.route(i: 2, n: Warp.routeTries), user: false, leavesOn: true) { job in
                    Warp.settleRoute(slow, progress: { i, n in job.progress(.route(i: i, n: n)) }, stop: { job.stopped })
                }
            }
        }
    }

    /// Main. `WarpResume.lapse` disarmed it: the setup notice goes (WARP's real state shows).
    private func resumeLapsed(_ lapse: WarpResume.Lapse) {
        let m = model
        switch lapse {
        case .turnedOff: Log.write("WARP auto-resume: off (WARP stayed Disconnected for \(Int(WarpResume.userOff)) s, turned off outside Splitwire)")
        case .expired: Log.write("WARP auto-resume: off (\(Int(WarpResume.expiry / 60)) minutes since it was armed)")
        }
        if m.warpNotice == .setupDone || m.warpNotice == .onAfterHotspot { m.warpNotice = nil }
    }

    /// Main. An attempt ended.
    func resumeEnded(_ failure: Warp.Failure?) {
        let m = model
        let outcome = m.warpResume.ended(failure)
        Log.write("WARP auto-resume: " + {
            switch outcome {
            case .succeeded: return "WARP is on"
            case .later: return "didn't connect (\(failure.map { "\($0)" } ?? "")); trying again later"
            case .gaveUp: return "didn't connect (\(failure.map { "\($0)" } ?? "")); no attempts left, showing why"
            case .noKey: return "WARP has no WireGuard key; showing the hotspot card"
            }
        }())
        guard outcome != .later else { return }
        m.hotspotTrip = false // the trip is over: no "WARP is on" after a trip either
        m.sentToHotspot = false
        // The setup notice gives way: to "WARP is on", or to the card that says what's wrong.
        if m.warpNotice == .setupDone || m.warpNotice == .onAfterHotspot { m.warpNotice = nil }
        if outcome != .succeeded { finishWarp(failure, doneShown: false) }
    }

    // MARK: The hotspot card (main)

    /// Shows or clears the hotspot card, and keeps it across restarts.
    private func setNeedsHotspot(_ on: Bool, why: String, detail: String? = nil) {
        let m = model
        if on {
            m.needsHotspotFailures += 1
            m.needsHotspotDetail = detail
            Log.write("WARP needs its one-time setup on a hotspot (\(m.needsHotspotFailures) in a row): \(why)")
        } else {
            guard m.needsHotspot || settings.needsHotspot else { return }
            m.needsHotspotFailures = 0
            m.needsHotspotDetail = nil
            settings.needsHotspotDevice = nil
            Log.write("WARP's one-time setup: card cleared (\(why))")
        }
        m.needsHotspot = on
        settings.needsHotspot = on
        settings.needsHotspotFailures = m.needsHotspotFailures
    }

    /// With the hotspot card up and no job running: reads WARP's key, protocol and registration
    /// once, and clears the card if it no longer applies. At launch and after each job, never
    /// on the poll.
    private func recheckHotspot() {
        guard model.needsHotspot, model.warpInstalled, model.warpActivity == nil else { return }
        let saved = settings.needsHotspotDevice
        DispatchQueue.global(qos: .utility).async {
            let reg = Warp.cmd(["registration", "show"])
            let key = reg.status == 0 ? Warp.keyKind(in: reg.out) : nil
            let id = reg.status == 0 ? Warp.deviceID(in: reg.out) : nil
            let proto = Warp.protocolName
            let settled = Warp.hotspotSettled(key: key, protocolName: proto, deviceID: id, savedDeviceID: saved)
            DispatchQueue.main.async {
                guard self.model.needsHotspot, self.model.warpActivity == nil else { return }
                if let settled { self.setNeedsHotspot(false, why: settled) }
                else if saved == nil, let id { self.settings.needsHotspotDevice = id }
            }
        }
    }

    // MARK: WARP jobs (main; jobs on a global queue, never on `work`)

    /// What a running job can report back. Its methods may be called from the job's thread.
    final class WarpJob {
        /// The hotspot card was up when the job started: say "Done" as soon as the key is fixed.
        let hotspot: Bool
        /// `AppModel.keepsSetupKey` when the job started: the user was sent to a hotspot for
        /// WARP's key (the hotspot card, the blocked download, or the not-set-up card after Turn
        /// WARP on), so a new WireGuard key is kept even if it doesn't connect on this network.
        let trip: Bool
        /// WARP was on (or trying to be) before the job, which only repairs it: quitting in the
        /// middle leaves it on.
        let leavesOn: Bool
        let progress: (WarpActivity) -> Void
        /// Signalled when the job is over, WARP's address put back (`terminate` waits for it).
        let ended = DispatchSemaphore(value: 0)
        private let done: () -> Void
        private var confirmed = false
        private let lock = NSLock()
        private var _stopped = false

        /// Stop was clicked, or Splitwire is quitting: the job gives up at its next look.
        var stopped: Bool { lock.lock(); defer { lock.unlock() }; return _stopped }
        func stop() { lock.lock(); _stopped = true; lock.unlock() }

        init(hotspot: Bool, trip: Bool, leavesOn: Bool, progress: @escaping (WarpActivity) -> Void, done: @escaping () -> Void) {
            self.hotspot = hotspot
            self.trip = trip
            self.leavesOn = leavesOn
            self.progress = progress
            self.done = done
        }

        /// Job thread, right after a key step that didn't fail: on the hotspot card's path, a key
        /// that now reads as WireGuard means the one-time setup is done. Shown at once, not when
        /// the job ends. A key that can't be read says nothing (the card stays).
        func confirmSetup() {
            guard hotspot, !confirmed else { return }
            if Warp.keyKind() == .wireGuard { setupDone() }
        }

        /// Job thread: the one-time setup is done, without reading the key back (the caller has
        /// just got WARP its WireGuard key). Once per job.
        func setupDone() {
            guard !confirmed else { return }
            confirmed = true
            Log.write("WARP's one-time setup is done")
            done()
        }
    }

    /// Connects as WARP is set up (the saved endpoint override, or WARP's own addresses); if
    /// that doesn't connect (within `Warp.tryTimeout` at most), searches for a working endpoint.
    /// Trying WARP's own addresses first means an open network never gets the override. WARP is
    /// asked to connect at once; what it is set to, and how slow this network is, are read
    /// meanwhile.
    func warpConnect() {
        runWarp(.connecting(saved: model.warpEndpoint != nil, started: Date()), turnsOn: true) { job in self.connectJob(job) }
    }

    /// nil when WARP connected, else why not.
    private func connectJob(_ job: WarpJob) -> Warp.Failure? {
        let started = Date()
        let link = Link.Measuring()
        let (refused, setup) = Warp.connectAndRead()
        let saved = setup.endpoint != nil
        let how = saved ? "with the saved endpoint" : "on its own addresses"
        // Set to WireGuard (by an earlier search) with a MASQUE key, WARP dials MASQUE and
        // can't get through where the search found WireGuard was needed. Re-key now: on a
        // network that reaches Cloudflare (a hotspot) this succeeds, even though there the
        // plain connect would work over MASQUE and no search would run. A WARP still on
        // MASQUE is left as it is.
        var noKey: String?
        if setup.needsKey {
            switch Warp.ensureWireGuardKey(progress: job.progress) { // turns WARP off first
            case .failed(let detail): noKey = detail
            case .rekeyed, .notNeeded: job.confirmSetup()
            }
            if job.stopped { return .stopped }
            job.progress(.connecting(saved: saved, started: started))
            if let refused = Warp.connect() { return refused }
        } else {
            if let refused { return refused }
            job.progress(.connecting(saved: saved, started: started))
            if setup.settled { job.confirmSetup() }
        }
        if Warp.waitFirstTry(wireGuard: setup.settled, link: link, stop: { job.stopped }) {
            Log.write("WARP connected \(how) after \(String(format: "%.1f", Date().timeIntervalSince(started))) s")
            if let ep = setup.endpoint { Endpoints.remember(ep) }
            return setup.settled ? nil : self.rekeyIfFresh(job)
        }
        if job.stopped { return .stopped }
        if let noKey {
            // Without a WireGuard key every endpoint fails the same way.
            Log.write("WARP did not connect and has no WireGuard key; not searching")
            Warp.disconnect() // not left dialing MASQUE at addresses that don't answer
            return .noKey(noKey)
        }
        Log.write("WARP did not connect \(how) after \(String(format: "%.1f", Date().timeIntervalSince(started))) s; searching")
        return self.search(job, link: link.result, justFailed: saved)
    }

    /// WARP has just connected, so Cloudflare is reachable: if it's a free WARP on Cloudflare's
    /// default protocol with a MASQUE key, get it a WireGuard key now (`Warp.setupRekey`) and
    /// connect again. Saves a second trip to a hotspot later on a network that only lets
    /// WireGuard through. If WireGuard then doesn't connect here, puts MASQUE back, unless the
    /// user was sent to a hotspot for this key (`job.trip`). nil if WARP ends connected.
    private func rekeyIfFresh(_ job: WarpJob) -> Warp.Failure? {
        if job.stopped { return .stopped }
        guard let id = Warp.setupRekeyNeeded() else { return nil }
        job.progress(.finishingSetup)
        let rekeyedFrom = Warp.setupRekey(id, progress: job.progress)
        // The hotspot card waits for exactly this.
        if rekeyedFrom != nil { job.confirmSetup() }
        if job.stopped { return .stopped }
        if Warp.status() == "Connected" { return nil } // nothing was done after all
        job.progress(.reconnecting)
        if Warp.connect() != nil { return .reconnectFailed }
        if Warp.waitConnected(30, stop: { job.stopped }) { Log.write("WARP connected again \(rekeyedFrom != nil ? "over WireGuard" : "as before")"); return nil }
        if job.stopped { return .stopped }
        guard let before = rekeyedFrom else { return .reconnectFailed }
        if job.trip {
            // The user was sent to a hotspot for this key, and it's what the blocked network
            // needs (this hotspot may just have no IPv4). Keep it and the WireGuard protocol,
            // say "Done" (`setupRekey` has just got the key, so it isn't read back), and turn
            // WARP off rather than leave it dialing: back on the usual Wi-Fi, Splitwire turns
            // WARP on by itself (`WarpResume`, which counts this "Disconnected" as its own to
            // fix: the failure below sets `offByUs`).
            Log.write("WARP: WireGuard didn't connect here; keeping the WireGuard key (the user came from the hotspot step)")
            Warp.disconnect()
            job.setupDone()
            return .reconnectFailed
        }
        // No endpoint search here: Splitwire started this, not the user, and on this network
        // MASQUE works, so put that back rather than spend minutes.
        job.progress(.restoringSettings)
        Warp.undoSetupRekey(before)
        if Warp.connect() != nil { return .reconnectFailed }
        return Warp.waitConnected(30, stop: { job.stopped }) ? nil : .reconnectFailed
    }

    func warpFind() {
        runWarp(.trying(i: 0, n: Warp.searchTries, started: Date()), turnsOn: true) { job in self.search(job) }
    }

    /// Stop (the card's button, the menu's "Stop connecting"): stops a connect or search while it
    /// tries addresses; WARP ends off. Never while WARP's setup is being changed. The user gave
    /// up: nothing turns WARP on by itself afterwards, and a notice saying it would goes.
    func warpStopNow() {
        let m = model
        guard let a = m.warpActivity, a.stoppable, let job = warpJob else { return }
        job.stop()
        m.warpActivity = .stopping
        disarmResume("the user clicked Stop")
        m.warpNotice = nil
    }

    func warpDisconnect() {
        runWarp(.turningOff) { _ in Warp.disconnect(); return nil }
    }

    /// nil when an endpoint got through, else why not. `link`: this network, if it was measured
    /// just now; `justFailed`: WARP was on its saved address until now and didn't connect;
    /// `yields`: ends when someone turns WARP off meanwhile.
    private func search(_ job: WarpJob, link: Link? = nil, justFailed: Bool = false, yields: Bool = false) -> Warp.Failure? {
        // The search uses WireGuard: without a WireGuard key no endpoint can work.
        if case .failed(let detail) = Warp.ensureWireGuardKey(progress: job.progress) { return .noKey(detail) }
        job.confirmSetup()
        if job.stopped { return .stopped }
        let started = Date()
        let found = Warp.findEndpoint(maxTries: Warp.searchTries, link: link, justFailed: justFailed, yields: yields, progress: { p in
            job.progress(.trying(i: p.i, n: p.n, started: started, left: p.left))
        }, stop: { job.stopped })
        switch found {
        case .success: return nil
        case .failure(let f): return f
        }
    }

    /// Runs a WARP job off the main thread; `body` returns nil on success, else why not.
    /// `user`: the user started it (a click), so an earlier notice goes, and Splitwire no longer
    /// turns WARP on by itself. Splitwire's own automatic steps leave both alone. `resume`: an
    /// attempt to turn WARP on again by itself (`WarpResume`). `turnsOn`: the job turns WARP on, so
    /// after it its route is looked at. `leavesOn`: see `WarpJob`.
    private func runWarp(_ start: WarpActivity, user: Bool = true, resume: Bool = false, turnsOn: Bool = false, leavesOn: Bool = false,
                         _ body: @escaping (WarpJob) -> Warp.Failure?) {
        guard model.warpActivity == nil, !terminating else { return }
        let m = model
        let wasCheckable = m.checkable
        let trip = m.keepsSetupKey // before a click clears the notice and the resume
        if user { disarmResume("the user started a WARP action") }
        m.warpActivity = start
        m.warpProblem = nil
        if user { m.warpNotice = nil }
        // Checks through WARP stop here: results from a WARP being reconnected say nothing.
        if m.checkable != wasCheckable { resetChecks() }
        warpJobSerial += 1
        // Main only: "Done" was shown during this job, so its later failure isn't.
        final class Flag { var on = false }
        let doneShown = Flag()
        let job = WarpJob(
            hotspot: m.needsHotspot,
            trip: trip,
            leavesOn: leavesOn,
            // "Stopping…" stays until the job ends.
            progress: { a in DispatchQueue.main.async { if m.warpActivity != nil, m.warpActivity != .stopping { m.warpActivity = a } } },
            done: { DispatchQueue.main.async {
                doneShown.on = true
                self.setupDoneShown()
            } })
        warpJob = start == .turningOff ? nil : job
        DispatchQueue.global(qos: .userInitiated).async {
            let failure = body(job)
            let stopped = job.stopped
            if stopped, !self.terminating {
                // Whatever it got to, WARP ends off, not trying an address that doesn't answer.
                Log.write("WARP job stopped; " + (Warp.disconnect() ? "disconnected" : "WARP did not confirm the disconnect"))
            }
            // Read before the job ends, so the card goes straight to how WARP is now.
            let st = Warp.statusAndReason()
            job.ended.signal()
            DispatchQueue.main.async {
                // Stop was clicked after the flag was read: turn WARP off next.
                let lateStop = job.stopped && !stopped
                self.warpJob = nil
                m.warpActivity = nil
                m.warpStatus = st?.status
                m.warpStatusReason = st?.reason
                let recheck = m.checkable && m.phase != .on
                self.warpJobSerial += 1
                self.warpJobEnded(stopped || lateStop ? .stopped : failure, resume: resume, doneShown: doneShown.on)
                let on = turnsOn && failure == nil && !stopped && !lateStop
                // Turned off by the user, here or (during a heal) elsewhere.
                let off = start == .turningOff || stopped || lateStop || failure == .stopped
                m.warpHeal.ours = on || (m.warpHeal.ours && !off)
                m.warpHeal.off = off && st?.status != "Disconnected"
                m.warpHeal.since = nil
                if lateStop { self.runWarp(.turningOff, user: false) { _ in Warp.disconnect(); return nil } } else { self.refreshWarp() }
                if on { self.fasterRoute(recheck: recheck) } else if recheck { self.resetChecks() }
                self.recheckHotspot()
            }
        }
    }

    /// Main. A job said the one-time setup is done: "Done. WARP is set up.", and Splitwire turns
    /// WARP on again by itself back on the usual Wi-Fi.
    func setupDoneShown() {
        let m = model
        m.warpNotice = .setupDone
        m.hotspotTrip = false // "Done" says when to go back; "WARP is on" after a trip mustn't follow
        m.sentToHotspot = false
        setNeedsHotspot(false, why: "the one-time setup is done")
        armResume("the one-time setup is done", keepsKey: true)
    }

    /// Main. A job ended (after `setupDoneShown`, if it said "Done").
    func warpJobEnded(_ failure: Warp.Failure?, resume: Bool, doneShown: Bool) {
        let m = model
        if resume {
            resumeEnded(failure)
        } else {
            if let failure, m.warpResume.armed {
                // Splitwire left WARP off after "Done": turning it on again is ours to do.
                m.warpResume.offByUs = true
                Log.write("WARP auto-resume: a job ended with \(failure); WARP may be off because of Splitwire")
            }
            finishWarp(failure, doneShown: doneShown)
        }
        m.warpResume.notConnectedSince = nil // the 30 s start again from now
        m.warpResume.userOffSince = nil
    }

    /// Main. Turns how a job ended into the card to show.
    func finishWarp(_ failure: Warp.Failure?, doneShown: Bool) {
        guard let failure else { return }
        if case .noEndpoint = failure { model.noAddressCount += 1 }
        // "Done. WARP is set up." wins over anything else from the same job (for example a
        // hotspot without IPv4, where WireGuard then can't connect): the user can leave.
        if doneShown { Log.write("WARP job ended with \(failure) after the setup was done; not shown"); return }
        if case .noKey(let detail) = failure {
            setNeedsHotspot(true, why: detail, detail: detail)
            return
        }
        guard let p = failure.problem else { return }
        model.warpProblem = p
        if case .notSetUp = p { model.hotspotTrip = true; model.sentToHotspot = true }
    }

    // MARK: Opening things (main)

    /// "Open WARP": Cloudflare's app, where its terms and its own messages are.
    func openWarpApp() {
        let ws = NSWorkspace.shared
        let url = FileManager.default.fileExists(atPath: Warp.appPath)
            ? URL(fileURLWithPath: Warp.appPath)
            : ws.urlForApplication(withBundleIdentifier: Warp.appBundleID)
        guard let url else { Log.write("Open WARP: Cloudflare WARP.app not found"); return }
        ws.openApplication(at: url, configuration: NSWorkspace.OpenConfiguration()) { _, error in
            if let error { Log.write("Open WARP: \(error.localizedDescription)") }
        }
    }

    /// "Help": the picture guide inside the app, in the system image viewer. Works offline.
    func openHelp() {
        if let url = Bundle.main.url(forResource: "Start here (Mac)", withExtension: "png") {
            NSWorkspace.shared.open(url)
        } else {
            Log.write("Help: Start here (Mac).png is missing from the app")
            if let res = Bundle.main.resourceURL { NSWorkspace.shared.open(res) }
        }
    }

    // MARK: Misc (main)

    func showLog() { NSWorkspace.shared.open(Log.url) }

    // MARK: Updates (main)

    /// Asks GitHub for the newest release, once a day (an hour after a try that got no answer).
    /// `force`: now, however recent the last one (the user just turned the checks on). Nothing
    /// while "Check for updates" is off.
    func checkForUpdate(force: Bool = false) {
        let now = Date()
        // A time in the future (the clock was wrong then) doesn't count as recent.
        func recent(_ at: Date?, _ within: TimeInterval) -> Bool {
            guard let at else { return false }
            let ago = now.timeIntervalSince(at)
            return ago >= 0 && ago < within
        }
        let isRecent = recent(settings.updateCheckedAt, Updates.every) || recent(settings.updateTriedAt, Updates.retry)
        guard settings.updateChecks, !updateRunning, force || !isRecent else { return }
        updateRunning = true
        settings.updateTriedAt = now
        Updates.fetchLatest { [weak self] latest in
            DispatchQueue.main.async {
                guard let self else { return }
                self.updateRunning = false
                guard let latest else { return }
                Log.write("update check: latest \(latest), this is \(Updates.installed)")
                self.settings.updateCheckedAt = now
                self.settings.latestVersion = latest
                self.publishUpdate()
            }
        }
    }

    func setUpdateChecks(_ on: Bool) {
        settings.updateChecks = on
        model.updateChecks = on
        publishUpdate()
        if on { checkForUpdate(force: true) }
    }

    /// The banner's close button: hidden until a newer release than that one.
    func dismissUpdate() {
        settings.dismissedVersion = settings.latestVersion
        publishUpdate()
    }

    /// Shows the newest release GitHub reported if it's newer than this build, its banner
    /// wasn't closed, and the checks are on.
    private func publishUpdate() {
        let v = settings.latestVersion
        let show = settings.updateChecks && v != nil && v != settings.dismissedVersion
            && Updates.isNewer(v!, than: Updates.installed)
        let update = show ? AppUpdate(version: v!) : nil
        if model.update != update { model.update = update }
    }
    func quit() { NSApp.terminate(nil) }
}

struct WarpGetError: Error {
    let text: String
    /// Something other than Cloudflare's signed installer came back (a sign-in or block page).
    let notCloudflare: Bool
    /// Fits after a colon: "Couldn't download WARP: the request timed out".
    init(_ text: String, notCloudflare: Bool = false) {
        var t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        while t.hasSuffix(".") { t.removeLast() }
        self.text = t.prefix(1).lowercased() + t.dropFirst()
        self.notCloudflare = notCloudflare
    }
}
