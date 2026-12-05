import Foundation
import SwiftUI
import AppKit

enum UebenFilter: String, CaseIterable, Hashable {
    case alles
    case grammatik
    case formen

    var label: String {
        switch self {
        case .alles: return "Alles"
        case .grammatik: return "Grammatik"
        case .formen: return "Formen"
        }
    }
}

enum SchreibenTab: String, CaseIterable, Hashable {
    case saetze
    case texte

    var label: String {
        switch self {
        case .saetze: return "Sätze"
        case .texte: return "Texte"
        }
    }
}

enum LehrplanTab: String, CaseIterable, Hashable {
    case grammatik
    case formen

    var label: String {
        switch self {
        case .grammatik: return "Grammatik"
        case .formen: return "Formen"
        }
    }
}

enum FehlerTab: String, CaseIterable, Hashable {
    case ueben
    case hartnaeckig
    case verlauf

    var label: String {
        switch self {
        case .ueben: return "Gezielt üben"
        case .hartnaeckig: return "Hartnäckig"
        case .verlauf: return "Verlauf"
        }
    }
}

enum SidebarArea: String, CaseIterable, Identifiable, Hashable {
    case start
    case ueben
    case schreiben
    case gespraech
    case lesen
    case translate
    case lehrplan
    case wortschatz
    case fehler
    case settings

    var id: String { rawValue }

    var title: String {
        switch self {
        case .start: return "Start"
        case .ueben: return "Üben"
        case .schreiben: return "Schreiben"
        case .gespraech: return "Gespräch"
        case .lesen: return "Lesen"
        case .translate: return "Rückübersetzung"
        case .lehrplan: return "Lehrplan"
        case .wortschatz: return "Eigene Karten"
        case .fehler: return "Fehler"
        case .settings: return "Einstellungen"
        }
    }

    var symbol: String {
        switch self {
        case .start: return "house"
        case .ueben: return "square.stack.3d.up"
        case .schreiben: return "pencil.line"
        case .gespraech: return "bubble.left.and.bubble.right"
        case .lesen: return "book"
        case .translate: return "arrow.left.arrow.right"
        case .lehrplan: return "list.bullet.rectangle"
        case .wortschatz: return "bookmark"
        case .fehler: return "target"
        case .settings: return "slider.horizontal.3"
        }
    }
}

enum AppRoute: Equatable, Hashable {
    case start
    case ueben(filter: UebenFilter = .alles, ahead: Bool = false, formSet: String? = nil)
    case schreiben(tab: SchreibenTab? = nil, writingID: Int64? = nil, sentenceID: Int64? = nil)
    case gespraech(id: Int64? = nil)
    case lesen(id: Int64? = nil)
    case translate(id: Int64? = nil)
    case lehrplan(tab: LehrplanTab = .grammatik, focusItemID: String? = nil)
    case wortschatz
    case fehler(tab: FehlerTab = .ueben, presetDays: Int? = nil, sessionCategory: String? = nil, extraRound: Bool = false, stubbornID: Int64? = nil, stubbornChain: Bool = false)
    case settings

    var sidebarArea: SidebarArea {
        switch self {
        case .start: return .start
        case .ueben: return .ueben
        case .schreiben: return .schreiben
        case .gespraech: return .gespraech
        case .lesen: return .lesen
        case .translate: return .translate
        case .lehrplan: return .lehrplan
        case .wortschatz: return .wortschatz
        case .fehler: return .fehler
        case .settings: return .settings
        }
    }
}

struct ToastAction {
    let label: String
    let run: @MainActor () -> Void
}

struct ToastMessage: Identifiable {
    let id = UUID()
    let text: String
    let action: ToastAction?
}

struct SavedWriteDraft: Codable, Equatable {
    var level: String
    var cefr: String
    var title: String
    var task: String
    var source: String
    var words: [Int]
    var phrases: [WritingPhrase]
    var text: String
}

struct SavedSentenceDraft: Codable, Equatable {
    var id: Int64?
    var cefr: String
    var task: SentenceTaskSpec
    var text: String
    var retried: Bool
}

@MainActor
final class BadgeStore: ObservableObject {
    @Published var badges: BadgesResponse?
}

@MainActor
final class ToastStore: ObservableObject {
    @Published var toast: ToastMessage?
}

@MainActor
final class VocabSavedStore: ObservableObject {
    @Published var savedKeys: Set<String> = []

    func isSaved(key: String, de: String) -> Bool {
        if !key.isEmpty && savedKeys.contains(key.lowercased()) { return true }
        if !de.isEmpty && savedKeys.contains(de.lowercased()) { return true }
        return false
    }
}

@MainActor
final class AppModel: ObservableObject {
    let backend = BackendManager()
    let api = APIClient()
    let speaker = SpeechSpeaker()
    let dictation = DictationService()

    // Decoupled stores so badge/toast/vocab updates never invalidate the whole app tree.
    let badgeStore = BadgeStore()
    let toastStore = ToastStore()
    let vocabStore = VocabSavedStore()

    @Published var route: AppRoute = .start
    @Published var reloadToken = UUID()
    @Published var textScale: Double = 1.0
    @Published var chatgptRefreshToken = UUID()

    // Non-reactive settings mirror and lightweight stale-while-revalidate view caches.
    var formsEvery: Int = 6
    var speechRate: Double = 1.0
    var articlesCacheDay: String?
    var articlesCache: [ArticleSourceFeed]?
    var cachedStats: StatsResponse?
    var cachedLevel: LevelResponse?
    var cachedCurriculum: [CurriculumItem]?
    var cachedFormSets: [FormSetSummary]?
    var cachedVocab: [VocabCard]?
    var cachedErrorOverview: ErrorPracticeOverviewResponse?
    var cachedStubborn: StubbornOverviewResponse?

    var badges: BadgesResponse? { badgeStore.badges }

    // Navigation history for ⌘[ / ⌘]
    private var backStack: [AppRoute] = []
    private var forwardStack: [AppRoute] = []

    // Active view keyboard & undo hooks
    var keyHandler: ((NSEvent) -> Bool)?
    var undoAction: (@MainActor () -> Void)?

    // Persisted drafts (mirroring original localStorage keys)
    static let writeDraftKey = "schreiben-entwurf"
    static let sentenceDraftKey = "schreiben-satz-entwurf"

    private var started = false
    private var toastDismissTask: Task<Void, Never>?
    private var badgeRefreshTask: Task<Void, Never>?
    private var lastBadgeRefresh: Date = .distantPast
    private var keyMonitor: Any?

    var canGoBack: Bool { !backStack.isEmpty }
    var canGoForward: Bool { !forwardStack.isEmpty }

    init() {
        let savedZoom = UserDefaults.standard.double(forKey: "textScale")
        self.textScale = savedZoom >= 0.7 && savedZoom <= 1.6 ? savedZoom : 1.0

        api.onCountsMaybeChanged = { [weak self] in
            self?.scheduleRefreshBadges()
        }
        backend.onReady = { [weak self] url in
            self?.onBackendReady(url)
        }
        installKeyMonitor()
    }

    func start() {
        guard !started else { return }
        started = true
        backend.start()
    }

    func onBackendReady(_ url: URL) {
        guard api.baseURL != url else { return }
        api.baseURL = url
        Task {
            await loadSettingsMirror()
            await refreshSavedVocab()
        }
    }

    func navigate(to newRoute: AppRoute, recordHistory: Bool = true) {
        if newRoute == route {
            reloadCurrentView()
            return
        }
        if recordHistory {
            backStack.append(route)
            if backStack.count > 50 { backStack.removeFirst() }
            forwardStack.removeAll()
        }
        cleanupOnNavigate()
        route = newRoute
        if case .start = newRoute {} else {
            refreshBadgesIfStale()
        }
    }

    func selectSidebar(_ area: SidebarArea) {
        switch area {
        case .start: navigate(to: .start)
        case .ueben: navigate(to: .ueben())
        case .schreiben:
            let hasDraft = loadWriteDraft() != nil
            navigate(to: .schreiben(tab: hasDraft ? .texte : .saetze))
        case .gespraech: navigate(to: .gespraech())
        case .lesen: navigate(to: .lesen())
        case .translate: navigate(to: .translate())
        case .lehrplan: navigate(to: .lehrplan())
        case .wortschatz: navigate(to: .wortschatz)
        case .fehler: navigate(to: .fehler())
        case .settings: navigate(to: .settings)
        }
    }

    func goBack() {
        guard let prev = backStack.popLast() else { return }
        forwardStack.append(route)
        cleanupOnNavigate()
        route = prev
        refreshBadgesIfStale()
    }

    func goForward() {
        guard let next = forwardStack.popLast() else { return }
        backStack.append(route)
        cleanupOnNavigate()
        route = next
        refreshBadgesIfStale()
    }

    func reloadCurrentView() {
        cleanupOnNavigate()
        clearViewCaches()
        reloadToken = UUID()
        scheduleRefreshBadges()
    }

    func clearViewCaches() {
        cachedStats = nil
        cachedLevel = nil
        cachedCurriculum = nil
        cachedFormSets = nil
        cachedVocab = nil
        cachedErrorOverview = nil
        cachedStubborn = nil
    }

    private func cleanupOnNavigate() {
        keyHandler = nil
        undoAction = nil
        speaker.stop()
        speaker.lastSpoken = ""
        dictation.cancel()
    }

    func handleIncomingURL(_ url: URL) {
        guard url.scheme == "deutschtrainer" else { return }
        NSApp.activate(ignoringOtherApps: true)
        if url.host == "settings" {
            chatgptRefreshToken = UUID()
            if route != .settings {
                navigate(to: .settings)
            }
        }
    }

    // MARK: - Zoom

    func zoomIn() { setTextScale(textScale + 0.1) }
    func zoomOut() { setTextScale(textScale - 0.1) }
    func zoomReset() { setTextScale(1.0) }

    func setTextScale(_ value: Double) {
        let clamped = min(1.5, max(0.8, (value * 10).rounded() / 10))
        textScale = clamped
        UserDefaults.standard.set(clamped, forKey: "textScale")
    }

    // MARK: - Settings & Badges

    func loadSettingsMirror() async {
        if let res: SettingsResponse = try? await api.get("/api/settings") {
            formsEvery = res.settings.forms_every
            speechRate = res.settings.speech_rate
            speaker.speechRate = res.settings.speech_rate
        }
    }

    func applySettings(_ s: AppSettings) {
        formsEvery = s.forms_every
        speechRate = s.speech_rate
        speaker.speechRate = s.speech_rate
    }

    func applyBadgesFromStats(_ s: StatsResponse) {
        cachedStats = s
        lastBadgeRefresh = Date()
        let flagged = s.forms_counts.flagged ?? 0
        let next = BadgesResponse(
            ueben: s.counts.due + s.forms_counts.due + flagged,
            grammatik: s.counts.due,
            formen: s.forms_counts.due + flagged,
            flagged: flagged,
            topics: s.counts,
            forms: s.forms_counts
        )
        if badgeStore.badges != next {
            badgeStore.badges = next
        }
    }

    func refreshBadgesIfStale() {
        if badgeStore.badges == nil || Date().timeIntervalSince(lastBadgeRefresh) > 60 {
            scheduleRefreshBadges()
        }
    }

    func scheduleRefreshBadges() {
        badgeRefreshTask?.cancel()
        badgeRefreshTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 40_000_000)
            guard !Task.isCancelled, let self else { return }
            if let b: BadgesResponse = try? await self.api.get("/api/badges") {
                self.lastBadgeRefresh = Date()
                if self.badgeStore.badges != b {
                    self.badgeStore.badges = b
                }
            }
        }
    }

    func refreshSavedVocab() async {
        if let res: VocabListResponse = try? await api.get("/api/vocab") {
            cachedVocab = res.vocab
            setSavedVocab(res.vocab)
        }
    }

    func setSavedVocab(_ list: [VocabCard]) {
        var keys = Set<String>()
        for v in list {
            if !v.de.isEmpty { keys.insert(v.de.lowercased()) }
            if let q = v.quelle, !q.isEmpty { keys.insert(q.lowercased()) }
        }
        if vocabStore.savedKeys != keys {
            vocabStore.savedKeys = keys
        }
    }

    func markVocabSaved(keys: [String]) {
        var updated = vocabStore.savedKeys
        for k in keys where !k.isEmpty {
            updated.insert(k.lowercased())
        }
        if updated != vocabStore.savedKeys {
            vocabStore.savedKeys = updated
        }
    }

    func isVocabSaved(key: String, de: String) -> Bool {
        vocabStore.isSaved(key: key, de: de)
    }

    func invalidateArticlesCache() {
        articlesCacheDay = nil
        articlesCache = nil
    }

    // MARK: - Toasts

    func showToast(_ text: String, action: ToastAction? = nil, duration: TimeInterval = 2.4) {
        toastDismissTask?.cancel()
        toastStore.toast = ToastMessage(text: text, action: action)
        let wait = action != nil ? max(duration, 6.0) : duration
        toastDismissTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(wait * 1_000_000_000))
            guard !Task.isCancelled else { return }
            self?.toastStore.toast = nil
        }
    }

    func dismissToast() {
        toastDismissTask?.cancel()
        toastStore.toast = nil
    }

    // MARK: - Persisted Preferences & Drafts

    func savedString(_ key: String, default fallback: String = "") -> String {
        UserDefaults.standard.string(forKey: key) ?? fallback
    }

    func saveString(_ value: String, forKey key: String) {
        if value.isEmpty {
            UserDefaults.standard.removeObject(forKey: key)
        } else {
            UserDefaults.standard.set(value, forKey: key)
        }
    }

    func loadWriteDraft() -> SavedWriteDraft? {
        guard let data = UserDefaults.standard.data(forKey: Self.writeDraftKey) else { return nil }
        return try? JSONDecoder().decode(SavedWriteDraft.self, from: data)
    }

    func saveWriteDraft(_ draft: SavedWriteDraft?) {
        if let draft, let data = try? JSONEncoder().encode(draft) {
            UserDefaults.standard.set(data, forKey: Self.writeDraftKey)
        } else {
            UserDefaults.standard.removeObject(forKey: Self.writeDraftKey)
        }
    }

    func loadSentenceDraft() -> SavedSentenceDraft? {
        guard let data = UserDefaults.standard.data(forKey: Self.sentenceDraftKey) else { return nil }
        return try? JSONDecoder().decode(SavedSentenceDraft.self, from: data)
    }

    func saveSentenceDraft(_ draft: SavedSentenceDraft?) {
        if let draft, let data = try? JSONEncoder().encode(draft) {
            UserDefaults.standard.set(data, forKey: Self.sentenceDraftKey)
        } else {
            UserDefaults.standard.removeObject(forKey: Self.sentenceDraftKey)
        }
    }

    // MARK: - Global Keyboard Monitor

    static func isEditingText() -> Bool {
        guard let fr = NSApp.keyWindow?.firstResponder else { return false }
        if let tv = fr as? NSTextView { return tv.isEditable }
        if let tf = fr as? NSTextField { return tf.isEditable }
        return false
    }

    static func currentTextIsEmpty() -> Bool {
        if let tv = NSApp.keyWindow?.firstResponder as? NSTextView, tv.isEditable {
            return tv.string.isEmpty
        }
        if let tf = NSApp.keyWindow?.firstResponder as? NSTextField, tf.isEditable {
            return tf.stringValue.isEmpty
        }
        return true
    }

    private func installKeyMonitor() {
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self else { return event }
            let mods = event.modifierFlags.intersection([.command, .control, .option, .shift])
            let chars = event.charactersIgnoringModifiers?.lowercased() ?? ""

            // Ctrl+Z (or Cmd+Z outside non-empty text inputs) triggers drill/form undo.
            if chars == "z" && (mods == .control || (mods == .command && (!Self.isEditingText() || Self.currentTextIsEmpty()))) {
                if let undo = self.undoAction {
                    undo()
                    return nil
                }
            }

            // V speaks the last spoken phrase when not typing in an input.
            if chars == "v" && mods.isEmpty && !Self.isEditingText() && !self.speaker.lastSpoken.isEmpty {
                self.speaker.speak(self.speaker.lastSpoken)
                return nil
            }

            if let handler = self.keyHandler, handler(event) {
                return nil
            }
            return event
        }
    }
}
