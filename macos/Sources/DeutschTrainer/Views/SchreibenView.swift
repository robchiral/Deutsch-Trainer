import SwiftUI

struct SchreibenView: View {
    @EnvironmentObject var app: AppModel
    let initialTab: SchreibenTab?
    let writingID: Int64?
    let sentenceID: Int64?

    var body: some View {
        if let writingID {
            WritingDetailView(id: writingID)
        } else if let sentenceID {
            SentenceDetailView(id: sentenceID)
        } else {
            let tab = initialTab ?? (app.loadWriteDraft() != nil ? .texte : .saetze)
            if tab == .texte {
                SchreibenTexteView()
            } else {
                SchreibenSaetzeView(initialItem: nil)
            }
        }
    }
}

// MARK: - Shared Redemittel Chips

struct RedemittelChipsView: View {
    let phrases: [String]
    let draftText: String
    var optionalLabel: Bool = false

    var body: some View {
        if !phrases.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                if optionalLabel {
                    Text("Redemittel (optional)")
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.muted)
                }
                FlowLayout(spacing: 6, lineSpacing: 6) {
                    ForEach(phrases, id: \.self) { phrase in
                        let used = TextUtilities.phraseUsed(in: draftText, phrase: phrase)
                        Text(phrase)
                            .font(.system(size: 13.5))
                            .foregroundStyle(used ? Theme.ok : Theme.accent)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 3.5)
                            .background(Capsule().fill(used ? Theme.okSoft : Theme.panel))
                            .overlay(
                                Capsule().stroke(used ? Theme.ok.opacity(0.32) : Theme.accent.opacity(0.24), lineWidth: 1)
                            )
                    }
                }
            }
        }
    }
}

// MARK: - Schreiben → Sätze

struct SchreibenSaetzeView: View {
    @EnvironmentObject var app: AppModel
    let initialItem: SavedSentenceDraft?

    private static let sentenceKinds = ["ausdruck", "anfang", "reaktion"]
    private static let modeButtons: [(String, String, String)] = [
        ("auto", "Zufällig", "Wechselt durch alle drei Übungsarten"),
        ("ausdruck", "Ausdruck", "2–3 Sätze mit passenden Wendungen"),
        ("anfang", "Satzanfang", "Satzanfang zu 2–4 Sätzen weiterführen"),
        ("reaktion", "Reaktion", "2–4 Sätze auf eine Nachricht antworten"),
    ]

    @State private var cefr: String = UserDefaults.standard.string(forKey: "schreiben-niveau") ?? "B2"
    @State private var sentences: [SentenceSummary] = []
    @State private var topicInput = ""
    @State private var generating = false
    @State private var genError: Error?

    @State private var activeDraft: SavedSentenceDraft?
    @State private var answerText = ""
    @State private var insertReq: NativeTextEditor.InsertTextRequest?
    @State private var focusTrigger = 0
    @State private var grading = false
    @State private var submittedResult: SentenceGradeResponse?
    @State private var submittedAnswer = ""
    @State private var recheckBusy = false

    @State private var confirmDiscardAction: (() -> Void)?
    @State private var deleteTarget: SentenceSummary?

    var body: some View {
        PageContainer { width in
            let sub = sentences.isEmpty ? "" : "\(sentences.count) \(sentences.count == 1 ? "Übung" : "Übungen")"
            PageHeader("Schreiben", subtitle: sub) {
                SegmentedTabs(
                    options: SchreibenTab.allCases.map { ($0, $0.label) },
                    selection: Binding(
                        get: { SchreibenTab.saetze },
                        set: { tab in app.navigate(to: .schreiben(tab: tab)) }
                    )
                )
            } trailing: {
                CEFRPicker(selection: $cefr)
            }

            if width >= 840 {
                HStack(alignment: .top, spacing: 16) {
                    mainColumn.frame(maxWidth: .infinity)
                    historyPanel.frame(width: min(350, max(280, width * 0.31)))
                }
            } else {
                VStack(alignment: .leading, spacing: 16) {
                    mainColumn
                    historyPanel
                }
            }
        }
        .onAppear {
            cefr = app.savedString("schreiben-niveau", default: "B2")
            if let initItem = initialItem {
                activateDraft(initItem)
            } else if let saved = app.loadSentenceDraft() {
                activateDraft(saved)
            }
        }
        .onChange(of: cefr) { _, v in app.saveString(v, forKey: "schreiben-niveau") }
        .task { await refreshList() }
        .alert("Aktuellen Entwurf verwerfen?", isPresented: Binding(get: { confirmDiscardAction != nil }, set: { if !$0 { confirmDiscardAction = nil } })) {
            Button("Abbrechen", role: .cancel) { confirmDiscardAction = nil }
            Button("Verwerfen", role: .destructive) {
                let run = confirmDiscardAction
                confirmDiscardAction = nil
                run?()
            }
        }
        .alert("Diese Übung löschen?", isPresented: Binding(get: { deleteTarget != nil }, set: { if !$0 { deleteTarget = nil } })) {
            Button("Abbrechen", role: .cancel) { deleteTarget = nil }
            Button("Löschen", role: .destructive) {
                if let item = deleteTarget { deleteSentence(item) }
                deleteTarget = nil
            }
        }
    }

    private var mainColumn: some View {
        VStack(alignment: .leading, spacing: 16) {
            PanelCard {
                Text("Neue Übung").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                HStack(spacing: 8) {
                    ForEach(Self.modeButtons, id: \.0) { mode, label, tip in
                        Button(label) { requestGenerate(mode: mode) }
                            .buttonStyle(AppSecondaryButtonStyle())
                            .disabled(generating)
                            .help(tip)
                    }
                    TextField("… oder Thema (↵)", text: $topicInput)
                        .textFieldStyle(AppTextFieldStyle())
                        .disabled(generating)
                        .onSubmit {
                            if !topicInput.trimmingCharacters(in: .whitespaces).isEmpty {
                                requestGenerate(mode: app.savedString("schreiben-satz-art", default: "auto"))
                            }
                        }
                }

                if generating {
                    LoadingView("Erstelle Übung …")
                } else if let genError {
                    ErrorBanner(genError)
                } else if let draft = activeDraft {
                    activeTaskView(draft)
                }
            }

            if let res = submittedResult {
                PanelCard {
                    TextFeedbackView(answer: submittedAnswer, feedback: res.feedback)
                    HStack(spacing: 10) {
                        Button(recheckBusy ? "Wird geprüft …" : "Neu prüfen") {
                            recheckSentence(res)
                        }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                        .padding(.leading, -8)
                        .disabled(recheckBusy)
                    }
                    HStack(spacing: 10) {
                        Button("Nächste Übung") {
                            requestGenerate(mode: app.savedString("schreiben-satz-art", default: "auto"))
                        }
                        .buttonStyle(AppPrimaryButtonStyle())
                    }
                    .padding(.top, 4)
                }
            }
        }
    }

    private func activeTaskView(_ draft: SavedSentenceDraft) -> some View {
        let task = draft.task
        let range = (task.sentences?.count ?? 0) >= 2 ? task.sentences! : [2, 3]
        let prefill = task.kind == "anfang" && !(task.starter ?? "").isEmpty ? "\(task.starter!) " : ""
        let locked = grading || submittedResult != nil
        let placeholder = task.kind == "umschreiben"
            ? "Formuliere den Text in \(range[0])–\(range[1]) flüssigen Sätzen neu …"
            : "\(range[0])–\(range[1]) zusammenhängende Sätze auf Deutsch …"

        return VStack(alignment: .leading, spacing: 10) {
            PromptBox {
                SentencePromptContent(task: task, cefr: draft.cefr, draftText: answerText)
            }

            StyledTextEditor(
                text: $answerText,
                placeholder: placeholder,
                minHeight: 112,
                isDisabled: locked,
                submitOnEnter: false,
                submitOnCmdEnter: true,
                focusTrigger: focusTrigger,
                insertRequest: insertReq,
                onSubmit: { submitSentence(draft, prefill: prefill) }
            )
            .onChange(of: answerText) { _, newVal in
                guard submittedResult == nil else { return }
                var updated = draft
                updated.text = newVal
                activeDraft = updated
                app.saveSentenceDraft(updated)
            }

            if !locked {
                UmlautBar { ch in insertReq = NativeTextEditor.InsertTextRequest(ch) }
            }

            Text("\(TextUtilities.wordCount(answerText)) Wörter · Ziel \(range[0])–\(range[1]) Sätze")
                .font(Theme.Typography.caption)
                .foregroundStyle(Theme.muted)
                .monospacedDigit()

            if submittedResult == nil {
                HStack(spacing: 10) {
                    Button {
                        submitSentence(draft, prefill: prefill)
                    } label: {
                        if grading {
                            HStack(spacing: 6) {
                                ProgressView().controlSize(.mini)
                                Text("Wird geprüft …")
                            }
                        } else {
                            Text("Prüfen ⌘↵")
                        }
                    }
                    .buttonStyle(AppPrimaryButtonStyle())
                    .disabled(grading || !TextUtilities.hasTypedBeyond(answerText, prefill: prefill))

                    MicButton(targetID: "sentence-answer", text: $answerText, disabled: grading)

                    Button("Verwerfen") {
                        let discard = { discardActiveSentence(draft) }
                        if TextUtilities.hasTypedBeyond(answerText, prefill: prefill) {
                            confirmDiscardAction = discard
                        } else {
                            discard()
                        }
                    }
                    .buttonStyle(AppGhostButtonStyle())
                    .disabled(grading)
                }
            }
        }
        .padding(.top, 4)
    }

    private var historyPanel: some View {
        PanelCard {
            Text("Frühere Übungen").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
            if sentences.isEmpty {
                Text("Noch keine.").font(.system(size: 14)).foregroundStyle(Theme.muted)
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(sentences.enumerated()), id: \.element.id) { idx, s in
                        if idx > 0 { Divider().overlay(Theme.border) }
                        let isCurrent = activeDraft?.id == s.id
                        HStack(alignment: .center, spacing: 8) {
                            Button {
                                app.navigate(to: .schreiben(tab: .saetze, sentenceID: s.id))
                            } label: {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(s.title)
                                        .font(.system(size: 14, weight: .medium))
                                        .foregroundStyle(Theme.accent)
                                        .lineLimit(2)
                                        .multilineTextAlignment(.leading)
                                    Text("\(TextUtilities.formatShortDate(s.created_at)) · \(AppConstants.sentenceShort[s.kind] ?? s.kind)\(s.done ? " · \(s.words) Wörter" : "")")
                                        .font(.system(size: 12))
                                        .foregroundStyle(Theme.muted)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .buttonStyle(.plain)
                            .pointingHandCursor()

                            Text(!s.done ? "offen" : (s.errors > 0 ? "\(s.errors) Fehler" : "fehlerfrei"))
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(s.done && s.errors == 0 ? Theme.ok : Theme.muted)

                            DeleteIconButton { deleteTarget = s }
                        }
                        .padding(.vertical, 8)
                        .padding(.horizontal, 6)
                        .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(isCurrent ? Theme.accentSoft : .clear))
                    }
                }
            }
        }
    }

    private func activateDraft(_ draft: SavedSentenceDraft) {
        activeDraft = draft
        answerText = draft.text
        submittedResult = nil
        submittedAnswer = ""
        genError = nil
        app.saveSentenceDraft(draft)
        focusTrigger += 1
    }

    private func hasUnsavedDraft() -> Bool {
        guard let d = activeDraft, submittedResult == nil, !grading else { return false }
        let prefill = d.task.kind == "anfang" && !(d.task.starter ?? "").isEmpty ? "\(d.task.starter!) " : ""
        return TextUtilities.hasTypedBeyond(answerText, prefill: prefill)
    }

    private func requestGenerate(mode: String) {
        if hasUnsavedDraft() {
            confirmDiscardAction = { performGenerate(mode: mode) }
        } else {
            performGenerate(mode: mode)
        }
    }

    private func performGenerate(mode: String) {
        let validMode = mode == "auto" || Self.sentenceKinds.contains(mode) ? mode : "auto"
        app.saveString(validMode, forKey: "schreiben-satz-art")
        let kind: String
        if validMode == "auto" {
            let idx = UserDefaults.standard.integer(forKey: "schreiben-satz-idx") % Self.sentenceKinds.count
            UserDefaults.standard.set((idx + 1) % Self.sentenceKinds.count, forKey: "schreiben-satz-idx")
            kind = Self.sentenceKinds[idx]
        } else {
            kind = validMode
        }
        let topic = topicInput.trimmingCharacters(in: .whitespacesAndNewlines)
        generating = true
        genError = nil
        submittedResult = nil
        activeDraft = nil

        Task {
            do {
                struct Req: Encodable { let kind: String; let cefr: String; let topic: String }
                let created: SentenceTaskCreated = try await app.api.post("/api/write/sentence/task", body: Req(kind: kind, cefr: cefr, topic: topic))
                topicInput = ""
                let prefill = created.task.kind == "anfang" && !(created.task.starter ?? "").isEmpty ? "\(created.task.starter!) " : ""
                let draft = SavedSentenceDraft(id: created.id, cefr: created.cefr, task: created.task, text: prefill, retried: false)
                activateDraft(draft)
                await refreshList()
            } catch {
                genError = error
            }
            generating = false
        }
    }

    private func submitSentence(_ draft: SavedSentenceDraft, prefill: String) {
        let trimmed = answerText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !grading, submittedResult == nil, TextUtilities.hasTypedBeyond(trimmed, prefill: prefill) else { return }
        app.dictation.cancel()
        grading = true
        Task {
            do {
                struct Req: Encodable { let id: Int64?; let task: SentenceTaskSpec; let cefr: String; let answer: String }
                let res: SentenceGradeResponse = try await app.api.post(
                    "/api/write/sentence/grade",
                    body: Req(id: draft.retried ? nil : draft.id, task: draft.task, cefr: draft.cefr, answer: trimmed)
                )
                app.saveSentenceDraft(nil)
                submittedAnswer = trimmed
                submittedResult = res
                await refreshList()
            } catch {
                app.showToast(error.localizedDescription, duration: 4.5)
            }
            grading = false
        }
    }

    private func recheckSentence(_ res: SentenceGradeResponse) {
        recheckBusy = true
        Task {
            do {
                let updated: SentenceGradeResponse = try await app.api.post("/api/recheck", body: ["attempt_id": res.attempt_id])
                submittedResult = updated
                await refreshList()
            } catch {
                app.showToast(error.localizedDescription)
            }
            recheckBusy = false
        }
    }

    private func discardActiveSentence(_ draft: SavedSentenceDraft) {
        app.saveSentenceDraft(nil)
        activeDraft = nil
        answerText = ""
        submittedResult = nil
        if let id = draft.id, !draft.retried {
            Task {
                let _: OKResponse? = try? await app.api.delete("/api/write/sentences/\(id)")
                await refreshList()
            }
        }
    }

    private func deleteSentence(_ s: SentenceSummary) {
        Task {
            do {
                let _: OKResponse = try await app.api.delete("/api/write/sentences/\(s.id)")
                if app.loadSentenceDraft()?.id == s.id { app.saveSentenceDraft(nil) }
                if activeDraft?.id == s.id {
                    activeDraft = nil
                    answerText = ""
                    submittedResult = nil
                }
                await refreshList()
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }

    private func refreshList() async {
        if let res: SentenceListResponse = try? await app.api.get("/api/write/sentences") {
            sentences = res.sentences
        }
    }
}

struct SentencePromptContent: View {
    let task: SentenceTaskSpec
    let cefr: String
    let draftText: String

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Text(task.title ?? AppConstants.sentenceLabels[task.kind] ?? "Übung")
                    .font(.system(size: 16, weight: .bold))
                Text("· \(AppConstants.sentenceLabels[task.kind] ?? "Übung")\(cefr.isEmpty ? "" : " · \(cefr)")")
                    .font(.system(size: 13))
                    .foregroundStyle(.secondary)
            }

            if task.kind == "anfang" {
                if let p = task.prompt, !p.isEmpty {
                    Text(p).font(.system(size: 15))
                }
                if let starter = task.starter, !starter.isEmpty {
                    Divider()
                    Text("\(starter) …").font(.system(size: 16, weight: .medium))
                }
            } else if task.kind == "umschreiben" {
                if let p = task.prompt, !p.isEmpty {
                    Text(p).font(.system(size: 13.5)).foregroundStyle(.secondary)
                }
                if let src = task.source, !src.isEmpty {
                    Text(src)
                        .padding(12)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(RoundedRectangle(cornerRadius: 8).fill(Theme.panel))
                        .overlay(Rectangle().fill(Theme.border).frame(width: 3), alignment: .leading)
                        .textSelection(.enabled)
                }
                RedemittelChipsView(phrases: task.chunks ?? [], draftText: draftText, optionalLabel: true)
            } else {
                if let p = task.prompt, !p.isEmpty {
                    Text(p).font(.system(size: 15))
                }
                RedemittelChipsView(phrases: task.chunks ?? [], draftText: draftText, optionalLabel: task.kind == "reaktion")
            }
        }
    }
}

struct SentenceDetailView: View {
    @EnvironmentObject var app: AppModel
    let id: Int64
    @State private var detail: SentenceDetailResponse?
    @State private var error: Error?
    @State private var loading = true
    @State private var recheckBusy = false
    @State private var retryDraft: SavedSentenceDraft?

    var body: some View {
        if let retryDraft {
            SchreibenSaetzeView(initialItem: retryDraft)
        } else {
            PageContainer { _ in
                let sub = detail.map {
                    "\(TextUtilities.formatShortDate($0.created_at)) · \(AppConstants.sentenceShort[$0.task.kind] ?? "Sätze") · \($0.words) Wörter"
                } ?? ""
                PageHeader("Schreiben", subtitle: sub)
                    .onBack { app.navigate(to: .schreiben(tab: .saetze)) }

                if loading {
                    LoadingView("Lade Übung …")
                } else if let error {
                    ErrorBanner(error)
                } else if let d = detail {
                    PanelCard {
                        PromptBox {
                            SentencePromptContent(task: d.task, cefr: d.cefr, draftText: d.answer ?? "")
                        }
                    }
                    if let fb = d.feedback, let ans = d.answer {
                        PanelCard {
                            TextFeedbackView(answer: ans, feedback: fb)
                            if let aid = d.attempt_id {
                                Button(recheckBusy ? "Wird geprüft …" : "Neu prüfen") {
                                    recheck(attemptID: aid)
                                }
                                .buttonStyle(AppGhostButtonStyle(compact: true))
                                .padding(.leading, -8)
                                .disabled(recheckBusy)
                            }
                            HStack(spacing: 10) {
                                Button("Neue Übung") {
                                    app.navigate(to: .schreiben(tab: .saetze))
                                }
                                .buttonStyle(AppPrimaryButtonStyle())
                                Button("Nochmal versuchen") {
                                    let prefill = d.task.kind == "anfang" && !(d.task.starter ?? "").isEmpty ? "\(d.task.starter!) " : ""
                                    retryDraft = SavedSentenceDraft(id: d.id, cefr: d.cefr, task: d.task, text: prefill, retried: true)
                                }
                                .buttonStyle(AppSecondaryButtonStyle())
                            }
                            .padding(.top, 4)
                        }
                    }
                }
            }
            .task(id: id) { await load() }
        }
    }

    private func load() async {
        loading = true
        error = nil
        do {
            let s: SentenceDetailResponse = try await app.api.get("/api/write/sentences/\(id)")
            if s.answer == nil || s.feedback == nil {
                let saved = app.loadSentenceDraft()
                let prefill = s.task.kind == "anfang" && !(s.task.starter ?? "").isEmpty ? "\(s.task.starter!) " : ""
                let text = (saved?.id == s.id && !(saved?.text.isEmpty ?? true)) ? saved!.text : prefill
                retryDraft = SavedSentenceDraft(id: s.id, cefr: s.cefr, task: s.task, text: text, retried: false)
            } else {
                detail = s
            }
        } catch {
            self.error = error
        }
        loading = false
    }

    private func recheck(attemptID: Int64) {
        recheckBusy = true
        Task {
            do {
                let r: SentenceGradeResponse = try await app.api.post("/api/recheck", body: ["attempt_id": attemptID])
                detail?.feedback = r.feedback
            } catch {
                app.showToast(error.localizedDescription)
            }
            recheckBusy = false
        }
    }
}

// MARK: - Schreiben → Texte

struct SchreibenTexteView: View {
    @EnvironmentObject var app: AppModel
    private static let levels: [(String, String, String)] = [
        ("guided", "Geführt", "Situation mit Stichpunkten"),
        ("open", "Offen", "Frage oder Erlebnis"),
        ("rewrite", "Umschreiben", "Einfachen A1–A2-Absatz flüssiger und präziser umschreiben"),
    ]

    @State private var cefr: String = UserDefaults.standard.string(forKey: "schreiben-niveau") ?? "B2"
    @State private var writings: [WritingSummary] = []
    @State private var ownTopic = ""
    @State private var generating = false
    @State private var genError: Error?

    @State private var activeDraft: SavedWriteDraft?
    @State private var bodyText = ""
    @State private var insertReq: NativeTextEditor.InsertTextRequest?
    @State private var focusTrigger = 0
    @State private var timedMode = false
    @State private var timerSecondsLeft = 0
    @State private var timerTask: Task<Void, Never>?

    @State private var submitting = false
    @State private var result: WritingSubmitResponse?
    @State private var submittedText = ""
    @State private var recheckBusy = false

    @State private var confirmDiscardAction: (() -> Void)?
    @State private var deleteTarget: WritingSummary?

    var body: some View {
        PageContainer { width in
            let sub = writings.isEmpty ? "" : "\(writings.count) \(writings.count == 1 ? "Text" : "Texte")"
            PageHeader("Schreiben", subtitle: sub) {
                SegmentedTabs(
                    options: SchreibenTab.allCases.map { ($0, $0.label) },
                    selection: Binding(
                        get: { SchreibenTab.texte },
                        set: { tab in app.navigate(to: .schreiben(tab: tab)) }
                    )
                )
            } trailing: {
                CEFRPicker(selection: $cefr)
            }

            if width >= 840 {
                HStack(alignment: .top, spacing: 16) {
                    mainColumn.frame(maxWidth: .infinity)
                    historyPanel.frame(width: min(350, max(280, width * 0.31)))
                }
            } else {
                VStack(alignment: .leading, spacing: 16) {
                    mainColumn
                    historyPanel
                }
            }
        }
        .onAppear {
            cefr = app.savedString("schreiben-niveau", default: "B2")
            if let saved = app.loadWriteDraft() {
                activeDraft = saved
                bodyText = saved.text
            }
        }
        .onDisappear { timerTask?.cancel() }
        .onChange(of: cefr) { _, v in app.saveString(v, forKey: "schreiben-niveau") }
        .task { await refreshList() }
        .alert("Aktuellen Entwurf verwerfen?", isPresented: Binding(get: { confirmDiscardAction != nil }, set: { if !$0 { confirmDiscardAction = nil } })) {
            Button("Abbrechen", role: .cancel) { confirmDiscardAction = nil }
            Button("Verwerfen", role: .destructive) {
                let run = confirmDiscardAction
                confirmDiscardAction = nil
                run?()
            }
        }
        .alert("Diesen Text löschen?", isPresented: Binding(get: { deleteTarget != nil }, set: { if !$0 { deleteTarget = nil } })) {
            Button("Abbrechen", role: .cancel) { deleteTarget = nil }
            Button("Löschen", role: .destructive) {
                if let w = deleteTarget { deleteWriting(w) }
                deleteTarget = nil
            }
        }
    }

    private var mainColumn: some View {
        VStack(alignment: .leading, spacing: 16) {
            PanelCard {
                Text("Neuer Text").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                HStack(spacing: 8) {
                    ForEach(Self.levels, id: \.0) { lvl, label, tip in
                        Button(label) { requestTask(level: lvl) }
                            .buttonStyle(AppSecondaryButtonStyle())
                            .disabled(generating)
                            .help(tip)
                    }
                    TextField("… oder eigenes Thema / freier Text (↵)", text: $ownTopic)
                        .textFieldStyle(AppTextFieldStyle())
                        .disabled(generating)
                        .onSubmit {
                            let t = ownTopic.trimmingCharacters(in: .whitespacesAndNewlines)
                            guard !t.isEmpty else { return }
                            let startOwn = {
                                ownTopic = ""
                                result = nil
                                let draft = SavedWriteDraft(level: "own", cefr: cefr, title: t, task: t, source: "", words: [100, 200], phrases: [], text: "")
                                activateDraft(draft)
                            }
                            if hasUnsavedDraft() { confirmDiscardAction = startOwn } else { startOwn() }
                        }
                }

                if generating {
                    LoadingView("Erstelle Aufgabe …")
                } else if let genError {
                    ErrorBanner(genError)
                } else if let draft = activeDraft {
                    activeEditorView(draft)
                }
            }

            if let res = result {
                PanelCard {
                    TextFeedbackView(answer: submittedText, feedback: res.feedback)
                    if let credited = res.credited, credited > 0 {
                        Text("\(credited) vorgeschlagene Wendung(en) richtig benutzt – zählt als Wiederholung.")
                            .font(.system(size: 13))
                            .foregroundStyle(Theme.muted)
                    }
                    Button(recheckBusy ? "Wird geprüft …" : "Neu prüfen") {
                        recheckWriting(res)
                    }
                    .buttonStyle(AppGhostButtonStyle(compact: true))
                    .padding(.leading, -8)
                    .disabled(recheckBusy)

                    Button("Neuer Text") {
                        activeDraft = nil
                        bodyText = ""
                        result = nil
                        app.saveWriteDraft(nil)
                    }
                    .buttonStyle(AppPrimaryButtonStyle())
                    .padding(.top, 4)
                }
            }
        }
    }

    private func activeEditorView(_ draft: SavedWriteDraft) -> some View {
        let locked = submitting || result != nil
        let placeholder = draft.level == "rewrite"
            ? "Formuliere den Absatz flüssiger und präziser neu …"
            : "Schreib einfach los …"
        let minW = draft.words.first ?? 80
        let maxW = draft.words.count > 1 ? draft.words[1] : 180

        return VStack(alignment: .leading, spacing: 10) {
            PromptBox {
                WritingPromptContent(
                    level: draft.level,
                    cefr: draft.cefr,
                    title: draft.title,
                    task: draft.task,
                    source: draft.source,
                    phrases: draft.phrases.map(\.de),
                    draftText: bodyText
                )
            }

            StyledTextEditor(
                text: $bodyText,
                placeholder: placeholder,
                minHeight: 220,
                isDisabled: locked,
                submitOnEnter: false,
                submitOnCmdEnter: true,
                focusTrigger: focusTrigger,
                insertRequest: insertReq,
                onSubmit: { submitWriting(draft) }
            )
            .onChange(of: bodyText) { _, newVal in
                guard result == nil else { return }
                var updated = draft
                updated.text = newVal
                activeDraft = updated
                app.saveWriteDraft(updated)
            }

            if !locked {
                UmlautBar { ch in insertReq = NativeTextEditor.InsertTextRequest(ch) }
            }

            HStack {
                Text("\(TextUtilities.wordCount(bodyText)) Wörter · Ziel \(minW)–\(maxW)")
                    .font(Theme.Typography.caption)
                    .foregroundStyle(Theme.muted)
                    .monospacedDigit()
                Spacer()
                if timedMode && timerSecondsLeft > 0 {
                    Text("noch \(TextUtilities.formatCountdown(timerSecondsLeft))")
                        .font(Theme.Typography.caption)
                        .foregroundStyle(Theme.muted)
                        .monospacedDigit()
                }
            }

            if result == nil {
                HStack(spacing: 12) {
                    Button {
                        submitWriting(draft)
                    } label: {
                        if submitting {
                            HStack(spacing: 6) {
                                ProgressView().controlSize(.mini)
                                Text("Wird gelesen …")
                            }
                        } else {
                            Text("Abgeben ⌘↵")
                        }
                    }
                    .buttonStyle(AppPrimaryButtonStyle())
                    .disabled(submitting || bodyText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)

                    MicButton(targetID: "write-text", text: $bodyText, disabled: submitting)

                    Toggle("10 Minuten", isOn: $timedMode)
                        .toggleStyle(AppCheckboxToggleStyle(compact: true))
                        .onChange(of: timedMode) { _, on in toggleTimer(on) }

                    Button("Verwerfen") {
                        let discard = {
                            timerTask?.cancel()
                            timedMode = false
                            activeDraft = nil
                            bodyText = ""
                            app.saveWriteDraft(nil)
                        }
                        if !bodyText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                            confirmDiscardAction = discard
                        } else {
                            discard()
                        }
                    }
                    .buttonStyle(AppGhostButtonStyle())
                    .disabled(submitting)
                }
            }
        }
        .padding(.top, 4)
    }

    private var historyPanel: some View {
        PanelCard {
            Text("Frühere Texte").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
            if writings.isEmpty {
                Text("Noch keine.").font(.system(size: 14)).foregroundStyle(Theme.muted)
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(writings.enumerated()), id: \.element.id) { idx, w in
                        if idx > 0 { Divider().overlay(Theme.border) }
                        HStack(alignment: .center, spacing: 8) {
                            Button {
                                app.navigate(to: .schreiben(tab: .texte, writingID: w.id))
                            } label: {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(w.title)
                                        .font(.system(size: 14, weight: .medium))
                                        .foregroundStyle(Theme.accent)
                                        .lineLimit(2)
                                        .multilineTextAlignment(.leading)
                                    Text("\(TextUtilities.formatShortDate(w.created_at))\(w.level == "rewrite" ? " · Umschreiben" : "") · \(w.words) Wörter")
                                        .font(.system(size: 12))
                                        .foregroundStyle(Theme.muted)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .buttonStyle(.plain)
                            .pointingHandCursor()

                            Text(w.errors > 0 ? "\(w.errors) Fehler" : "fehlerfrei")
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(w.errors == 0 ? Theme.ok : Theme.muted)

                            DeleteIconButton { deleteTarget = w }
                        }
                        .padding(.vertical, 8)
                    }
                }
            }
        }
    }

    private func hasUnsavedDraft() -> Bool {
        activeDraft != nil && result == nil && !submitting && !bodyText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private func activateDraft(_ draft: SavedWriteDraft) {
        timerTask?.cancel()
        timedMode = false
        timerSecondsLeft = 0
        activeDraft = draft
        bodyText = draft.text
        result = nil
        genError = nil
        app.saveWriteDraft(draft)
        focusTrigger += 1
    }

    private func requestTask(level: String) {
        if hasUnsavedDraft() {
            confirmDiscardAction = { fetchTask(level: level) }
        } else {
            fetchTask(level: level)
        }
    }

    private func fetchTask(level: String) {
        let topic = ownTopic.trimmingCharacters(in: .whitespacesAndNewlines)
        generating = true
        genError = nil
        result = nil
        activeDraft = nil
        Task {
            do {
                struct Req: Encodable { let level: String; let cefr: String; let topic: String }
                let t: WritingTaskResponse = try await app.api.post("/api/write/task", body: Req(level: level, cefr: cefr, topic: topic))
                if !topic.isEmpty { ownTopic = "" }
                let draft = SavedWriteDraft(
                    level: level,
                    cefr: cefr,
                    title: t.title,
                    task: t.task,
                    source: t.source ?? "",
                    words: t.words,
                    phrases: (t.phrases ?? []).filter { !$0.de.isEmpty },
                    text: ""
                )
                activateDraft(draft)
            } catch {
                genError = error
            }
            generating = false
        }
    }

    private func toggleTimer(_ on: Bool) {
        timerTask?.cancel()
        timerTask = nil
        guard on else { timerSecondsLeft = 0; return }
        timerSecondsLeft = 10 * 60
        timerTask = Task {
            while timerSecondsLeft > 0 && !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                guard !Task.isCancelled else { return }
                timerSecondsLeft -= 1
            }
            if !Task.isCancelled && timerSecondsLeft == 0 {
                app.showToast("Zeit um – du kannst weiterschreiben oder abgeben", duration: 5.0)
            }
        }
    }

    private func submitWriting(_ draft: SavedWriteDraft) {
        let text = bodyText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !submitting, result == nil, !text.isEmpty else { return }
        app.dictation.cancel()
        timerTask?.cancel()
        submitting = true
        Task {
            do {
                struct Req: Encodable {
                    let level: String; let cefr: String; let title: String; let task: String
                    let source: String; let text: String; let phrases: [WritingPhrase]
                }
                let res: WritingSubmitResponse = try await app.api.post(
                    "/api/write",
                    body: Req(level: draft.level, cefr: draft.cefr, title: draft.title, task: draft.task, source: draft.source, text: bodyText, phrases: draft.phrases)
                )
                app.saveWriteDraft(nil)
                submittedText = bodyText
                result = res
                await refreshList()
            } catch {
                app.showToast(error.localizedDescription, duration: 4.5)
            }
            submitting = false
        }
    }

    private func recheckWriting(_ res: WritingSubmitResponse) {
        recheckBusy = true
        Task {
            do {
                let updated: WritingSubmitResponse = try await app.api.post("/api/recheck", body: ["attempt_id": res.attempt_id])
                result = updated
                await refreshList()
            } catch {
                app.showToast(error.localizedDescription)
            }
            recheckBusy = false
        }
    }

    private func deleteWriting(_ w: WritingSummary) {
        Task {
            do {
                let _: OKResponse = try await app.api.delete("/api/write/\(w.id)")
                await refreshList()
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }

    private func refreshList() async {
        if let res: WritingListResponse = try? await app.api.get("/api/write") {
            writings = res.writings
        }
    }
}

struct WritingPromptContent: View {
    let level: String
    let cefr: String
    let title: String
    let task: String
    let source: String
    let phrases: [String]
    let draftText: String

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if level == "rewrite" || !source.isEmpty {
                HStack(spacing: 6) {
                    Text(title).font(.system(size: 16, weight: .bold))
                    Text("· Umschreiben\(cefr.isEmpty ? "" : " · \(cefr)")")
                        .font(.system(size: 13))
                        .foregroundStyle(.secondary)
                }
                if !task.isEmpty {
                    Text(task).font(.system(size: 13.5)).foregroundStyle(.secondary)
                }
                Text(source)
                    .padding(12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 8).fill(Theme.panel))
                    .overlay(Rectangle().fill(Theme.border).frame(width: 3), alignment: .leading)
                    .textSelection(.enabled)
                RedemittelChipsView(phrases: phrases, draftText: draftText, optionalLabel: true)
            } else {
                HStack(spacing: 6) {
                    Text(title).font(.system(size: 16, weight: .bold))
                    if !cefr.isEmpty {
                        Text("· \(cefr)").font(.system(size: 13)).foregroundStyle(.secondary)
                    }
                }
                Text(task).font(.system(size: 15))
                RedemittelChipsView(phrases: phrases, draftText: draftText)
            }
        }
    }
}

struct WritingDetailView: View {
    @EnvironmentObject var app: AppModel
    let id: Int64
    @State private var detail: WritingDetailResponse?
    @State private var error: Error?
    @State private var loading = true
    @State private var recheckBusy = false

    var body: some View {
        PageContainer { _ in
            let sub = detail.map {
                "\(TextUtilities.formatShortDate($0.created_at))\($0.level == "rewrite" ? " · Umschreiben" : "") · \($0.words) Wörter"
            } ?? ""
            PageHeader("Schreiben", subtitle: sub)
                .onBack { app.navigate(to: .schreiben(tab: .texte)) }

            if loading {
                LoadingView("Lade Text …")
            } else if let error {
                ErrorBanner(error)
            } else if let w = detail {
                PanelCard {
                    PromptBox {
                        WritingPromptContent(level: w.level, cefr: w.cefr ?? "", title: w.title, task: w.task, source: w.source ?? "", phrases: [], draftText: w.text)
                    }
                }
                PanelCard {
                    TextFeedbackView(answer: w.text, feedback: w.feedback)
                    if let aid = w.attempt_id {
                        Button(recheckBusy ? "Wird geprüft …" : "Neu prüfen") {
                            recheck(attemptID: aid)
                        }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                        .padding(.leading, -8)
                        .disabled(recheckBusy)
                    }
                    Button("Neuer Text") {
                        app.navigate(to: .schreiben(tab: .texte))
                    }
                    .buttonStyle(AppPrimaryButtonStyle())
                    .padding(.top, 4)
                }
            }
        }
        .task(id: id) { await load() }
    }

    private func load() async {
        loading = true
        error = nil
        do {
            detail = try await app.api.get("/api/write/\(id)")
        } catch {
            self.error = error
        }
        loading = false
    }

    private func recheck(attemptID: Int64) {
        recheckBusy = true
        Task {
            do {
                let r: WritingSubmitResponse = try await app.api.post("/api/recheck", body: ["attempt_id": attemptID])
                detail?.feedback = r.feedback
            } catch {
                app.showToast(error.localizedDescription)
            }
            recheckBusy = false
        }
    }
}
