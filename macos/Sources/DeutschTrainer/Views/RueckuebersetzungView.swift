import SwiftUI
import AppKit

struct RueckuebersetzungView: View {
    @EnvironmentObject var app: AppModel
    let passageID: Int64?

    var body: some View {
        if let id = passageID {
            PassageWorkView(passageID: id)
        } else {
            PassagesIndexView()
        }
    }
}

// MARK: - Passages Index

private struct PassagesIndexView: View {
    @EnvironmentObject var app: AppModel
    @State private var passages: [PassageSummary] = []
    @State private var loading = true
    @State private var error: Error?

    @State private var cefr: String = UserDefaults.standard.string(forKey: "rueck-niveau") ?? "C1"
    @State private var textType: String = UserDefaults.standard.string(forKey: "rueck-textsorte") ?? ""
    @State private var sentenceCount: Int = {
        let saved = UserDefaults.standard.integer(forKey: "rueck-saetze")
        return [4, 6, 10].contains(saved) ? saved : 6
    }()
    @State private var topic = ""
    @State private var generating = false
    @State private var genError: Error?

    @State private var pasteTitle = ""
    @State private var pasteText = ""
    @State private var adding = false
    @State private var addError: Error?

    @State private var deleteTarget: PassageSummary?

    var body: some View {
        PageContainer { width in
            let sub = passages.isEmpty ? "" : "\(passages.count) \(passages.count == 1 ? "Text" : "Texte")"
            PageHeader("Rückübersetzung", subtitle: sub) {
                CEFRPicker(selection: $cefr)
            }

            if loading {
                LoadingView("Lade Texte …")
            } else if let error {
                ErrorBanner(error)
            } else {
                if width >= 840 {
                    HStack(alignment: .top, spacing: 16) {
                        leftColumn.frame(maxWidth: .infinity)
                        listPanel.frame(width: min(350, max(280, width * 0.31)))
                    }
                } else {
                    VStack(alignment: .leading, spacing: 16) {
                        leftColumn
                        listPanel
                    }
                }
            }
        }
        .onChange(of: cefr) { _, v in app.saveString(v, forKey: "rueck-niveau") }
        .onChange(of: textType) { _, v in app.saveString(v, forKey: "rueck-textsorte") }
        .onChange(of: sentenceCount) { _, v in UserDefaults.standard.set(v, forKey: "rueck-saetze") }
        .task { await load() }
        .alert("Diesen Text löschen?", isPresented: Binding(get: { deleteTarget != nil }, set: { if !$0 { deleteTarget = nil } })) {
            Button("Abbrechen", role: .cancel) { deleteTarget = nil }
            Button("Löschen", role: .destructive) {
                if let p = deleteTarget { deletePassage(p) }
                deleteTarget = nil
            }
        }
    }

    private var leftColumn: some View {
        VStack(alignment: .leading, spacing: 16) {
            PanelCard {
                Text("Neuer Text").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                HStack(spacing: 8) {
                    AppDropdown(
                        options: [("", "Textsorte: Zufällig")] + AppConstants.textTypes.map { ($0, $0) },
                        selection: $textType,
                        disabled: generating
                    )
                    .frame(width: 218)

                    AppDropdown(
                        options: [(4, "4 Sätze"), (6, "6 Sätze"), (10, "10 Sätze")],
                        selection: $sentenceCount,
                        disabled: generating
                    )
                    .frame(width: 112)

                    TextField("… oder Thema (↵)", text: $topic)
                        .textFieldStyle(AppTextFieldStyle())
                        .disabled(generating)
                        .onSubmit { generate() }
                }

                Button {
                    generate()
                } label: {
                    if generating {
                        HStack(spacing: 6) {
                            ProgressView().controlSize(.mini)
                            Text("Wird geschrieben …")
                        }
                    } else {
                        Text("Generieren")
                    }
                }
                .buttonStyle(AppPrimaryButtonStyle())
                .disabled(generating)
                .padding(.top, 2)

                if let genError { ErrorBanner(genError) }
            }

            PanelCard {
                Text("Eigenen Text einfügen").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                TextField("Titel (optional)", text: $pasteTitle)
                    .textFieldStyle(AppTextFieldStyle())
                    .disabled(adding)
                StyledTextEditor(
                    text: $pasteText,
                    placeholder: "Deutscher Text, am besten einer, den du schon gelesen hast …",
                    minHeight: 110,
                    isDisabled: adding
                )
                Button {
                    addPasted()
                } label: {
                    if adding {
                        HStack(spacing: 6) {
                            ProgressView().controlSize(.mini)
                            Text("Wird übersetzt …")
                        }
                    } else {
                        Text("Hinzufügen")
                    }
                }
                .buttonStyle(AppPrimaryButtonStyle())
                .disabled(adding || pasteText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .padding(.top, 2)

                if let addError { ErrorBanner(addError) }
            }
        }
    }

    private var listPanel: some View {
        PanelCard {
            Text("Frühere Texte").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
            if passages.isEmpty {
                Text("Noch keine.").font(.system(size: 14)).foregroundStyle(Theme.muted)
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(passages.enumerated()), id: \.element.id) { idx, p in
                        if idx > 0 { Divider().overlay(Theme.border) }
                        HStack(alignment: .center, spacing: 8) {
                            Button {
                                app.navigate(to: .translate(id: p.id))
                            } label: {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(p.title)
                                        .font(.system(size: 14, weight: .medium))
                                        .foregroundStyle(Theme.accent)
                                        .lineLimit(2)
                                        .multilineTextAlignment(.leading)
                                    Text("\(TextUtilities.formatShortDate(p.created_at))\(p.source == "paste" ? " · eigener Text" : "")")
                                        .font(.system(size: 12))
                                        .foregroundStyle(Theme.muted)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .buttonStyle(.plain)
                            .pointingHandCursor()

                            Text(p.done == p.total ? "fertig" : "\(p.done)/\(p.total)")
                                .font(.system(size: 12, weight: .medium))
                                .monospacedDigit()
                                .foregroundStyle(p.done == p.total ? Theme.ok : Theme.muted)

                            DeleteIconButton { deleteTarget = p }
                        }
                        .padding(.vertical, 8)
                    }
                }
            }
        }
    }

    private func load() async {
        loading = true
        error = nil
        do {
            let res: PassagesListResponse = try await app.api.get("/api/passages")
            passages = res.passages
        } catch {
            self.error = error
        }
        loading = false
    }

    private func generate() {
        guard !generating else { return }
        generating = true
        genError = nil
        let pickedType = textType.isEmpty ? (AppConstants.textTypes.randomElement() ?? "Zeitungsartikel") : textType
        Task {
            do {
                struct Req: Encodable { let topic: String; let level: String; let sentences: Int; let text_type: String }
                let res: IDResponse = try await app.api.post(
                    "/api/passages/generate",
                    body: Req(topic: topic, level: cefr, sentences: sentenceCount, text_type: pickedType)
                )
                app.navigate(to: .translate(id: res.id))
            } catch {
                genError = error
            }
            generating = false
        }
    }

    private func addPasted() {
        guard !adding, !pasteText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        adding = true
        addError = nil
        Task {
            do {
                struct Req: Encodable { let title: String; let text: String }
                let res: IDResponse = try await app.api.post("/api/passages", body: Req(title: pasteTitle, text: pasteText))
                app.navigate(to: .translate(id: res.id))
            } catch {
                addError = error
            }
            adding = false
        }
    }

    private func deletePassage(_ p: PassageSummary) {
        Task {
            do {
                let _: OKResponse = try await app.api.delete("/api/passages/\(p.id)")
                await load()
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }
}

// MARK: - Passage Chunk Practice View

private struct PassageWorkView: View {
    @EnvironmentObject var app: AppModel
    let passageID: Int64

    @State private var passage: PassageDetailResponse?
    @State private var loading = true
    @State private var error: Error?
    @State private var currentIdx: Int?

    @State private var answer = ""
    @State private var insertReq: NativeTextEditor.InsertTextRequest?
    @State private var focusTrigger = 0

    @State private var glosses: [GlossItem]?
    @State private var loadingGlosses = false
    @State private var revealedGlossIDs: Set<String> = []
    @State private var noGlossesFound = false

    @State private var grading = false
    @State private var result: ChunkAnswerResponse?
    @State private var submittedAnswer = ""
    @State private var recheckBusy = false
    @State private var confirmSkipDraft = false

    var body: some View {
        PageContainer { width in
            if loading {
                PageHeader("Rückübersetzung").onBack { app.navigate(to: .translate()) }
                LoadingView("Lade Text …")
            } else if let error {
                PageHeader("Rückübersetzung").onBack { app.navigate(to: .translate()) }
                ErrorBanner(error)
            } else if let p = passage {
                if let idx = currentIdx, idx < p.chunks.count {
                    chunkScreen(p, idx: idx, width: width)
                } else {
                    doneScreen(p)
                }
            }
        }
        .task(id: passageID) { await load() }
        .alert("Entwurf überspringen?", isPresented: $confirmSkipDraft) {
            Button("Abbrechen", role: .cancel) {}
            Button("Überspringen") { performSkip() }
        } message: {
            Text("Dein Entwurf bleibt für diesen Abschnitt gespeichert.")
        }
    }

    private func isDaily(_ p: PassageDetailResponse) -> Bool { p.daily == true }

    private func leave(_ p: PassageDetailResponse) {
        app.navigate(to: isDaily(p) ? .start : .translate())
    }

    @ViewBuilder
    private func doneScreen(_ p: PassageDetailResponse) -> some View {
        if isDaily(p) {
            VStack(alignment: .leading, spacing: 16) {
                PageHeader(p.title, subtitle: "fertig").onBack { leave(p) }
                PanelCard {
                    ForEach(p.chunks) { chunk in
                        if chunk.id != p.chunks.first?.id { Divider().overlay(Theme.border) }
                        VStack(alignment: .leading, spacing: 4) {
                            Text(chunk.english)
                                .font(.custom("Iowan Old Style", size: 15.5))
                                .foregroundStyle(.secondary)
                            HStack(alignment: .top, spacing: 6) {
                                Text(chunk.german)
                                    .font(.custom("Iowan Old Style", size: 18))
                                    .textSelection(.enabled)
                                SpeakButton(text: chunk.german)
                            }
                        }
                        .padding(.vertical, 4)
                    }
                    Button("Fertig") { leave(p) }
                        .buttonStyle(AppPrimaryButtonStyle())
                        .padding(.top, 6)
                }
            }
        } else {
            textDoneScreen(p)
        }
    }

    private func textDoneScreen(_ p: PassageDetailResponse) -> some View {
        let fullGerman = p.chunks.map(\.german).joined(separator: " ")
        return VStack(alignment: .leading, spacing: 16) {
            PageHeader("Rückübersetzung", subtitle: "\(p.title) · fertig")
                .onBack { app.navigate(to: .translate()) }
            PanelCard {
                HStack {
                    Text("Originaltext").font(.system(size: 16, weight: .semibold))
                    Spacer()
                    SpeakButton(text: fullGerman)
                }
                Text(fullGerman)
                    .font(.custom("Iowan Old Style", size: 18))
                    .lineSpacing(6)
                    .textSelection(.enabled)
                HStack(spacing: 10) {
                    Button("Von vorn beginnen") { resetPassage(p.id) }
                        .buttonStyle(AppSecondaryButtonStyle())
                    Button("Zurück") { app.navigate(to: .translate()) }
                        .buttonStyle(AppGhostButtonStyle())
                }
                .padding(.top, 6)
            }
        }
    }

    private func chunkScreen(_ p: PassageDetailResponse, idx: Int, width: CGFloat) -> some View {
        let chunk = p.chunks[idx]
        let context = isDaily(p) ? [] : Array(p.chunks[max(0, idx - 2)..<idx])
        let canSkip = nextUndoneIndex(in: p, from: idx) != nil
        let upcoming = p.chunks.enumerated().first(where: { $0.offset > idx && $0.element.done_at == nil })?.element
        let locked = grading || result != nil

        return VStack(alignment: .leading, spacing: 16) {
            PageHeader(isDaily(p) ? p.title : "Rückübersetzung", subtitle: isDaily(p) ? "" : p.title) {
                HStack(spacing: 4) {
                    Text(isDaily(p) ? "Satz" : "Abschnitt").foregroundStyle(.secondary)
                    Text("\(idx + 1) / \(p.chunks.count)").fontWeight(.semibold).monospacedDigit()
                }
                .font(.system(size: 14))
            }
            .onBack { leave(p) }

            PanelCard {
                if !context.isEmpty {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(context) { prev in
                            Text(prev.german)
                                .font(.custom("Iowan Old Style", size: 15.5))
                                .foregroundStyle(.secondary)
                        }
                    }
                    .padding(.bottom, 6)
                }

                let englishPane = VStack(alignment: .leading, spacing: 10) {
                    PromptBox {
                        Text(chunk.english)
                            .font(.custom("Iowan Old Style", size: 17.5))
                            .lineSpacing(4)
                            .textSelection(.enabled)
                    }
                    if let glosses, !glosses.isEmpty {
                        VStack(alignment: .leading, spacing: 6) {
                            SectionLabel("Hinweise (anklicken zum Aufdecken)")
                            FlowLayout(spacing: 6, lineSpacing: 6) {
                                ForEach(glosses) { g in
                                    let open = revealedGlossIDs.contains(g.id)
                                    HStack(spacing: 6) {
                                        Button {
                                            revealedGlossIDs.insert(g.id)
                                        } label: {
                                            Text(g.en)
                                                .underline(true, pattern: .dot)
                                                .foregroundStyle(Theme.text)
                                        }
                                        .buttonStyle(.plain)
                                        .pointingHandCursor()

                                        if open {
                                            Text("→ \(g.de)")
                                                .fontWeight(.semibold)
                                                .foregroundStyle(Theme.accent)
                                            AddGlossVocabButton(gloss: g)
                                        }
                                    }
                                    .font(.system(size: 13.5))
                                    .padding(.horizontal, 9)
                                    .padding(.vertical, 5)
                                    .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(Theme.field))
                                    .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).stroke(Theme.border, lineWidth: 1))
                                }
                            }
                        }
                    }
                }

                let editorPane = VStack(alignment: .leading, spacing: 8) {
                    StyledTextEditor(
                        text: $answer,
                        placeholder: "Auf Deutsch …",
                        minHeight: 112,
                        isDisabled: locked,
                        submitOnEnter: false,
                        submitOnCmdEnter: true,
                        focusTrigger: focusTrigger,
                        insertRequest: insertReq,
                        onSubmit: { submitChunk(chunk, passage: p, idx: idx) }
                    )
                    .onChange(of: answer) { _, val in
                        if result == nil { app.saveString(val, forKey: "rueck-entwurf-\(chunk.id)") }
                    }

                    if !locked {
                        UmlautBar { ch in insertReq = NativeTextEditor.InsertTextRequest(ch) }
                        HStack(spacing: 10) {
                            Button("Vergleichen ⌘↵") { submitChunk(chunk, passage: p, idx: idx) }
                                .buttonStyle(AppPrimaryButtonStyle())
                                .disabled(answer.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)

                            MicButton(targetID: "chunk-\(chunk.id)", text: $answer)

                            if glosses == nil && !noGlossesFound {
                                Button(loadingGlosses ? "Hinweise …" : "Hinweise") {
                                    fetchGlosses(chunk)
                                }
                                .buttonStyle(AppGhostButtonStyle())
                                .disabled(loadingGlosses)
                            } else if noGlossesFound {
                                Text("Keine Hinweise").font(.system(size: 13)).foregroundStyle(Theme.muted)
                            }

                            if canSkip {
                                Button("Überspringen") {
                                    if !answer.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                                        confirmSkipDraft = true
                                    } else {
                                        performSkip()
                                    }
                                }
                                .buttonStyle(AppGhostButtonStyle(tint: Theme.muted))
                            }
                        }
                        .padding(.top, 2)
                    }
                }

                if width >= 860 {
                    HStack(alignment: .top, spacing: 18) {
                        englishPane.frame(maxWidth: .infinity)
                        editorPane.frame(maxWidth: .infinity)
                    }
                } else {
                    VStack(alignment: .leading, spacing: 14) {
                        englishPane
                        editorPane
                    }
                }
            }

            if grading {
                LoadingView("Wird verglichen …")
                if let upcoming {
                    PanelCard {
                        SectionLabel("Als Nächstes")
                        Text(upcoming.english)
                            .font(.custom("Iowan Old Style", size: 15.5))
                            .foregroundStyle(.secondary)
                    }
                }
            } else if let res = result {
                feedbackCard(res, passage: p, idx: idx)
            }
        }
    }

    private func feedbackCard(_ res: ChunkAnswerResponse, passage p: PassageDetailResponse, idx: Int) -> some View {
        let fb = res.feedback
        return PanelCard {
            VStack(alignment: .leading, spacing: 10) {
                CorrectionSectionView(
                    answer: submittedAnswer,
                    corrected: fb.corrected ?? submittedAnswer,
                    errors: fb.errors ?? [],
                    meaningOK: fb.meaning_ok,
                    meaningNote: fb.meaning_note,
                    phrasesFirst: true
                )

                SectionLabel("Original")
                HStack(alignment: .top, spacing: 6) {
                    Text(res.original)
                        .font(.custom("Iowan Old Style", size: 17))
                        .textSelection(.enabled)
                    SpeakButton(text: res.original)
                }

                if let comps = fb.comparison, !comps.isEmpty {
                    SectionLabel("Vergleich mit dem Original")
                    ForEach(Array(comps.enumerated()), id: \.offset) { pos, c in
                        if pos > 0 { Divider() }
                        VStack(alignment: .leading, spacing: 3) {
                            HStack(alignment: .firstTextBaseline, spacing: 6) {
                                if let l = c.learner, !l.isEmpty {
                                    Text(l).foregroundStyle(Theme.muted)
                                    Text("→").foregroundStyle(Theme.muted)
                                }
                                Text(c.original).foregroundStyle(Theme.ok).fontWeight(.semibold)
                                Spacer()
                                AddAIVocabButton(
                                    wrong: c.learner ?? "",
                                    right: c.original,
                                    sentence: TextUtilities.sentenceContaining(res.original, phrase: c.original),
                                    tag: "",
                                    explanation: c.note
                                )
                            }
                            if !c.note.isEmpty {
                                Text(c.note).font(Theme.Typography.secondary).foregroundStyle(Theme.muted)
                            }
                        }
                    }
                }

                if let comment = fb.comment, !comment.isEmpty {
                    Text(comment)
                }

                Button(recheckBusy ? "Wird geprüft …" : "Neu prüfen") {
                    recheckChunk(res)
                }
                .buttonStyle(AppGhostButtonStyle(compact: true))
                .padding(.leading, -8)
                .disabled(recheckBusy)

                HStack(spacing: 10) {
                    Button("Weiter ↵") { goNextChunk() }
                        .buttonStyle(AppPrimaryButtonStyle())
                    Button("Nochmal versuchen") { openChunk(idx) }
                        .buttonStyle(AppSecondaryButtonStyle())
                }
                .padding(.top, 4)
            }
        }
    }

    // MARK: - Actions

    private func load() async {
        loading = true
        error = nil
        do {
            let p: PassageDetailResponse = try await app.api.get("/api/passages/\(passageID)")
            passage = p
            if let firstUndone = p.chunks.firstIndex(where: { $0.done_at == nil }) {
                openChunk(firstUndone)
            } else {
                currentIdx = nil
            }
        } catch {
            self.error = error
        }
        loading = false
    }

    private func openChunk(_ idx: Int) {
        guard let p = passage, idx < p.chunks.count else { currentIdx = nil; return }
        app.keyHandler = nil
        currentIdx = idx
        result = nil
        submittedAnswer = ""
        glosses = nil
        revealedGlossIDs = []
        noGlossesFound = false
        loadingGlosses = false
        answer = app.savedString("rueck-entwurf-\(p.chunks[idx].id)")
        focusTrigger += 1
    }

    private func nextUndoneIndex(in p: PassageDetailResponse, from idx: Int) -> Int? {
        if let after = p.chunks.indices.first(where: { $0 > idx && p.chunks[$0].done_at == nil }) { return after }
        return p.chunks.indices.first(where: { $0 < idx && p.chunks[$0].done_at == nil })
    }

    private func goNextChunk() {
        guard let p = passage, let idx = currentIdx else { return }
        if let next = nextUndoneIndex(in: p, from: idx) {
            openChunk(next)
        } else {
            app.keyHandler = nil
            currentIdx = nil
        }
    }

    private func performSkip() {
        guard let p = passage, let idx = currentIdx, let next = nextUndoneIndex(in: p, from: idx) else { return }
        openChunk(next)
    }

    private func fetchGlosses(_ chunk: PassageChunk) {
        loadingGlosses = true
        Task {
            do {
                let res: ChunkGlossesResponse = try await app.api.get("/api/passages/chunk/\(chunk.id)/glosses")
                if res.glosses.isEmpty {
                    noGlossesFound = true
                    app.showToast("Keine Hinweise für diesen Abschnitt")
                } else {
                    glosses = res.glosses
                }
            } catch {
                app.showToast(error.localizedDescription)
            }
            loadingGlosses = false
        }
    }

    private func submitChunk(_ chunk: PassageChunk, passage p: PassageDetailResponse, idx: Int) {
        let trimmed = answer.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !grading, result == nil else { return }
        app.dictation.cancel()
        NSApp.keyWindow?.makeFirstResponder(nil)
        grading = true
        Task {
            do {
                let res: ChunkAnswerResponse = try await app.api.post("/api/chunks/\(chunk.id)/answer", body: ["answer": trimmed])
                app.saveString("", forKey: "rueck-entwurf-\(chunk.id)")
                if var updated = passage, idx < updated.chunks.count {
                    updated.chunks[idx].done_at = Int64(Date().timeIntervalSince1970)
                    passage = updated
                }
                submittedAnswer = trimmed
                result = res
                app.keyHandler = { event in
                    let mods = event.modifierFlags.intersection([.command, .control, .option])
                    if mods.isEmpty && !AppModel.isEditingText() && (event.keyCode == 36 || event.keyCode == 76) {
                        goNextChunk()
                        return true
                    }
                    return false
                }
            } catch {
                app.showToast(error.localizedDescription, duration: 4.5)
            }
            grading = false
        }
    }

    private func recheckChunk(_ res: ChunkAnswerResponse) {
        recheckBusy = true
        Task {
            do {
                let updated: ChunkAnswerResponse = try await app.api.post("/api/recheck", body: ["attempt_id": res.attempt_id])
                result = updated
            } catch {
                app.showToast(error.localizedDescription)
            }
            recheckBusy = false
        }
    }

    private func resetPassage(_ id: Int64) {
        Task {
            do {
                let _: OKResponse = try await app.api.post("/api/passages/\(id)/reset")
                await load()
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }
}
