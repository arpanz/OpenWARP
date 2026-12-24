import SwiftUI

// MARK: - Look

/// Monochrome: black, greys and white. The only colours are the status lights, so green
/// always means on / open. Primary buttons are inverted ink pills.
enum Palette {
    static func dyn(_ light: UInt32, _ dark: UInt32) -> Color {
        Color(nsColor: NSColor(name: nil) { a in
            let v = a.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? dark : light
            return NSColor(srgbRed: CGFloat((v >> 16) & 0xFF) / 255, green: CGFloat((v >> 8) & 0xFF) / 255,
                           blue: CGFloat(v & 0xFF) / 255, alpha: 1)
        })
    }
    static let bg = dyn(0xF2F2F3, 0x050505)
    static let card = dyn(0xFFFFFF, 0x111111)
    static let raised = dyn(0xF0F0F2, 0x1C1C1C)
    static let raised2 = dyn(0xE6E6E9, 0x2A2A2A)
    static let hairline = dyn(0xE2E2E5, 0x222222)
    static let ink = dyn(0x0A0A0B, 0xFAFAFA)
    static let sub = dyn(0x6B6B73, 0x9A9A9A)
    static let offTrack = dyn(0xB4B4BB, 0x4A4A4A)
    static let good = dyn(0x16A34A, 0x22C55E)
    static let bad = dyn(0xDC2626, 0xF87171)
    static let warn = dyn(0xD97706, 0xFBBF24)
}

/// Springs: bouncy for what the pointer moves, smooth for layout.
extension Animation {
    static let bouncy = Animation.spring(response: 0.38, dampingFraction: 0.62)
    static let smooth = Animation.spring(response: 0.42, dampingFraction: 0.9)
}

extension Verdict {
    /// Only two words on screen: a site is open or it isn't. The reason is in the tooltip.
    var color: Color { self == .pass ? Palette.good : Palette.bad }
    var label: String { self == .pass ? "Open" : "Blocked" }
}

extension SiteResult {
    /// A short plain reason for the row's tooltip ("Blocked: no answer").
    var reason: String {
        switch detail {
        case "connection reset after the TLS hello", "empty reply": return "connection cut"
        case "no answer (timed out)": return "no answer"
        case "DNS lookup failed": return "name not found"
        case "could not connect", "proxy could not connect (IP block or no network)": return "couldn't connect"
        case "server reached (certificate problem)": return "reached, with a certificate problem"
        default: return verdict == .pass ? "" : "no answer"
        }
    }
    var tooltip: String { reason.isEmpty ? "\(host): \(verdict.label)" : "\(host): \(verdict.label) (\(reason))" }
}

extension AppModel {
    /// Menu bar mark: WARP first, then the bypass. Filled when something is on and working,
    /// outline when off or busy, a dot when sites are blocked or the bypass failed.
    var menuMark: Brand.Style {
        if warpOn { return .filled }
        if warpActivity != nil && warpWanted || warpStatus == "Connecting" { return .outline }
        switch phase {
        case .off, .starting, .stopping: return .outline
        case .failed: return .alert
        case .on: return results.isEmpty || passCount == results.count ? .filled : .alert
        }
    }

    var bypassSymbol: String {
        switch phase {
        case .off: return "shield.slash"
        case .starting, .stopping: return "shield"
        case .failed: return "xmark.shield"
        case .on:
            if results.isEmpty { return "shield" }
            if passCount == results.count { return "checkmark.shield.fill" }
            if passCount == 0 { return "xmark.shield" }
            return "exclamationmark.shield"
        }
    }

    /// Nothing is on: the menu bar icon is dimmed.
    var allOff: Bool { phase == .off && !warpOn && !warpWanted }

    // WARP (the hero): the card's colour.

    var warpTint: Color {
        let c = warpCard
        switch c.orb ?? c.tone {
        case .on: return Palette.good
        case .good: return Palette.good
        case .partly, .problem: return Palette.warn
        case .busy: return Palette.ink
        case .plain: return warpWanted ? Palette.ink : Palette.sub
        }
    }

    // Bypass (secondary)

    var bypassTint: Color {
        switch phase {
        case .off, .stopping: return Palette.sub
        case .starting: return Palette.ink
        case .failed: return Palette.bad
        case .on:
            if results.isEmpty { return Palette.ink }
            if passCount == results.count { return Palette.good }
            if passCount == 0 { return Palette.bad }
            return Palette.warn
        }
    }

    var bypassStatus: String {
        switch phase {
        case .off: return "Off · for websites blocked by name"
        case .starting: return "Turning on…"
        case .stopping: return "Turning off…"
        case .failed: return "Stopped"
        case .on:
            if !results.isEmpty && passCount < results.count { return "On · \(passCount) of \(results.count) test sites open" }
            return onlyRouted ? "On for your chosen sites" : "On for all websites"
        }
    }
}

// MARK: - Building blocks

struct Card<Content: View>: View {
    var padding: CGFloat = 14
    /// A tinted panel (green for a success notice).
    var tint: Color?
    @ViewBuilder var content: Content
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 18, style: .continuous)
        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Palette.card, in: shape)
            .overlay(shape.fill(tint?.opacity(0.07) ?? .clear).allowsHitTesting(false))
            .overlay(shape.strokeBorder(tint?.opacity(0.55) ?? Palette.hairline))
    }
}

/// Numbered steps: a circle with the number, then the text. The active step is inked and
/// carries what is happening now (and its bar) under it.
struct StepList: View {
    let steps: [String]
    var active: Int?
    var activity: String?
    var bar: WarpCard.Bar?
    var smallPicture = false

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            ForEach(Array(steps.enumerated()), id: \.offset) { i, step in
                let n = i + 1
                let isActive = active == n
                HStack(alignment: .firstTextBaseline, spacing: 9) {
                    Text("\(n)")
                        .font(.system(size: 10.5, weight: .bold))
                        .foregroundStyle(isActive ? Palette.bg : Palette.ink)
                        .frame(width: 18, height: 18)
                        .background(Circle().fill(isActive ? Palette.ink : Palette.raised2))
                        .alignmentGuide(.firstTextBaseline) { d in d[.bottom] - 5 }
                    VStack(alignment: .leading, spacing: 6) {
                        Text(step)
                            .font(.system(size: 12.5, weight: isActive ? .semibold : .regular))
                            .foregroundStyle(active == nil || isActive ? Palette.ink : Palette.sub)
                            .fixedSize(horizontal: false, vertical: true)
                        if isActive, let activity {
                            Text(activity).font(.system(size: 11.5)).foregroundStyle(Palette.sub)
                                .fixedSize(horizontal: false, vertical: true)
                            if let bar { WarpBar(bar: bar) }
                        }
                        if smallPicture && n == steps.count {
                            HotspotPicture().frame(width: 150)
                        }
                    }
                }
            }
        }
    }
}

/// The waiting bar: moving when the length is unknown, filled to i of n in a search.
struct WarpBar: View {
    let bar: WarpCard.Bar
    var body: some View {
        Group {
            switch bar {
            case .indeterminate: ProgressView().progressViewStyle(.linear)
            case .fraction(let f): ProgressView(value: min(max(f, 0), 1)).progressViewStyle(.linear)
            }
        }
        .tint(Palette.ink)
        .controlSize(.small)
    }
}

/// The one-time hotspot picture: a laptop on the phone's hotspot reaching Cloudflare.
/// Black lines in light mode, white in dark (both shipped in the app's Resources).
struct HotspotPicture: View {
    @Environment(\.colorScheme) private var scheme
    private static let light = load("hotspot-once-light")
    private static let dark = load("hotspot-once-dark")
    private static func load(_ name: String) -> NSImage? {
        Bundle.main.url(forResource: name, withExtension: "png").flatMap { NSImage(contentsOf: $0) }
    }
    var body: some View {
        if let img = scheme == .dark ? Self.dark : Self.light {
            Image(nsImage: img)
                .resizable()
                .interpolation(.high)
                .aspectRatio(contentMode: .fit)
                .frame(maxWidth: 300)
                .accessibilityLabel("This computer on your phone's hotspot, reaching Cloudflare through the phone")
        }
    }
}

/// "What does this mean?": a plain explanation, then a grey "Technical details" line. Local
/// text only, never a link: the networks where it's needed often block the web pages.
struct Explainer: View {
    @Binding var open: Bool
    var explain: String?
    var more: String?
    var detail: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button { withAnimation(.smooth) { open.toggle() } } label: {
                HStack(spacing: 5) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .bold))
                        .rotationEffect(.degrees(open ? 90 : 0))
                    Text("What does this mean?").font(.system(size: 12, weight: .medium))
                }
                .foregroundStyle(Palette.sub)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(open ? "Open" : "Closed")
            if open {
                VStack(alignment: .leading, spacing: 6) {
                    if let explain { Text(explain).font(.system(size: 12)).foregroundStyle(Palette.ink) }
                    if let more { Text(more).font(.system(size: 12)).foregroundStyle(Palette.ink) }
                    if let detail {
                        Text("Technical details: \(detail)")
                            .font(.system(size: 10.5)).foregroundStyle(Palette.sub)
                            .textSelection(.enabled)
                    }
                }
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .transition(.opacity.combined(with: .move(edge: .top)))
            }
        }
    }
}

/// Pill button: inverted ink (primary) or quiet grey; squashes a little while pressed.
struct Pill: ButtonStyle {
    var primary = true
    func makeBody(configuration: Configuration) -> some View {
        PillBody(configuration: configuration, primary: primary)
    }
    private struct PillBody: View {
        let configuration: Configuration
        let primary: Bool
        @Environment(\.isEnabled) private var enabled
        @State private var hover = false
        var body: some View {
            configuration.label
                .font(.system(size: 12, weight: .semibold))
                .padding(.horizontal, 13).padding(.vertical, 6)
                .foregroundStyle(primary ? Palette.bg : Palette.ink)
                .background(Capsule().fill(primary ? Palette.ink : (hover ? Palette.raised2 : Palette.raised)))
                .scaleEffect(configuration.isPressed ? 0.94 : 1)
                .opacity(enabled ? 1 : 0.4)
                .animation(.bouncy, value: configuration.isPressed)
                .animation(.smooth, value: hover)
                .onHover { hover = $0 }
        }
    }
}

/// The switch: green track when on, a white thumb that slides on a spring and stretches
/// while held.
struct SpringSwitch: ToggleStyle {
    var large = false
    func makeBody(configuration: Configuration) -> some View {
        Button { configuration.isOn.toggle() } label: { EmptyView() }
            .buttonStyle(Knob(isOn: configuration.isOn, large: large))
    }
    private struct Knob: ButtonStyle {
        let isOn: Bool
        let large: Bool
        func makeBody(configuration: Configuration) -> some View {
            KnobBody(isOn: isOn, pressed: configuration.isPressed, large: large)
        }
    }
    private struct KnobBody: View {
        let isOn: Bool
        let pressed: Bool
        let large: Bool
        @Environment(\.isEnabled) private var enabled
        var body: some View {
            let h: CGFloat = large ? 30 : 22
            let w: CGFloat = large ? 52 : 38
            let pad: CGFloat = large ? 3 : 2.5
            let t = h - pad * 2
            ZStack(alignment: isOn ? .trailing : .leading) {
                Capsule().fill(isOn ? Palette.good : Palette.offTrack)
                Capsule().fill(.white)
                    .frame(width: t + (pressed && enabled ? (large ? 7 : 5) : 0), height: t)
                    .shadow(color: .black.opacity(0.18), radius: 1.5, y: 1)
                    .padding(pad)
            }
            .frame(width: w, height: h)
            .opacity(enabled ? 1 : 0.5)
            .contentShape(Capsule())
            .animation(.bouncy, value: isOn)
            .animation(.bouncy, value: pressed)
        }
    }
}

/// Status orb: a tinted disc with a symbol; a ring breathes out of it while `live`, an arc
/// circles it while `busy`.
struct Orb: View {
    let symbol: String
    let tint: Color
    let live: Bool
    let busy: Bool
    var size: CGFloat = 52

    var body: some View {
        ZStack {
            if live {
                Circle().fill(tint.opacity(0.35))
                    .phaseAnimator([false, true]) { v, p in v.scaleEffect(p ? 1.45 : 1).opacity(p ? 0 : 0.8) }
                        animation: { p in p ? .easeOut(duration: 1.8) : .linear(duration: 0.01) }
            }
            if busy {
                Circle().trim(from: 0, to: 0.25)
                    .stroke(tint, style: StrokeStyle(lineWidth: 2.5, lineCap: .round))
                    .frame(width: size + 10, height: size + 10)
                    .phaseAnimator([0.0, 360.0]) { v, a in v.rotationEffect(.degrees(a)) }
                        animation: { a in a == 360 ? .linear(duration: 1.0) : .linear(duration: 0) }
            }
            Circle().fill(tint.opacity(0.16))
            Image(systemName: symbol)
                .font(.system(size: size * 0.42, weight: .semibold))
                .foregroundStyle(tint)
                .contentTransition(.symbolEffect(.replace))
        }
        .frame(width: size, height: size)
        .animation(.smooth, value: live)
    }
}

/// Small pill label, e.g. "6 / 6 open".
struct Chip: View {
    let text: String
    var color: Color = Palette.sub
    var body: some View {
        Text(text)
            .font(.system(size: 10.5, weight: .semibold))
            .foregroundStyle(color)
            .padding(.horizontal, 8).padding(.vertical, 3)
            .background(Capsule().fill(color.opacity(0.13)))
            .contentTransition(.numericText())
    }
}

struct Banner: View {
    let symbol: String
    let text: String
    let color: Color
    var action: (title: String, run: () -> Void)?
    var body: some View {
        HStack(alignment: .center, spacing: 10) {
            Image(systemName: symbol)
                .font(.system(size: 11, weight: .bold))
                .foregroundStyle(color)
                .frame(width: 24, height: 24)
                .background(Circle().fill(color.opacity(0.15)))
            Text(text).font(.callout).foregroundStyle(Palette.ink).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            if let action { Button(action.title, action: action.run).buttonStyle(Pill()) }
        }
        .padding(10)
        .background(Palette.card, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(color.opacity(0.35)))
    }
}

struct FooterButton: View {
    let title: String
    let symbol: String
    var key: KeyEquivalent?
    let action: () -> Void
    @State private var hover = false
    var body: some View {
        let b = Button(action: action) {
            Label(title, systemImage: symbol)
                .labelStyle(.titleAndIcon)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(hover ? Palette.ink : Palette.sub)
                .padding(.horizontal, 9).padding(.vertical, 5)
                .background(Capsule().fill(hover ? Palette.raised : .clear))
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .onHover { hover = $0 }
        .animation(.smooth, value: hover)
        if let key { b.keyboardShortcut(key, modifiers: .command) } else { b }
    }
}

/// "Splitwire 0.4.0 is out": how to update (the install command again, in Terminal), what's
/// new, and a close button that hides it until the next release.
struct UpdateCard: View {
    let update: AppUpdate
    let dismiss: () -> Void
    let openRelease: () -> Void
    @State private var copied = false

    var body: some View {
        Card(padding: 12) {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 10) {
                    Image(systemName: "arrow.down")
                        .font(.system(size: 11, weight: .bold))
                        .foregroundStyle(Palette.good)
                        .frame(width: 24, height: 24)
                        .background(Circle().fill(Palette.good.opacity(0.15)))
                    Text("Splitwire \(update.version) is out")
                        .font(.system(size: 13, weight: .bold)).foregroundStyle(Palette.ink)
                    Spacer(minLength: 0)
                    Button(action: dismiss) {
                        Image(systemName: "xmark").font(.system(size: 10, weight: .bold)).foregroundStyle(Palette.sub)
                            .frame(width: 22, height: 22).contentShape(Circle())
                    }
                    .buttonStyle(.plain)
                    .help("Hide until the next version")
                }
                Text("To update, run the install command again in Terminal.")
                    .font(.system(size: 12)).foregroundStyle(Palette.sub)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 8) {
                    Button(copied ? "Copied" : "Copy command") {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(Updates.installCommand, forType: .string)
                        copied = true
                        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { copied = false }
                    }
                    .buttonStyle(Pill())
                    .help(Updates.installCommand)
                    Button("What's new", action: openRelease).buttonStyle(Pill(primary: false))
                        .help("Opens the release on GitHub")
                }
            }
        }
    }
}

// MARK: - Popover

struct PopoverView: View {
    @EnvironmentObject var m: AppModel
    @AppStorage("sitesOpen") private var sitesOpenStored = false
    /// Snapshots only: show the test sites open or closed without touching the stored choice.
    var sitesOpenOverride: Bool?
    private var sitesOpen: Bool { sitesOpenOverride ?? sitesOpenStored }
    /// "What does this mean?" on the WARP card and on the bypass card.
    @State private var explainOpen: Bool
    @State private var bypassExplainOpen: Bool

    /// Scrolls when taller than the screen (a card with steps and a picture on a 13-inch Mac).
    /// Snapshots turn it off to render everything.
    private let fitsScreen: Bool
    /// Snapshots only: the screen height to fit.
    private let maxHeightOverride: CGFloat?
    @State private var contentHeight: CGFloat = 0

    init(sitesOpenOverride: Bool? = nil, explainOpen: Bool = false, fitsScreen: Bool = true, maxHeightOverride: CGFloat? = nil) {
        self.sitesOpenOverride = sitesOpenOverride
        self.fitsScreen = fitsScreen
        self.maxHeightOverride = maxHeightOverride
        _explainOpen = State(initialValue: explainOpen)
        _bypassExplainOpen = State(initialValue: explainOpen)
    }

    private var maxHeight: CGFloat {
        maxHeightOverride ?? max(400, (NSScreen.main?.visibleFrame.height ?? 800) - 40)
    }

    var body: some View {
        if fitsScreen {
            ScrollView(.vertical) {
                content.background(GeometryReader { g in
                    Color.clear.preference(key: ContentHeight.self, value: g.size.height)
                })
            }
            .scrollBounceBehavior(.basedOnSize)
            .frame(width: 360, height: min(max(contentHeight, 1), maxHeight))
            .background(Palette.bg)
            .onPreferenceChange(ContentHeight.self) { contentHeight = $0 }
        } else {
            content
        }
    }

    private struct ContentHeight: PreferenceKey {
        static var defaultValue: CGFloat = 0
        static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: 10) {
            header
            if let u = m.update {
                UpdateCard(update: u, dismiss: m.dismissUpdate, openRelease: m.openRelease)
                    .transition(.opacity.combined(with: .move(edge: .top)))
            }
            hero
            bypass
            sites
            footer
        }
        .padding(12)
        .frame(width: 360)
        .background(Palette.bg)
        .animation(.smooth, value: m.phase)
        .animation(.smooth, value: m.warpStatus)
        .animation(.smooth, value: m.warpActivity)
        .animation(.smooth, value: m.warpProblem)
        .animation(.smooth, value: m.warpNotice)
        .animation(.smooth, value: m.needsHotspot)
        .animation(.smooth, value: m.update)
        .animation(.smooth, value: m.results.map(\.host))
        .background {
            // ⌘T: WARP, ⌘B: the bypass.
            Button("") { m.toggleWarp() }.keyboardShortcut("t").disabled(!m.warpSwitchEnabled).opacity(0).allowsHitTesting(false)
            Button("") { m.toggle() }.keyboardShortcut("b").disabled(m.busy).opacity(0).allowsHitTesting(false)
        }
    }

    private var header: some View {
        HStack(spacing: 8) {
            BrandMark()
                .frame(width: 14, height: 14)
                .foregroundStyle(Palette.bg)
                .frame(width: 22, height: 22)
                .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(Palette.ink))
            Text("Splitwire").font(.system(size: 15, weight: .heavy)).kerning(-0.3).foregroundStyle(Palette.ink)
            Spacer()
        }
        .padding(.horizontal, 4).padding(.top, 2)
    }

    // WARP: the main switch, and one card for whatever is going on.
    private var hero: some View {
        let c = m.warpCard
        return Card(padding: 16, tint: c.tone == .good ? Palette.good : nil) {
            VStack(alignment: .leading, spacing: 12) {
                HStack(alignment: .center) {
                    Orb(symbol: c.symbol, tint: m.warpTint, live: (c.orb ?? c.tone) == .on,
                        busy: m.warpActivity != nil || m.warpStatus == "Connecting")
                    Spacer()
                    if m.warpInstalled {
                        Toggle("WARP", isOn: Binding(get: { m.warpWanted }, set: { m.setWarp($0) }))
                            .toggleStyle(SpringSwitch(large: true))
                            .labelsHidden()
                            .disabled(!m.warpSwitchEnabled)
                            .help(m.warpActivity != nil ? (m.warpActivity!.stoppable ? "Locked while Splitwire connects. To give up, click Stop." : "Locked until Splitwire is done.") : "Turn Cloudflare WARP on or off (⌘T)")
                    }
                }
                VStack(alignment: .leading, spacing: 4) {
                    // Word roll: the new headline pushes the old one up.
                    ZStack(alignment: .leading) {
                        Text(c.title)
                            .font(.system(size: c.title.count > 20 ? 18 : 22, weight: .heavy))
                            .kerning(c.title.count > 20 ? -0.4 : -0.6)
                            .foregroundStyle(Palette.ink)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .id(c.title)
                            .transition(.push(from: .bottom))
                    }
                    .clipped()
                    .animation(.bouncy, value: c.title)
                    if !c.body.isEmpty {
                        Text(c.body)
                            .font(.system(size: 12.5))
                            .foregroundStyle(Palette.sub)
                            .fixedSize(horizontal: false, vertical: true)
                            .contentTransition(.opacity)
                    }
                    if let extra = c.extra {
                        Text(extra)
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(Palette.ink)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.top, 2)
                    }
                }
                if let bar = c.bar, c.activeStep == nil {
                    WarpBar(bar: bar).transition(.opacity)
                }
                if c.picture == .full {
                    HotspotPicture().frame(maxWidth: .infinity)
                }
                if !c.steps.isEmpty {
                    StepList(steps: c.steps, active: c.activeStep, activity: c.activity, bar: c.bar,
                             smallPicture: c.picture == .small)
                }
                if c.primary != nil || c.secondary != nil {
                    HStack(spacing: 8) {
                        if let b = c.primary { cardButton(b, primary: true) }
                        if let b = c.secondary { cardButton(b, primary: false) }
                    }
                    .transition(.opacity.combined(with: .scale(scale: 0.95)))
                }
                if c.hasExplainer {
                    Explainer(open: $explainOpen, explain: c.explain, more: c.explainMore, detail: c.detail)
                }
            }
        }
        .onChange(of: c.situation) { _, _ in explainOpen = false }
    }

    private func cardButton(_ b: WarpCard.Button, primary: Bool) -> some View {
        Button(b.title) { m.perform(b.action) }
            .buttonStyle(Pill(primary: primary))
            .disabled(!b.enabled)
            .help(b.help ?? "")
    }

    // The bypass: secondary.
    private var bypass: some View {
        Card {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 10) {
                    Image(systemName: m.bypassSymbol)
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(m.bypassTint)
                        .frame(width: 32, height: 32)
                        .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(m.bypassTint.opacity(0.14)))
                        .contentTransition(.symbolEffect(.replace))
                    VStack(alignment: .leading, spacing: 1) {
                        Text("Bypass").font(.system(size: 13.5, weight: .bold)).foregroundStyle(Palette.ink)
                        Text(m.bypassStatus).font(.system(size: 11.5)).foregroundStyle(Palette.sub)
                            .contentTransition(.opacity)
                    }
                    Spacer(minLength: 8)
                    if m.busy { ProgressView().controlSize(.small).transition(.opacity) }
                    Toggle("Bypass", isOn: Binding(get: { m.bypassIsOn }, set: { m.setOn($0) }))
                        .toggleStyle(SpringSwitch())
                        .labelsHidden()
                        .disabled(m.busy)
                        .help("Opens websites this network blocks by name. Not for apps or games. (⌘B)")
                }
                if case .failed(let msg) = m.phase {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("The bypass stopped").font(.system(size: 13, weight: .bold)).foregroundStyle(Palette.ink)
                        Text("Your normal internet settings are back. Click Try again."
                             + (m.bypassFailures >= 2 ? " If it keeps stopping, quit Splitwire and open it again." : ""))
                            .font(.system(size: 12)).foregroundStyle(Palette.sub)
                            .fixedSize(horizontal: false, vertical: true)
                        Button("Try again") { m.retry() }.buttonStyle(Pill())
                        Explainer(open: $bypassExplainOpen, detail: msg)
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Palette.raised.opacity(0.6), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Palette.bad.opacity(0.35)))
                    .transition(.opacity.combined(with: .move(edge: .top)))
                }
                // Not while WARP is on: then the tunnel is WARP's own, Splitwire's normal setup.
                if let note = m.note, m.phase == .on, !m.warpOn {
                    Banner(symbol: "info", text: note, color: Palette.warn)
                        .transition(.opacity.combined(with: .move(edge: .top)))
                }
            }
        }
    }

    // Test sites: collapsed to a summary line until opened.
    private var sites: some View {
        Card(padding: 0) {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 8) {
                        Text("Test sites").font(.system(size: 13.5, weight: .bold)).foregroundStyle(Palette.ink)
                        Chip(text: summary.text, color: summary.color)
                        Spacer()
                        if sitesOpen && m.checkable {
                            if m.checking {
                                ProgressView().controlSize(.mini).transition(.opacity)
                            } else {
                                Button { m.checkNow() } label: {
                                    Image(systemName: "arrow.clockwise").font(.system(size: 11, weight: .bold))
                                }
                                .buttonStyle(.borderless)
                                .keyboardShortcut("r")
                                .help("Check now (⌘R)")
                                .transition(.scale.combined(with: .opacity))
                            }
                        }
                        Image(systemName: "chevron.right")
                            .font(.system(size: 11, weight: .bold))
                            .foregroundStyle(Palette.sub)
                            .rotationEffect(.degrees(sitesOpen ? 90 : 0))
                            .animation(.bouncy, value: sitesOpen)
                }
                .padding(.horizontal, 14).padding(.vertical, 12)
                .contentShape(Rectangle())
                .onTapGesture { withAnimation(.smooth) { sitesOpenStored.toggle() } }
                .accessibilityAddTraits(.isButton)
                .accessibilityLabel("Test sites, \(summary.text)")

                if sitesOpen {
                    VStack(alignment: .leading, spacing: 0) {
                        Rectangle().fill(Palette.hairline).frame(height: 1).padding(.bottom, 6)
                        ScrollView {
                            VStack(spacing: 1) {
                                if m.results.isEmpty {
                                    ForEach(m.sites, id: \.self) { host in SiteRow(host: host, result: nil, pending: m.checkable || m.phase == .starting) }
                                } else {
                                    ForEach(m.results, id: \.host) { r in SiteRow(host: r.host, result: r, pending: false) }
                                }
                            }
                        }
                        .scrollBounceBehavior(.basedOnSize)
                        .frame(height: min(CGFloat(max(m.results.isEmpty ? m.sites.count : m.results.count, 1)) * 28, 28 * 10))
                        HStack {
                            if let t = m.lastCheck {
                                TimelineView(.periodic(from: .now, by: 15)) { ctx in
                                    Text("Checked through \(m.lastCheckPath == .warp ? "WARP" : "the bypass") · \(ago(t, now: ctx.date))")
                                        .font(.caption).foregroundStyle(Palette.sub)
                                }
                            } else if !m.checkable {
                                Text(m.warpPartly ? "WARP is only partly on, so test sites aren't checked through it."
                                                  : "Turn WARP or the bypass on to check these.")
                                    .font(.caption).foregroundStyle(Palette.sub)
                            }
                        }
                        .padding(.top, 6)
                    }
                    .padding(.horizontal, 10).padding(.bottom, 12)
                    .transition(.opacity.combined(with: .move(edge: .top)))
                }
            }
            .clipped()
        }
    }

    private var summary: (text: String, color: Color) {
        if !m.checkable { return ("Off", Palette.sub) }
        if m.results.isEmpty { return ("Checking", Palette.sub) }
        let p = m.passCount, n = m.results.count
        return ("\(p) of \(n) open", p == n ? Palette.good : (p == 0 ? Palette.bad : Palette.warn))
    }

    private var footer: some View {
        HStack(spacing: 2) {
            FooterButton(title: "Help", symbol: "questionmark.circle") { m.openHelp() }
            FooterButton(title: "Settings…", symbol: "gearshape", key: ",") { m.openSettings() }
            FooterButton(title: "Log", symbol: "doc.text") { m.showLog() }
            Spacer()
            FooterButton(title: "Quit", symbol: "power", key: "q") { m.quit() }
        }
    }

    private func ago(_ t: Date, now: Date) -> String {
        let s = Int(now.timeIntervalSince(t))
        if s < 20 { return "just now" }
        if s < 60 { return "\(s / 10 * 10) s ago" }
        if s < 3600 { return "\(s / 60) min ago" }
        return "\(s / 3600) h ago"
    }
}

struct SiteRow: View {
    let host: String
    let result: SiteResult?
    let pending: Bool
    @State private var hover = false

    var body: some View {
        HStack(spacing: 10) {
            Group {
                if let result {
                    Circle().fill(result.verdict.color).frame(width: 8, height: 8)
                } else if pending {
                    ProgressView().controlSize(.mini).frame(width: 14, height: 14)
                } else {
                    Circle().fill(Palette.offTrack.opacity(0.6)).frame(width: 8, height: 8)
                }
            }
            .frame(width: 14)
            Text(host)
                .font(.system(size: 12.5, weight: .medium))
                .foregroundStyle(result == nil ? Palette.sub : Palette.ink)
                .lineLimit(1).truncationMode(.middle)
            Spacer(minLength: 6)
            if let result {
                Text(result.verdict.label)
                    .font(.system(size: 11, weight: .semibold)).foregroundStyle(result.verdict.color)
                    .lineLimit(1)
            }
        }
        .padding(.horizontal, 6).frame(height: 27)
        .background(hover ? Palette.raised : .clear, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
        .onHover { hover = $0 }
        .help(result?.tooltip ?? host)
    }
}

// MARK: - Settings window

/// The Settings window's panes; shown as toolbar tabs by an NSTabViewController.
enum SettingsPane: Int, CaseIterable {
    case general, sites, routed
    var title: String { ["General", "Test Sites", "Sites for the bypass"][rawValue] }
    var symbol: String { ["gearshape", "checklist", "list.bullet.indent"][rawValue] }
    var size: NSSize { NSSize(width: 540, height: self == .general ? 500 : 430) }

    @ViewBuilder func view(_ m: AppModel) -> some View {
        Group {
            switch self {
            case .general: GeneralPane()
            case .sites:
                ListPane(info: "Checked every 90 seconds through the bypass when it is on, otherwise through WARP. Never checked directly on this network. Use sites that are blocked on this network. One per line.",
                         defaults: Defaults.sites, key: \.sites, save: { m.saveSites($0) })
            case .routed:
                ListPane(info: "Used when “Bypass for” is set to “Only your chosen sites”. One per line. gog.com also covers www.gog.com.",
                         defaults: Defaults.routed, key: \.routed, save: { m.saveRouted($0) })
            }
        }
        .frame(width: size.width, height: size.height)
        .environmentObject(m)
    }
}

struct GeneralPane: View {
    @EnvironmentObject var m: AppModel
    @State private var flags = ""
    @State private var loaded = false

    var body: some View {
        Form {
            Section {
                Toggle("Open at Login", isOn: Binding(get: { m.loginEnabled }, set: { m.setLogin($0) }))
                switch m.loginNote {
                case .waitingApproval?:
                    HStack {
                        Text("Waiting for approval in System Settings > General > Login Items.")
                            .font(.caption).foregroundStyle(.orange)
                        Spacer()
                        Button("Open System Settings") { m.openLoginItems() }.controlSize(.small)
                    }
                case .failed?:
                    Text("Couldn't change this. Try again, or turn it on in System Settings > General > Login Items.")
                        .font(.caption).foregroundStyle(.orange)
                case nil:
                    Text("Splitwire opens when you log in. If the bypass was on when you quit, it turns back on. WARP keeps its own on/off state.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                Toggle("Check for updates", isOn: Binding(get: { m.updateChecks }, set: { m.setUpdateChecks($0) }))
                Text("This is version \(Updates.installed). Once a day, asks GitHub for the newest release. Nothing about you is sent, but GitHub sees your IP address.")
                    .font(.caption).foregroundStyle(.secondary)
            }

            Section {
                Picker("Bypass for:", selection: Binding(get: { m.onlyRouted }, set: { m.setOnlyRouted($0) })) {
                    Text("All websites").tag(false)
                    Text("Only your chosen sites (\(m.routed.count))").tag(true)
                }
                .pickerStyle(.radioGroup)
                Text(m.onlyRouted ? "Other sites don't use the bypass. Edit the list under Sites for the bypass."
                                  : "Sites you didn't list work too. Local addresses never use the bypass.")
                    .font(.caption).foregroundStyle(.secondary)
            }

            Section("Advanced") {
                VStack(alignment: .leading, spacing: 8) {
                    Text("ByeDPI flags").font(.headline)
                    PlainTextEditor(text: $flags)
                        .frame(height: 58)
                        .modifier(EditorBox())
                    HStack(spacing: 8) {
                        if m.validatingFlags {
                            ProgressView().controlSize(.small)
                            Text("Testing the flags…").font(.caption).foregroundStyle(.secondary)
                        } else if let err = m.flagsError {
                            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.red)
                            Text(err).font(.caption).foregroundStyle(.red).lineLimit(3)
                                .fixedSize(horizontal: false, vertical: true)
                        } else {
                            Text("Added after “-i 127.0.0.1 -p <port>”. New flags are test-run before use.")
                                .font(.caption).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button("Reset to defaults") { flags = Defaults.flags }
                            .disabled(flags == Defaults.flags || m.validatingFlags)
                        Button("Save") { m.saveFlags(flags) }
                            .keyboardShortcut("s")
                            .disabled(!dirty || m.validatingFlags)
                    }
                }
                if let ep = m.warpEndpoint {
                    LabeledContent("Saved WARP address", value: ep)
                        .help("Saved by Splitwire inside the Cloudflare WARP app. It only affects WARP.")
                }
            }
        }
        .formStyle(.grouped)
        .onAppear { if !loaded { flags = m.flags; loaded = true } }
        .onChange(of: m.flags) { _, new in flags = new }
        .onChange(of: flags) { old, _ in if loaded && !old.isEmpty { m.flagsError = nil } }
    }

    private var dirty: Bool { normalizeFlags(flags) != m.flags }
}

struct ListPane: View {
    @EnvironmentObject var m: AppModel
    let info: String
    let defaults: [String]
    /// Read live from the model: the Settings window is reused, so a captured copy would go stale.
    let key: KeyPath<AppModel, [String]>
    let save: (String) -> Void
    private var value: [String] { m[keyPath: key] }
    @State private var text = ""
    @State private var loaded = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(info).font(.callout).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            PlainTextEditor(text: $text)
                .modifier(EditorBox())
            HStack {
                Text("\(count) \(count == 1 ? "entry" : "entries")").font(.caption).foregroundStyle(.secondary)
                Spacer()
                Button("Reset to defaults") { text = defaults.joined(separator: "\n") }
                    .disabled(lines == defaults)
                Button("Undo changes") { text = value.joined(separator: "\n") }
                    .disabled(!dirty)
                Button("Save") { save(text) }
                    .keyboardShortcut("s")
                    .disabled(!dirty)
            }
        }
        .padding(20)
        .onAppear { if !loaded { text = value.joined(separator: "\n"); loaded = true } }
        .onChange(of: value) { _, new in text = new.joined(separator: "\n") }
    }

    private var lines: [String] {
        text.split(whereSeparator: { $0 == "\n" || $0 == "," || $0 == " " }).compactMap { normalizeHost(String($0)) }
    }
    private var count: Int { lines.count }
    private var dirty: Bool { lines != value }
}

// MARK: - Plain text editor

/// NSTextView with every automatic substitution off: smart dashes would turn "--tlsrec"
/// into "—tlsrec", and smart quotes or autocorrect would mangle flags and host names.
struct PlainTextEditor: NSViewRepresentable {
    @Binding var text: String

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        scroll.borderType = .noBorder
        scroll.drawsBackground = false
        scroll.autohidesScrollers = true
        let tv = scroll.documentView as! NSTextView
        tv.font = .monospacedSystemFont(ofSize: 12, weight: .regular)
        tv.isRichText = false
        tv.allowsUndo = true
        tv.drawsBackground = false
        tv.isAutomaticQuoteSubstitutionEnabled = false
        tv.isAutomaticDashSubstitutionEnabled = false
        tv.isAutomaticTextReplacementEnabled = false
        tv.isAutomaticSpellingCorrectionEnabled = false
        tv.isAutomaticLinkDetectionEnabled = false
        tv.isAutomaticDataDetectionEnabled = false
        tv.isContinuousSpellCheckingEnabled = false
        tv.isGrammarCheckingEnabled = false
        tv.smartInsertDeleteEnabled = false
        tv.textContainerInset = NSSize(width: 4, height: 6)
        tv.string = text
        tv.delegate = context.coordinator
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        context.coordinator.parent = self
        guard let tv = scroll.documentView as? NSTextView, tv.string != text else { return }
        tv.string = text
    }

    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: PlainTextEditor
        init(_ p: PlainTextEditor) { parent = p }
        func textDidChange(_ n: Notification) {
            guard let tv = n.object as? NSTextView else { return }
            parent.text = tv.string
        }
    }
}

struct EditorBox: ViewModifier {
    func body(content: Content) -> some View {
        content
            .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 6))
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Color.secondary.opacity(0.3)))
    }
}
