import SwiftUI
import AppKit

/// Runs through a batch of form items (`verb`, `nomen`, or 1–3 gap cloze incl. custom cards).
struct FormRoundView: View {
    @EnvironmentObject var app: AppModel
    let items: [FormItem]
    let onDone: () -> Void
    var onCountsRefresh: (() -> Void)? = nil
    var onAnswered: ((Int64, [FormItem], Int) -> Void)? = nil
    var onUndoRequest: (() -> Void)? = nil
    /// An automatic card was thrown away; earlier steps may still show it, so they can't be undone any more.
    var onDiscarded: (() -> Void)? = nil

    @State private var index: Int
    @State private var praet = ""
    @State private var part = ""
    @State private var aux = ""
    @State private var chosenArt = ""
    @State private var plural = ""
    @State private var gaps: [String] = [""]
    @State private var focusedField = 0
    @State private var gapFocusRequest: GapFocusRequest?
    @State private var gapInsertReq: NativeTextEditor.InsertTextRequest?
    @State private var gapInsertTarget = 0
    @State private var startedAt = Date()

    @State private var submitting = false
    @State private var result: FormAnswerResponse?
    @State private var currentRating = 3
    @State private var ratingBusy = false
    @State private var typoMessage: String?

    @FocusState private var fieldFocus: Int?
    @State private var collapseFieldSelection = false

    init(
        items: [FormItem],
        initialIndex: Int = 0,
        onDone: @escaping () -> Void,
        onCountsRefresh: (() -> Void)? = nil,
        onAnswered: ((Int64, [FormItem], Int) -> Void)? = nil,
        onUndoRequest: (() -> Void)? = nil,
        onDiscarded: (() -> Void)? = nil
    ) {
        self.items = items
        self.onDone = onDone
        self.onCountsRefresh = onCountsRefresh
        self.onAnswered = onAnswered
        self.onUndoRequest = onUndoRequest
        self.onDiscarded = onDiscarded
        _index = State(initialValue: min(max(0, initialIndex), max(0, items.count - 1)))
    }

    var body: some View {
        Group {
            if !items.isEmpty {
                let f = items[min(index, items.count - 1)]
                VStack(alignment: .leading, spacing: 14) {
                    PanelCard {
                        VStack(alignment: .leading, spacing: 12) {
                            Text(metaLine(f))
                                .font(.system(size: 12.5, weight: .semibold))
                                .foregroundStyle(Theme.muted)

                            formInputs(f)
                                .id("\(index)-\(f.id)")

                            if result == nil {
                                UmlautBar { ch in insertUmlaut(ch, for: f) }
                                HStack {
                                    Button("Prüfen ↵") { submit(f) }
                                        .buttonStyle(AppPrimaryButtonStyle())
                                        .disabled(submitting || !canSubmit(f))
                                }
                                .padding(.top, 2)
                            }
                        }
                    }

                    if let res = result {
                        feedbackPanel(f, res)
                    }
                }
            }
        }
        .onAppear { prepareCurrent() }
        .onChange(of: fieldFocus) { _, v in
            if v != nil && collapseFieldSelection {
                collapseFieldSelection = false
                UmlautBar.collapseFocusedSelectionToEnd()
            }
        }
    }

    private func metaLine(_ f: FormItem) -> String {
        let area = f.auto == true ? "Ausdruck" : (f.set == "wortschatz" ? "Eigene Karten" : "Formen")
        let state = (f.is_new == true) ? "neu" : ((f.learning == true) ? "Lernschritt" : "Wiederholung")
        return [area, state, TextUtilities.formatDueDays(f.due_days)]
            .compactMap { $0 }
            .joined(separator: " · ")
    }

    @ViewBuilder
    private func formInputs(_ f: FormItem) -> some View {
        let locked = result != nil || submitting
        if f.kind == "verb" {
            PromptBox {
                Text(f.inf ?? "").font(.system(size: 17, weight: .medium))
            }
            HStack(spacing: 12) {
                labeledInput("Präteritum (er/sie/es)", text: $praet, tag: 0, locked: locked) { fieldFocus = 1 }
                labeledInput("Partizip II", text: $part, tag: 1, locked: locked) { fieldFocus = 2 }
                labeledInput("Hilfsverb", text: $aux, placeholder: "hat / ist", tag: 2, locked: locked) { submit(f) }
            }
        } else if f.kind == "nomen" {
            PromptBox {
                HStack(spacing: 6) {
                    Text(f.wort ?? "").font(.system(size: 17, weight: .medium))
                    if let bed = f.bedeutung, !bed.isEmpty {
                        Text("(\(bed))").font(Theme.Typography.body).foregroundStyle(Theme.muted)
                    }
                }
            }
            HStack(spacing: 8) {
                ForEach(Array(["der", "die", "das"].enumerated()), id: \.offset) { idx, art in
                    FormArticleButton(
                        index: idx + 1,
                        title: art,
                        selected: chosenArt == art,
                        disabled: locked
                    ) {
                        guard !locked else { return }
                        chosenArt = art
                        fieldFocus = 0
                    }
                }
            }
            labeledInput("Plural (– wenn es keinen gibt)", text: $plural, tag: 0, locked: locked) { submit(f) }
                .frame(maxWidth: 320)
        } else {
            if let en = f.englisch, !en.isEmpty {
                Text(en)
                    .font(.system(size: 15))
                    .foregroundStyle(Theme.muted)
            }
            let parts = (f.satz ?? "___").components(separatedBy: "___")
            FlowLayout(spacing: 5, lineSpacing: 12) {
                ForEach(Array(parts.enumerated()), id: \.offset) { idx, partText in
                    ForEach(Array(partText.split(whereSeparator: { $0.isWhitespace }).enumerated()), id: \.offset) { _, word in
                        Text(String(word)).font(.system(size: 17.5)).foregroundStyle(Theme.text)
                    }
                    if idx < parts.count - 1 {
                        let isPrepPair = f.set != "wortschatz" && gaps.count == 2
                        StyledInlineGapField(
                            text: Binding(
                                get: { idx < gaps.count ? gaps[idx] : "" },
                                set: { newVal in
                                    if idx < gaps.count { gaps[idx] = newVal }
                                }
                            ),
                            width: max(96, CGFloat((idx < gaps.count ? gaps[idx].count : 0) + 3) * 10.5),
                            isDisabled: locked,
                            focusRequest: gapFocusRequest,
                            gapIndex: idx,
                            insertRequest: gapInsertTarget == idx ? gapInsertReq : nil,
                            advanceOnSpace: isPrepPair && idx == 0,
                            onFocusChange: { isFocused in
                                if isFocused { focusedField = idx }
                            },
                            onSubmit: {
                                if idx < gaps.count - 1 {
                                    gapFocusRequest = GapFocusRequest(idx + 1)
                                } else {
                                    submit(f)
                                }
                            },
                            onTab: idx < gaps.count - 1 ? { gapFocusRequest = GapFocusRequest(idx + 1) } : nil,
                            onBacktab: idx > 0 ? { gapFocusRequest = GapFocusRequest(idx - 1) } : nil,
                            onBackspaceWhenEmpty: (isPrepPair && idx == 1) ? { gapFocusRequest = GapFocusRequest(0) } : nil,
                            onSpaceAdvance: (isPrepPair && idx == 0) ? { gapFocusRequest = GapFocusRequest(1) } : nil
                        )
                    }
                }
            }
            .padding(.vertical, 4)
        }
    }

    private func labeledInput(
        _ label: String,
        text: Binding<String>,
        placeholder: String = "",
        tag: Int,
        locked: Bool,
        onCommit: @escaping () -> Void
    ) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(label).font(.system(size: 13.5, weight: .medium)).foregroundStyle(Theme.text)
            TextField(placeholder, text: text)
                .textFieldStyle(AppTextFieldStyle())
                .disabled(locked)
                .focused($fieldFocus, equals: tag)
                .onChange(of: fieldFocus) { _, v in if let v { focusedField = v } }
                .onSubmit(onCommit)
        }
    }

    private func feedbackPanel(_ f: FormItem, _ res: FormAnswerResponse) -> some View {
        let wrongFields = res.fields.filter { !$0.ok }
        let verdictColor: Color = res.verdict == "richtig" ? Theme.ok : (res.verdict == "fast" ? Theme.warn : Theme.bad)
        let verdictLabel = res.verdict == "richtig" ? "Richtig" : (res.verdict == "fast" ? "Fast richtig" : "Leider falsch")

        return PanelCard {
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Text(verdictLabel)
                        .font(.system(size: 16.5, weight: .bold))
                        .foregroundStyle(verdictColor)
                    Spacer()
                    if f.auto == true {
                        Button("Karte verwerfen") { discard(f, attemptID: res.attempt_id) }
                            .buttonStyle(AppGhostButtonStyle(compact: true, tint: Theme.muted))
                            .disabled(ratingBusy)
                    }
                }

                if !wrongFields.isEmpty && res.fields.count > 1 {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(wrongFields) { wf in
                            HStack(spacing: 6) {
                                Text("\(wf.label):").foregroundStyle(Theme.muted)
                                Text(wf.given.trimmingCharacters(in: .whitespaces).isEmpty ? "leer" : wf.given)
                                    .foregroundStyle(Theme.bad)
                                    .strikethrough()
                                Text("→").foregroundStyle(Theme.muted)
                                Text(wf.expected)
                                    .foregroundStyle(Theme.ok)
                                    .fontWeight(.semibold)
                            }
                            .font(.system(size: 14.5))
                        }
                    }
                }

                SectionLabel("Lösung")
                HStack(spacing: 6) {
                    Text(res.solution).font(.system(size: 16.5)).textSelection(.enabled)
                    SpeakButton(text: res.solution)
                }

                if let hint = res.hinweis, !hint.isEmpty {
                    Text(hint).font(Theme.Typography.secondary).foregroundStyle(Theme.muted)
                }

                if res.archived == true {
                    HStack(spacing: 4) {
                        Text("Sicher gelernt – aus „Eigene Karten“ ausgesetzt.")
                            .font(.system(size: 13))
                            .foregroundStyle(Theme.muted)
                        Button("Bearbeiten") { app.navigate(to: .wortschatz) }
                            .buttonStyle(AppGhostButtonStyle(compact: true))
                    }
                }

                if let typoMessage {
                    Text(typoMessage).font(.system(size: 13)).foregroundStyle(Theme.muted)
                } else if res.verdict == "falsch" {
                    Button("Nur ein Tippfehler – als richtig werten") {
                        overrideTypo(attemptID: res.attempt_id)
                    }
                    .buttonStyle(AppGhostButtonStyle(compact: true))
                }

                RatingBarView(
                    intervals: res.intervals,
                    suggested: currentRating,
                    disabled: ratingBusy
                ) { r in
                    chooseRating(r, attemptID: res.attempt_id)
                }
            }
        }
    }

    // MARK: - Logic

    private func prepareCurrent() {
        guard index < items.count else {
            onDone()
            return
        }
        let f = items[index]
        praet = ""
        part = ""
        aux = ""
        chosenArt = ""
        plural = ""
        let nGaps = max(1, (f.satz ?? "___").components(separatedBy: "___").count - 1)
        gaps = Array(repeating: "", count: nGaps)
        focusedField = 0
        gapInsertReq = nil
        collapseFieldSelection = false
        startedAt = Date()
        submitting = false
        result = nil
        currentRating = 3
        ratingBusy = false
        typoMessage = nil

        if f.kind == "verb" {
            gapFocusRequest = nil
            Task { @MainActor in
                await Task.yield()
                fieldFocus = 0
                try? await Task.sleep(nanoseconds: 40_000_000)
                if result == nil && !submitting && !AppModel.isEditingText() {
                    fieldFocus = 0
                }
            }
        } else if f.kind == "nomen" {
            gapFocusRequest = nil
        } else {
            gapFocusRequest = GapFocusRequest(0)
        }
        installKeyboard(for: f)
    }

    private func installKeyboard(for f: FormItem) {
        app.keyHandler = { event in
            let mods = event.modifierFlags.intersection([.command, .control, .option])
            guard mods.isEmpty else { return false }

            // Before answer: 1–3 picks article for nomen even when plural field is focused.
            if result == nil && f.kind == "nomen",
               let ch = event.charactersIgnoringModifiers, ch.count == 1,
               let n = Int(ch), (1...3).contains(n) {
                let arts = ["der", "die", "das"]
                chosenArt = arts[n - 1]
                fieldFocus = 0
                return true
            }

            // After answer: Enter continues, 1–4 overrides rating.
            if let res = result {
                if event.keyCode == 36 || event.keyCode == 76 {
                    chooseRating(currentRating, attemptID: res.attempt_id)
                    return true
                }
                if !AppModel.isEditingText(),
                   let ch = event.charactersIgnoringModifiers, ch.count == 1,
                   let n = Int(ch), (1...4).contains(n) {
                    chooseRating(n, attemptID: res.attempt_id)
                    return true
                }
            }
            return false
        }
    }

    private func insertUmlaut(_ ch: String, for f: FormItem) {
        if f.kind == "verb" {
            let target = min(max(0, focusedField), 2)
            if fieldFocus == target && UmlautBar.insertIntoFocusedTextView(ch) {
                return
            }
            switch target {
            case 0: praet += ch
            case 1: part += ch
            default: aux += ch
            }
            if fieldFocus == target {
                UmlautBar.collapseFocusedSelectionToEnd()
            } else {
                collapseFieldSelection = true
                fieldFocus = target
            }
        } else if f.kind == "nomen" {
            if fieldFocus == 0 && UmlautBar.insertIntoFocusedTextView(ch) {
                return
            }
            plural += ch
            if fieldFocus == 0 {
                UmlautBar.collapseFocusedSelectionToEnd()
            } else {
                collapseFieldSelection = true
                fieldFocus = 0
            }
        } else {
            let i = min(max(0, focusedField), max(0, gaps.count - 1))
            if i < gaps.count {
                gapInsertTarget = i
                gapInsertReq = NativeTextEditor.InsertTextRequest(ch)
            }
        }
    }

    private func canSubmit(_ f: FormItem) -> Bool {
        switch f.kind {
        case "verb":
            return ![praet, part, aux].allSatisfy { $0.trimmingCharacters(in: .whitespaces).isEmpty }
        case "nomen":
            return !chosenArt.isEmpty
        default:
            return !gaps.allSatisfy { $0.trimmingCharacters(in: .whitespaces).isEmpty }
        }
    }

    private func submit(_ f: FormItem) {
        guard result == nil, !submitting else { return }
        if f.kind == "nomen" && chosenArt.isEmpty {
            app.showToast("Bitte zuerst der, die oder das wählen (Tasten 1–3)")
            return
        }
        guard canSubmit(f) else { return }
        submitting = true
        fieldFocus = nil
        NSApp.keyWindow?.makeFirstResponder(nil)

        let ms = Int((Date().timeIntervalSince(startedAt) * 1000).rounded())
        var answerPayload: [String: Any] = [:]
        switch f.kind {
        case "verb":
            answerPayload = ["praet": praet, "part": part, "aux": aux]
        case "nomen":
            answerPayload = ["art": chosenArt, "plural": plural]
        default:
            if gaps.count > 1 {
                answerPayload = ["gaps": gaps]
            } else {
                answerPayload = ["text": gaps.first ?? ""]
            }
        }

        Task { [weak app] in
            guard let app else { return }
            do {
                let res: FormAnswerResponse = try await app.api.postJSONObject(
                    "/api/forms/answer",
                    object: ["form_id": f.id, "answer": answerPayload, "ms": ms]
                )
                result = res
                currentRating = res.rating
                onCountsRefresh?()
                onAnswered?(res.attempt_id, items, index)
            } catch {
                app.showToast(error.localizedDescription)
            }
            submitting = false
        }
    }

    private func overrideTypo(attemptID: Int64) {
        Task {
            do {
                let r: FormNextIntervalResponse = try await app.api.post("/api/forms/override", body: ["attempt_id": attemptID])
                currentRating = 3
                typoMessage = "Als richtig gewertet · nächste Wiederholung: \(r.next ?? "")"
                onCountsRefresh?()
                if let undo = onUndoRequest {
                    app.showToast("Als richtig gewertet", action: ToastAction(label: "Rückgängig (⌃Z)") { undo() })
                }
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }

    /// Takes the answer back (it says nothing about the learner) and deletes the card for good.
    private func discard(_ f: FormItem, attemptID: Int64) {
        guard !ratingBusy, let id = f.id.split(separator: ":").last else { return }
        ratingBusy = true
        Task {
            do {
                let _: OKResponse = try await app.api.post("/api/forms/undo", body: ["attempt_id": attemptID])
                let _: OKResponse = try await app.api.delete("/api/vocab/\(id)")
                app.cachedVocab = nil
                onDiscarded?()
                onCountsRefresh?()
                app.showToast("Karte verworfen")
                goOn()
            } catch {
                ratingBusy = false
                app.showToast(error.localizedDescription)
            }
        }
    }

    private func chooseRating(_ rating: Int, attemptID: Int64) {
        guard !ratingBusy else { return }
        if rating == currentRating {
            advance(rating: rating)
            return
        }
        ratingBusy = true
        Task {
            do {
                struct Req: Encodable { let attempt_id: Int64; let rating: Int }
                let _: FormNextIntervalResponse = try await app.api.post("/api/forms/rate", body: Req(attempt_id: attemptID, rating: rating))
                currentRating = rating
                onCountsRefresh?()
                advance(rating: rating)
            } catch {
                ratingBusy = false
                app.showToast(error.localizedDescription)
            }
        }
    }

    private func advance(rating: Int) {
        ratingBusy = true
        let undoAction = onUndoRequest.map { undo in
            ToastAction(label: "Rückgängig (⌃Z)") { undo() }
        }
        app.showToast("Bewertet: \(AppConstants.ratingLabels[rating] ?? "")", action: undoAction)
        goOn()
    }

    private func goOn() {
        if index + 1 >= items.count {
            app.keyHandler = nil
            onDone()
        } else {
            index += 1
            prepareCurrent()
        }
    }
}

private struct FormArticleButton: View {
    let index: Int
    let title: String
    let selected: Bool
    let disabled: Bool
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                Text("\(index)")
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.muted.opacity(0.75))
                Text(title)
                    .font(.system(size: 16, weight: .medium))
                    .foregroundStyle(Theme.text)
            }
            .padding(.horizontal, 15)
            .padding(.vertical, 8.5)
            .background(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .fill(selected ? Theme.accentSoft : Theme.panel)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .stroke(
                        selected || (hovered && !disabled) ? Theme.accent : Theme.borderStrong,
                        lineWidth: selected ? 1.6 : 1
                    )
            )
            .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .hoverCursor(!disabled) { hovered = $0 }
    }
}
