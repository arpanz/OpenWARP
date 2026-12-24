import AppKit
import Combine
import SwiftUI

// MARK: - App

final class AppDelegate: NSObject, NSApplicationDelegate, NSPopoverDelegate {
    let model = AppModel()
    var controller: Controller!
    var statusItem: NSStatusItem!
    let popover = NSPopover()
    var settingsWindow: NSWindow?
    var signalSources: [DispatchSourceSignal] = []
    var clickMonitor: Any?
    var bag: Set<AnyCancellable> = []
    var iconKey = ""
    /// When the popover last closed: a click on the shield that closed it (the transient
    /// popover closes on mouse-down) must not reopen it on mouse-up.
    var lastClose = Date.distantPast

    func applicationDidFinishLaunching(_ n: Notification) {
        let others = NSRunningApplication.runningApplications(withBundleIdentifier: Bundle.main.bundleIdentifier ?? "")
            .filter { $0 != NSRunningApplication.current }
        if !others.isEmpty { NSApp.terminate(nil); return }

        Log.open()
        Log.write("---- Splitwire started")
        installMainMenu()

        controller = Controller(model: model)
        controller.openSettings = { [weak self] in self?.showSettings() }

        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        if let button = statusItem.button {
            button.target = self
            button.action = #selector(statusClicked)
            button.sendAction(on: [.leftMouseUp, .rightMouseUp])
        }
        model.objectWillChange
            .receive(on: DispatchQueue.main)
            .sink { [weak self] in self?.refreshIcon() }
            .store(in: &bag)
        refreshIcon()

        let host = NSHostingController(rootView: PopoverView().environmentObject(model))
        host.sizingOptions = [.preferredContentSize]
        popover.contentViewController = host
        popover.behavior = .transient
        popover.animates = false
        popover.delegate = self

        for sig in [SIGTERM, SIGHUP, SIGINT] {
            signal(sig, SIG_IGN)
            let src = DispatchSource.makeSignalSource(signal: sig, queue: .main)
            src.setEventHandler { NSApp.terminate(nil) }
            src.resume()
            signalSources.append(src)
        }

        controller.launch()
        if CommandLine.arguments.contains("--toggle-test") { runToggleTest() }
        // Development aid: turns WARP on the way the switch does, to check the route step live.
        if CommandLine.arguments.contains("--warp-on-test") {
            DispatchQueue.main.asyncAfter(deadline: .now() + 3) { Log.write("warp-on-test: setWarp(true)"); self.model.setWarp(true) }
        }
    }

    /// Development aid: drives the same path as the switch (off, on, then five quick flips)
    /// and logs each step, so the reconcile logic can be checked without clicking.
    func runToggleTest() {
        let steps: [(Double, Bool)] = [(4, false), (8, true), (14, false), (14.1, true), (14.2, false), (14.3, true), (14.4, false)]
        for (t, on) in steps {
            DispatchQueue.main.asyncAfter(deadline: .now() + t) {
                Log.write("toggle-test: setWanted(\(on))")
                self.model.setOn(on)
            }
        }
        // Then flags on the running bypass (with a stray newline), and back to the default.
        DispatchQueue.main.asyncAfter(deadline: .now() + 18) { Log.write("toggle-test: on"); self.model.setOn(true) }
        DispatchQueue.main.asyncAfter(deadline: .now() + 23) { Log.write("toggle-test: flags"); self.model.saveFlags("--tlsrec 1+s\n  -d 1+s") }
        DispatchQueue.main.asyncAfter(deadline: .now() + 30) { Log.write("toggle-test: default flags"); self.model.saveFlags("") }
        DispatchQueue.main.asyncAfter(deadline: .now() + 38) {
            Log.write("toggle-test: done; phase \(self.model.phase), pending \(self.model.pending), results \(self.model.results.count), flags \(self.model.flags)")
        }
    }

    func applicationWillTerminate(_ n: Notification) {
        guard let controller else { return }   // the duplicate-instance early exit
        controller.terminate()
        Log.write("---- Splitwire quit")
    }

    // MARK: Status item

    /// Reads the model on the next run-loop pass (objectWillChange fires before the change).
    func refreshIcon() {
        guard let button = statusItem?.button else { return }
        let key = "\(model.menuMark)|\(model.tooltip)|\(model.allOff)"
        guard key != iconKey else { return }
        iconKey = key
        let img = Brand.image(model.menuMark)
        img.accessibilityDescription = model.tooltip
        button.image = img
        button.toolTip = model.tooltip
        button.appearsDisabled = model.allOff
    }

    @objc func statusClicked() {
        let right = NSApp.currentEvent.map { $0.type == .rightMouseUp || $0.modifierFlags.contains(.control) } ?? false
        if right {
            popover.performClose(nil)
            showQuickMenu()
        } else if popover.isShown {
            popover.performClose(nil)
        } else if Date().timeIntervalSince(lastClose) > 0.3 {
            showPopover()
        }
    }

    func showPopover() {
        guard let button = statusItem.button else { return }
        NSApp.activate(ignoringOtherApps: true)
        popover.show(relativeTo: button.bounds, of: button, preferredEdge: .minY)
        popover.contentViewController?.view.window?.makeKey()
    }

    /// Right-click: the few things you might want without opening the panel.
    func showQuickMenu() {
        let menu = NSMenu()
        menu.autoenablesItems = false
        // While Splitwire tries addresses the item is "Stop connecting"; during any other work on
        // WARP it is locked.
        let item = model.warpMenuItem
        let w = NSMenuItem(title: item.title, action: #selector(quickWarp), keyEquivalent: "")
        w.target = self
        w.isEnabled = item.enabled
        menu.addItem(w)
        let t = NSMenuItem(title: model.bypassIsOn ? "Turn the bypass off" : "Turn the bypass on", action: #selector(quickToggle), keyEquivalent: "")
        t.target = self
        t.isEnabled = !model.busy
        menu.addItem(t)
        let c = NSMenuItem(title: "Check test sites now", action: #selector(quickCheck), keyEquivalent: "")
        c.target = self
        c.isEnabled = model.checkable && !model.checking
        menu.addItem(c)
        menu.addItem(.separator())
        let h = NSMenuItem(title: "Help", action: #selector(quickHelp), keyEquivalent: "")
        h.target = self
        menu.addItem(h)
        let s = NSMenuItem(title: "Settings…", action: #selector(showSettings), keyEquivalent: "")
        s.target = self
        menu.addItem(s)
        let q = NSMenuItem(title: "Quit Splitwire", action: #selector(quitApp), keyEquivalent: "")
        q.target = self
        menu.addItem(q)
        statusItem.menu = menu
        statusItem.button?.performClick(nil)
        statusItem.menu = nil
    }

    @objc func quickToggle() { model.toggle() }
    @objc func quickWarp() {
        if model.warpInstalled { model.toggleWarp(); return }
        // "Get Cloudflare WARP…": start it, and show the panel so its progress is visible.
        model.getWarp()
        showPopover()
    }
    @objc func quickHelp() { model.openHelp() }
    @objc func quickCheck() { model.checkNow() }
    @objc func quitApp() { NSApp.terminate(nil) }

    // MARK: Popover

    func popoverDidShow(_ n: Notification) {
        controller.popoverVisible(true)
        // A transient popover in an accessory app doesn't always close on clicks in other
        // apps; this makes sure it does.
        clickMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] _ in
            self?.popover.performClose(nil)
        }
    }

    func popoverDidClose(_ n: Notification) {
        lastClose = Date()
        controller.popoverVisible(false)
        if let m = clickMonitor { NSEvent.removeMonitor(m); clickMonitor = nil }
    }

    // MARK: Settings window

    @objc func showSettings() {
        popover.performClose(nil)
        controller.refreshLogin()
        if settingsWindow == nil {
            let tabs = NSTabViewController()
            tabs.tabStyle = .toolbar
            for pane in SettingsPane.allCases {
                let vc = NSHostingController(rootView: pane.view(model))
                vc.preferredContentSize = pane.size
                vc.title = pane.title
                let item = NSTabViewItem(viewController: vc)
                item.label = pane.title
                item.image = NSImage(systemSymbolName: pane.symbol, accessibilityDescription: pane.title)
                tabs.addTabViewItem(item)
            }
            let w = NSWindow(contentViewController: tabs)
            w.styleMask = [.titled, .closable, .miniaturizable]
            w.toolbarStyle = .preference
            w.isReleasedWhenClosed = false
            w.setContentSize(SettingsPane.general.size)
            w.center()
            settingsWindow = w
        }
        NSApp.activate(ignoringOtherApps: true)
        settingsWindow?.makeKeyAndOrderFront(nil)
    }

    /// An accessory app shows no menu bar, but key equivalents still go through the main
    /// menu: without an Edit menu, ⌘C/⌘V/⌘A don't work in text fields.
    func installMainMenu() {
        let main = NSMenu()
        func sub(_ title: String, _ items: [(String, Selector?, String)]) {
            let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
            let m = NSMenu(title: title)
            for (t, sel, key) in items {
                if t == "-" { m.addItem(.separator()); continue }
                let i = NSMenuItem(title: t, action: sel, keyEquivalent: key)
                if key == "Z" { i.keyEquivalentModifierMask = [.command, .shift]; i.keyEquivalent = "z" }
                m.addItem(i)
            }
            item.submenu = m
            main.addItem(item)
        }
        sub("Splitwire", [("Settings…", #selector(showSettings), ","), ("-", nil, ""),
                          ("Quit Splitwire", #selector(NSApplication.terminate(_:)), "q")])
        sub("Edit", [("Undo", Selector(("undo:")), "z"), ("Redo", Selector(("redo:")), "Z"), ("-", nil, ""),
                     ("Cut", #selector(NSText.cut(_:)), "x"), ("Copy", #selector(NSText.copy(_:)), "c"),
                     ("Paste", #selector(NSText.paste(_:)), "v"), ("Select All", #selector(NSText.selectAll(_:)), "a")])
        sub("Window", [("Close", #selector(NSWindow.performClose(_:)), "w")])
        main.items.first?.submenu?.items.first?.target = self
        NSApp.mainMenu = main
    }
}

// MARK: - Entry

let app = NSApplication.shared
if let i = CommandLine.arguments.firstIndex(of: "--snapshot"), i + 1 < CommandLine.arguments.count {
    // Development aid: renders the UI in sample states to PNGs and exits. Touches nothing.
    Snapshot.run(to: CommandLine.arguments[i + 1])
    exit(0)
}
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.accessory)
app.run()
