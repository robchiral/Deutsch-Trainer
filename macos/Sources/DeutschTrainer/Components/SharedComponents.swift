import SwiftUI
import AppKit

// MARK: - Theme & Adaptive Semantic Colors

enum Theme {
    static let contentMaxWidth: CGFloat = 1120
    static let cardCornerRadius: CGFloat = 12
    static let panelPadX: CGFloat = 22
    static let panelPadY: CGFloat = 20

    enum Control {
        static let height: CGFloat = 36
        static let compactHeight: CGFloat = 28
        static let radius: CGFloat = 8
        static let compactRadius: CGFloat = 7
        static let focusLineWidth: CGFloat = 1.5
    }

    enum Typography {
        static let pageTitle = Font.system(size: 24, weight: .bold)
        static let panelTitle = Font.system(size: 16, weight: .semibold)
        static let subheading = Font.system(size: 14, weight: .semibold)
        static let body = Font.system(size: 14)
        static let bodyMedium = Font.system(size: 14, weight: .medium)
        static let fieldLabel = Font.system(size: 13, weight: .medium)
        static let secondary = Font.system(size: 13)
        static let secondaryMedium = Font.system(size: 13, weight: .medium)
        static let caption = Font.system(size: 12)
        static let captionSemibold = Font.system(size: 12, weight: .semibold)
        static let mono = Font.system(size: 12.5, design: .monospaced)
    }

    private static func dynamicNSColor(
        light: (CGFloat, CGFloat, CGFloat, CGFloat),
        dark: (CGFloat, CGFloat, CGFloat, CGFloat)
    ) -> NSColor {
        NSColor(name: nil) { appearance in
            let isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            let c = isDark ? dark : light
            return NSColor(srgbRed: c.0, green: c.1, blue: c.2, alpha: c.3)
        }
    }

    private static func hexNSColor(
        _ lightHex: UInt32,
        dark darkHex: UInt32,
        lightAlpha: CGFloat = 1,
        darkAlpha: CGFloat = 1
    ) -> NSColor {
        func comps(_ h: UInt32, _ a: CGFloat) -> (CGFloat, CGFloat, CGFloat, CGFloat) {
            (
                CGFloat((h >> 16) & 0xFF) / 255.0,
                CGFloat((h >> 8) & 0xFF) / 255.0,
                CGFloat(h & 0xFF) / 255.0,
                a
            )
        }
        return dynamicNSColor(light: comps(lightHex, lightAlpha), dark: comps(darkHex, darkAlpha))
    }

    private static func dynamic(
        light: (CGFloat, CGFloat, CGFloat, CGFloat),
        dark: (CGFloat, CGFloat, CGFloat, CGFloat)
    ) -> Color {
        Color(nsColor: dynamicNSColor(light: light, dark: dark))
    }

    private static func hex(
        _ lightHex: UInt32,
        dark darkHex: UInt32,
        lightAlpha: CGFloat = 1,
        darkAlpha: CGFloat = 1
    ) -> Color {
        Color(nsColor: hexNSColor(lightHex, dark: darkHex, lightAlpha: lightAlpha, darkAlpha: darkAlpha))
    }

    static let nsText = hexNSColor(0x1D1D1F, dark: 0xECECEF)
    static let nsMuted = hexNSColor(0x6C6C72, dark: 0x9B9BA3)
    static let nsAccent = hexNSColor(0x2F62D6, dark: 0x7AA2FF)
    static let nsAccentSoft = hexNSColor(0xE7EDFC, dark: 0x233154)

    static let bg = hex(0xF4F4F6, dark: 0x151517)
    static let sidebar = hex(0xEBEBEF, dark: 0x1D1D20)
    static let panel = hex(0xFFFFFF, dark: 0x202023)
    static let field = hex(0xF6F6F8, dark: 0x19191C)
    static let text = hex(0x1D1D1F, dark: 0xECECEF)
    static let muted = hex(0x6C6C72, dark: 0x9B9BA3)
    static let border = hex(0xE3E3E8, dark: 0x2F2F35)
    static let borderStrong = hex(0xD4D4DA, dark: 0x3D3D44)
    static let hover = dynamic(light: (0, 0, 0, 0.045), dark: (1, 1, 1, 0.06))

    static let accent = hex(0x2F62D6, dark: 0x7AA2FF)
    static let accentStrong = hex(0x2552BD, dark: 0x93B4FF)
    static let accentSoft = hex(0xE7EDFC, dark: 0x233154)
    static let primaryText = hex(0xFFFFFF, dark: 0x0D1526)

    static let ok = hex(0x1F8A4C, dark: 0x5FCF8D)
    static let okSoft = hex(0xE2F3E8, dark: 0x1C3627)
    static let warn = hex(0xA8650A, dark: 0xF0B252)
    static let warnSoft = hex(0xFBF0DC, dark: 0x3A2E1D)
    static let bad = hex(0xC0362C, dark: 0xFF7B6E)
    static let badSoft = hex(0xFBE5E3, dark: 0x43221F)

    static let purple = hex(0x8A4FD6, dark: 0xA97AF0)
    static let pink = hex(0xD6457A, dark: 0xEC6C99)
    static let teal = hex(0x1F9E8F, dark: 0x47C5B6)

    static let cardShadow = dynamic(light: (0.08, 0.08, 0.12, 0.06), dark: (0, 0, 0, 0))
    static let toastBg = hex(0x1D1D1F, dark: 0xECECEF)
    static let toastText = hex(0xF4F4F6, dark: 0x151517)

    static func levelColor(_ level: String) -> Color {
        switch level {
        case "B1": return Color(red: 0.227, green: 0.616, blue: 0.365)
        case "B2": return Color(red: 0.184, green: 0.498, blue: 0.839)
        case "C1": return Color(red: 0.541, green: 0.310, blue: 0.839)
        case "C2": return Color(red: 0.761, green: 0.255, blue: 0.047)
        default: return muted
        }
    }
}

// MARK: - AppKit Window & Scroll Chrome Helpers

struct WindowConfigurator: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { ConfigView() }
    func updateNSView(_ nsView: NSView, context: Context) {}

    private final class ConfigView: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            window.titlebarAppearsTransparent = true
            window.titleVisibility = .hidden
            window.styleMask.insert(.fullSizeContentView)
            window.toolbar = nil
        }
    }
}

/// Disables macOS rubber-band overscroll bounce and hides scrollbars on the enclosing NSScrollView.
struct ScrollViewNoBounce: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { EnclosingScrollProbe() }
    func updateNSView(_ nsView: NSView, context: Context) {
        (nsView as? EnclosingScrollProbe)?.applyIfNeeded()
    }

    private final class EnclosingScrollProbe: NSView {
        private var applied = false

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            applied = false
            guard window != nil else { return }
            DispatchQueue.main.async { [weak self] in self?.applyIfNeeded() }
        }

        func applyIfNeeded() {
            guard !applied else { return }
            var cur: NSView? = self
            while let v = cur {
                if let sv = v as? NSScrollView {
                    sv.verticalScrollElasticity = .none
                    sv.horizontalScrollElasticity = .none
                    sv.hasVerticalScroller = false
                    sv.hasHorizontalScroller = false
                    applied = true
                    break
                }
                cur = v.superview
            }
        }
    }
}

/// Safe pointing-hand cursor modifier that always pops on disappear so the cursor stack never leaks.
/// Optionally forwards hover state through the same tracking area to avoid duplicate `.onHover` modifiers.
private struct HoverCursorModifier: ViewModifier {
    let enabled: Bool
    let onHoverChange: ((Bool) -> Void)?
    @State private var pushed = false

    func body(content: Content) -> some View {
        content
            .onHover { inside in
                onHoverChange?(inside)
                guard enabled else {
                    if pushed { NSCursor.pop(); pushed = false }
                    return
                }
                if inside && !pushed {
                    NSCursor.pointingHand.push()
                    pushed = true
                } else if !inside && pushed {
                    NSCursor.pop()
                    pushed = false
                }
            }
            .onDisappear {
                if pushed {
                    NSCursor.pop()
                    pushed = false
                }
            }
    }
}

extension View {
    func pointingHandCursor(_ enabled: Bool = true) -> some View {
        modifier(HoverCursorModifier(enabled: enabled, onHoverChange: nil))
    }

    func hoverCursor(_ enabled: Bool = true, onChange: @escaping (Bool) -> Void) -> some View {
        modifier(HoverCursorModifier(enabled: enabled, onHoverChange: onChange))
    }
}

// MARK: - Unified Button & TextField Styles

struct AppPrimaryButtonStyle: ButtonStyle {
    var compact: Bool = false

    func makeBody(configuration: Configuration) -> some View {
        PrimaryButtonBody(configuration: configuration, compact: compact)
    }

    private struct PrimaryButtonBody: View {
        @Environment(\.isEnabled) private var isEnabled
        @State private var hovered = false
        let configuration: Configuration
        let compact: Bool

        var body: some View {
            let r = compact ? Theme.Control.compactRadius : Theme.Control.radius
            configuration.label
                .font(.system(size: compact ? 13 : 14, weight: .semibold))
                .foregroundStyle(Theme.primaryText)
                .padding(.horizontal, compact ? 11 : 15)
                .frame(minHeight: compact ? Theme.Control.compactHeight : Theme.Control.height)
                .background(
                    RoundedRectangle(cornerRadius: r, style: .continuous)
                        .fill(hovered && isEnabled ? Theme.accentStrong : Theme.accent)
                )
                .opacity(isEnabled ? (configuration.isPressed ? 0.9 : 1.0) : 0.45)
                .contentShape(RoundedRectangle(cornerRadius: r, style: .continuous))
                .hoverCursor(isEnabled) { hovered = $0 }
        }
    }
}

struct AppSecondaryButtonStyle: ButtonStyle {
    var compact: Bool = false
    var danger: Bool = false

    func makeBody(configuration: Configuration) -> some View {
        SecondaryButtonBody(configuration: configuration, compact: compact, danger: danger)
    }

    private struct SecondaryButtonBody: View {
        @Environment(\.isEnabled) private var isEnabled
        @State private var hovered = false
        let configuration: Configuration
        let compact: Bool
        let danger: Bool

        var body: some View {
            let r = compact ? Theme.Control.compactRadius : Theme.Control.radius
            configuration.label
                .font(.system(size: compact ? 13 : 14, weight: .medium))
                .foregroundStyle(danger ? Theme.bad : Theme.text)
                .padding(.horizontal, compact ? 10 : 14)
                .frame(minHeight: compact ? Theme.Control.compactHeight : Theme.Control.height)
                .background(
                    RoundedRectangle(cornerRadius: r, style: .continuous)
                        .fill(danger ? (hovered && isEnabled ? Theme.badSoft : Color.clear) : Theme.panel)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: r, style: .continuous)
                        .stroke(
                            danger ? Theme.bad : (hovered && isEnabled ? Theme.accent : Theme.borderStrong),
                            lineWidth: 1
                        )
                )
                .opacity(isEnabled ? (configuration.isPressed ? 0.85 : 1.0) : 0.45)
                .contentShape(RoundedRectangle(cornerRadius: r, style: .continuous))
                .hoverCursor(isEnabled) { hovered = $0 }
        }
    }
}

struct AppGhostButtonStyle: ButtonStyle {
    var compact: Bool = false
    var tint: Color = Theme.accent

    func makeBody(configuration: Configuration) -> some View {
        GhostButtonBody(configuration: configuration, compact: compact, tint: tint)
    }

    private struct GhostButtonBody: View {
        @Environment(\.isEnabled) private var isEnabled
        @State private var hovered = false
        let configuration: Configuration
        let compact: Bool
        let tint: Color

        var body: some View {
            let r = compact ? Theme.Control.compactRadius : Theme.Control.radius
            configuration.label
                .font(.system(size: compact ? 13 : 14, weight: .medium))
                .foregroundStyle(isEnabled ? tint : Theme.muted)
                .padding(.horizontal, compact ? 9 : 12)
                .frame(minHeight: compact ? Theme.Control.compactHeight : Theme.Control.height)
                .background(
                    RoundedRectangle(cornerRadius: r, style: .continuous)
                        .fill(hovered && isEnabled ? Theme.hover : .clear)
                )
                .opacity(configuration.isPressed ? 0.8 : 1.0)
                .contentShape(RoundedRectangle(cornerRadius: r, style: .continuous))
                .hoverCursor(isEnabled) { hovered = $0 }
        }
    }
}

/// Custom flat checkbox matching the app's border, radius, and accent tokens instead of the system NSButton bezel.
struct AppCheckboxToggleStyle: ToggleStyle {
    var compact: Bool = false

    func makeBody(configuration: Configuration) -> some View {
        CheckboxBody(configuration: configuration, compact: compact)
    }

    private struct CheckboxBody: View {
        @Environment(\.isEnabled) private var isEnabled
        @State private var hovered = false
        let configuration: Configuration
        let compact: Bool

        var body: some View {
            let boxSize: CGFloat = compact ? 15.5 : 17
            let checked = configuration.isOn
            Button {
                configuration.isOn.toggle()
            } label: {
                HStack(spacing: compact ? 7 : 8) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 4.5, style: .continuous)
                            .fill(checked ? Theme.accent : Theme.field)
                        if !checked {
                            RoundedRectangle(cornerRadius: 4.5, style: .continuous)
                                .stroke(hovered && isEnabled ? Theme.accent : Theme.borderStrong, lineWidth: 1.4)
                        }
                        if checked {
                            Image(systemName: "checkmark")
                                .font(.system(size: compact ? 9.5 : 10, weight: .bold))
                                .foregroundStyle(Theme.primaryText)
                        }
                    }
                    .frame(width: boxSize, height: boxSize)

                    configuration.label
                        .font(.system(size: compact ? 13 : 14))
                        .foregroundStyle(isEnabled ? Theme.text : Theme.muted)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .opacity(isEnabled ? 1 : 0.45)
            .hoverCursor(isEnabled) { hovered = $0 }
        }
    }
}

/// Process-wide focus notification hub so having many text fields never registers 4xN observers.
@MainActor
private final class FocusNotificationHub {
    static let shared = FocusNotificationHub()

    private struct WeakEntry {
        weak var observer: FieldFocusObserver.Coordinator?
    }

    private final class WindowWatch {
        weak var window: NSWindow?
        var kvo: NSKeyValueObservation?
        init(window: NSWindow, kvo: NSKeyValueObservation) {
            self.window = window
            self.kvo = kvo
        }
        deinit { kvo?.invalidate() }
    }

    private var entries: [WeakEntry] = []
    private var windows: [ObjectIdentifier: WindowWatch] = [:]
    private var installed = false
    private var evalScheduled = false

    func register(_ observer: FieldFocusObserver.Coordinator) {
        installIfNeeded()
        entries.removeAll { $0.observer == nil || $0.observer === observer }
        entries.append(WeakEntry(observer: observer))
        if let win = observer.hostView?.window {
            observeWindow(win)
        }
        scheduleEvaluate()
    }

    func observeWindow(_ window: NSWindow?) {
        guard let window else { return }
        let key = ObjectIdentifier(window)
        if windows[key]?.window == nil {
            let kvo = window.observe(\.firstResponder, options: [.new]) { [weak self] _, _ in
                Task { @MainActor [weak self] in
                    self?.scheduleEvaluate()
                }
            }
            windows[key] = WindowWatch(window: window, kvo: kvo)
        }
        scheduleEvaluate()
    }

    func unregister(_ observer: FieldFocusObserver.Coordinator) {
        entries.removeAll { $0.observer == nil || $0.observer === observer }
        pruneWindows()
    }

    private func installIfNeeded() {
        guard !installed else { return }
        installed = true
        let nc = NotificationCenter.default
        for name in [
            NSText.didBeginEditingNotification,
            NSText.didEndEditingNotification,
            NSTextView.didChangeSelectionNotification,
            NSWindow.didResignKeyNotification,
            NSWindow.didBecomeKeyNotification
        ] {
            nc.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.scheduleEvaluate()
                }
            }
        }
    }

    private func pruneWindows() {
        let activeIDs = Set(entries.compactMap { $0.observer?.hostView?.window }.map(ObjectIdentifier.init))
        windows = windows.filter { key, watch in
            watch.window != nil && activeIDs.contains(key)
        }
    }

    private func scheduleEvaluate() {
        guard !evalScheduled else { return }
        evalScheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.evalScheduled = false
            var live: [WeakEntry] = []
            live.reserveCapacity(self.entries.count)
            for entry in self.entries {
                if let obs = entry.observer {
                    obs.evaluate()
                    live.append(entry)
                }
            }
            self.entries = live
            self.pruneWindows()
        }
    }
}

private struct FieldFocusObserver: NSViewRepresentable {
    let onChange: (Bool) -> Void

    private final class ProbeView: NSView {
        weak var coordinator: Coordinator?
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            Task { @MainActor [weak self] in
                guard let self, let coord = self.coordinator else { return }
                FocusNotificationHub.shared.observeWindow(self.window)
                coord.evaluate()
            }
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(onChange: onChange) }
    func makeNSView(context: Context) -> NSView {
        let v = ProbeView()
        v.coordinator = context.coordinator
        context.coordinator.attach(to: v)
        return v
    }
    func updateNSView(_ nsView: NSView, context: Context) {
        context.coordinator.onChange = onChange
    }

    static func dismantleNSView(_ nsView: NSView, coordinator: Coordinator) {
        coordinator.detach()
    }

    @MainActor
    final class Coordinator: NSObject {
        var onChange: (Bool) -> Void
        weak var hostView: NSView?
        private var lastFocused = false

        init(onChange: @escaping (Bool) -> Void) { self.onChange = onChange }

        func attach(to view: NSView) {
            self.hostView = view
            FocusNotificationHub.shared.register(self)
        }

        func detach() {
            hostView = nil
            FocusNotificationHub.shared.unregister(self)
        }

        func evaluate() {
            guard let host = hostView,
                  let window = host.window,
                  window.isKeyWindow,
                  let fr = window.firstResponder as? NSView,
                  (fr is NSTextView || fr is NSTextField) else {
                setFocused(false)
                return
            }
            let hostRect = host.convert(host.bounds, to: nil)
            let frRect = fr.convert(fr.bounds, to: nil)
            guard !hostRect.isEmpty, !frRect.isEmpty else {
                setFocused(false)
                return
            }
            setFocused(hostRect.intersects(frRect))
        }

        private func setFocused(_ value: Bool) {
            guard value != lastFocused else { return }
            lastFocused = value
            onChange(value)
        }
    }
}

struct AppTextFieldStyle: TextFieldStyle {
    var compact: Bool = false

    func _body(configuration: TextField<Self._Label>) -> some View {
        BodyView(configuration: configuration, compact: compact)
    }

    private struct BodyView: View {
        let configuration: TextField<AppTextFieldStyle._Label>
        let compact: Bool
        @State private var focused = false

        var body: some View {
            let r = compact ? Theme.Control.compactRadius : Theme.Control.radius
            configuration
                .textFieldStyle(.plain)
                .autocorrectionDisabled(true)
                .font(.system(size: compact ? 13 : 14))
                .foregroundStyle(Theme.text)
                .padding(.horizontal, compact ? 10 : 12)
                .frame(minHeight: compact ? Theme.Control.compactHeight : Theme.Control.height)
                .background(
                    ZStack {
                        RoundedRectangle(cornerRadius: r, style: .continuous)
                            .fill(focused ? Theme.panel : Theme.field)
                        FieldFocusObserver { focused = $0 }
                            .allowsHitTesting(false)
                    }
                )
                .overlay(
                    RoundedRectangle(cornerRadius: r, style: .continuous)
                        .stroke(focused ? Theme.accent : Theme.borderStrong, lineWidth: focused ? Theme.Control.focusLineWidth : 1)
                )
        }
    }
}

struct GapFocusRequest: Equatable {
    let id: UUID
    let index: Int
    init(_ index: Int) {
        self.id = UUID()
        self.index = index
    }
}

/// AppKit-backed single-line fill-in-the-blank field for `FlowLayout` exercises (`luecke` and form clozes).
/// Manages `window.makeFirstResponder` directly (including deferred focus on `viewDidMoveToWindow` and
/// insertion-point timer restart) so the blinking caret and focus border reliably appear on every card.
private struct NativeInlineGapField: NSViewRepresentable {
    @Binding var text: String
    var width: CGFloat
    var isDisabled: Bool
    var focusRequest: GapFocusRequest?
    var gapIndex: Int
    var insertRequest: NativeTextEditor.InsertTextRequest?
    var advanceOnSpace: Bool
    var onFocusChange: (Bool) -> Void
    var onSubmit: () -> Void
    var onTab: (() -> Void)?
    var onBacktab: (() -> Void)?
    var onBackspaceWhenEmpty: (() -> Void)?
    var onSpaceAdvance: (() -> Void)?

    static let fieldHeight: CGFloat = 30

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> GapFieldContainerView {
        let container = GapFieldContainerView()
        container.textField.delegate = context.coordinator
        context.coordinator.container = container
        container.onFocusChange = { [weak coord = context.coordinator] focused in
            coord?.parent.onFocusChange(focused)
        }
        container.textField.stringValue = text
        return container
    }

    func updateNSView(_ container: GapFieldContainerView, context: Context) {
        let coord = context.coordinator
        coord.parent = self
        let tf = container.textField

        tf.isEditable = !isDisabled
        tf.isSelectable = true
        tf.isEnabled = !isDisabled
        tf.alphaValue = isDisabled ? 0.68 : 1.0
        container.invalidateCursorRectsIfNeeded(editable: !isDisabled)

        if isDisabled {
            coord.resetGeneration &+= 1
            container.cancelPendingFocus()
            if let win = container.window, tf.currentEditor() != nil, win.firstResponder === tf.currentEditor() {
                DispatchQueue.main.async {
                    if let cur = tf.currentEditor(), win.firstResponder === cur {
                        win.makeFirstResponder(nil)
                    }
                }
            }
        }

        if tf.stringValue != text {
            let hasMarked = (tf.currentEditor() as? NSTextView)?.hasMarkedText() == true
            if !hasMarked || text.isEmpty {
                tf.stringValue = text
                container.lastCaretLocation = nil
                coord.resetGeneration &+= 1
                if !isDisabled, let editor = tf.currentEditor() as? NSTextView {
                    let len = (text as NSString).length
                    editor.selectedRange = NSRange(location: len, length: 0)
                    editor.updateInsertionPointStateAndRestartTimer(true)
                }
            }
        }

        if let req = focusRequest {
            if req.index == gapIndex {
                if req.id != coord.lastFocusID, !isDisabled {
                    coord.lastFocusID = req.id
                    coord.resetGeneration &+= 1
                    container.requestFocus()
                }
            } else {
                container.cancelPendingFocus()
            }
        } else {
            container.cancelPendingFocus()
        }

        if let req = insertRequest, req.id != coord.lastInsertID, !isDisabled {
            coord.lastInsertID = req.id
            let textToInsert = req.text
            let gen = coord.resetGeneration
            DispatchQueue.main.async {
                guard coord.resetGeneration == gen, container.window != nil, !coord.parent.isDisabled else { return }
                container.insertTextAtCaret(textToInsert) { updated in
                    if coord.parent.text != updated {
                        coord.parent.text = updated
                    }
                }
            }
        }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: GapFieldContainerView, context: Context) -> CGSize? {
        CGSize(width: width, height: Self.fieldHeight)
    }

    final class Coordinator: NSObject, NSTextFieldDelegate {
        var parent: NativeInlineGapField
        weak var container: GapFieldContainerView?
        var lastFocusID: UUID?
        var lastInsertID: UUID?
        var resetGeneration: Int = 0

        init(_ parent: NativeInlineGapField) {
            self.parent = parent
            self.lastInsertID = parent.insertRequest?.id
        }

        func controlTextDidEndEditing(_ obj: Notification) {
            if let editor = obj.userInfo?["NSFieldEditor"] as? NSTextView {
                let sel = editor.selectedRange()
                container?.lastCaretLocation = sel.location + sel.length
            }
        }

        func controlTextDidChange(_ obj: Notification) {
            guard let tf = obj.object as? NSTextField else { return }
            let val = tf.stringValue
            if parent.advanceOnSpace && val.hasSuffix(" ") {
                let trimmed = val.trimmingCharacters(in: .whitespaces)
                if !trimmed.isEmpty {
                    tf.stringValue = trimmed
                    parent.text = trimmed
                    parent.onSpaceAdvance?()
                    return
                }
            }
            if parent.text != val {
                parent.text = val
            }
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
            switch commandSelector {
            case #selector(NSResponder.insertNewline(_:)):
                guard !textView.hasMarkedText() else { return false }
                parent.onSubmit()
                return true
            case #selector(NSResponder.insertTab(_:)):
                if let onTab = parent.onTab {
                    onTab()
                    return true
                }
                return false
            case #selector(NSResponder.insertBacktab(_:)):
                if let onBacktab = parent.onBacktab {
                    onBacktab()
                    return true
                }
                return false
            case #selector(NSResponder.deleteBackward(_:)):
                if textView.string.isEmpty, let onEmpty = parent.onBackspaceWhenEmpty {
                    onEmpty()
                    return true
                }
                return false
            default:
                return false
            }
        }
    }

    final class GapTextField: NSTextField {
        var onBecomeFirstResponder: (() -> Void)?

        override func becomeFirstResponder() -> Bool {
            let ok = super.becomeFirstResponder()
            if ok {
                if let editor = currentEditor() as? NSTextView {
                    editor.isAutomaticQuoteSubstitutionEnabled = false
                    editor.isAutomaticDashSubstitutionEnabled = false
                    editor.isAutomaticSpellingCorrectionEnabled = false
                    editor.isContinuousSpellCheckingEnabled = false
                    editor.isAutomaticTextReplacementEnabled = false
                    editor.updateInsertionPointStateAndRestartTimer(true)
                }
                onBecomeFirstResponder?()
            }
            return ok
        }
    }

    final class GapFieldContainerView: NSView {
        let textField = GapTextField()
        var onFocusChange: ((Bool) -> Void)?
        var lastCaretLocation: Int?

        private var pendingFocus = false
        private var lastFocused = false
        private var lastEditable = true
        private var firstResponderObs: NSKeyValueObservation?
        private var windowTokens: [NSObjectProtocol] = []

        override var isFlipped: Bool { true }

        override init(frame frameRect: NSRect) {
            super.init(frame: frameRect)
            textField.isBordered = false
            textField.isBezeled = false
            textField.drawsBackground = false
            textField.focusRingType = .none
            textField.usesSingleLineMode = true
            textField.lineBreakMode = .byClipping
            textField.cell?.isScrollable = true
            textField.cell?.wraps = false
            textField.alignment = .left
            textField.font = NSFont.systemFont(ofSize: 16.5)
            textField.textColor = Theme.nsText
            textField.onBecomeFirstResponder = { [weak self] in
                DispatchQueue.main.async { self?.syncFocus() }
            }
            addSubview(textField)
        }

        required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

        deinit {
            firstResponderObs?.invalidate()
            for t in windowTokens { NotificationCenter.default.removeObserver(t) }
        }

        override func layout() {
            super.layout()
            let padX: CGFloat = 8
            let fieldH = max(20, ceil(textField.fittingSize.height))
            let y = floor((bounds.height - fieldH) / 2)
            textField.frame = NSRect(x: padX, y: y, width: max(10, bounds.width - padX * 2), height: fieldH)
            if let editor = textField.currentEditor() as? NSTextView, window?.firstResponder === editor {
                editor.updateInsertionPointStateAndRestartTimer(true)
            }
        }

        override func resetCursorRects() {
            if textField.isEditable {
                addCursorRect(bounds, cursor: .iBeam)
            }
        }

        func invalidateCursorRectsIfNeeded(editable: Bool) {
            guard editable != lastEditable else { return }
            lastEditable = editable
            window?.invalidateCursorRects(for: self)
        }

        override func mouseDown(with event: NSEvent) {
            guard textField.isEditable, let window else {
                super.mouseDown(with: event)
                return
            }
            let pt = convert(event.locationInWindow, from: nil)
            window.makeFirstResponder(textField)
            if let editor = textField.currentEditor() as? NSTextView {
                let pos = pt.x < textField.frame.minX ? 0 : (textField.stringValue as NSString).length
                editor.selectedRange = NSRange(location: pos, length: 0)
                editor.updateInsertionPointStateAndRestartTimer(true)
            }
            syncFocus()
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            firstResponderObs?.invalidate()
            firstResponderObs = nil
            for t in windowTokens { NotificationCenter.default.removeObserver(t) }
            windowTokens.removeAll()

            if let win = window {
                firstResponderObs = win.observe(\.firstResponder, options: [.new]) { [weak self] _, _ in
                    DispatchQueue.main.async { self?.syncFocus() }
                }
                let nc = NotificationCenter.default
                windowTokens.append(nc.addObserver(forName: NSWindow.didBecomeKeyNotification, object: win, queue: .main) { [weak self] _ in
                    guard let self else { return }
                    if self.pendingFocus {
                        self.attemptFocus(retriesLeft: 2)
                    } else {
                        self.syncFocus()
                    }
                })
                windowTokens.append(nc.addObserver(forName: NSWindow.didResignKeyNotification, object: win, queue: .main) { [weak self] _ in
                    self?.syncFocus()
                })
                if pendingFocus {
                    DispatchQueue.main.async { [weak self] in self?.attemptFocus(retriesLeft: 3) }
                }
            }
            DispatchQueue.main.async { [weak self] in self?.syncFocus() }
        }

        func requestFocus() {
            pendingFocus = true
            DispatchQueue.main.async { [weak self] in
                self?.attemptFocus(retriesLeft: 3)
            }
        }

        func cancelPendingFocus() {
            pendingFocus = false
        }

        private func attemptFocus(retriesLeft: Int) {
            guard pendingFocus, textField.isEditable else {
                pendingFocus = false
                return
            }
            guard let win = window else { return }
            if win.isKeyWindow {
                if textField.currentEditor() == nil || win.firstResponder !== textField.currentEditor() {
                    win.makeFirstResponder(textField)
                }
                if let editor = textField.currentEditor() as? NSTextView, win.firstResponder === editor {
                    let len = (textField.stringValue as NSString).length
                    editor.selectedRange = NSRange(location: len, length: 0)
                    editor.updateInsertionPointStateAndRestartTimer(true)
                    pendingFocus = false
                    syncFocus()
                    return
                }
            }
            if retriesLeft > 0 {
                let delay: TimeInterval = retriesLeft == 3 ? 0.015 : 0.04
                DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
                    self?.attemptFocus(retriesLeft: retriesLeft - 1)
                }
            }
        }

        func insertTextAtCaret(_ insertion: String, onUpdated: (String) -> Void) {
            guard textField.isEditable else { return }
            pendingFocus = false
            if let win = window {
                let wasFocused = textField.currentEditor() != nil && win.firstResponder === textField.currentEditor()
                if !wasFocused {
                    win.makeFirstResponder(textField)
                }
                if let editor = textField.currentEditor() as? NSTextView {
                    if !wasFocused {
                        let len = (textField.stringValue as NSString).length
                        let pos = min(lastCaretLocation ?? len, len)
                        editor.selectedRange = NSRange(location: pos, length: 0)
                    }
                    editor.insertText(insertion, replacementRange: editor.selectedRange())
                    editor.updateInsertionPointStateAndRestartTimer(true)
                    lastCaretLocation = editor.selectedRange().location
                    onUpdated(textField.stringValue)
                    syncFocus()
                    return
                }
            }
            textField.stringValue += insertion
            lastCaretLocation = (textField.stringValue as NSString).length
            onUpdated(textField.stringValue)
            requestFocus()
        }

        func syncFocus() {
            let nowFocused = (window?.isKeyWindow == true)
                && textField.isEditable
                && (textField.currentEditor() != nil)
                && (window?.firstResponder === textField.currentEditor())
            if nowFocused, let editor = textField.currentEditor() as? NSTextView {
                editor.updateInsertionPointStateAndRestartTimer(true)
            }
            guard nowFocused != lastFocused else { return }
            lastFocused = nowFocused
            onFocusChange?(nowFocused)
        }
    }
}

struct StyledInlineGapField: View {
    @Binding var text: String
    var width: CGFloat
    var isDisabled: Bool = false
    var focusRequest: GapFocusRequest? = nil
    var gapIndex: Int = 0
    var insertRequest: NativeTextEditor.InsertTextRequest? = nil
    var advanceOnSpace: Bool = false
    var onFocusChange: ((Bool) -> Void)? = nil
    var onSubmit: () -> Void
    var onTab: (() -> Void)? = nil
    var onBacktab: (() -> Void)? = nil
    var onBackspaceWhenEmpty: (() -> Void)? = nil
    var onSpaceAdvance: (() -> Void)? = nil

    @State private var focused = false

    var body: some View {
        NativeInlineGapField(
            text: $text,
            width: width,
            isDisabled: isDisabled,
            focusRequest: focusRequest,
            gapIndex: gapIndex,
            insertRequest: insertRequest,
            advanceOnSpace: advanceOnSpace,
            onFocusChange: { isFocused in
                focused = isFocused
                onFocusChange?(isFocused)
            },
            onSubmit: onSubmit,
            onTab: onTab,
            onBacktab: onBacktab,
            onBackspaceWhenEmpty: onBackspaceWhenEmpty,
            onSpaceAdvance: onSpaceAdvance
        )
        .frame(width: width, height: NativeInlineGapField.fieldHeight)
        .background(
            RoundedRectangle(cornerRadius: 6, style: .continuous)
                .fill(focused && !isDisabled ? Theme.panel : Theme.field)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 6, style: .continuous)
                .stroke(focused && !isDisabled ? Theme.accent : Theme.borderStrong, lineWidth: focused && !isDisabled ? Theme.Control.focusLineWidth : 1)
        )
    }
}

/// Live-updating integer field styled with AppTextFieldStyle (avoids SwiftUI format: .number commit lag on ⌘S).
struct AppIntField: View {
    @Binding var value: Int
    var min: Int = 0
    var max: Int = 9999
    var compact: Bool = false
    @State private var text: String = ""

    var body: some View {
        TextField("", text: $text)
            .textFieldStyle(AppTextFieldStyle(compact: compact))
            .monospacedDigit()
            .onAppear { text = "\(value)" }
            .onChange(of: value) { _, newVal in
                if Int(text.trimmingCharacters(in: .whitespaces)) != newVal {
                    text = "\(newVal)"
                }
            }
            .onChange(of: text) { _, newText in
                let digits = newText.filter { $0.isNumber }
                if digits != newText {
                    text = digits
                }
                if let n = Int(digits) {
                    let clamped = Swift.min(max, Swift.max(min, n))
                    if clamped != value { value = clamped }
                } else if digits.isEmpty {
                    value = min
                }
            }
    }
}

/// Unified native macOS dropdown menu styled to match AppTextFieldStyle and AppSecondaryButtonStyle.
/// Uses a pure SwiftUI trigger button paired with a genuine AppKit NSMenu so every dropdown
/// across the app has identical height, corners, border, hover, and focus states without
/// system NSPopUpButton bezel inconsistencies.
struct AppDropdown<T: Hashable>: View {
    let options: [(value: T, label: String)]
    @Binding var selection: T
    var compact: Bool = false
    var fullWidth: Bool = true
    var disabled: Bool = false

    @StateObject private var coordinator = AppDropdownCoordinator()
    @State private var isOpen = false

    private var currentLabel: String {
        options.first(where: { $0.value == selection })?.label ?? ""
    }

    var body: some View {
        Button {
            presentMenu()
        } label: {
            HStack(spacing: 8) {
                Text(currentLabel)
                    .font(.system(size: compact ? 13 : 14))
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                    .truncationMode(.tail)
                if fullWidth {
                    Spacer(minLength: 4)
                }
                Image(systemName: "chevron.down")
                    .font(.system(size: compact ? 9.5 : 10.5, weight: .semibold))
                    .foregroundStyle(isOpen ? Theme.accent : Theme.muted)
                    .rotationEffect(.degrees(isOpen ? 180 : 0))
            }
            .padding(.horizontal, compact ? 10 : 12)
            .frame(minHeight: compact ? Theme.Control.compactHeight : Theme.Control.height)
            .frame(maxWidth: fullWidth ? .infinity : nil, alignment: .leading)
        }
        .buttonStyle(AppDropdownButtonStyle(isOpen: isOpen, compact: compact))
        .background(
            AppDropdownAnchorView { view in
                coordinator.anchorView = view
            }
            .allowsHitTesting(false)
        )
        .disabled(disabled)
    }

    private func presentMenu() {
        guard !disabled, !isOpen, let anchor = coordinator.anchorView else { return }
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.font = NSFont.systemFont(ofSize: compact ? 13 : 13.5)
        menu.minimumWidth = max(anchor.bounds.width, 120)

        coordinator.onPick = { idx in
            guard options.indices.contains(idx) else { return }
            selection = options[idx].value
        }

        for (idx, opt) in options.enumerated() {
            let item = NSMenuItem(
                title: opt.label,
                action: #selector(AppDropdownCoordinator.pick(_:)),
                keyEquivalent: ""
            )
            item.target = coordinator
            item.representedObject = idx
            item.state = (opt.value == selection) ? .on : .off
            menu.addItem(item)
        }

        isOpen = true
        DispatchQueue.main.async {
            menu.popUp(positioning: nil, at: NSPoint(x: 0, y: anchor.bounds.height + 4), in: anchor)
            isOpen = false
        }
    }
}

@MainActor
private final class AppDropdownCoordinator: NSObject, ObservableObject {
    weak var anchorView: NSView?
    var onPick: ((Int) -> Void)?

    @objc func pick(_ sender: NSMenuItem) {
        if let idx = sender.representedObject as? Int {
            onPick?(idx)
        }
    }
}

private struct AppDropdownAnchorView: NSViewRepresentable {
    let onAttach: (NSView) -> Void

    final class FlippedAnchorView: NSView {
        override var isFlipped: Bool { true }
    }

    func makeNSView(context: Context) -> FlippedAnchorView {
        let view = FlippedAnchorView(frame: .zero)
        onAttach(view)
        return view
    }

    func updateNSView(_ nsView: FlippedAnchorView, context: Context) {
        onAttach(nsView)
    }
}

private struct AppDropdownButtonStyle: ButtonStyle {
    var isOpen: Bool = false
    var compact: Bool = false
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovered = false

    func makeBody(configuration: Configuration) -> some View {
        let active = (hovered || configuration.isPressed || isOpen) && isEnabled
        let r = compact ? Theme.Control.compactRadius : Theme.Control.radius
        configuration.label
            .background(
                RoundedRectangle(cornerRadius: r, style: .continuous)
                    .fill(
                        configuration.isPressed
                            ? Theme.hover
                            : (active ? Theme.panel : Theme.field)
                    )
            )
            .overlay(
                RoundedRectangle(cornerRadius: r, style: .continuous)
                    .stroke(
                        active ? Theme.accent : Theme.borderStrong,
                        lineWidth: isOpen ? Theme.Control.focusLineWidth : 1
                    )
            )
            .contentShape(RoundedRectangle(cornerRadius: r, style: .continuous))
            .opacity(isEnabled ? 1 : 0.5)
            .hoverCursor(isEnabled) { hovered = $0 }
    }
}

// MARK: - Segmented Tabs & Custom Disclosure

struct SegmentedTabs<T: Hashable>: View {
    let options: [(value: T, label: String)]
    @Binding var selection: T
    var compact: Bool = false

    var body: some View {
        HStack(spacing: 2) {
            ForEach(Array(options.enumerated()), id: \.offset) { _, opt in
                SegmentItem(
                    label: opt.label,
                    selected: selection == opt.value,
                    compact: compact
                ) {
                    selection = opt.value
                }
            }
        }
        .padding(3)
        .background(
            RoundedRectangle(cornerRadius: 9, style: .continuous)
                .fill(Theme.muted.opacity(0.14))
        )
    }

    private struct SegmentItem: View {
        let label: String
        let selected: Bool
        let compact: Bool
        let action: () -> Void
        @State private var hovered = false

        var body: some View {
            Button(action: action) {
                Text(label)
                    .font(.system(size: compact ? 13 : 13.5, weight: .medium))
                    .monospacedDigit()
                    .foregroundStyle(selected || hovered ? Theme.text : Theme.muted)
                    .padding(.horizontal, compact ? 10 : 12)
                    .padding(.vertical, 4.5)
                    .background(
                        RoundedRectangle(cornerRadius: 6.5, style: .continuous)
                            .fill(selected ? Theme.panel : .clear)
                            .shadow(color: selected ? .black.opacity(0.12) : .clear, radius: 1.5, y: 1)
                    )
                    .contentShape(RoundedRectangle(cornerRadius: 6.5, style: .continuous))
            }
            .buttonStyle(.plain)
            .hoverCursor { hovered = $0 }
        }
    }
}

struct AppDisclosure<Label: View, Content: View>: View {
    @Binding var isExpanded: Bool
    var tintLabel: Bool = true
    @ViewBuilder var label: () -> Label
    @ViewBuilder var content: () -> Content
    @State private var hovered = false

    init(
        isExpanded: Binding<Bool>,
        tintLabel: Bool = true,
        @ViewBuilder label: @escaping () -> Label,
        @ViewBuilder content: @escaping () -> Content
    ) {
        self._isExpanded = isExpanded
        self.tintLabel = tintLabel
        self.label = label
        self.content = content
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                // Toggle immediately without an animated removal transition so AppKit-hosted
                // subviews (NSTextView / NSScrollView) tear down cleanly without ghosting or overflow.
                isExpanded.toggle()
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 10.5, weight: .semibold))
                        .foregroundStyle(tintLabel ? Theme.accent : Theme.muted)
                        .rotationEffect(.degrees(isExpanded ? 90 : 0))
                        .animation(.easeOut(duration: 0.12), value: isExpanded)
                        .frame(width: 12)
                    label()
                        .foregroundStyle(tintLabel ? Theme.accent : Theme.text)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .opacity(hovered ? 0.85 : 1)
            .hoverCursor { hovered = $0 }

            if isExpanded {
                content()
                    .padding(.top, 10)
                    .transition(.identity)
            }
        }
    }
}

struct SimpleDisclosure<Content: View>: View {
    let title: String
    var secondary: String = ""
    var tintLabel: Bool = true
    var initiallyExpanded: Bool = false
    @ViewBuilder let content: () -> Content
    @State private var expanded: Bool

    init(
        _ title: String,
        secondary: String = "",
        tintLabel: Bool = true,
        initiallyExpanded: Bool = false,
        @ViewBuilder content: @escaping () -> Content
    ) {
        self.title = title
        self.secondary = secondary
        self.tintLabel = tintLabel
        self.initiallyExpanded = initiallyExpanded
        self.content = content
        self._expanded = State(initialValue: initiallyExpanded)
    }

    var body: some View {
        AppDisclosure(isExpanded: $expanded, tintLabel: tintLabel) {
            HStack(spacing: 5) {
                Text(title)
                    .font(.system(size: 13.5, weight: .medium))
                if !secondary.isEmpty {
                    Text(secondary)
                        .font(.system(size: 13))
                        .foregroundStyle(Theme.muted)
                }
            }
        } content: {
            content()
        }
    }
}

// MARK: - Layout Helpers

struct PageContainer<Content: View>: View {
    let maxWidth: CGFloat
    @ViewBuilder let content: (CGFloat) -> Content

    init(maxWidth: CGFloat = Theme.contentMaxWidth, @ViewBuilder content: @escaping (CGFloat) -> Content) {
        self.maxWidth = maxWidth
        self.content = content
    }

    var body: some View {
        GeometryReader { geo in
            let padX: CGFloat = geo.size.width < 680 ? 18 : 38
            let innerWidth = max(280, min(geo.size.width - padX * 2, maxWidth))
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    content(innerWidth)
                }
                .frame(maxWidth: maxWidth, alignment: .leading)
                .padding(.horizontal, padX)
                .padding(.top, 34)
                .padding(.bottom, 64)
                .frame(maxWidth: .infinity, alignment: .center)
            }
            .scrollIndicators(.hidden)
            .background(ScrollViewNoBounce())
            .background(Theme.bg)
        }
    }
}

struct StickyHeaderPageContainer<Header: View, Content: View>: View {
    let maxWidth: CGFloat
    @ViewBuilder let header: () -> Header
    @ViewBuilder let content: (CGFloat) -> Content

    init(
        maxWidth: CGFloat = Theme.contentMaxWidth,
        @ViewBuilder header: @escaping () -> Header,
        @ViewBuilder content: @escaping (CGFloat) -> Content
    ) {
        self.maxWidth = maxWidth
        self.header = header
        self.content = content
    }

    var body: some View {
        GeometryReader { geo in
            let padX: CGFloat = geo.size.width < 680 ? 18 : 38
            let innerWidth = max(280, min(geo.size.width - padX * 2, maxWidth))
            VStack(spacing: 0) {
                header()
                    .frame(maxWidth: maxWidth, alignment: .leading)
                    .padding(.horizontal, padX)
                    .padding(.top, 34)
                    .padding(.bottom, 12)
                    .frame(maxWidth: .infinity, alignment: .center)
                    .background(Theme.bg)
                    .overlay(alignment: .bottom) {
                        LinearGradient(
                            colors: [Theme.bg, Theme.bg.opacity(0)],
                            startPoint: .top,
                            endPoint: .bottom
                        )
                        .frame(height: 12)
                        .offset(y: 12)
                        .allowsHitTesting(false)
                    }
                    .zIndex(2)

                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        content(innerWidth)
                    }
                    .frame(maxWidth: maxWidth, alignment: .leading)
                    .padding(.horizontal, padX)
                    .padding(.top, 6)
                    .padding(.bottom, 64)
                    .frame(maxWidth: .infinity, alignment: .center)
                }
                .scrollIndicators(.hidden)
                .background(ScrollViewNoBounce())
            }
            .background(Theme.bg)
        }
    }
}

struct PanelCard<Content: View>: View {
    var accentBorder: Color? = nil
    var stretchHeight: Bool = false
    var spacing: CGFloat = 14
    @ViewBuilder let content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: spacing) {
            content()
        }
        .padding(.horizontal, Theme.panelPadX)
        .padding(.vertical, Theme.panelPadY)
        .frame(maxWidth: .infinity, maxHeight: stretchHeight ? .infinity : nil, alignment: .topLeading)
        .background(
            RoundedRectangle(cornerRadius: Theme.cardCornerRadius, style: .continuous)
                .fill(Theme.panel)
                .shadow(color: Theme.cardShadow, radius: 2, y: 1)
        )
        .overlay(
            RoundedRectangle(cornerRadius: Theme.cardCornerRadius, style: .continuous)
                .stroke(accentBorder ?? Theme.border, lineWidth: accentBorder != nil ? 1.2 : 1)
        )
    }
}

struct PageHeader<Leading: View, Trailing: View>: View {
    let title: String
    var subtitle: String = ""
    private var backAction: (() -> Void)?
    @ViewBuilder var leadingExtra: () -> Leading
    @ViewBuilder var trailing: () -> Trailing

    init(
        _ title: String,
        subtitle: String = "",
        @ViewBuilder leadingExtra: @escaping () -> Leading,
        @ViewBuilder trailing: @escaping () -> Trailing
    ) {
        self.title = title
        self.subtitle = subtitle
        self.backAction = nil
        self.leadingExtra = leadingExtra
        self.trailing = trailing
    }

    init(
        _ title: String,
        subtitle: String = "",
        @ViewBuilder trailing: @escaping () -> Trailing
    ) where Leading == EmptyView {
        self.title = title
        self.subtitle = subtitle
        self.backAction = nil
        self.leadingExtra = { EmptyView() }
        self.trailing = trailing
    }

    init(
        _ title: String,
        subtitle: String = ""
    ) where Leading == EmptyView, Trailing == EmptyView {
        self.title = title
        self.subtitle = subtitle
        self.backAction = nil
        self.leadingExtra = { EmptyView() }
        self.trailing = { EmptyView() }
    }

    func onBack(_ action: @escaping () -> Void) -> Self {
        var copy = self
        copy.backAction = action
        return copy
    }

    var body: some View {
        HStack(alignment: .center, spacing: 14) {
            HStack(alignment: .center, spacing: 12) {
                if let backAction {
                    BackIconButton(action: backAction)
                }
                Text(title)
                    .font(Theme.Typography.pageTitle)
                    .tracking(-0.4)
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                leadingExtra()
                if !subtitle.isEmpty {
                    Text(subtitle)
                        .font(Theme.Typography.body)
                        .foregroundStyle(Theme.muted)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
            }
            Spacer(minLength: 12)
            HStack(alignment: .center, spacing: 8) {
                trailing()
            }
        }
        .frame(minHeight: Theme.Control.height)
        .padding(.bottom, 2)
    }

    private struct BackIconButton: View {
        let action: () -> Void
        @State private var hovered = false

        var body: some View {
            Button(action: action) {
                Image(systemName: "chevron.left")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(hovered ? Theme.text : Theme.muted)
                    .frame(width: 30, height: 30)
                    .background(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .fill(hovered ? Theme.hover : .clear)
                    )
            }
            .buttonStyle(.plain)
            .hoverCursor { hovered = $0 }
            .help("Zurück")
        }
    }
}

struct FlowLayout: Layout {
    var spacing: CGFloat = 8
    var lineSpacing: CGFloat = 8
    // Ideal sizes are independent of the proposed width. SwiftUI refreshes the
    // cache when subviews change, including when a gap grows as the user types.
    func makeCache(subviews: Subviews) -> [CGSize] {
        subviews.map { $0.sizeThatFits(.unspecified) }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout [CGSize]) -> CGSize {
        layout(cache, width: proposal.width ?? .infinity)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout [CGSize]) {
        let sizes = cache
        layout(sizes, width: bounds.width) { indices, y, height in
            var x = bounds.minX
            for i in indices {
                let size = sizes[i]
                let origin = CGPoint(x: x, y: bounds.minY + y + (height - size.height) / 2)
                subviews[i].place(at: origin, proposal: ProposedViewSize(size))
                x += size.width + spacing
            }
        }
    }

    @discardableResult
    func layout(_ sizes: [CGSize], width: CGFloat, placeLine: (Range<Int>, CGFloat, CGFloat) -> Void = { _, _, _ in }) -> CGSize {
        var start = 0
        var lineWidth: CGFloat = 0
        var lineHeight: CGFloat = 0
        var usedWidth: CGFloat = 0
        var y: CGFloat = 0
        for (i, size) in sizes.enumerated() {
            if i > start && lineWidth + spacing + size.width > width {
                placeLine(start..<i, y, lineHeight)
                y += lineHeight + lineSpacing
                start = i
                lineWidth = 0
                lineHeight = 0
            }
            lineWidth += (i == start ? 0 : spacing) + size.width
            lineHeight = max(lineHeight, size.height)
            usedWidth = max(usedWidth, lineWidth)
        }
        if start < sizes.count { placeLine(start..<sizes.count, y, lineHeight) }
        return CGSize(width: min(width, usedWidth), height: y + lineHeight)
    }
}

// MARK: - Small UI Atoms

struct LevelBadge: View {
    let level: String
    var body: some View {
        Text(level)
            .font(.system(size: 11.5, weight: .bold))
            .tracking(0.2)
            .foregroundStyle(.white)
            .padding(.horizontal, 7)
            .padding(.vertical, 2)
            .background(RoundedRectangle(cornerRadius: 5, style: .continuous).fill(Theme.levelColor(level)))
    }
}

struct CEFRPicker: View {
    @Binding var selection: String
    var body: some View {
        SegmentedTabs(
            options: AppConstants.cefrLevels.map { ($0, $0) },
            selection: $selection,
            compact: true
        )
    }
}

struct CountsStrip: View {
    let newLeft: Int
    let learning: Int
    let reviews: Int
    var flagged: Int = 0
    var tooltip: String = ""

    var body: some View {
        HStack(spacing: 14) {
            countItem("Neu", newLeft, Theme.accent)
            if flagged > 0 {
                countItem("Eigene", flagged, Theme.warn)
            }
            countItem("Lernen", learning, Theme.bad)
            countItem("Wiederholen", reviews, Theme.ok)
        }
        .font(.system(size: 14.5))
        .monospacedDigit()
        .help(tooltip)
    }

    private func countItem(_ label: String, _ value: Int, _ color: Color) -> some View {
        HStack(spacing: 4) {
            Text(label).foregroundStyle(Theme.muted)
            Text("\(value)").fontWeight(.semibold).foregroundStyle(color)
        }
    }
}

struct PromptBox<Content: View>: View {
    @ViewBuilder let content: () -> Content
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            content()
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 13)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: 9, style: .continuous)
                .fill(Theme.accentSoft)
        )
    }
}

struct SectionLabel: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View {
        Text(text)
            .font(.system(size: 12.5, weight: .semibold))
            .tracking(0.15)
            .foregroundStyle(Theme.muted)
    }
}

/// Delayed loading indicator (220 ms) so instant local loads never flicker a spinner.
struct LoadingView: View {
    let message: String
    @State private var visible = false

    init(_ message: String) { self.message = message }

    var body: some View {
        HStack(spacing: 10) {
            ProgressView().controlSize(.small)
            Text(message)
                .font(.system(size: 14.5))
                .foregroundStyle(Theme.muted)
        }
        .padding(.vertical, 14)
        .opacity(visible ? 1 : 0)
        .task {
            try? await Task.sleep(nanoseconds: 220_000_000)
            guard !Task.isCancelled else { return }
            withAnimation(.easeOut(duration: 0.15)) {
                visible = true
            }
        }
    }
}

struct ErrorBanner: View {
    @EnvironmentObject var app: AppModel
    let message: String
    var isAIUnavailable: Bool = false
    @State private var showDetails = false

    init(_ error: Error) {
        if let apiErr = error as? APIError {
            self.message = apiErr.message
            self.isAIUnavailable = apiErr.isAIUnavailable
        } else {
            self.message = error.localizedDescription
            self.isAIUnavailable = false
        }
    }

    init(message: String, isAIUnavailable: Bool = false) {
        self.message = message
        self.isAIUnavailable = isAIUnavailable
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if isAIUnavailable {
                Text("Die KI ist gerade nicht erreichbar – alle Modelle sind überlastet, ohne Budget oder lehnen den Schlüssel ab.")
                    .font(.system(size: 14))
                HStack(spacing: 10) {
                    Button("Im Bereich Üben ohne KI weitermachen") {
                        app.navigate(to: .ueben())
                    }
                    .buttonStyle(AppGhostButtonStyle(compact: true))
                    Button(showDetails ? "Details ausblenden" : "Details") {
                        showDetails.toggle()
                    }
                    .buttonStyle(AppGhostButtonStyle(compact: true))
                }
                if showDetails {
                    Text(message)
                        .font(.system(size: 12.5))
                        .textSelection(.enabled)
                }
            } else {
                Text(message)
                    .font(.system(size: 14))
                    .textSelection(.enabled)
            }
        }
        .foregroundStyle(Theme.bad)
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: 9, style: .continuous)
                .fill(Theme.badSoft)
        )
    }
}

struct SpeakButton: View {
    @EnvironmentObject var app: AppModel
    let text: String
    @State private var hovered = false

    var body: some View {
        if !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            Button {
                app.speaker.speak(text)
            } label: {
                Image(systemName: "speaker.wave.2")
                    .font(.system(size: 13.5, weight: .medium))
                    .foregroundStyle(Theme.accent)
                    .frame(width: 26, height: 24)
                    .background(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(hovered ? Theme.hover : .clear)
                    )
            }
            .buttonStyle(.plain)
            .hoverCursor { hovered = $0 }
            .help("Vorlesen (Taste V)")
            .onAppear {
                app.speaker.lastSpoken = text
            }
        }
    }
}

struct DeleteIconButton: View {
    var help: String = "Löschen"
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            Image(systemName: "xmark")
                .font(.system(size: 11.5, weight: .semibold))
                .foregroundStyle(hovered ? Theme.bad : Theme.muted)
                .frame(width: 24, height: 24)
                .background(
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .fill(hovered ? Theme.badSoft : .clear)
                )
        }
        .buttonStyle(.plain)
        .hoverCursor { hovered = $0 }
        .help(help)
    }
}

struct MicButton: View {
    @EnvironmentObject var app: AppModel
    let targetID: String
    @Binding var text: String
    var disabled: Bool = false
    @State private var hovered = false
    @State private var pulse = false

    private var isActive: Bool { app.dictation.activeTargetID == targetID }
    private var recording: Bool { isActive && !app.dictation.isStopping }

    var body: some View {
        Button {
            app.speaker.stop()
            app.dictation.toggle(
                targetID: targetID,
                currentText: text,
                onUpdate: { updated in text = updated },
                onError: { err in app.showToast(err, duration: 5.5) }
            )
        } label: {
            HStack(spacing: 7) {
                Circle()
                    .fill(recording ? Theme.bad : Theme.muted)
                    .frame(width: 8, height: 8)
                    .opacity(recording && pulse ? 0.3 : 1.0)
                Text(isActive ? (app.dictation.isStopping ? "Moment …" : "Stopp") : "Sprechen")
                    .font(.system(size: 14, weight: .medium))
            }
            .foregroundStyle(recording ? Theme.bad : Theme.text)
            .padding(.horizontal, 14)
            .frame(minHeight: Theme.Control.height)
            .background(
                RoundedRectangle(cornerRadius: Theme.Control.radius, style: .continuous)
                    .fill(Theme.panel)
            )
            .overlay(
                RoundedRectangle(cornerRadius: Theme.Control.radius, style: .continuous)
                    .stroke(recording ? Theme.bad : (hovered ? Theme.accent : Theme.borderStrong), lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
        .disabled(disabled || (isActive && app.dictation.isStopping))
        .opacity(disabled ? 0.45 : 1)
        .hoverCursor(!disabled) { hovered = $0 }
        .onChange(of: recording) { _, on in
            if on {
                withAnimation(.easeInOut(duration: 0.55).repeatForever(autoreverses: true)) {
                    pulse = true
                }
            } else {
                pulse = false
            }
        }
        .help("Antwort sprechen")
    }
}

struct UmlautBar: View {
    let onInsert: (String) -> Void

    @MainActor
    static func insertIntoFocusedTextView(_ insertion: String) -> Bool {
        guard let tv = (NSApp.keyWindow ?? NSApp.mainWindow)?.firstResponder as? NSTextView,
              tv.isEditable else { return false }
        tv.insertText(insertion, replacementRange: tv.selectedRange())
        tv.updateInsertionPointStateAndRestartTimer(true)
        return true
    }

    @MainActor
    static func collapseFocusedSelectionToEnd() {
        DispatchQueue.main.async {
            guard let tv = (NSApp.keyWindow ?? NSApp.mainWindow)?.firstResponder as? NSTextView,
                  tv.isEditable else { return }
            let len = (tv.string as NSString).length
            tv.setSelectedRange(NSRange(location: len, length: 0))
            tv.updateInsertionPointStateAndRestartTimer(true)
        }
    }

    var body: some View {
        HStack(spacing: 4) {
            ForEach(AppConstants.umlauts, id: \.self) { ch in
                UmlautKey(ch: ch) { onInsert(ch) }
            }
        }
    }

    private struct UmlautKey: View {
        let ch: String
        let action: () -> Void
        @State private var hovered = false

        var body: some View {
            Button(action: action) {
                Text(ch)
                    .font(.system(size: 14, weight: .medium))
                    .foregroundStyle(hovered ? Theme.text : Theme.muted)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 3.5)
                    .background(
                        RoundedRectangle(cornerRadius: 7, style: .continuous)
                            .fill(Theme.panel)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 7, style: .continuous)
                            .stroke(hovered ? Theme.accent : Theme.borderStrong, lineWidth: 1)
                    )
            }
            .buttonStyle(.plain)
            .focusable(false)
            .hoverCursor { hovered = $0 }
        }
    }
}

// MARK: - Native Auto-Growing Text Editor (AppKit NSTextView)

struct NativeTextEditor: NSViewRepresentable {
    @Binding var text: String
    var placeholder: String = ""
    var minHeight: CGFloat = 76
    var fontSize: CGFloat = 14.5
    var monospaced: Bool = false
    var isDisabled: Bool = false
    var submitOnEnter: Bool = false
    var submitOnCmdEnter: Bool = true
    var focusTrigger: Int = 0
    var insertRequest: InsertTextRequest? = nil
    var onSubmit: (() -> Void)? = nil
    var onFocusChange: ((Bool) -> Void)? = nil

    private var resolvedFont: NSFont {
        monospaced
            ? .monospacedSystemFont(ofSize: fontSize, weight: .regular)
            : .systemFont(ofSize: fontSize)
    }

    struct InsertTextRequest: Equatable {
        let id: UUID
        let text: String
        init(_ text: String) {
            self.id = UUID()
            self.text = text
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSScrollView()
        scroll.hasVerticalScroller = false
        scroll.hasHorizontalScroller = false
        scroll.verticalScrollElasticity = .none
        scroll.horizontalScrollElasticity = .none
        scroll.drawsBackground = false
        scroll.borderType = .noBorder

        let tv = SubmitTextView()
        tv.delegate = context.coordinator
        tv.coordinator = context.coordinator
        tv.isRichText = false
        tv.allowsUndo = true
        tv.isAutomaticQuoteSubstitutionEnabled = false
        tv.isAutomaticDashSubstitutionEnabled = false
        tv.isAutomaticSpellingCorrectionEnabled = false
        tv.isContinuousSpellCheckingEnabled = false
        tv.isAutomaticTextReplacementEnabled = false
        tv.font = resolvedFont
        tv.textColor = .labelColor
        tv.backgroundColor = .clear
        tv.drawsBackground = false
        tv.textContainerInset = NSSize(width: 7, height: 8)
        tv.isVerticallyResizable = true
        tv.isHorizontallyResizable = false
        tv.autoresizingMask = [.width]
        tv.textContainer?.widthTracksTextView = true
        tv.placeholderString = placeholder
        tv.string = text

        scroll.documentView = tv
        context.coordinator.textView = tv
        context.coordinator.lastMonospaced = monospaced
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        let coord = context.coordinator
        coord.parent = self
        guard let tv = scroll.documentView as? SubmitTextView else { return }
        if tv.string != text && (!tv.hasMarkedText() || text.isEmpty) {
            let oldLen = (tv.string as NSString).length
            let selected = tv.selectedRange()
            let wasAtEnd = selected.location == oldLen && selected.length == 0
            tv.string = text
            let len = (text as NSString).length
            let safeLoc = wasAtEnd ? len : min(selected.location, len)
            tv.setSelectedRange(NSRange(location: safeLoc, length: 0))
            tv.needsDisplay = true
            coord.resetGeneration &+= 1
        }
        tv.isEditable = !isDisabled
        tv.isSelectable = true
        tv.alphaValue = isDisabled ? 0.68 : 1.0
        if isDisabled {
            coord.resetGeneration &+= 1
            if tv.window?.firstResponder === tv {
                DispatchQueue.main.async {
                    tv.window?.makeFirstResponder(nil)
                }
            }
        }
        if tv.font?.pointSize != fontSize || coord.lastMonospaced != monospaced {
            tv.font = resolvedFont
            coord.lastMonospaced = monospaced
        }
        tv.placeholderString = placeholder

        if coord.lastFocusTrigger != focusTrigger && !isDisabled {
            coord.lastFocusTrigger = focusTrigger
            coord.resetGeneration &+= 1
            DispatchQueue.main.async {
                guard tv.window != nil, tv.isEditable, !coord.parent.isDisabled else { return }
                tv.window?.makeFirstResponder(tv)
                let len = (tv.string as NSString).length
                tv.setSelectedRange(NSRange(location: len, length: 0))
            }
        }
        if let req = insertRequest, req.id != coord.lastInsertID, !isDisabled {
            coord.lastInsertID = req.id
            let textToInsert = req.text
            let gen = coord.resetGeneration
            DispatchQueue.main.async {
                guard coord.resetGeneration == gen,
                      tv.window != nil, tv.isEditable, !coord.parent.isDisabled else { return }
                tv.window?.makeFirstResponder(tv)
                tv.insertText(textToInsert, replacementRange: tv.selectedRange())
                tv.updateInsertionPointStateAndRestartTimer(true)
                if coord.parent.text != tv.string {
                    coord.parent.text = tv.string
                }
            }
        }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: NSScrollView, context: Context) -> CGSize? {
        let width = proposal.width ?? 500
        let coord = context.coordinator
        guard let tv = nsView.documentView as? NSTextView,
              let container = tv.textContainer,
              let lm = tv.layoutManager else {
            return CGSize(width: width, height: minHeight)
        }
        let currentText = tv.string
        if abs(coord.lastMeasuredWidth - width) < 0.5
            && coord.lastMeasuredFont == fontSize
            && coord.lastMeasuredMono == monospaced
            && coord.lastMeasuredMinHeight == minHeight
            && coord.lastMeasuredText == currentText {
            return CGSize(width: width, height: coord.lastMeasuredHeight)
        }
        let targetW = max(40, width - tv.textContainerInset.width * 2)
        if abs(container.containerSize.width - targetW) > 0.5 {
            container.containerSize = NSSize(width: targetW, height: .greatestFiniteMagnitude)
        }
        lm.ensureLayout(for: container)
        let used = lm.usedRect(for: container)
        let h = max(minHeight, ceil(used.height + tv.textContainerInset.height * 2 + 4))
        coord.lastMeasuredWidth = width
        coord.lastMeasuredFont = fontSize
        coord.lastMeasuredMono = monospaced
        coord.lastMeasuredMinHeight = minHeight
        coord.lastMeasuredText = currentText
        coord.lastMeasuredHeight = h
        return CGSize(width: width, height: h)
    }

    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: NativeTextEditor
        weak var textView: SubmitTextView?
        var lastFocusTrigger: Int = -1
        var lastInsertID: UUID?
        var resetGeneration: Int = 0
        var lastMonospaced: Bool = false
        var lastMeasuredWidth: CGFloat = -1
        var lastMeasuredFont: CGFloat = -1
        var lastMeasuredMono: Bool = false
        var lastMeasuredMinHeight: CGFloat = -1
        var lastMeasuredText: String = ""
        var lastMeasuredHeight: CGFloat = 0

        init(_ parent: NativeTextEditor) {
            self.parent = parent
            self.lastInsertID = parent.insertRequest?.id
        }

        func textDidChange(_ notification: Notification) {
            guard let tv = notification.object as? NSTextView else { return }
            lastMeasuredWidth = -1
            if parent.text != tv.string {
                parent.text = tv.string
            }
            tv.needsDisplay = true
        }
    }

    final class SubmitTextView: NSTextView {
        weak var coordinator: Coordinator?
        var placeholderString: String = "" {
            didSet { if oldValue != placeholderString { needsDisplay = true } }
        }

        override func becomeFirstResponder() -> Bool {
            let ok = super.becomeFirstResponder()
            if ok {
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.window != nil, self.superview != nil else { return }
                    self.coordinator?.parent.onFocusChange?(true)
                }
            }
            return ok
        }

        override func resignFirstResponder() -> Bool {
            let ok = super.resignFirstResponder()
            if ok {
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.window != nil, self.superview != nil else { return }
                    self.coordinator?.parent.onFocusChange?(false)
                }
            }
            return ok
        }

        override func keyDown(with event: NSEvent) {
            guard let parent = coordinator?.parent else {
                super.keyDown(with: event)
                return
            }
            let isReturn = event.keyCode == 36 || event.keyCode == 76
            if isReturn && !hasMarkedText() {
                let mods = event.modifierFlags.intersection([.command, .control, .shift, .option])
                if parent.submitOnCmdEnter && (mods == .command || mods == .control) {
                    parent.onSubmit?()
                    return
                }
                if parent.submitOnEnter && mods.isEmpty {
                    parent.onSubmit?()
                    return
                }
            }
            super.keyDown(with: event)
        }

        override func draw(_ dirtyRect: NSRect) {
            super.draw(dirtyRect)
            if string.isEmpty && !placeholderString.isEmpty {
                let attrs: [NSAttributedString.Key: Any] = [
                    .font: font ?? NSFont.systemFont(ofSize: 15.5),
                    .foregroundColor: NSColor.placeholderTextColor
                ]
                let rect = NSRect(
                    x: textContainerInset.width + (textContainer?.lineFragmentPadding ?? 5),
                    y: textContainerInset.height,
                    width: bounds.width - textContainerInset.width * 2 - 10,
                    height: bounds.height - textContainerInset.height * 2
                )
                placeholderString.draw(in: rect, withAttributes: attrs)
            }
        }
    }
}

struct StyledTextEditor: View {
    @Binding var text: String
    var placeholder: String = ""
    var minHeight: CGFloat = 84
    var fontSize: CGFloat = 14.5
    var monospaced: Bool = false
    var isDisabled: Bool = false
    var submitOnEnter: Bool = false
    var submitOnCmdEnter: Bool = true
    var focusTrigger: Int = 0
    var insertRequest: NativeTextEditor.InsertTextRequest? = nil
    var onSubmit: (() -> Void)? = nil

    @State private var focused = false

    var body: some View {
        NativeTextEditor(
            text: $text,
            placeholder: placeholder,
            minHeight: minHeight,
            fontSize: fontSize,
            monospaced: monospaced,
            isDisabled: isDisabled,
            submitOnEnter: submitOnEnter,
            submitOnCmdEnter: submitOnCmdEnter,
            focusTrigger: focusTrigger,
            insertRequest: insertRequest,
            onSubmit: onSubmit,
            onFocusChange: { isFocused in focused = isFocused }
        )
        .background(
            RoundedRectangle(cornerRadius: Theme.Control.radius, style: .continuous)
                .fill(focused && !isDisabled ? Theme.panel : Theme.field)
        )
        .overlay(
            RoundedRectangle(cornerRadius: Theme.Control.radius, style: .continuous)
                .stroke(focused && !isDisabled ? Theme.accent : Theme.borderStrong, lineWidth: focused && !isDisabled ? Theme.Control.focusLineWidth : 1)
        )
    }
}

// MARK: - Stacked Progress Meter

struct StackedMeterSegment {
    let value: Int
    let color: Color
    let label: String
}

struct StackedMeterBar: View {
    let segments: [StackedMeterSegment]
    let total: Int

    var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .leading) {
                RoundedRectangle(cornerRadius: 3, style: .continuous)
                    .fill(Theme.accentSoft)
                HStack(spacing: 0) {
                    ForEach(Array(segments.enumerated()), id: \.offset) { _, seg in
                        if seg.value > 0 && total > 0 {
                            Rectangle()
                                .fill(seg.color)
                                .frame(width: geo.size.width * CGFloat(seg.value) / CGFloat(max(1, total)))
                        }
                    }
                }
                .clipShape(RoundedRectangle(cornerRadius: 3, style: .continuous))
            }
        }
        .frame(height: 6)
    }
}

// MARK: - Tag Pill, Diff, Feedback Errors, Improvements & Add Vocab

struct TagPill: View {
    @EnvironmentObject var app: AppModel
    let tag: String
    let title: String
    @State private var hovered = false

    var body: some View {
        if tag == "wortschatz" {
            Button(title) {
                app.navigate(to: .ueben(filter: .formen, formSet: "wortschatz"))
            }
            .buttonStyle(.plain)
            .modifier(TagPillStyle(hovered: hovered))
            .hoverCursor { hovered = $0 }
        } else if AppConstants.extraTags.contains(tag) || tag.isEmpty {
            Text(title)
                .modifier(TagPillStyle(hovered: false))
        } else {
            Button(title) {
                app.navigate(to: .lehrplan(tab: .grammatik, focusItemID: tag))
            }
            .buttonStyle(.plain)
            .modifier(TagPillStyle(hovered: hovered))
            .hoverCursor { hovered = $0 }
        }
    }
}

private struct TagPillStyle: ViewModifier {
    let hovered: Bool

    func body(content: Content) -> some View {
        content
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(Theme.accent)
            .padding(.horizontal, 8.5)
            .padding(.vertical, 2)
            .background(Capsule().fill(hovered ? Theme.accent.opacity(0.22) : Theme.accentSoft))
            .lineLimit(1)
    }
}

struct DiffTextView: View {
    let original: String
    let corrected: String

    var body: some View {
        Text(TextUtilities.diffAttributedString(from: original, to: corrected))
            .font(.system(size: 16.5))
            .lineSpacing(3)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
    }
}

struct CorrectionSectionView: View {
    let answer: String
    let corrected: String
    let errors: [ErrorItem]
    var meaningOK: Bool? = nil
    var meaningNote: String? = nil
    /// Wording first, then grammar; spelling and commas folded away below.
    var phrasesFirst = false

    private static let minorTags: Set<String> = ["rechtschreibung", "gross-klein", "kommasetzung"]
    private static let phraseTags: Set<String> = [
        "wortwahl", "verben-praeposition", "adjektive-praeposition", "nomen-praeposition", "funktionsverbgefuege",
    ]

    private var mainErrors: [ErrorItem] {
        guard phrasesFirst else { return errors }
        let main = errors.filter { !Self.minorTags.contains($0.tag) }
        return main.filter { Self.phraseTags.contains($0.tag) } + main.filter { !Self.phraseTags.contains($0.tag) }
    }

    private var minorErrors: [ErrorItem] {
        phrasesFirst ? errors.filter { Self.minorTags.contains($0.tag) } : []
    }

    private var unchanged: Bool {
        TextUtilities.normalizeWhitespace(answer) == TextUtilities.normalizeWhitespace(corrected)
    }

    private var clean: Bool {
        unchanged && errors.isEmpty
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if meaningOK == false {
                let note = (meaningNote ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                Text("Inhalt nicht vollständig getroffen\(note.isEmpty ? "." : ": \(note)")")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(Theme.warn)
            }

            if clean {
                Text("Keine Fehler.")
                    .font(.system(size: 15.5, weight: .semibold))
                    .foregroundStyle(Theme.ok)
                Text(answer)
                    .font(.system(size: 16.5))
                    .foregroundStyle(Theme.text)
                    .textSelection(.enabled)
            } else {
                SectionLabel("Deine Antwort, korrigiert")
                DiffTextView(original: answer, corrected: corrected)
            }

            if !mainErrors.isEmpty {
                errorRows(mainErrors).padding(.top, 4)
            }
            if !minorErrors.isEmpty {
                SimpleDisclosure("Rechtschreibung und Kommas (\(minorErrors.count))", tintLabel: false) {
                    errorRows(minorErrors)
                }
            }
        }
    }

    private func errorRows(_ list: [ErrorItem]) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(list.enumerated()), id: \.offset) { idx, e in
                if idx > 0 { Divider().overlay(Theme.border).padding(.vertical, 9) }
                ErrorRowView(error: e, unchanged: unchanged, correctedSentence: TextUtilities.sentenceContaining(corrected, phrase: e.right))
            }
        }
    }
}

struct ErrorRowView: View {
    let error: ErrorItem
    let unchanged: Bool
    let correctedSentence: String

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if error.unlocated == true && !unchanged {
                    Text("Stelle: siehe korrigierte Antwort oben")
                        .font(.system(size: 15))
                        .foregroundStyle(Theme.muted)
                } else {
                    if !error.wrong.isEmpty {
                        Text(error.wrong)
                            .font(.system(size: 15.5))
                            .foregroundStyle(Theme.bad)
                            .strikethrough()
                        Text("→").foregroundStyle(Theme.muted)
                    } else {
                        Text("fehlt:").font(.system(size: 14.5)).foregroundStyle(Theme.muted)
                    }
                    Text(error.right)
                        .font(.system(size: 15.5, weight: .semibold))
                        .foregroundStyle(Theme.ok)
                }
                TagPill(tag: error.tag, title: error.tag_title ?? error.tag)
                Spacer(minLength: 4)
                if error.unlocated != true && !error.right.isEmpty {
                    AddAIVocabButton(
                        wrong: error.wrong,
                        right: error.right,
                        sentence: correctedSentence,
                        tag: error.tag,
                        explanation: error.explanation
                    )
                }
            }
            .textSelection(.enabled)

            if !error.explanation.isEmpty {
                Text(error.explanation)
                    .font(.system(size: 14))
                    .foregroundStyle(Theme.muted)
                    .lineSpacing(2)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

struct ImprovementsSectionView: View {
    let items: [ImprovementItem]
    let context: String

    var body: some View {
        if !items.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                SectionLabel("Idiomatischer")
                ForEach(Array(items.enumerated()), id: \.offset) { idx, item in
                    if idx > 0 { Divider().overlay(Theme.border).padding(.vertical, 5) }
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(alignment: .firstTextBaseline, spacing: 6) {
                            Text(item.original).font(.system(size: 15)).foregroundStyle(Theme.muted)
                            Text("→").foregroundStyle(Theme.muted)
                            Text(item.better).font(.system(size: 15, weight: .semibold)).foregroundStyle(Theme.ok)
                            Spacer(minLength: 4)
                            let sent = TextUtilities.sentenceContaining(context, phrase: item.original)
                                .replacingOccurrences(of: item.original, with: item.better)
                            AddAIVocabButton(
                                wrong: item.original,
                                right: item.better,
                                sentence: sent,
                                tag: "",
                                explanation: item.why
                            )
                        }
                        if !item.why.isEmpty {
                            Text(item.why)
                                .font(.system(size: 14))
                                .foregroundStyle(Theme.muted)
                                .lineSpacing(2)
                        }
                    }
                }
            }
            .padding(.top, 6)
        }
    }
}

struct TextFeedbackView: View {
    let answer: String
    let feedback: WritingFeedback

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            CorrectionSectionView(
                answer: answer,
                corrected: feedback.corrected ?? answer,
                errors: feedback.errors ?? []
            )
            ImprovementsSectionView(items: feedback.improvements ?? [], context: feedback.corrected ?? answer)
            if let comment = feedback.comment, !comment.isEmpty {
                Text(comment)
                    .font(.system(size: 15))
                    .foregroundStyle(Theme.text)
                    .lineSpacing(3)
                    .padding(.top, 4)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let model = feedback.model, !model.isEmpty {
                Divider().overlay(Theme.border).padding(.vertical, 4)
                SectionLabel("Musterfassung")
                HStack(alignment: .top, spacing: 6) {
                    Text(model)
                        .font(.system(size: 16))
                        .lineSpacing(3)
                        .foregroundStyle(Theme.text)
                        .textSelection(.enabled)
                    SpeakButton(text: model)
                }
            }
        }
    }
}

// MARK: - "+ Karte" Buttons & Inline Card Preview/Editor

struct AddAIVocabButton: View {
    @EnvironmentObject var app: AppModel
    @EnvironmentObject var vocabStore: VocabSavedStore
    let wrong: String
    let right: String
    let sentence: String
    let tag: String
    let explanation: String

    @State private var busy = false
    @State private var createdCard: VocabCard?
    @State private var savedLabel: String?

    private var vocabKey: String {
        TextUtilities.vocabKey(wrong: wrong, right: right, sentence: sentence, tag: tag)
    }

    private var eligible: Bool {
        TextUtilities.hasWord(right) && !AppConstants.noVocabTags.contains(tag)
    }

    private var isSaved: Bool {
        savedLabel != nil || vocabStore.isSaved(key: vocabKey, de: right)
    }

    var body: some View {
        if eligible {
            VStack(alignment: .trailing, spacing: 6) {
                Button {
                    save()
                } label: {
                    if busy {
                        HStack(spacing: 4) {
                            ProgressView().controlSize(.mini)
                            Text("Karte wird erstellt …")
                        }
                    } else {
                        Text(savedLabel ?? (isSaved ? "Gespeichert" : "+ Karte"))
                    }
                }
                .buttonStyle(AppGhostButtonStyle(compact: true, tint: isSaved ? Theme.muted : Theme.accent))
                .disabled(busy || isSaved)

                if let card = createdCard {
                    CardPreviewBox(
                        card: card,
                        onUpdated: { updated in createdCard = updated },
                        onDeleted: {
                            createdCard = nil
                            savedLabel = nil
                            Task { await app.refreshSavedVocab() }
                        }
                    )
                }
            }
        }
    }

    private func save() {
        busy = true
        Task {
            do {
                struct Req: Encodable {
                    let wrong: String
                    let right: String
                    let sentence: String
                    let tag: String
                    let explanation: String
                }
                let res: VocabSaveResponse = try await app.api.post(
                    "/api/vocab/card",
                    body: Req(wrong: wrong, right: right.trimmingCharacters(in: .whitespacesAndNewlines), sentence: sentence, tag: tag, explanation: explanation)
                )
                savedLabel = res.new ? "Gespeichert" : "Schon gespeichert"
                app.markVocabSaved(keys: [vocabKey, right, res.card?.de ?? "", res.card?.quelle ?? ""])
                createdCard = res.card
            } catch {
                app.showToast(error.localizedDescription, duration: 4.0)
            }
            busy = false
        }
    }
}

struct AddGlossVocabButton: View {
    @EnvironmentObject var app: AppModel
    @EnvironmentObject var vocabStore: VocabSavedStore
    let gloss: GlossItem

    @State private var busy = false
    @State private var savedLabel: String?

    private var isSaved: Bool {
        savedLabel != nil || vocabStore.isSaved(key: gloss.de, de: gloss.de)
    }

    var body: some View {
        if TextUtilities.hasWord(gloss.de) {
            Button(busy ? "Speichert …" : (savedLabel ?? (isSaved ? "Gespeichert" : "+ Karte"))) {
                save()
            }
            .buttonStyle(AppSecondaryButtonStyle(compact: true))
            .disabled(busy || isSaved)
        }
    }

    private func save() {
        busy = true
        Task {
            do {
                struct Req: Encodable {
                    let en: String
                    let de: String
                    let satz: String
                    let antworten: [String]
                    let hinweis: String
                }
                let res: VocabSaveResponse = try await app.api.post(
                    "/api/vocab",
                    body: Req(
                        en: gloss.en.isEmpty ? gloss.de : gloss.en,
                        de: gloss.de.trimmingCharacters(in: .whitespacesAndNewlines),
                        satz: gloss.satz ?? "",
                        antworten: gloss.antworten ?? [],
                        hinweis: gloss.note ?? ""
                    )
                )
                savedLabel = res.new ? "Gespeichert" : "Schon gespeichert"
                app.markVocabSaved(keys: [gloss.de, res.card?.de ?? "", res.card?.quelle ?? ""])
            } catch {
                app.showToast(error.localizedDescription, duration: 4.0)
            }
            busy = false
        }
    }
}

struct CardPreviewBox: View {
    @EnvironmentObject var app: AppModel
    let card: VocabCard
    let onUpdated: (VocabCard) -> Void
    let onDeleted: () -> Void

    @State private var editing = false
    @State private var en = ""
    @State private var de = ""
    @State private var satz = ""
    @State private var ans = ""
    @State private var note = ""
    @State private var busy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if editing {
                VocabFormFields(en: $en, de: $de, satz: $satz, ans: $ans, note: $note, showPlaceholders: false)
                HStack(spacing: 8) {
                    Button("Speichern") { saveEdit() }
                        .buttonStyle(AppPrimaryButtonStyle(compact: true))
                        .disabled(busy)
                    Button("Abbrechen") { editing = false }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                }
                .padding(.top, 4)
            } else {
                HStack(alignment: .firstTextBaseline) {
                    HStack(spacing: 4) {
                        Text(card.de).fontWeight(.semibold).foregroundStyle(Theme.text)
                        if !card.en.isEmpty {
                            Text("· \(card.en)").foregroundStyle(Theme.muted)
                        }
                    }
                    Spacer()
                    Button("Bearbeiten") {
                        en = card.en
                        de = card.de
                        satz = card.satz == "___" ? "" : card.satz
                        ans = card.antworten.joined(separator: ", ")
                        note = card.hinweis
                        editing = true
                    }
                    .buttonStyle(AppGhostButtonStyle(compact: true))
                    Button("Löschen") { deleteCard() }
                        .buttonStyle(AppGhostButtonStyle(compact: true, tint: Theme.bad))
                }
                let joinedAns = card.antworten.joined(separator: " / ")
                if !card.satz.isEmpty && card.satz != "___" {
                    HStack(spacing: 6) {
                        Text(card.satz).foregroundStyle(Theme.text)
                        if !joinedAns.isEmpty {
                            Text("→ \(joinedAns)").foregroundStyle(Theme.ok).fontWeight(.semibold)
                        }
                    }
                } else if !joinedAns.isEmpty {
                    Text("→ \(joinedAns)").foregroundStyle(Theme.ok).fontWeight(.semibold)
                }
                if !card.hinweis.isEmpty {
                    Text(card.hinweis).font(.system(size: 12.5)).foregroundStyle(Theme.muted)
                }
            }
        }
        .font(.system(size: 13.5))
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Theme.field))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Theme.border, lineWidth: 1))
    }

    private func saveEdit() {
        busy = true
        Task {
            do {
                struct Req: Encodable {
                    let id: Int64
                    let en: String
                    let de: String
                    let satz: String
                    let antworten: [String]
                    let hinweis: String
                }
                let list = ans.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
                let res: VocabSaveResponse = try await app.api.post(
                    "/api/vocab",
                    body: Req(id: card.id, en: en, de: de, satz: satz, antworten: list, hinweis: note)
                )
                await app.refreshSavedVocab()
                app.showToast("Gespeichert")
                editing = false
                if let updated = res.card { onUpdated(updated) }
            } catch {
                app.showToast(error.localizedDescription)
            }
            busy = false
        }
    }

    private func deleteCard() {
        Task {
            do {
                let _: OKResponse = try await app.api.delete("/api/vocab/\(card.id)")
                app.showToast("Karte gelöscht")
                onDeleted()
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }
}

struct VocabFormFields: View {
    @Binding var en: String
    @Binding var de: String
    @Binding var satz: String
    @Binding var ans: String
    @Binding var note: String
    var showPlaceholders: Bool = true

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 14) {
                labeledField("Hinweis (optional)", text: $en, placeholder: showPlaceholders ? "z. B. (der Regen) oder Bedeutung" : "")
                labeledField("Ausdruck / Regel", text: $de, placeholder: showPlaceholders ? "trotz + Genitiv · oder Wendung" : "")
            }
            HStack(spacing: 14) {
                labeledField("Satz mit ___", text: $satz, placeholder: showPlaceholders ? "Wir gingen trotz ___ spazieren." : "")
                labeledField("Antwort", text: $ans, placeholder: showPlaceholders ? "des Regens · bei 2 Lücken: auf | angewiesen" : "")
            }
            labeledField(showPlaceholders ? "Erklärung (optional)" : "Erklärung", text: $note, placeholder: showPlaceholders ? "„trotz“ verlangt den Genitiv" : "")
        }
    }

    private func labeledField(_ label: String, text: Binding<String>, placeholder: String) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(label).font(.system(size: 13.5, weight: .medium)).foregroundStyle(Theme.text)
            TextField(placeholder, text: text)
                .textFieldStyle(AppTextFieldStyle())
        }
    }
}

// MARK: - FSRS Rating Bar

struct RatingBarView: View {
    let intervals: [String]
    let suggested: Int
    var pace: String = ""
    var disabled: Bool = false
    let onRate: (Int) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                ForEach(1...4, id: \.self) { r in
                    RatingButtonCell(
                        rating: r,
                        label: AppConstants.ratingLabels[r] ?? "",
                        interval: intervals.indices.contains(r - 1) ? intervals[r - 1] : "",
                        isSuggested: r == suggested,
                        disabled: disabled
                    ) {
                        onRate(r)
                    }
                    .help(r == 2 ? "Mit Mühe – oder nur ein Detail vergessen" : "")
                }
            }
            let prefix = pace.isEmpty ? "" : "\(pace) · "
            Text("\(prefix)1–4 bewerten · ↵ \(AppConstants.ratingLabels[suggested] ?? "Gut") · ⌃Z zurück")
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.muted)
        }
        .padding(.top, 8)
    }

    private struct RatingButtonCell: View {
        let rating: Int
        let label: String
        let interval: String
        let isSuggested: Bool
        let disabled: Bool
        let action: () -> Void
        @State private var hovered = false

        var body: some View {
            Button(action: action) {
                VStack(spacing: 2) {
                    Text(label)
                        .font(.system(size: 14.5, weight: .semibold))
                        .foregroundStyle(rating == 1 ? Theme.bad : Theme.text)
                    Text(interval)
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.muted)
                        .monospacedDigit()
                    Text("\(rating)")
                        .font(.system(size: 11))
                        .foregroundStyle(Theme.muted.opacity(0.65))
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 9)
                .background(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .fill(isSuggested ? Theme.accentSoft : Theme.panel)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .stroke(
                            isSuggested ? Theme.accent : (hovered && !disabled ? Theme.accent : Theme.borderStrong),
                            lineWidth: isSuggested ? 1.6 : 1
                        )
                )
                .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            .buttonStyle(.plain)
            .disabled(disabled)
            .opacity(disabled ? 0.5 : 1)
            .hoverCursor(!disabled) { hovered = $0 }
        }
    }
}

// MARK: - Grammar Card Side Panel

struct GrammarCardPanel: View {
    let card: CardInfo
    @State var isExpanded: Bool

    init(card: CardInfo, initiallyExpanded: Bool? = nil) {
        self.card = card
        self._isExpanded = State(initialValue: initiallyExpanded ?? (card.is_new ?? false))
    }

    var body: some View {
        PanelCard {
            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .center, spacing: 8) {
                    Text(card.title)
                        .font(.system(size: 18.5, weight: .bold))
                        .tracking(-0.2)
                        .foregroundStyle(Theme.text)
                    Spacer(minLength: 4)
                    LevelBadge(level: card.level)
                }
                Text("\(card.kurz) · \(card.category)")
                    .font(.system(size: 14))
                    .foregroundStyle(Theme.muted)

                AppDisclosure(isExpanded: $isExpanded) {
                    Text("Regel & Beispiele")
                        .font(.system(size: 14, weight: .medium))
                } content: {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(card.rule)
                            .font(.system(size: 14.5))
                            .foregroundStyle(Theme.text)
                            .lineSpacing(3)
                            .fixedSize(horizontal: false, vertical: true)
                        VStack(alignment: .leading, spacing: 4) {
                            ForEach(card.examples, id: \.self) { ex in
                                HStack(alignment: .top, spacing: 6) {
                                    Text("•").foregroundStyle(Theme.muted)
                                    Text(ex)
                                        .italic()
                                        .font(.system(size: 14))
                                        .foregroundStyle(Theme.text)
                                }
                            }
                        }
                        .padding(.leading, 4)
                    }
                }
                .padding(.top, 4)
            }
        }
    }
}
