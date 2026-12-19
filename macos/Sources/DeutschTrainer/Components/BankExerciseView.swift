import SwiftUI
import AppKit

/// Interactive native renderer for all 6 exercise bank types:
/// `luecke`, `auswahl`, `satzbau`, `fehler`, `komma`, `umformen`.
struct BankExerciseView<ExtraActions: View>: View {
    @EnvironmentObject var app: AppModel

    let exercise: BankExercise
    let metaLine: String
    let isLocked: Bool
    let gapResults: [GapResult]?
    let aiAccepted: Bool
    let expectedChoice: String?
    let gradedVerdict: String?
    let initialResponse: [String: Any]?
    let onSubmit: ([String: Any], Int) -> Void
    @ViewBuilder let extraActions: () -> ExtraActions

    // State per exercise type
    @State private var gaps: [String] = []
    @State private var focusedGapIndex: Int = 0
    @State private var gapFocusRequest: GapFocusRequest?
    @State private var gapInsertReq: NativeTextEditor.InsertTextRequest?
    @State private var gapInsertTarget: Int = 0
    @State private var chosenOption: String?
    @State private var pool: [String] = []
    @State private var built: [String] = []
    @State private var fehlerStart: Int?
    @State private var fehlerEnd: Int?
    @State private var fehlerAnchor: Int?
    @State private var fehlerDragAnchor: Int?
    @State private var fehlerWordFrames: [Int: CGRect] = [:]
    @State private var fehlerHover: Int?
    @State private var fehlerFix: String = ""
    @State private var commas: Set<Int> = []
    @State private var rewriteText: String = ""
    @State private var insertReq: NativeTextEditor.InsertTextRequest?
    @State private var startedAt = Date()
    @State private var focusTrigger = 0
    @FocusState private var fixFieldFocused: Bool
    @State private var collapseFixSelection = false

    init(
        exercise: BankExercise,
        metaLine: String,
        isLocked: Bool,
        gapResults: [GapResult]? = nil,
        aiAccepted: Bool = false,
        expectedChoice: String? = nil,
        gradedVerdict: String? = nil,
        initialResponse: [String: Any]? = nil,
        onSubmit: @escaping ([String: Any], Int) -> Void,
        @ViewBuilder extraActions: @escaping () -> ExtraActions = { EmptyView() }
    ) {
        self.exercise = exercise
        self.metaLine = metaLine
        self.isLocked = isLocked
        self.gapResults = gapResults
        self.aiAccepted = aiAccepted
        self.expectedChoice = expectedChoice
        self.gradedVerdict = gradedVerdict
        self.initialResponse = initialResponse
        self.onSubmit = onSubmit
        self.extraActions = extraActions
    }

    var body: some View {
        PanelCard {
            VStack(alignment: .leading, spacing: 12) {
                if !metaLine.isEmpty {
                    Text(metaLine)
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(Theme.muted)
                }
                Text(exercise.instruction)
                    .font(.system(size: 15))
                    .foregroundStyle(Theme.muted)

                switch exercise.type {
                case "luecke":
                    lueckeBody
                case "auswahl":
                    auswahlBody
                case "satzbau":
                    satzbauBody
                case "fehler":
                    fehlerBody
                case "komma":
                    kommaBody
                default:
                    umformenBody
                }
            }
        }
        .onAppear { resetForExercise() }
        .onChange(of: exercise.id) { _, _ in resetForExercise() }
        .onChange(of: isLocked) { _, locked in
            if !locked { installKeyboardShortcuts() }
        }
    }

    private func submit(_ response: [String: Any]) {
        guard !isLocked else { return }
        // Relinquish shortcuts before grading. A fast response can install the
        // rating keys before SwiftUI delivers the change to isLocked.
        app.keyHandler = nil
        onSubmit(response, Int((Date().timeIntervalSince(startedAt) * 1000).rounded()))
    }

    private func resetForExercise() {
        startedAt = Date()
        let gapCount = max(1, exercise.gaps ?? (exercise.text?.components(separatedBy: "___").count ?? 2) - 1)
        if let savedGaps = initialResponse?["gaps"] as? [String], savedGaps.count == gapCount {
            gaps = savedGaps
        } else {
            gaps = Array(repeating: "", count: gapCount)
        }
        focusedGapIndex = 0
        chosenOption = initialResponse?["choice"] as? String
        if let savedOrder = initialResponse?["order"] as? [String] {
            built = savedOrder
            pool = []
        } else {
            pool = exercise.tiles ?? []
            built = []
        }
        fehlerStart = initialResponse?["start"] as? Int
        fehlerEnd = initialResponse?["end"] as? Int
        fehlerAnchor = fehlerStart
        fehlerDragAnchor = nil
        fehlerHover = nil
        fehlerFix = initialResponse?["fix"] as? String ?? ""
        if let savedCommas = initialResponse?["commas"] as? [Int] {
            commas = Set(savedCommas)
        } else {
            commas = []
        }
        rewriteText = initialResponse?["text"] as? String ?? ""
        gapInsertReq = nil
        insertReq = nil
        collapseFixSelection = false
        focusTrigger += 1

        if !isLocked && exercise.type == "luecke" {
            gapFocusRequest = GapFocusRequest(0)
        } else {
            gapFocusRequest = nil
        }
        installKeyboardShortcuts()
    }

    private func installKeyboardShortcuts() {
        guard !isLocked else { return }
        switch exercise.type {
        case "auswahl":
            app.keyHandler = { event in
                guard !isLocked, !AppModel.isEditingText() else { return false }
                let mods = event.modifierFlags.intersection([.command, .control, .option])
                guard mods.isEmpty, let ch = event.charactersIgnoringModifiers, ch.count == 1,
                      let n = Int(ch), let opts = exercise.options, n >= 1 && n <= opts.count else { return false }
                chosenOption = opts[n - 1]
                submit(["choice": opts[n - 1]])
                return true
            }
        case "satzbau":
            app.keyHandler = { event in
                guard !isLocked, !AppModel.isEditingText() else { return false }
                let mods = event.modifierFlags.intersection([.command, .control, .option])
                guard mods.isEmpty else { return false }
                if event.keyCode == 51 { // Backspace
                    if let last = built.popLast() {
                        pool.append(last)
                        return true
                    }
                    return false
                }
                if event.keyCode == 36 || event.keyCode == 76 { // Return
                    if pool.isEmpty {
                        submit(["order": built + pool])
                        return true
                    }
                    return false
                }
                if let ch = event.charactersIgnoringModifiers, ch.count == 1,
                   let n = Int(ch), n >= 1 && n <= pool.count {
                    let tile = pool.remove(at: n - 1)
                    built.append(tile)
                    return true
                }
                return false
            }
        case "komma":
            app.keyHandler = { event in
                guard !isLocked, !AppModel.isEditingText() else { return false }
                let mods = event.modifierFlags.intersection([.command, .control, .option])
                if mods.isEmpty && (event.keyCode == 36 || event.keyCode == 76) {
                    submit(["commas": Array(commas).sorted()])
                    return true
                }
                return false
            }
        default:
            app.keyHandler = nil
        }
    }

    // MARK: - 1. Lücke

    @ViewBuilder
    private var lueckeBody: some View {
        let parts = (exercise.text ?? "").components(separatedBy: "___")
        FlowLayout(spacing: 5, lineSpacing: 12) {
            ForEach(Array(parts.enumerated()), id: \.offset) { idx, part in
                let trimmedTokens = splitPreservingLeadingSpace(part)
                ForEach(Array(trimmedTokens.enumerated()), id: \.offset) { _, word in
                    Text(word)
                        .font(.system(size: 17.5))
                        .foregroundStyle(Theme.text)
                }
                if idx < parts.count - 1 {
                    if let results = gapResults, idx < results.count {
                        gapResultBadge(results[idx])
                    } else {
                        StyledInlineGapField(
                            text: Binding(
                                get: { idx < gaps.count ? gaps[idx] : "" },
                                set: { val in
                                    if idx < gaps.count { gaps[idx] = val }
                                }
                            ),
                            width: max(92, CGFloat((idx < gaps.count ? gaps[idx].count : 0) + 3) * 10.5),
                            isDisabled: isLocked,
                            focusRequest: gapFocusRequest,
                            gapIndex: idx,
                            insertRequest: gapInsertTarget == idx ? gapInsertReq : nil,
                            onFocusChange: { isFocused in
                                if isFocused { focusedGapIndex = idx }
                            },
                            onSubmit: {
                                if idx < gaps.count - 1 {
                                    gapFocusRequest = GapFocusRequest(idx + 1)
                                } else {
                                    submitLuecke()
                                }
                            },
                            onTab: idx < gaps.count - 1 ? { gapFocusRequest = GapFocusRequest(idx + 1) } : nil,
                            onBacktab: idx > 0 ? { gapFocusRequest = GapFocusRequest(idx - 1) } : nil
                        )
                    }
                }
            }
        }
        .padding(.vertical, 4)

        if !isLocked {
            UmlautBar { ch in
                let i = min(max(0, focusedGapIndex), max(0, gaps.count - 1))
                if i < gaps.count {
                    gapInsertTarget = i
                    gapInsertReq = NativeTextEditor.InsertTextRequest(ch)
                }
            }
            HStack(spacing: 10) {
                Button("Prüfen ↵") { submitLuecke() }
                    .buttonStyle(AppPrimaryButtonStyle())
                    .disabled(gaps.allSatisfy { $0.trimmingCharacters(in: .whitespaces).isEmpty })
                extraActions()
            }
            .padding(.top, 2)
        }
    }

    private func splitPreservingLeadingSpace(_ s: String) -> [String] {
        s.split(whereSeparator: { $0.isWhitespace }).map(String.init)
    }

    @ViewBuilder
    private func gapResultBadge(_ r: GapResult) -> some View {
        let v = aiAccepted ? "richtig" : r.verdict
        HStack(spacing: 4) {
            if v == "richtig" {
                Text(r.given)
                    .fontWeight(.semibold)
                    .foregroundStyle(Theme.ok)
            } else {
                if !r.given.isEmpty {
                    Text(r.given)
                        .foregroundStyle(Theme.bad)
                        .strikethrough()
                }
                Text(r.expected)
                    .fontWeight(.semibold)
                    .foregroundStyle(v == "fast" ? Theme.warn : Theme.ok)
            }
        }
        .font(.system(size: 16.5))
        .padding(.horizontal, 7)
        .padding(.vertical, 2.5)
        .background(
            RoundedRectangle(cornerRadius: 5, style: .continuous)
                .fill(v == "richtig" ? Theme.okSoft : (v == "fast" ? Theme.warnSoft : Theme.badSoft))
        )
    }

    private func submitLuecke() {
        guard !isLocked, !gaps.allSatisfy({ $0.trimmingCharacters(in: .whitespaces).isEmpty }) else { return }
        submit(["gaps": gaps])
    }

    // MARK: - 2. Auswahl

    @ViewBuilder
    private var auswahlBody: some View {
        let displayText = (exercise.text ?? "").replacingOccurrences(of: "___", with: "_____")
        Text(displayText)
            .font(.system(size: 17.5))
            .foregroundStyle(Theme.text)
            .lineSpacing(4)
            .padding(.vertical, 4)

        FlowLayout(spacing: 8, lineSpacing: 8) {
            ForEach(Array((exercise.options ?? []).enumerated()), id: \.offset) { idx, opt in
                let isRight = expectedChoice != nil && opt == expectedChoice
                let isWrong = expectedChoice != nil && opt == chosenOption && opt != expectedChoice
                AuswahlOptionButton(
                    index: idx + 1,
                    title: opt,
                    isRight: isRight,
                    isWrong: isWrong,
                    disabled: isLocked
                ) {
                    guard !isLocked else { return }
                    chosenOption = opt
                    submit(["choice": opt])
                }
            }
        }
        if !isLocked {
            HStack(spacing: 10) {
                extraActions()
            }
        }
    }

    // MARK: - 3. Satzbau

    @ViewBuilder
    private var satzbauBody: some View {
        VStack(alignment: .leading, spacing: 10) {
            FlowLayout(spacing: 6, lineSpacing: 8) {
                if let prefix = exercise.prefix, !prefix.isEmpty {
                    Text(prefix).font(.system(size: 17.5)).foregroundStyle(Theme.text)
                }
                if built.isEmpty {
                    Text("…").font(.system(size: 17.5)).foregroundStyle(Theme.muted)
                } else {
                    ForEach(Array(built.enumerated()), id: \.offset) { idx, tile in
                        SatzbauTileButton(title: tile, placed: true, index: nil, disabled: isLocked) {
                            guard !isLocked else { return }
                            let removed = built.remove(at: idx)
                            pool.append(removed)
                        }
                    }
                }
                if let suffix = exercise.suffix, !suffix.isEmpty {
                    Text(suffix).font(.system(size: 17.5)).foregroundStyle(Theme.text)
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 50, alignment: .leading)
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .strokeBorder(style: StrokeStyle(lineWidth: 1, dash: [5, 4]))
                    .foregroundStyle(Theme.borderStrong)
            )

            if !pool.isEmpty {
                FlowLayout(spacing: 6, lineSpacing: 6) {
                    ForEach(Array(pool.enumerated()), id: \.offset) { idx, tile in
                        SatzbauTileButton(title: tile, placed: false, index: idx + 1, disabled: isLocked) {
                            guard !isLocked else { return }
                            let picked = pool.remove(at: idx)
                            built.append(picked)
                        }
                    }
                }
            }

            if !isLocked {
                Text("Ziffern wählen · Rücktaste nimmt die letzte zurück")
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.muted)
                HStack(spacing: 10) {
                    Button("Prüfen ↵") {
                        submit(["order": built + pool])
                    }
                    .buttonStyle(AppPrimaryButtonStyle())
                    extraActions()
                }
            }
        }
    }

    // MARK: - 4. Fehler

    @ViewBuilder
    private var fehlerBody: some View {
        let words = exercise.words ?? []
        VStack(alignment: .leading, spacing: 10) {
            FlowLayout(spacing: 4, lineSpacing: 8) {
                ForEach(Array(words.enumerated()), id: \.offset) { idx, w in
                    FehlerWordChip(
                        word: w,
                        selected: isWordSelected(idx),
                        hovered: !isLocked && fehlerHover == idx,
                        verdict: gradedVerdict
                    )
                    .background(
                        GeometryReader { geo in
                            Color.clear.preference(
                                key: FehlerWordFramesKey.self,
                                value: [idx: geo.frame(in: .named("fehlerWords"))]
                            )
                        }
                    )
                }
            }
            .coordinateSpace(name: "fehlerWords")
            .onPreferenceChange(FehlerWordFramesKey.self) { frames in
                fehlerWordFrames = frames
            }
            .overlay {
                FehlerWordSelector(
                    frames: fehlerWordFrames,
                    enabled: !isLocked,
                    onHover: { fehlerHover = $0 },
                    onPress: { idx, extend in
                        if extend, let existing = fehlerAnchor {
                            fehlerDragAnchor = existing
                        } else {
                            fehlerDragAnchor = idx
                            fehlerAnchor = idx
                        }
                        applyFehlerRange(fehlerDragAnchor ?? idx, idx, words: words)
                    },
                    onDrag: { idx in
                        guard let anchor = fehlerDragAnchor else { return }
                        applyFehlerRange(anchor, idx, words: words)
                    },
                    onRelease: {
                        fehlerDragAnchor = nil
                        DispatchQueue.main.async { fixFieldFocused = true }
                    }
                )
            }

            if let s = fehlerStart, let e = fehlerEnd, s <= e, e < words.count {
                let marked = words[s...e].joined(separator: " ")
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 4) {
                        Text("Korrektur für").font(.system(size: 13)).foregroundStyle(Theme.muted)
                        Text(marked).font(.system(size: 13, weight: .semibold)).foregroundStyle(Theme.text)
                    }
                    TextField("Korrektur", text: $fehlerFix)
                        .textFieldStyle(AppTextFieldStyle())
                        .frame(maxWidth: 340)
                        .disabled(isLocked)
                        .focused($fixFieldFocused)
                        .onChange(of: fixFieldFocused) { _, focused in
                            if focused && collapseFixSelection {
                                collapseFixSelection = false
                                UmlautBar.collapseFocusedSelectionToEnd()
                            }
                        }
                        .onSubmit { submitFehler() }
                    if !isLocked {
                        UmlautBar { ch in
                            if fixFieldFocused && UmlautBar.insertIntoFocusedTextView(ch) {
                                return
                            }
                            fehlerFix += ch
                            if fixFieldFocused {
                                UmlautBar.collapseFocusedSelectionToEnd()
                            } else {
                                collapseFixSelection = true
                                fixFieldFocused = true
                            }
                        }
                    }
                }
                .padding(.top, 2)
            }

            if !isLocked {
                HStack(spacing: 10) {
                    Button("Prüfen ↵") { submitFehler() }
                        .buttonStyle(AppPrimaryButtonStyle())
                        .disabled(fehlerStart == nil)
                    if exercise.no_error != false {
                        Button("Kein Fehler") {
                            submit([:])
                        }
                        .buttonStyle(AppSecondaryButtonStyle())
                    }
                    extraActions()
                }
                .padding(.top, 2)
            }
        }
    }

    private func isWordSelected(_ idx: Int) -> Bool {
        guard let s = fehlerStart, let e = fehlerEnd else { return false }
        return idx >= s && idx <= e
    }

    private func applyFehlerRange(_ a: Int, _ b: Int, words: [String]) {
        let s = min(a, b)
        let e = max(a, b)
        guard s >= 0, e < words.count else { return }
        if fehlerStart == s && fehlerEnd == e { return }
        fehlerStart = s
        fehlerEnd = e
        let marked = words[s...e].joined(separator: " ")
        fehlerFix = marked.trimmingCharacters(in: CharacterSet.alphanumerics.inverted)
    }

    private func submitFehler() {
        guard !isLocked, let s = fehlerStart, let e = fehlerEnd else { return }
        submit(["start": s, "end": e, "fix": fehlerFix])
    }

    // MARK: - 5. Komma

    @ViewBuilder
    private var kommaBody: some View {
        let words = exercise.words ?? []
        VStack(alignment: .leading, spacing: 12) {
            FlowLayout(spacing: 2, lineSpacing: 10) {
                ForEach(Array(words.enumerated()), id: \.offset) { idx, w in
                    Text(w).font(.system(size: 17.5)).foregroundStyle(Theme.text)
                    if idx < words.count - 1 {
                        let on = commas.contains(idx)
                        KommaSlotButton(isOn: on, disabled: isLocked, word: w) {
                            guard !isLocked else { return }
                            if on { commas.remove(idx) } else { commas.insert(idx) }
                        }
                    }
                }
            }
            if !isLocked {
                HStack(spacing: 10) {
                    Button("Prüfen ↵") {
                        submit(["commas": Array(commas).sorted()])
                    }
                    .buttonStyle(AppPrimaryButtonStyle())
                    extraActions()
                }
            }
        }
    }

    // MARK: - 6. Umformen

    @ViewBuilder
    private var umformenBody: some View {
        VStack(alignment: .leading, spacing: 10) {
            PromptBox {
                Text(exercise.source ?? "")
                    .font(.system(size: 16.5))
                    .foregroundStyle(Theme.text)
                    .textSelection(.enabled)
            }
            StyledTextEditor(
                text: $rewriteText,
                placeholder: "Umgeformter Satz …",
                minHeight: 72,
                isDisabled: isLocked,
                submitOnEnter: true,
                submitOnCmdEnter: true,
                focusTrigger: focusTrigger,
                insertRequest: insertReq,
                onSubmit: submitUmformen
            )
            if !isLocked {
                UmlautBar { ch in
                    insertReq = NativeTextEditor.InsertTextRequest(ch)
                }
                HStack(spacing: 10) {
                    Button("Prüfen ↵") { submitUmformen() }
                        .buttonStyle(AppPrimaryButtonStyle())
                        .disabled(rewriteText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    extraActions()
                }
                .padding(.top, 2)
            }
        }
    }

    private func submitUmformen() {
        guard !isLocked, !rewriteText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        submit(["text": rewriteText])
    }
}

// MARK: - Tactile Interactive Subviews

private struct AuswahlOptionButton: View {
    let index: Int
    let title: String
    let isRight: Bool
    let isWrong: Bool
    let disabled: Bool
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                Text("\(index)")
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(Theme.muted.opacity(0.75))
                Text(title)
                    .font(.system(size: 16, weight: .medium))
                    .foregroundStyle(Theme.text)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 8.5)
            .background(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .fill(isRight ? Theme.okSoft : (isWrong ? Theme.badSoft : Theme.panel))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .stroke(
                        isRight ? Theme.ok : (isWrong ? Theme.bad : (hovered && !disabled ? Theme.accent : Theme.borderStrong)),
                        lineWidth: (isRight || isWrong) ? 1.6 : 1
                    )
            )
            .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .hoverCursor(!disabled) { hovered = $0 }
    }
}

private struct SatzbauTileButton: View {
    let title: String
    let placed: Bool
    let index: Int?
    let disabled: Bool
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                if let index {
                    Text("\(index)")
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.muted.opacity(0.75))
                }
                Text(title)
                    .font(.system(size: 15.5, weight: .medium))
                    .foregroundStyle(Theme.text)
            }
            .padding(.horizontal, 11)
            .padding(.vertical, 5.5)
            .background(
                RoundedRectangle(cornerRadius: 7, style: .continuous)
                    .fill(placed ? Theme.accentSoft : Theme.panel)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 7, style: .continuous)
                    .stroke(
                        placed || (hovered && !disabled) ? Theme.accent : Theme.borderStrong,
                        lineWidth: 1
                    )
            )
            .contentShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .hoverCursor(!disabled) { hovered = $0 }
    }
}

private struct FehlerWordFramesKey: PreferenceKey {
    static var defaultValue: [Int: CGRect] = [:]
    static func reduce(value: inout [Int: CGRect], nextValue: () -> [Int: CGRect]) {
        value.merge(nextValue()) { _, new in new }
    }
}

/// Mouse handling for the Fehler word row, laid over the chips: a click marks one word, dragging marks
/// every word between press and pointer (also across line breaks and past the row's edges), Shift-click
/// extends from the last anchor. AppKit delivers the whole mouseDown → mouseDragged → mouseUp sequence to
/// this view, so the drag can't get lost between chips. `frames` are in the row's own coordinate space
/// (top-left origin, matching this flipped view). Also owns hover and the pointing-hand cursor, since the
/// chips underneath no longer receive the pointer.
private struct FehlerWordSelector: NSViewRepresentable {
    var frames: [Int: CGRect]
    var enabled: Bool
    var onHover: (Int?) -> Void
    var onPress: (_ index: Int, _ extend: Bool) -> Void
    var onDrag: (_ index: Int) -> Void
    var onRelease: () -> Void

    func makeNSView(context: Context) -> SelectorView { SelectorView() }

    func updateNSView(_ view: SelectorView, context: Context) {
        view.onHover = onHover
        view.onPress = onPress
        view.onDrag = onDrag
        view.onRelease = onRelease
        view.frames = frames
        view.enabled = enabled
    }

    final class SelectorView: NSView {
        var onHover: (Int?) -> Void = { _ in }
        var onPress: (Int, Bool) -> Void = { _, _ in }
        var onDrag: (Int) -> Void = { _ in }
        var onRelease: () -> Void = {}
        var frames: [Int: CGRect] = [:] {
            didSet { if frames != oldValue { window?.invalidateCursorRects(for: self) } }
        }
        var enabled = true {
            didSet {
                guard enabled != oldValue else { return }
                if !enabled { dragging = false; setHover(nil) }
                window?.invalidateCursorRects(for: self)
            }
        }
        private var dragging = false
        private var hovered: Int?

        override var isFlipped: Bool { true }
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
        override func hitTest(_ point: NSPoint) -> NSView? { enabled ? super.hitTest(point) : nil }

        override func resetCursorRects() {
            guard enabled else { return }
            for rect in frames.values { addCursorRect(rect, cursor: .pointingHand) }
        }

        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            for area in trackingAreas { removeTrackingArea(area) }
            addTrackingArea(NSTrackingArea(
                rect: .zero,
                options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
                owner: self
            ))
        }

        override func mouseMoved(with event: NSEvent) {
            guard enabled else { return }
            setHover(index(at: location(of: event), nearest: false))
        }

        override func mouseExited(with event: NSEvent) { setHover(nil) }

        override func mouseDown(with event: NSEvent) {
            guard enabled, let idx = index(at: location(of: event), nearest: false) else {
                dragging = false
                return
            }
            dragging = true
            onPress(idx, event.modifierFlags.contains(.shift))
        }

        override func mouseDragged(with event: NSEvent) {
            guard dragging, let idx = index(at: location(of: event), nearest: true) else { return }
            onDrag(idx)
        }

        override func mouseUp(with event: NSEvent) {
            guard dragging else { return }
            dragging = false
            onRelease()
            setHover(index(at: location(of: event), nearest: false))
        }

        private func location(of event: NSEvent) -> CGPoint {
            convert(event.locationInWindow, from: nil)
        }

        private func setHover(_ idx: Int?) {
            guard idx != hovered else { return }
            hovered = idx
            onHover(idx)
        }

        /// The word under `point`; gaps between chips (4 pt) and half the line gap count as the
        /// neighbouring word. With `nearest`, the closest line first, then the closest word on it, so
        /// dragging past a line's end selects up to its last word.
        private func index(at point: CGPoint, nearest: Bool) -> Int? {
            func gap(_ v: CGFloat, _ lo: CGFloat, _ hi: CGFloat) -> CGFloat { v < lo ? lo - v : (v > hi ? v - hi : 0) }
            var best: (idx: Int, dy: CGFloat, dx: CGFloat)?
            for (idx, rect) in frames {
                let dy = gap(point.y, rect.minY, rect.maxY)
                let dx = gap(point.x, rect.minX, rect.maxX)
                if let b = best, (b.dy, b.dx, b.idx) <= (dy, dx, idx) { continue }
                best = (idx, dy, dx)
            }
            guard let best else { return nil }
            return nearest || (best.dy <= 4 && best.dx <= 4) ? best.idx : nil
        }
    }
}

private struct FehlerWordChip: View {
    let word: String
    let selected: Bool
    let hovered: Bool
    let verdict: String?

    var body: some View {
        let bg: Color = {
            guard selected else { return hovered ? Theme.hover : .clear }
            if let v = verdict {
                return v == "richtig" ? Theme.okSoft : Theme.badSoft
            }
            return Theme.accentSoft
        }()
        let border: Color = {
            if selected {
                if let v = verdict { return v == "richtig" ? Theme.ok : Theme.bad }
                return Theme.accent
            }
            return hovered ? Theme.borderStrong : .clear
        }()

        Text(word)
            .font(.system(size: 17.5))
            .foregroundStyle(Theme.text)
            .padding(.horizontal, 6)
            .padding(.vertical, 3)
            .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(bg))
            .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).stroke(border, lineWidth: selected ? 1.3 : 1))
    }
}

private struct KommaSlotButton: View {
    let isOn: Bool
    let disabled: Bool
    let word: String
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            Text(isOn ? "," : " ")
                .font(.system(size: 18, weight: .heavy))
                .foregroundStyle(Theme.accent)
                .frame(width: 17, height: 26)
                .background(
                    RoundedRectangle(cornerRadius: 4, style: .continuous)
                        .fill(isOn || (hovered && !disabled) ? Theme.accentSoft : .clear)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 4, style: .continuous)
                        .stroke(
                            isOn || (hovered && !disabled) ? Theme.accent : Theme.border.opacity(0.65),
                            style: StrokeStyle(lineWidth: 1, dash: isOn ? [] : [2, 2])
                        )
                )
                .contentShape(RoundedRectangle(cornerRadius: 4, style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .hoverCursor(!disabled) { hovered = $0 }
        .help("Komma nach „\(word)“")
    }
}
