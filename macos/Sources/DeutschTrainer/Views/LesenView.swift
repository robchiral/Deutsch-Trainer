import SwiftUI
import AppKit

struct LesenView: View {
    let readingID: Int64?

    var body: some View {
        if let id = readingID {
            ReadingDetailView(readingID: id).id(id)
        } else {
            ReadingIndexView()
        }
    }
}

// MARK: - Lesen Index (Articles + Saved Readings + Paste)

struct ArticleFeed {
    struct FlatArticle: Identifiable {
        let id: String
        let sourceID: String
        let sourceName: String
        let title: String
        let link: String
        let date: Int64
        let teaser: String
    }

    let hasSources: Bool
    let items: [FlatArticle]

    init(_ sources: [ArticleSourceFeed]) {
        hasSources = !sources.isEmpty
        items = sources.flatMap { src in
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
    }
}

private struct ReadingIndexView: View {
    @EnvironmentObject var app: AppModel

    @State private var readings: [ReadingSummary] = []
    @State private var feed: ArticleFeed?
    @State private var loadingArticles = false
    @State private var refreshingArticles = false
    @State private var articlesError: Error?
    @State private var importingLink: String?
    @State private var refreshID = 0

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
        .task { await loadReadings() }
        .task(id: refreshID) { await loadArticles(forceRefresh: refreshID > 0) }
        .alert("Text löschen?", isPresented: Binding(get: { deleteTarget != nil }, set: { if !$0 { deleteTarget = nil } })) {
            Button("Abbrechen", role: .cancel) { deleteTarget = nil }
            Button("Löschen", role: .destructive) {
                if let r = deleteTarget { deleteReading(r) }
                deleteTarget = nil
            }
        }
    }

    private var articlesPanel: some View {
        let flatItems = feed?.items ?? []

        return PanelCard {
            HStack {
                Text("Neue Artikel").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                Spacer()
                Button(refreshingArticles ? "Aktualisiert …" : "Aktualisieren") {
                    refreshID += 1
                }
                .buttonStyle(AppGhostButtonStyle(compact: true))
                .disabled(refreshingArticles || loadingArticles)
            }

            if loadingArticles && feed == nil {
                LoadingView("Lade Artikel …")
            } else if let articlesError {
                ErrorBanner(articlesError)
            } else if flatItems.isEmpty {
                Text(feed?.hasSources != true ? "Keine Quellen gewählt (Einstellungen → Lernen)." : "Gerade keine Artikel erreichbar.")
                    .font(.system(size: 14))
                    .foregroundStyle(Theme.muted)
            } else {
                LazyVStack(spacing: 0) {
                    ForEach(flatItems) { a in
                        if a.id != flatItems.first?.id { Divider().overlay(Theme.border) }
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

    private func loadArticles(forceRefresh: Bool) async {
        if !forceRefresh, app.articlesCacheDay == Self.todayKey, let cached = app.articlesCache {
            feed = cached
            return
        }
        if forceRefresh { app.invalidateArticlesCache() }
        loadingArticles = feed == nil
        refreshingArticles = forceRefresh
        articlesError = nil
        defer {
            loadingArticles = false
            refreshingArticles = false
        }
        do {
            for attempt in 0...4 {
                if attempt > 0 { try await Task.sleep(for: .seconds(4)) }
                let path = forceRefresh && attempt == 0 ? "/api/articles?refresh=true" : "/api/articles"
                let res: ArticlesResponse = try await app.api.get(path)
                try Task.checkCancellation()
                let updated = ArticleFeed(res.sources)
                feed = updated
                loadingArticles = false
                guard res.refreshing == true else {
                    if !updated.hasSources || !updated.items.isEmpty {
                        app.articlesCacheDay = Self.todayKey
                        app.articlesCache = updated
                    }
                    return
                }
                refreshingArticles = true
            }
        } catch {
            if !Task.isCancelled { articlesError = error }
        }
    }

    private func importArticle(_ a: ArticleFeed.FlatArticle) {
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

    @State private var article: ReadingArticle?
    @State private var loading = true
    @State private var error: Error?

    private var prep: ReadingPrep? { article?.reading.prep }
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

    var body: some View {
        PageContainer { width in
            PageHeader("Lesen", subtitle: article.map { "\($0.minutes) Min. Lesezeit" } ?? "") {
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
            } else if let article {
                if width >= 960 {
                    HStack(alignment: .top, spacing: 18) {
                        mainColumn(article).frame(maxWidth: .infinity)
                        sideColumn.frame(width: 320)
                    }
                } else {
                    VStack(alignment: .leading, spacing: 16) {
                        if lookup != nil { lookupCard }
                        mainColumn(article)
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
                    closeLookup()
                    return true
                }
                return false
            }
        }
        .task(id: readingID) { await load() }
    }

    private func mainColumn(_ article: ReadingArticle) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            PanelCard {
                VStack(alignment: .leading, spacing: 6) {
                    Text(article.reading.title)
                        .font(.custom("Iowan Old Style", size: fontSize * 1.48))
                        .fontWeight(.bold)
                        .textSelection(.enabled)
                    Text("Doppelklick auf ein Wort oder Ausdruck markieren für eine Erklärung")
                        .font(Theme.Typography.caption)
                        .foregroundStyle(Theme.muted)
                        .padding(.bottom, 12)

                    ReadingArticleTextView(
                        article: article,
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
                        closeLookup()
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
                        Text("· \(article?.marks.count ?? 0)")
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
                let shown = article?.marks ?? []
                if shown.isEmpty {
                    Text("Keine im Text gefunden.").font(.system(size: 14)).foregroundStyle(Theme.muted)
                } else {
                    VStack(spacing: 0) {
                        ForEach(shown, id: \.index) { mark in
                            let idx = mark.index
                            if idx != shown.first?.index { Divider().overlay(Theme.border) }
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
            guard !Task.isCancelled else { return }
            article = ReadingArticle(r)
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

    private func closeLookup() {
        lookupSeq += 1
        lookup = nil
        activeGlossIndex = nil
    }

    private func showPreparedGloss(_ idx: Int) {
        guard let glosses = prep?.glosses, idx < glosses.count else { return }
        lookupSeq += 1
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
        guard var reading = article?.reading else { return }
        preparing = true
        prepError = nil
        Task {
            do {
                let res: ReadingPrepareResponse = try await app.api.post("/api/read/\(readingID)/prepare")
                reading.prep = res.prep
                article = ReadingArticle(reading)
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
    let article: ReadingArticle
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
        applyContent(to: tv)
        return tv
    }

    func updateNSView(_ tv: InteractiveArticleNSTextView, context: Context) {
        let previous = context.coordinator.parent
        context.coordinator.parent = self
        if previous.article !== article || previous.fontSize != fontSize {
            applyContent(to: tv)
        } else if previous.activeGlossIndex != activeGlossIndex, let storage = tv.textStorage {
            storage.beginEditing()
            for mark in article.marks where mark.index == previous.activeGlossIndex || mark.index == activeGlossIndex {
                if mark.index == activeGlossIndex {
                    storage.addAttributes([.underlineColor: Theme.nsAccent, .backgroundColor: Theme.nsAccentSoft], range: mark.range)
                } else {
                    storage.addAttribute(.underlineColor, value: Theme.nsMuted, range: mark.range)
                    storage.removeAttribute(.backgroundColor, range: mark.range)
                }
            }
            storage.endEditing()
        }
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

    private func applyContent(to tv: InteractiveArticleNSTextView) {
        let serifFont = NSFont(name: "Iowan Old Style", size: fontSize)
            ?? NSFont(name: "Charter", size: fontSize)
            ?? NSFont(name: "Georgia", size: fontSize)
            ?? NSFont.systemFont(ofSize: fontSize)

        let pStyle = NSMutableParagraphStyle()
        pStyle.lineHeightMultiple = 1.65
        pStyle.paragraphSpacing = fontSize * 0.95
        pStyle.hyphenationFactor = 0.85

        let attr = NSMutableAttributedString(
            string: article.paragraphs.map(\.text).joined(separator: "\n"),
            attributes: [.font: serifFont, .foregroundColor: NSColor.labelColor, .paragraphStyle: pStyle]
        )
        for (index, range) in article.marks {
            attr.addAttributes([
                .link: URL(string: "deutschgloss://\(index)")!,
                .underlineStyle: NSUnderlineStyle.single.rawValue | NSUnderlineStyle.patternDot.rawValue,
                .underlineColor: activeGlossIndex == index ? Theme.nsAccent : Theme.nsMuted,
                .foregroundColor: Theme.nsText
            ], range: range)
            if activeGlossIndex == index {
                attr.addAttribute(.backgroundColor, value: Theme.nsAccentSoft, range: range)
            }
        }

        tv.textStorage?.setAttributedString(attr)
        tv.invalidateIntrinsicContentSize()
    }

    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: ReadingArticleTextView

        init(_ parent: ReadingArticleTextView) { self.parent = parent }

        func textView(_ textView: NSTextView, clickedOnLink link: Any, at charIndex: Int) -> Bool {
            if let url = link as? URL, url.scheme == "deutschgloss", let host = url.host, let idx = Int(host) {
                parent.onGlossTap(idx)
                return true
            }
            return false
        }

        func paragraph(at charIndex: Int) -> String {
            let paragraphs = parent.article.paragraphs
            return paragraphs.first { charIndex <= NSMaxRange($0.range) }?.text
                ?? paragraphs.map(\.text).joined(separator: "\n\n")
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
