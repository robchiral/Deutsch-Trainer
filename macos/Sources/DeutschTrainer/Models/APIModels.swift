import Foundation

// MARK: - Counts & Badges

struct QueueCounts: Codable, Equatable {
    var due: Int = 0
    var learning: Int = 0
    var young: Int = 0
    var mature: Int = 0
    var new_left: Int = 0
    var new_total: Int?
    var flagged: Int?
    var ahead: Int?
    var later: Int?
    var later_first: Int64?

    var reviews: Int { young + mature }
    var open: Int { new_left + learning + reviews }
}

struct BadgesResponse: Codable, Equatable {
    var ueben: Int
    var grammatik: Int
    var formen: Int
    var flagged: Int
    var topics: QueueCounts
    var forms: QueueCounts
}

// MARK: - Stats & Home

struct StatsResponse: Codable {
    var counts: QueueCounts
    var forms_counts: QueueCounts
    var forms_progress: FormsProgress
    var error_practice_open: Int
    var stubborn_open: Int?
    var open_passage: PassageSummary?
    var daily: DailySentences?
    var today: TodayStats
    var bank: BankStats
    var structures: StructuresStats
    var coverage: [LevelCoverage]
    var forecast: [Int]
    var forecast_split: ForecastSplit
    var levels: [LevelBreakdown]
    var activity: [ActivityDay]
}

struct TodayStats: Codable {
    var total: Int
    var correct: Int
    var streak: Int
    var minutes: Int
}

struct BankStats: Codable {
    var exercises: Int
    var seen: Int
    var solved: Int
    var last_right: Int
    var last_wrong: Int
}

struct StructuresStats: Codable {
    var started: Int
    var total: Int
}

struct LevelCoverage: Codable, Identifiable {
    var id: String { level }
    var level: String
    var exercises: Int
    var seen: Int
    var structures: Int
    var started: Int
}

struct ForecastSplit: Codable {
    var topics: [Int]
    var forms: [Int]
}

struct LevelBreakdown: Codable {
    var level: String
    var new: Int
    var learning: Int
    var review: Int
    var mature: Int
    var suspended: Int
    var total: Int
}

struct ActivityDay: Codable, Identifiable {
    var id: Int64 { day }
    var day: Int64
    var drill: Int?
    var repair: Int?
    var stubborn: Int?
    var translate: Int?
    var bank: Int?
    var form: Int?
    var write: Int?
    var sentence: Int?
    var talk: Int?
    var read: Int?
    var correct: Int?

    var writeTotal: Int { (write ?? 0) + (sentence ?? 0) + (read ?? 0) }
    var drillTotal: Int { (drill ?? 0) + (repair ?? 0) + (stubborn ?? 0) }
    var total: Int { drillTotal + (bank ?? 0) + (translate ?? 0) + (form ?? 0) + writeTotal + (talk ?? 0) }
}

struct FormsProgress: Codable {
    var learned: Int
    var mature: Int
    var total: Int
    var areas: [FormAreaProgress]
}

struct FormAreaProgress: Codable, Identifiable {
    var id: String { name }
    var name: String
    var learned: Int
    var total: Int
}

// MARK: - Level Estimate

struct LevelResponse: Codable {
    var history: [LevelHistoryEntry]
    var due: Bool
    var enough: Bool
    var own_texts: Int
    var min_texts: Int
    var domains: [LevelDomainMeta]
    var scale: [String]
}

struct LevelDomainMeta: Codable, Identifiable {
    var id: String
    var title: String
}

struct LevelHistoryEntry: Codable, Identifiable {
    var id: Int64 { created_at }
    var created_at: Int64
    var result: LevelEstimateResult
}

struct LevelEstimateResult: Codable {
    var summary: String?
    var domains: [LevelDomainScore]?
}

struct LevelDomainScore: Codable, Identifiable {
    var id: String
    var level: String
    var confidence: String?
    var evidence: String?
    var next_step: String?
}

// MARK: - Shared Grading & Feedback

struct ErrorItem: Codable, Identifiable {
    var id: String { "\(tag)|\(wrong)|\(right)|\(explanation)" }
    var wrong: String
    var right: String
    var tag: String
    var explanation: String
    var tag_title: String?
    var unlocated: Bool?
}

struct ImprovementItem: Codable, Identifiable {
    var id: String { "\(original)|\(better)|\(why)" }
    var original: String
    var better: String
    var why: String
}

struct ComparisonItem: Codable, Identifiable {
    var id: String { "\(learner ?? "")|\(original)|\(note)" }
    var learner: String?
    var original: String
    var note: String
}

struct GlossItem: Codable, Identifiable, Equatable {
    var id: String { "\(de)|\(en)|\(stelle ?? "")" }
    var en: String
    var de: String
    var stelle: String?
    var satz: String?
    var antworten: [String]?
    var note: String?
}

struct DrillFeedback: Codable {
    var meaning_ok: Bool?
    var meaning_note: String?
    var target: String?
    var errors: [ErrorItem]?
    var corrected: String?
    var improvements: [ImprovementItem]?
    var comment: String?
}

struct WritingFeedback: Codable {
    var corrected: String?
    var errors: [ErrorItem]?
    var improvements: [ImprovementItem]?
    var comment: String?
    var model: String?
    var used: [String]?
}

struct BacktranslationFeedback: Codable {
    var meaning_ok: Bool?
    var meaning_note: String?
    var errors: [ErrorItem]?
    var corrected: String?
    var comparison: [ComparisonItem]?
    var comment: String?
}

// MARK: - Drill & Exercise Bank

struct CardInfo: Codable, Identifiable {
    var id: String
    var level: String
    var category: String
    var title: String
    var kurz: String
    var rule: String
    var examples: [String]
    var is_new: Bool?
    var learning: Bool?
    var reps: Int?
    var lapses: Int?
    var due_days: Int?
}

struct AIDrillExercise: Codable, Identifiable {
    var id: Int64
    var task_type: String?
    var instruction: String
    var prompt: String
    var hint: String?
}

struct BankExercise: Codable, Identifiable {
    var id: String
    var type: String
    var instruction: String
    var text: String?
    var gaps: Int?
    var options: [String]?
    var prefix: String?
    var suffix: String?
    var tiles: [String]?
    var words: [String]?
    var no_error: Bool?
    var task: String?
    var source: String?
}

struct DrillNextResponse: Codable {
    var done: Bool?
    var card: CardInfo?
    var bank: BankExercise?
    var follow_up_id: Int64?
    var exercise: AIDrillExercise?
    var ai: Bool?
    var early: Bool?
    var due_in: Int?
    var hold: Bool?
    var forms: FormsNextResponse?
}

struct GapResult: Codable {
    var given: String
    var expected: String
    var verdict: String
}

struct BankItemRef: Codable {
    var id: String
    var title: String?
}

struct BankAnswerResponse: Codable {
    var attempt_id: Int64
    var verdict: String
    var note: String?
    var solution: String
    var expected: String?
    var credited_forms: [String]?
    var alternatives: [String]?
    var gaps: [GapResult]?
    var explanation: String?
    var item: BankItemRef?
    var suggested: Int
    var pace: String?
    var intervals: [String]
    var can_accept: Bool?
    var can_recheck: Bool?

    // Merged client-side after on-demand AI check / manual accept
    var ai: DrillFeedback?
    var aiAnswer: String?
    var aiAccepted: Bool?
    var manuallyAccepted: Bool?
}

struct BankRecheckResponse: Codable {
    var accepted: Bool
    var answer: String
    var ai: DrillFeedback
    var suggested: Int
}

struct BankAcceptResponse: Codable {
    var ok: Bool
    var suggested: Int
}

struct BankUnacceptResponse: Codable {
    var ok: Bool
    var verdict: String
    var suggested: Int
}

struct DrillAnswerResponse: Codable {
    var attempt_id: Int64
    var feedback: DrillFeedback
    var reference: String?
    var suggested: Int
    var intervals: [String]
}

struct DrillUndoResponse: Codable {
    var ok: Bool
    var attempt_id: Int64
    var intervals: [String]
}

// MARK: - Forms & Custom Cards (Eigene Karten)

struct FormItem: Codable, Identifiable {
    var id: String
    var kind: String
    var set: String
    var auto: Bool?
    var is_new: Bool?
    var learning: Bool?
    var flagged: Bool?
    var due_days: Int?
    var inf: String?
    var wort: String?
    var bedeutung: String?
    var satz: String?
    var englisch: String?
}

struct FormsNextResponse: Codable {
    var set_title: String?
    var items: [FormItem]
    var counts: QueueCounts
    var next_in: Int?
    var hold: Bool?
}

struct FormFieldResult: Codable, Identifiable {
    var id: String { "\(label)|\(given)|\(expected)" }
    var label: String
    var given: String
    var expected: String
    var ok: Bool
}

struct FormAnswerResponse: Codable {
    var attempt_id: Int64
    var verdict: String
    var fields: [FormFieldResult]
    var solution: String
    var hinweis: String?
    var rating: Int
    var archived: Bool?
    var intervals: [String]
    var next: String?
}

struct FormNextIntervalResponse: Codable {
    var ok: Bool
    var next: String?
}

struct FormSetSummary: Codable, Identifiable {
    var id: String { self.set }
    var set: String
    var title: String
    var gruppe: String?
    var item: String?
    var items: [String]?
    var total: Int
    var learned: Int
    var mature: Int?
    var due: Int
}

struct FormsOverviewResponse: Codable {
    var sets: [FormSetSummary]
    var counts: QueueCounts
}

struct VocabCard: Codable, Identifiable, Equatable {
    var id: Int64
    var en: String
    var de: String
    var satz: String
    var antworten: [String]
    var hinweis: String
    var created_at: Int64?
    var archived: Bool?
    var quelle: String?
    var auto_at: Int64?
    var state: Int?
    var due: Int64?
    var status: String?
}

struct VocabListResponse: Codable {
    var vocab: [VocabCard]
}

struct VocabSaveResponse: Codable {
    var id: Int64
    var new: Bool
    var card: VocabCard?
}

// MARK: - Writing (Texte & Sätze)

struct WritingPhrase: Codable, Identifiable, Equatable {
    var id: String
    var de: String
}

struct WritingTaskResponse: Codable, Equatable {
    var title: String
    var task: String
    var source: String?
    var words: [Int]
    var phrases: [WritingPhrase]?
}

struct WritingSummary: Codable, Identifiable {
    var id: Int64
    var created_at: Int64
    var level: String
    var title: String
    var words: Int
    var errors: Int
}

struct WritingListResponse: Codable {
    var writings: [WritingSummary]
}

struct WritingDetailResponse: Codable {
    var id: Int64
    var created_at: Int64
    var level: String
    var title: String
    var task: String
    var source: String?
    var text: String
    var feedback: WritingFeedback
    var words: Int
    var cefr: String?
    var attempt_id: Int64?
}

struct WritingSubmitResponse: Codable {
    var id: Int64
    var attempt_id: Int64
    var feedback: WritingFeedback
    var credited: Int?
    var words: Int?
}

struct SentenceTaskSpec: Codable, Equatable {
    var kind: String
    var title: String?
    var prompt: String?
    var starter: String?
    var source: String?
    var chunks: [String]?
    var sentences: [Int]?
}

struct SentenceTaskCreated: Codable, Equatable {
    var id: Int64
    var created_at: Int64?
    var cefr: String
    var task: SentenceTaskSpec
}

struct SentenceSummary: Codable, Identifiable {
    var id: Int64
    var created_at: Int64
    var kind: String
    var cefr: String
    var title: String
    var done: Bool
    var words: Int
    var errors: Int
}

struct SentenceListResponse: Codable {
    var sentences: [SentenceSummary]
}

struct SentenceDetailResponse: Codable {
    var id: Int64
    var created_at: Int64
    var cefr: String
    var task: SentenceTaskSpec
    var answer: String?
    var words: Int
    var feedback: WritingFeedback?
    var attempt_id: Int64?
}

struct SentenceGradeResponse: Codable {
    var id: Int64
    var attempt_id: Int64
    var feedback: WritingFeedback
}

// MARK: - Conversation (Gespräch)

struct TalkCategory: Codable, Identifiable {
    var id: String
    var title: String
}

struct TalkScenariosResponse: Codable {
    var categories: [TalkCategory]
}

struct TalkSummaryRow: Codable, Identifiable {
    var id: Int64
    var created_at: Int64
    var title: String
    var turns: Int
    var done: Bool
}

struct TalkListResponse: Codable {
    var conversations: [TalkSummaryRow]
}

struct TalkMessageFeedback: Codable {
    var corrected: String?
    var errors: [ErrorItem]?
    var better: String?
    var attempt_id: Int64?
}

struct TalkMessage: Codable, Identifiable {
    var localID: String?
    var role: String
    var text: String
    var feedback: TalkMessageFeedback?

    var id: String { localID ?? "\(role)|\(feedback?.attempt_id ?? 0)|\(text.prefix(40))" }

    enum CodingKeys: String, CodingKey {
        case role, text, feedback
    }
}

struct TalkSummary: Codable {
    var summary: String?
    var focus: [String]?
    var phrases: [GlossItem]?
}

struct TalkDetailResponse: Codable {
    var id: Int64
    var title: String
    var context: String?
    var cefr: String
    var messages: [TalkMessage]
    var summary: TalkSummary?
    var created_at: Int64?
}

struct TalkStartResponse: Codable {
    var id: Int64
    var title: String
    var context: String?
    var cefr: String
    var messages: [TalkMessage]
}

struct TalkSayResponse: Codable {
    var reply: String
    var feedback: TalkMessageFeedback
}

struct TalkRecheckResponse: Codable {
    var feedback: TalkMessageFeedback
}

struct TalkEndResponse: Codable {
    var summary: TalkSummary?
    var deleted: Bool?
}

// MARK: - Reading (Lesen) & Articles

struct ReadingSummary: Codable, Identifiable {
    var id: Int64
    var created_at: Int64
    var title: String
    var reacted: Bool
}

struct ReadingListResponse: Codable {
    var readings: [ReadingSummary]
}

struct ArticleFeedItem: Codable, Identifiable {
    var id: String { link }
    var title: String
    var link: String
    var date: Int64?
    var teaser: String?
}

struct ArticleSourceFeed: Codable, Identifiable {
    var id: String
    var name: String
    var items: [ArticleFeedItem]
}

struct ArticlesResponse: Codable {
    var sources: [ArticleSourceFeed]
    var refreshing: Bool?
}

struct IDResponse: Codable {
    var id: Int64
}

struct ReadingPrep: Codable {
    var drop_paragraphs: [Int]?
    var glosses: [GlossItem]?
    var reaction_prompt: String?
    var reaction_phrases: [String]?
}

struct ReadingReaction: Codable {
    var attempt_id: Int64
    var answer: String
    var feedback: WritingFeedback
}

struct ReadingDetailResponse: Codable {
    var id: Int64
    var title: String
    var text: String
    var paragraphs: [String]?
    var created_at: Int64
    var prep: ReadingPrep?
    var reaction: ReadingReaction?
}

struct ReadingPrepareResponse: Codable {
    var prep: ReadingPrep
}

// MARK: - Back-Translation (Rückübersetzung)

/// Daily sentences: `ready`, `done`, `open`, and from `/api/daily` also `preparing` or `off` (no AI).
struct DailySentences: Codable {
    var state: String
    var id: Int64?
    var done: Int
    var total: Int
}

struct PassageSummary: Codable, Identifiable {
    var id: Int64
    var title: String
    var source: String
    var created_at: Int64
    var total: Int
    var done: Int
}

struct PassagesListResponse: Codable {
    var passages: [PassageSummary]
}

struct PassageChunk: Codable, Identifiable {
    var id: Int64
    var passage_id: Int64
    var idx: Int
    var german: String
    var english: String
    var done_at: Int64?
}

struct PassageDetailResponse: Codable {
    var id: Int64
    var title: String
    var daily: Bool?
    var chunks: [PassageChunk]
}

struct ChunkGlossesResponse: Codable {
    var glosses: [GlossItem]
}

struct ChunkAnswerResponse: Codable {
    var attempt_id: Int64
    var feedback: BacktranslationFeedback
    var original: String
}

// MARK: - Curriculum (Lehrplan)

struct CurriculumItem: Codable, Identifiable {
    var id: String
    var level: String
    var category: String
    var title: String
    var kurz: String
    var rule: String
    var examples: [String]
    var order: Int
    var state: Int
    var due: Int64?
    var reps: Int
    var lapses: Int
    var stability: Double
    var suspended: Bool
    var priority: Int
    var errors: Int
    var bank: Int
}

struct CurriculumResponse: Codable {
    var items: [CurriculumItem]
}

// MARK: - Error Practice & History (Fehler)

struct ErrorTargetItem: Codable, Identifiable {
    var id: Int64
    var kind: String
    var category: String
    var tag: String
    var tag_title: String
    var focus: String
    var wrong: String
    var right: String
    var explanation: String
    var attempts: Int
    var hits: Int
    var source_created_at: Int64
}

struct ErrorPracticeCategory: Codable, Identifiable {
    var id: String { name }
    var name: String
    var count: Int
    var items: [ErrorTargetItem]
}

struct ErrorPracticeOverviewResponse: Codable {
    var total_open: Int
    var cleared_14d: Int
    var extra_available: Int
    var uncurated: Int
    var curating: Bool
    var ai_ready: Bool
    var categories: [ErrorPracticeCategory]
}

struct ErrorPracticeNextResponse: Codable {
    var done: Bool
    var extra: Bool?
    var remaining: Int
    var extra_available: Int?
    var target: ErrorTargetItem?
    var card: CardInfo?
    var exercise: BankExercise?
}

struct ErrorPracticeAnswerResponse: Codable {
    var attempt_id: Int64
    var passed: Bool
    var extra: Bool
    var verdict: String
    var note: String?
    var solution: String
    var expected: String?
    var alternatives: [String]?
    var gaps: [GapResult]?
    var explanation: String?
    var ai: DrillFeedback?
    var ai_answer: String?
    var ai_accepted: Bool?
    var can_recheck: Bool?
    var target: ErrorTargetItem
    var remaining: Int
}

struct ErrorPracticeReopenResponse: Codable {
    var ok: Bool
    var remaining: Int
}

// MARK: - Hartnäckig (stubborn items)

struct StubbornDay: Codable {
    var day: Int64
    var ok: Bool
}

struct StubbornMiss: Codable {
    var wrong: String
    var right: String
    var count: Int
    var task: String?
}

struct StubbornItem: Codable, Identifiable {
    var id: Int64
    var kind: String
    var target: String
    var label: String
    var group: String
    var sub: String
    var misses: Int
    var cold_days: Int
    var ok_since_miss: Int
    var needed: Int
    var days: [StubbornDay]
    var typical: [StubbornMiss]
    var muster: String?
    var practiced_today: Bool
    var rounds: Int
}

struct StubbornOverviewResponse: Codable {
    var items: [StubbornItem]
    var open: Int
    var practiced_today: Int
    var ai_ready: Bool
}

struct StubbornContrast: Codable {
    var wendung: String
    var beispiel: String
}

struct StubbornTask: Codable, Identifiable {
    var id: Int { index }
    var index: Int
    var fokus: String
    var exercise: BankExercise
}

struct StubbornFormInfo: Codable {
    var solution: String
    var hinweis: String?
}

struct StubbornRoundResponse: Codable {
    var item: StubbornItem
    var muster: String
    var erklaerung: String
    var kontrast: [StubbornContrast]
    var aufgaben: [StubbornTask]
    var eigener_satz: String?
    var next_id: Int64?
    var next_label: String?
    var card: CardInfo?
    var form: StubbornFormInfo?
}

struct StubbornAnswerResponse: Codable {
    var attempt_id: Int64
    var passed: Bool
    var verdict: String
    var note: String?
    var solution: String
    var expected: String?
    var alternatives: [String]?
    var gaps: [GapResult]?
    var explanation: String?
    var ai: DrillFeedback?
    var ai_answer: String?
    var ai_accepted: Bool?
    var can_recheck: Bool?
}

struct StubbornSentenceResponse: Codable {
    var attempt_id: Int64
    var passed: Bool
    var answer: String
    var ai: DrillFeedback
    var beispiel: String?
}

struct StubbornFinishResponse: Codable {
    var ok: Bool
    var next_id: Int64?
    var next_label: String?
    var open: Int
}

struct ErrorHistoryEntry: Codable, Identifiable {
    var id: String { "\(kind)|\(source_id)|\(created_at)" }
    var kind: String
    var source_id: Int64
    var attempt_kind: String
    var created_at: Int64
    var day: Int64
    var category: String
    var tag: String
    var tag_title: String
    var wrong: String
    var right: String
    var explanation: String
    var sentence: String?
    var count: Int
    var practice_status: String?
}

struct ErrorHistoryResponse: Codable {
    var days: Int
    var source: String
    var total: Int
    var open_by_category: [String: Int]
    var items: [ErrorHistoryEntry]
}

// MARK: - Settings, FSRS, ChatGPT, Backups

struct AppSettings: Codable {
    var new_per_day: Int
    var new_forms_per_day: Int
    var levels: [String]
    var models: [String]
    var card_model: String
    var token_budgets: [String: Int]
    var retention_topic: Double
    var retention_form: Double
    var max_interval_topic: Int
    var max_interval_form: Int
    var forms_every: Int
    var ai_in_practice: String
    var speech_rate: Double
    var article_sources: [String]
    var backups_keep: Int
    var icloud_backup: Bool
}

struct ArticleSourceMeta: Codable, Identifiable {
    var id: String
    var name: String
}

struct UsageModelRow: Codable, Identifiable {
    var id: String { model }
    var model: String
    var requests: Int
    var tokens: Int
}

struct UsageBudgetRow: Codable, Identifiable {
    var id: String { key }
    var key: String
    var budget: Int
    var used: Int
    var active: Bool
}

struct UsageReport: Codable {
    var models: [UsageModelRow]
    var budgets: [UsageBudgetRow]
}

struct APIKeyStatus: Codable {
    var set: Bool
    var hint: String?
}

struct SettingsResponse: Codable {
    var settings: AppSettings
    var levels: [String]
    var article_sources: [ArticleSourceMeta]
    var usage: UsageReport
    var api_keys: [String: APIKeyStatus]
    var icloud_available: Bool
}

struct SettingsPutRequest: Encodable {
    var new_per_day: Int
    var new_forms_per_day: Int
    var levels: [String]
    var models: [String]
    var card_model: String
    var token_budgets: [String: Int]
    var retention_topic: Double
    var retention_form: Double
    var max_interval_topic: Int
    var max_interval_form: Int
    var forms_every: Int
    var ai_in_practice: String
    var speech_rate: Double
    var article_sources: [String]
    var backups_keep: Int
    var icloud_backup: Bool
    var api_keys: [String: String]?
}

struct FsrsFitInfo: Codable {
    var fitted_at: Int64
    var reviews: Int
    var improvement: Double
}

struct FsrsKindStatus: Codable {
    var reviews: Int
    var needed: Int
    var days: Int?
    var needed_days: Int?
    var fit: FsrsFitInfo?
}

struct FsrsStatusResponse: Codable {
    var topic: FsrsKindStatus
    var form: FsrsKindStatus
}

struct FsrsOptimizeResponse: Codable {
    var accepted: Bool
    var reviews: Int?
    var improvement: Double?
    var message: String
}

struct ChatGptStatusResponse: Codable {
    var connected: Bool
    var registered: Bool?
    var email: String?
    var plan: Bool?
}

struct ChatGptLoginResponse: Codable {
    var url: String
}

struct ChatGptLogoutResponse: Codable {
    var ok: Bool
    var revoked: Bool?
}

struct ChatGptModelInfo: Codable, Identifiable {
    var id: String { slug }
    var slug: String
    var name: String
}

struct ChatGptModelsResponse: Codable {
    var models: [ChatGptModelInfo]
}

struct BackupInfo: Codable, Identifiable, Hashable {
    var id: String { "\(source)|\(name)" }
    var name: String
    var source: String
    var modified: Int64
    var size: UInt64
}

struct BackupsListResponse: Codable {
    var backups: [BackupInfo]
}

struct BackupCreateResponse: Codable {
    var ok: Bool
    var name: String?
    var backups: [BackupInfo]
}

struct BackupRestoreResponse: Codable {
    var ok: Bool
    var backup: String?
    var backups: [BackupInfo]
}

struct ResetProgressResponse: Codable {
    var ok: Bool
    var backup: String?
}
