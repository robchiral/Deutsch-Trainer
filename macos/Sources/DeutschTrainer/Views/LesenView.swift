import SwiftUI
import AppKit

struct LesenView: View {
    @EnvironmentObject var app: AppModel
    let readingID: Int64?

    var body: some View {
        if let id = readingID {
            ReadingDetailView(readingID: id)
        } else {
            ReadingIndexView()
        }
    }
}

// MARK: - Lesen Index (Articles + Saved Readings + Paste)

private struct ReadingIndexView: View {
    @EnvironmentObject var app: AppModel

    struct FlatArticle: Identifiable {
        let id: String
        let sourceID: String
        let sourceName: String
        let title: String
        let link: String
        let date: Int64
        let teaser: String
    }

    @State private var readings: [ReadingSummary] = []
    @State private var sources: [ArticleSourceFeed]?
    @State private var loadingArticles = false
    @State private var refreshingArticles = false
    @State private var articlesError: Error?
    @State private var importingLink: String?
    @State private var pollTask: Task<Void, Never>?

    @State private var pasteTitle = ""
    @State private var pasteText = ""
    @State private var addingText = false
    @State private var deleteTarget: ReadingSummary?

    private static var todayKey: String {
        let c = Calendar.current.dateComponents([.year, .month, .day], from: Date())
        return "\(c.year ?? 0)-\(c.month ?? 0)-\(c.day ?? 0)"
    }

    var body: some View {
        PageContainer { width in
            let sub = readings.isEmpty ? "" : "\(readings.count) \(readings.count == 1 ? "Text" : "Texte")"
            PageHeader("Lesen", subtitle: sub)

            if width >= 820 {
                HStack(alignment: .top, spacing: 16) {
                    articlesPanel.frame(maxWidth: .infinity)
                    rightColumn.frame(width: min(390, max(300, width * 0.39)))
                }
            } else {
                VStack(alignment: .leading, spacing: 16) {
                    articlesPanel
                    rightColumn
                }
            }
        }
        .task {
            async let rTask: Void = loadReadings()
            async let aTask: Void = loadArticles(forceRefresh: false, pollLeft: 4)
            _ = await (rTask, aTask)
        }
        .onDisappear { pollTask?.cancel() }
        .alert("Text löschen?", isPresented: Binding(get: { deleteTarget != nil }, set: { if !$0 { deleteTarget = nil } })) {
            Button("Abbrechen", role: .cancel) { deleteTarget = nil }
            Button("Löschen", role: .destructive) {
                if let r = deleteTarget { deleteReading(r) }
                deleteTarget = nil
            }
        }
    }

    private var articlesPanel: some View {
        let flatItems: [FlatArticle] = (sources ?? []).flatMap { src in
            src.items.map { item in
                FlatArticle(
                    id: "\(src.id)|\(item.link)",
                    sourceID: src.id,
                    sourceName: src.name,
                    title: item.title,
                    link: item.link,
                    date: item.date ?? 0,
                    teaser: item.teaser ?? ""
                )
            }
        }.sorted { $0.date > $1.date }

        return PanelCard {
            HStack {
                Text("Neue Artikel").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                Spacer()
                Button(refreshingArticles ? "Aktualisiert …" : "Aktualisieren") {
                    Task { await loadArticles(forceRefresh: true, pollLeft: 4) }
                }
                .buttonStyle(AppGhostButtonStyle(compact: true))
                .disabled(refreshingArticles || loadingArticles)
            }

            if loadingArticles && sources == nil {
                LoadingView("Lade Artikel …")
            } else if let articlesError {
                ErrorBanner(articlesError)
            } else if flatItems.isEmpty {
                Text((sources?.isEmpty ?? true) ? "Keine Quellen gewählt (Einstellungen → Lernen)." : "Gerade keine Artikel erreichbar.")
                    .font(.system(size: 14))
                    .foregroundStyle(Theme.muted)
            } else {
                LazyVStack(spacing: 0) {
                    ForEach(Array(flatItems.enumerated()), id: \.element.id) { idx, a in
                        if idx > 0 { Divider().overlay(Theme.border) }
                        let isBusy = importingLink == a.link
                        VStack(alignment: .leading, spacing: 3) {
                            HStack(alignment: .firstTextBaseline, spacing: 6) {
                                Button {
                                    importArticle(a)
                                } label: {
                                    Text(a.title)
                                        .font(.system(size: 15, weight: .semibold))
                                        .foregroundStyle(Theme.accent)
                                        .multilineTextAlignment(.leading)
                                }
                                .buttonStyle(.plain)
                                .pointingHandCursor(importingLink == nil)
                                .disabled(importingLink != nil)
                                .opacity(isBusy ? 0.5 : 1)

                                if isBusy {
                                    ProgressView().controlSize(.mini)
                                }
                            }
                            Text("\(a.sourceName)\(a.date > 0 ? " · \(TextUtilities.formatShortDate(a.date))" : "")")
                                .font(.system(size: 12.5))
                                .foregroundStyle(Theme.muted)
                            if !a.teaser.isEmpty {
                                Text(a.teaser)
                                    .font(.system(size: 13.5))
                                    .foregroundStyle(Theme.muted)
                                    .lineSpacing(2)
                                    .lineLimit(3)
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.vertical, 10)
                    }
                }
            }
        }
    }

    private var rightColumn: some View {
        VStack(alignment: .leading, spacing: 16) {
            if !readings.isEmpty {
                PanelCard {
                    Text("Meine Texte").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                    VStack(spacing: 0) {
                        ForEach(Array(readings.enumerated()), id: \.element.id) { idx, r in
                            if idx > 0 { Divider().overlay(Theme.border) }
                            HStack(spacing: 8) {
                                Button {
                                    app.navigate(to: .lesen(id: r.id))
                                } label: {
                                    Text(r.title)
                                        .font(.system(size: 14, weight: .medium))
                                        .foregroundStyle(Theme.accent)
                                        .lineLimit(2)
                                        .multilineTextAlignment(.leading)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }
                                .buttonStyle(.plain)
                                .pointingHandCursor()

                                Text("\(TextUtilities.formatShortDate(r.created_at))\(r.reacted ? " · Reaktion" : "")")
                                    .font(.system(size: 12))
                                    .foregroundStyle(Theme.muted)

                                DeleteIconButton { deleteTarget = r }
                            }
                            .padding(.vertical, 8)
                        }
                    }
                }
            }

            PanelCard {
                Text("Eigenen Text einfügen").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                TextField("Titel (optional)", text: $pasteTitle)
                    .textFieldStyle(AppTextFieldStyle())
                StyledTextEditor(
                    text: $pasteText,
                    placeholder: "Deutscher Text, z. B. ein Artikel …",
                    minHeight: 130,
                    isDisabled: addingText
                )
                Button("Hinzufügen") { addOwnReading() }
                    .buttonStyle(AppPrimaryButtonStyle())
                    .disabled(addingText || pasteText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    .padding(.top, 2)
            }
        }
    }

    private func loadReadings() async {
        if let res: ReadingListResponse = try? await app.api.get("/api/read") {
            readings = res.readings
        }
    }

    private func loadArticles(forceRefresh: Bool, pollLeft: Int) async {
        pollTask?.cancel()
        if !forceRefresh, app.articlesCacheDay == Self.todayKey, let cached = app.articlesCache {
            sources = cached
            refreshingArticles = false
            loadingArticles = false
            return
        }
        if forceRefresh {
            app.invalidateArticlesCache()
            sources = nil
        }
        loadingArticles = sources == nil
        refreshingArticles = forceRefresh
        articlesError = nil
        do {
            let res: ArticlesResponse = try await app.api.get(forceRefresh ? "/api/articles?refresh=true" : "/api/articles")
            sources = res.sources
            let isRefreshing = res.refreshing ?? false
            refreshingArticles = isRefreshing && pollLeft > 0
            if !isRefreshing && (res.sources.isEmpty || res.sources.contains(where: { !$0.items.isEmpty })) {
                app.articlesCacheDay = Self.todayKey
                app.articlesCache = res.sources
            }
            if isRefreshing && pollLeft > 0 {
                pollTask = Task {
                    try? await Task.sleep(nanoseconds: 4_000_000_000)
                    guard !Task.isCancelled else { return }
                    await loadArticles(forceRefresh: false, pollLeft: pollLeft - 1)
                }
            }
        } catch {
            articlesError = error
            refreshingArticles = false
        }
        loadingArticles = false
    }

    private func importArticle(_ a: FlatArticle) {
        importingLink = a.link
        Task {
            do {
                struct Req: Encodable { let source: String; let link: String }
                let res: IDResponse = try await app.api.post("/api/articles/import", body: Req(source: a.sourceID, link: a.link))
                app.navigate(to: .lesen(id: res.id))
            } catch {
                app.showToast(error.localizedDescription, duration: 5.0)
            }
            importingLink = nil
        }
    }

    private func addOwnReading() {
        addingText = true
        Task {
            do {
                struct Req: Encodable { let title: String; let text: String }
                let res: IDResponse = try await app.api.post("/api/read", body: Req(title: pasteTitle, text: pasteText))
                app.navigate(to: .lesen(id: res.id))
            } catch {
                app.showToast(error.localizedDescription)
            }
            addingText = false
        }
    }

    private func deleteReading(_ r: ReadingSummary) {
        Task {
            do {
                let _: OKResponse = try await app.api.delete("/api/read/\(r.id)")
                await loadReadings()
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }
}

// MARK: - Reading Detail View (Native Serif Article + Double-Click/Selection Lookup + Reaction)

private struct ReadingDetailView: View {
    @EnvironmentObject var app: AppModel
    let readingID: Int64

    struct LookupState {
        let title: String
        var loading: Bool
        var gloss: GlossItem?
        var error: Error?
    }

    @State private var reading: ReadingDetailResponse?
    @State private var loading = true
    @State private var error: Error?

    @State private var prep: ReadingPrep?
    @State private var preparing = false
    @State private var prepError: Error?
    @State private var activeGlossIndex: Int?
    @State private var lookup: LookupState?
    @State private var lookupSeq = 0

    @State private var fontSize: CGFloat = 18.5
    @State private var savedReaction: ReadingReaction?
    @State private var showReactionForm = false
    @State private var reactionText = ""
    @State private var reactionInsertReq: NativeTextEditor.InsertTextRequest?
    @State private var reactionSubmitting = false
    @State private var recheckBusy = false

    private var reactDraftKey: String { "lesen-reaktion-\(readingID)" }

    private var allParagraphs: [String] {
        guard let r = reading else { return [] }
        if let p = r.paragraphs, !p.isEmpty { return p }
        return r.text.components(separatedBy: "\n\n")
            .map { TextUtilities.normalizeWhitespace($0) }
            .filter { !$0.isEmpty }
    }

    private var keptParagraphs: [String] {
        let dropped = Set(prep?.drop_paragraphs ?? [])
        return allParagraphs.enumerated().compactMap { dropped.contains($0.offset) ? nil : $0.element }
    }

    private var readingMinutes: Int {
        let words = keptParagraphs.reduce(0) { $0 + TextUtilities.wordCount($1) }
        return max(1, Int((Double(words) / 200.0).rounded()))
    }

    private var matchedGlossIndices: [Int] {
        let glosses = prep?.glosses ?? []
        let kept = keptParagraphs
        var found: [Int] = []
        var takenRanges: [Int: [Range<String.Index>]] = [:]
        for (i, g) in glosses.enumerated() {
            let candidates = [g.stelle, g.de].compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
            var matched = false
            for cand in candidates {
                for (pi, para) in kept.enumerated() {
                    if let range = TextUtilities.findPhraseRange(in: para, phrase: cand) {
                        let overlaps = (takenRanges[pi] ?? []).contains { $0.overlaps(range) }
                        if !overlaps {
                            takenRanges[pi, default: []].append(range)
                            found.append(i)
                            matched = true
                            break
                        }
                    }
                }
                if matched { break }
            }
        }
        return found
    }

    var body: some View {
        PageContainer { width in
            PageHeader("Lesen", subtitle: reading != nil ? "\(readingMinutes) Min. Lesezeit" : "") {
                HStack(spacing: 4) {
                    Button("A−") { adjustFontSize(-1.5) }
                        .buttonStyle(AppGhostButtonStyle(compact: true, tint: Theme.text))
                        .help("Kleinere Schrift")
                    Button("A+") { adjustFontSize(1.5) }
                        .buttonStyle(AppGhostButtonStyle(compact: true, tint: Theme.text))
                        .help("Größere Schrift")
                }
            }
            .onBack { app.navigate(to: .lesen()) }

            if loading {
                LoadingView("Lade Text …")
            } else if let error {
                ErrorBanner(error)
            } else if let r = reading {
                if width >= 960 {
                    HStack(alignment: .top, spacing: 18) {
                        mainColumn(r).frame(maxWidth: .infinity)
                        sideColumn.frame(width: 320)
                    }
                } else {
                    VStack(alignment: .leading, spacing: 16) {
                        if lookup != nil { lookupCard }
                        mainColumn(r)
                        phrasesCard
                    }
                }
            }
        }
        .onAppear {
            let saved = UserDefaults.standard.double(forKey: "lesen-schrift-pt")
            if saved >= 14 && saved <= 26 { fontSize = CGFloat(saved) }
            reactionText = app.savedString(reactDraftKey)
            app.keyHandler = { event in
                if event.keyCode == 53 && lookup != nil { // Escape
                    lookup = nil
                    activeGlossIndex = nil
                    return true
                }
                return false
            }
        }
        .task(id: readingID) { await load() }
    }

    private func mainColumn(_ r: ReadingDetailResponse) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            PanelCard {
                VStack(alignment: .leading, spacing: 6) {
                    Text(r.title)
                        .font(.custom("Iowan Old Style", size: fontSize * 1.48))
                        .fontWeight(.bold)
                        .textSelection(.enabled)
                    Text("Doppelklick auf ein Wort oder Ausdruck markieren für eine Erklärung")
                        .font(Theme.Typography.caption)
                        .foregroundStyle(Theme.muted)
                        .padding(.bottom, 12)

                    ReadingArticleTextView(
                        paragraphs: keptParagraphs,
                        glosses: prep?.glosses ?? [],
                        activeGlossIndex: activeGlossIndex,
                        fontSize: fontSize,
                        onGlossTap: { idx in showPreparedGloss(idx) },
                        onLookup: { phrase, para in explainPhrase(phrase, in: para) }
                    )
                }
                .frame(maxWidth: max(620, fontSize * 34), alignment: .leading)
                .frame(maxWidth: .infinity, alignment: .center)
                .padding(.horizontal, 24)
                .padding(.vertical, 20)
            }

            reactionPanel
        }
    }

    private var sideColumn: some View {
        VStack(alignment: .leading, spacing: 16) {
            if lookup != nil { lookupCard }
            phrasesCard
        }
    }

    @ViewBuilder
    private var lookupCard: some View {
        if let lk = lookup {
            PanelCard(accentBorder: Theme.accent) {
                HStack(alignment: .top) {
                    HStack(spacing: 6) {
                        Text(lk.gloss?.de ?? lk.title).font(.system(size: 15.5, weight: .bold)).foregroundStyle(Theme.text)
                        SpeakButton(text: lk.gloss?.de ?? lk.title)
                    }
                    Spacer()
                    Button("Schließen") {
                        lookup = nil
                        activeGlossIndex = nil
                    }
                    .buttonStyle(AppGhostButtonStyle(compact: true, tint: Theme.muted))
                }
                if lk.loading {
                    LoadingView("Erkläre …")
                } else if let err = lk.error {
                    ErrorBanner(err)
                } else if let g = lk.gloss {
                    Text(g.en).font(.system(size: 14.5)).foregroundStyle(Theme.text)
                    if let note = g.note, !note.isEmpty {
                        Text(note).font(.system(size: 13.5)).foregroundStyle(Theme.muted)
                    }
                    AddGlossVocabButton(gloss: g)
                }
            }
        }
    }

    private var phrasesCard: some View {
        PanelCard {
            HStack {
                HStack(spacing: 4) {
                    Text("Wendungen").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                    if prep != nil {
                        Text("· \(matchedGlossIndices.count)")
                            .font(.system(size: 13.5))
                            .foregroundStyle(Theme.muted)
                    }
                }
                Spacer()
                if prep == nil && !preparing {
                    Button(prepError != nil ? "Erneut versuchen" : "Vorbereiten") { runPrepare() }
                        .buttonStyle(AppSecondaryButtonStyle(compact: true))
                }
            }

            if preparing {
                LoadingView("Wird vorbereitet …")
            } else if let prepError {
                ErrorBanner(prepError)
            } else if let glosses = prep?.glosses {
                let shown = matchedGlossIndices
                if shown.isEmpty {
                    Text("Keine im Text gefunden.").font(.system(size: 14)).foregroundStyle(Theme.muted)
                } else {
                    VStack(spacing: 0) {
                        ForEach(Array(shown.enumerated()), id: \.element) { pos, idx in
                            if pos > 0 { Divider().overlay(Theme.border) }
                            let g = glosses[idx]
                            VStack(alignment: .leading, spacing: 2) {
                                Button {
                                    showPreparedGloss(idx)
                                } label: {
                                    Text(g.de)
                                        .font(.system(size: 14.5, weight: .semibold))
                                        .foregroundStyle(activeGlossIndex == idx ? Theme.accent : Theme.text)
                                        .multilineTextAlignment(.leading)
                                }
                                .buttonStyle(.plain)
                                .pointingHandCursor()
                                Text(g.en).font(.system(size: 13.5)).foregroundStyle(Theme.muted)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.vertical, 8)
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private var reactionPanel: some View {
        PanelCard {
            HStack {
                Text("Kurze Reaktion").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                Spacer()
                if prep == nil && savedReaction == nil && !preparing {
                    Button(prepError != nil ? "Erneut versuchen" : "Vorbereiten") { runPrepare() }
                        .buttonStyle(AppSecondaryButtonStyle(compact: true))
                }
            }

            if let saved = savedReaction, !showReactionForm {
                if let prompt = prep?.reaction_prompt, !prompt.isEmpty {
                    PromptBox {
                        Text(prompt).font(.system(size: 15.5)).foregroundStyle(Theme.text)
                        RedemittelChipsView(phrases: prep?.reaction_phrases ?? [], draftText: saved.answer, optionalLabel: true)
                    }
                }
                TextFeedbackView(answer: saved.answer, feedback: saved.feedback)
                HStack(spacing: 6) {
                    Button(recheckBusy ? "Wird geprüft …" : "Neu prüfen") {
                        recheckReaction(saved)
                    }
                    .buttonStyle(AppGhostButtonStyle(compact: true))
                    .disabled(recheckBusy)

                    Button("Nochmal schreiben") {
                        showReactionForm = true
                    }
                    .buttonStyle(AppGhostButtonStyle(compact: true))
                }
                .padding(.leading, -8)
            } else if preparing {
                LoadingView("Wird vorbereitet …")
            } else if let prepError, prep == nil {
                ErrorBanner(prepError)
            } else if let prompt = prep?.reaction_prompt, !prompt.isEmpty {
                PromptBox {
                    Text(prompt).font(.system(size: 15.5)).foregroundStyle(Theme.text)
                    RedemittelChipsView(phrases: prep?.reaction_phrases ?? [], draftText: reactionText, optionalLabel: true)
                }
                StyledTextEditor(
                    text: $reactionText,
                    placeholder: "2–4 Sätze auf Deutsch …",
                    minHeight: 96,
                    isDisabled: reactionSubmitting,
                    submitOnEnter: false,
                    submitOnCmdEnter: true,
                    insertRequest: reactionInsertReq,
                    onSubmit: submitReaction
                )
                .onChange(of: reactionText) { _, val in app.saveString(val, forKey: reactDraftKey) }

                UmlautBar { ch in reactionInsertReq = NativeTextEditor.InsertTextRequest(ch) }

                Text("\(TextUtilities.wordCount(reactionText)) Wörter · Ziel 2–4 Sätze")
                    .font(.system(size: 13))
                    .foregroundStyle(Theme.muted)
                    .monospacedDigit()

                HStack(spacing: 10) {
                    Button {
                        submitReaction()
                    } label: {
                        if reactionSubmitting {
                            HStack(spacing: 6) {
                                ProgressView().controlSize(.mini)
                                Text("Wird geprüft …")
                            }
                        } else {
                            Text("Prüfen ⌘↵")
                        }
                    }
                    .buttonStyle(AppPrimaryButtonStyle())
                    .disabled(reactionSubmitting || reactionText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)

                    MicButton(targetID: "read-react-\(readingID)", text: $reactionText, disabled: reactionSubmitting)
                }
            }
        }
    }

    // MARK: - Actions

    private func load() async {
        loading = true
        error = nil
        do {
            let r: ReadingDetailResponse = try await app.api.get("/api/read/\(readingID)")
            reading = r
            prep = r.prep
            savedReaction = r.reaction
            showReactionForm = false
        } catch {
            self.error = error
        }
        loading = false
    }

    private func adjustFontSize(_ delta: CGFloat) {
        fontSize = min(26, max(14, fontSize + delta))
        UserDefaults.standard.set(Double(fontSize), forKey: "lesen-schrift-pt")
    }

    private func showPreparedGloss(_ idx: Int) {
        guard let glosses = prep?.glosses, idx < glosses.count else { return }
        activeGlossIndex = idx
        let g = glosses[idx]
        lookup = LookupState(title: g.de, loading: false, gloss: g, error: nil)
    }

    private func explainPhrase(_ rawPhrase: String, in paragraph: String) {
        let trimSet = CharacterSet(charactersIn: "„“\"'(.,;:!?”) ")
        let phrase = rawPhrase.trimmingCharacters(in: trimSet)
        guard !phrase.isEmpty, phrase.split(whereSeparator: { $0.isWhitespace }).count <= 12 else { return }
        lookupSeq += 1
        let seq = lookupSeq
        activeGlossIndex = nil
        let sentence = TextUtilities.extractReadSentence(paragraph: paragraph, phrase: phrase)
        lookup = LookupState(title: phrase, loading: true, gloss: nil, error: nil)

        Task {
            do {
                struct Req: Encodable { let sentence: String; let phrase: String }
                let g: GlossItem = try await app.api.post("/api/read/explain", body: Req(sentence: sentence, phrase: phrase))
                guard seq == lookupSeq else { return }
                lookup = LookupState(title: g.de, loading: false, gloss: g, error: nil)
            } catch {
                guard seq == lookupSeq else { return }
                lookup = LookupState(title: phrase, loading: false, gloss: nil, error: error)
            }
        }
    }

    private func runPrepare() {
        preparing = true
        prepError = nil
        Task {
            do {
                let res: ReadingPrepareResponse = try await app.api.post("/api/read/\(readingID)/prepare")
                prep = res.prep
            } catch {
                prepError = error
            }
            preparing = false
        }
    }

    private func submitReaction() {
        let trimmed = reactionText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !reactionSubmitting else { return }
        app.dictation.cancel()
        reactionSubmitting = true
        Task {
            do {
                let res: ReadingReaction = try await app.api.post("/api/read/\(readingID)/react", body: ["answer": trimmed])
                app.saveString("", forKey: reactDraftKey)
                reactionText = ""
                savedReaction = res
                showReactionForm = false
            } catch {
                app.showToast(error.localizedDescription, duration: 4.5)
            }
            reactionSubmitting = false
        }
    }

    private func recheckReaction(_ current: ReadingReaction) {
        recheckBusy = true
        Task {
            do {
                let updated: ReadingReaction = try await app.api.post("/api/recheck", body: ["attempt_id": current.attempt_id])
                savedReaction = updated
            } catch {
                app.showToast(error.localizedDescription)
            }
            recheckBusy = false
        }
    }
}

// MARK: - Native AppKit Serif Reading View (Gloss Links + Double-Click & Multi-Word Selection Lookup)

private struct ReadingArticleTextView: NSViewRepresentable {
    let paragraphs: [String]
    let glosses: [GlossItem]
    let activeGlossIndex: Int?
    let fontSize: CGFloat
    let onGlossTap: (Int) -> Void
    let onLookup: (String, String) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> InteractiveArticleNSTextView {
        let tv = InteractiveArticleNSTextView()
        tv.coordinator = context.coordinator
        tv.delegate = context.coordinator
        tv.isEditable = false
        tv.isSelectable = true
        tv.drawsBackground = false
        tv.isRichText = true
        tv.textContainerInset = .zero
        tv.textContainer?.lineFragmentPadding = 0
        tv.textContainer?.widthTracksTextView = true
        tv.isVerticallyResizable = true
        tv.isHorizontallyResizable = false
        tv.linkTextAttributes = [
            .cursor: NSCursor.pointingHand
        ]
        tv.selectedTextAttributes = [
            .backgroundColor: Theme.nsAccentSoft
        ]
        applyContent(to: tv, context: context)
        return tv
    }

    func updateNSView(_ tv: InteractiveArticleNSTextView, context: Context) {
        context.coordinator.parent = self
        applyContent(to: tv, context: context)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: InteractiveArticleNSTextView, context: Context) -> CGSize? {
        let width = proposal.width ?? 620
        guard let tc = nsView.textContainer, let lm = nsView.layoutManager else {
            return CGSize(width: width, height: 200)
        }
        tc.containerSize = NSSize(width: width, height: .greatestFiniteMagnitude)
        lm.ensureLayout(for: tc)
        let used = lm.usedRect(for: tc)
        return CGSize(width: width, height: ceil(used.height) + 8)
    }

    private func applyContent(to tv: InteractiveArticleNSTextView, context: Context) {
        let fingerprint = "\(paragraphs.count)|\(paragraphs.first?.prefix(20) ?? "")|\(glosses.count)|\(activeGlossIndex ?? -1)|\(fontSize)"
        guard context.coordinator.lastFingerprint != fingerprint else { return }
        context.coordinator.lastFingerprint = fingerprint

        let serifFont = NSFont(name: "Iowan Old Style", size: fontSize)
            ?? NSFont(name: "Charter", size: fontSize)
            ?? NSFont(name: "Georgia", size: fontSize)
            ?? NSFont.systemFont(ofSize: fontSize)

        let pStyle = NSMutableParagraphStyle()
        pStyle.lineHeightMultiple = 1.65
        pStyle.paragraphSpacing = fontSize * 0.95
        pStyle.hyphenationFactor = 0.85

        // Find first non-overlapping word-boundary match for each gloss
        var marksPerPara: [Int: [(NSRange, Int)]] = [:]
        for (gi, g) in glosses.enumerated() {
            let candidates = [g.stelle, g.de].compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
            var placed = false
            for cand in candidates {
                for (pi, para) in paragraphs.enumerated() {
                    if let r = TextUtilities.findPhraseRange(in: para, phrase: cand) {
                        let nsRange = NSRange(r, in: para)
                        let overlaps = (marksPerPara[pi] ?? []).contains { NSIntersectionRange($0.0, nsRange).length > 0 }
                        if !overlaps {
                            marksPerPara[pi, default: []].append((nsRange, gi))
                            placed = true
                            break
                        }
                    }
                }
                if placed { break }
            }
        }

        let attr = NSMutableAttributedString()
        var paraRanges: [(NSRange, String)] = []

        for (pi, para) in paragraphs.enumerated() {
            let start = attr.length
            let paraAttr = NSMutableAttributedString(string: para, attributes: [
                .font: serifFont,
                .foregroundColor: NSColor.labelColor,
                .paragraphStyle: pStyle
            ])
            for (r, gi) in marksPerPara[pi] ?? [] {
                let isCurrent = activeGlossIndex == gi
                var attrs: [NSAttributedString.Key: Any] = [
                    .link: URL(string: "deutschgloss://\(gi)")!,
                    .underlineStyle: NSUnderlineStyle.single.rawValue | NSUnderlineStyle.patternDot.rawValue,
                    .underlineColor: isCurrent ? Theme.nsAccent : Theme.nsMuted,
                    .foregroundColor: Theme.nsText
                ]
                if isCurrent {
                    attrs[.backgroundColor] = Theme.nsAccentSoft
                }
                paraAttr.addAttributes(attrs, range: r)
            }
            attr.append(paraAttr)
            let range = NSRange(location: start, length: paraAttr.length)
            paraRanges.append((range, para))
            if pi < paragraphs.count - 1 {
                attr.append(NSAttributedString(string: "\n", attributes: [.font: serifFont, .paragraphStyle: pStyle]))
            }
        }

        context.coordinator.paragraphRanges = paraRanges
        tv.textStorage?.setAttributedString(attr)
        tv.invalidateIntrinsicContentSize()
    }

    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: ReadingArticleTextView
        var lastFingerprint = ""
        var paragraphRanges: [(NSRange, String)] = []

        init(_ parent: ReadingArticleTextView) { self.parent = parent }

        func textView(_ textView: NSTextView, clickedOnLink link: Any, at charIndex: Int) -> Bool {
            if let url = link as? URL, url.scheme == "deutschgloss", let host = url.host, let idx = Int(host) {
                parent.onGlossTap(idx)
                return true
            }
            return false
        }

        func paragraph(at charIndex: Int) -> String {
            for (r, text) in paragraphRanges {
                if charIndex >= r.location && charIndex <= r.location + r.length {
                    return text
                }
            }
            return parent.paragraphs.joined(separator: "\n\n")
        }
    }

    final class InteractiveArticleNSTextView: NSTextView {
        weak var coordinator: Coordinator?

        override func mouseUp(with event: NSEvent) {
            super.mouseUp(with: event)
            guard let coord = coordinator else { return }
            let selRange = selectedRange()
            guard selRange.length > 0, let full = textStorage?.string as NSString? else { return }
            // Ignore clicks on prepared gloss links (handled by clickedOnLink).
            if let attrs = textStorage?.attributes(at: selRange.location, effectiveRange: nil), attrs[.link] != nil {
                return
            }
            let selectedText = full.substring(with: selRange)
                .split(whereSeparator: { $0.isWhitespace })
                .joined(separator: " ")
            guard !selectedText.isEmpty else { return }
            let wordCount = selectedText.split(separator: " ").count
            if event.clickCount == 2 || wordCount >= 2 {
                let para = coord.paragraph(at: selRange.location)
                coord.parent.onLookup(selectedText, para)
            }
        }
    }
}
