import SwiftUI
import AppKit

struct UebenView: View {
    @EnvironmentObject var app: AppModel
    let filter: UebenFilter
    let ahead: Bool
    let formSet: String?

    private enum ScreenState {
        case loading(String)
        case error(Error)
        case bank(id: UUID, card: CardInfo, exercise: BankExercise, followUpID: Int64?, initialResponse: [String: Any]?)
        case aiDrill(id: UUID, card: CardInfo, exercise: AIDrillExercise, ai: Bool)
        case formRound(id: UUID, items: [FormItem], startIndex: Int)
        case waiting(seconds: Int, hold: Bool, onNow: () -> Void, onDue: () -> Void)
        case done(stats: StatsResponse?, todayErrors: [ErrorHistoryEntry])
    }

    private enum RatedDrillSource {
        case bank(card: CardInfo, exercise: BankExercise, followUpID: Int64?, hintStage: Int, response: [String: Any], result: BankAnswerResponse)
        case aiDrill(card: CardInfo, exercise: AIDrillExercise, ai: Bool, answer: String, result: DrillAnswerResponse)
    }

    private enum UndoStep {
        case bankAnswer(attemptID: Int64, card: CardInfo, exercise: BankExercise, followUpID: Int64?, hintStage: Int)
        case bankAccept(attemptID: Int64, card: CardInfo, exercise: BankExercise, followUpID: Int64?, hintStage: Int, response: [String: Any], previousResult: BankAnswerResponse)
        case drillRate(attemptID: Int64, source: RatedDrillSource)
        case aiDrillAnswer(attemptID: Int64, card: CardInfo, exercise: AIDrillExercise, ai: Bool)
        case formAnswer(attemptID: Int64, items: [FormItem], index: Int)
    }

    private static let maxUndoDepth = 50

    @State private var screen: ScreenState = .loading("Übung wird vorbereitet …")
    @State private var loadGeneration = 0
    @State private var bankSinceForms = 0
    @State private var listTitle: String = ""
    @State private var listCounts: QueueCounts?
    @State private var undoStack: [UndoStep] = []
    @State private var undoBusy = false

    // Bank exercise state
    @State private var hintStage = 0 // 0 = hidden, 1 = title shown, 2 = full rule shown
    @State private var bankResult: BankAnswerResponse?
    @State private var bankLastResponse: [String: Any] = [:]
    @State private var bankGrading = false
    @State private var recheckBusy = false
    @State private var acceptBusy = false

    // AI drill state
    @State private var aiAnswer = ""
    @State private var aiInsertReq: NativeTextEditor.InsertTextRequest?
    @State private var aiFocusTrigger = 0
    @State private var aiResult: DrillAnswerResponse?
    @State private var aiGrading = false

    // Rating / waiting / done state
    @State private var ratingBusy = false
    @State private var countdownLeft = 0
    @State private var countdownTask: Task<Void, Never>?
    @State private var loadingDelayTask: Task<Void, Never>?
    @State private var extraTopics = 3
    @State private var extraForms = 5

    var body: some View {
        PageContainer { width in
            headerView

            switch screen {
            case .loading(let msg):
                LoadingView(msg)

            case .error(let err):
                ErrorBanner(err)
                Button("Nochmal versuchen") { Task { await loadNext() } }
                    .buttonStyle(AppPrimaryButtonStyle())

            case .bank(let id, let card, let ex, let followUpID, let initialResponse):
                workLayout(width: width) {
                    VStack(alignment: .leading, spacing: 14) {
                        BankExerciseView(
                            exercise: ex,
                            metaLine: itemMeta("Grammatik", isNew: card.is_new ?? false, learning: card.learning ?? false, ai: followUpID != nil, dueDays: card.due_days),
                            isLocked: bankResult != nil || bankGrading,
                            gapResults: bankResult?.gaps,
                            aiAccepted: bankResult?.aiAccepted == true,
                            expectedChoice: bankResult?.expected,
                            gradedVerdict: bankResult?.verdict,
                            initialResponse: initialResponse,
                            onSubmit: { resp, ms in submitBank(card: card, exercise: ex, followUpID: followUpID, response: resp, ms: ms) }
                        ) {
                            if let fuID = followUpID {
                                Button("Andere Aufgabe") { skipFollowUp(fuID) }
                                    .buttonStyle(AppGhostButtonStyle())
                            }
                        }
                        .id(id)
                        if bankGrading {
                            LoadingView("Wird geprüft …")
                        } else if let res = bankResult {
                            bankFeedbackCard(card: card, exercise: ex, followUpID: followUpID, res: res)
                        }
                    }
                } side: {
                    bankTopicSide(card: card)
                }

            case .aiDrill(_, let card, let ex, let isAI):
                workLayout(width: width) {
                    VStack(alignment: .leading, spacing: 14) {
                        aiDrillCard(card: card, ex: ex, isAI: isAI)
                        if aiGrading {
                            LoadingView("Wird korrigiert …")
                        } else if let res = aiResult {
                            aiDrillFeedbackCard(res)
                        }
                    }
                } side: {
                    GrammarCardPanel(card: card)
                }

            case .formRound(let id, let items, let startIndex):
                workLayout(width: width) {
                    FormRoundView(
                        items: items,
                        initialIndex: startIndex,
                        onDone: { Task { await loadNext() } },
                        onCountsRefresh: { Task { await refreshListCountsIfNeeded() } },
                        onAnswered: { attemptID, roundItems, idx in
                            pushUndo(.formAnswer(attemptID: attemptID, items: roundItems, index: idx))
                        },
                        onUndoRequest: { performUndo() }
                    )
                    .id(id)
                } side: {
                    EmptyView()
                }

            case .waiting(_, let hold, let onNow, _):
                workLayout(width: width) {
                    PanelCard {
                        Text("Gleich geht's weiter").font(.system(size: 20, weight: .bold)).foregroundStyle(Theme.text)
                        Text("Nächste Wiederholung in \(TextUtilities.formatCountdown(countdownLeft)) – danach geht es automatisch weiter.")
                            .font(.system(size: 14.5))
                            .foregroundStyle(Theme.muted)
                            .monospacedDigit()
                        HStack(spacing: 10) {
                            Button(hold ? "Jetzt schon wiederholen" : "Jetzt schon wiederholen ↵") {
                                stopCountdown()
                                onNow()
                            }
                            .buttonStyle(AppPrimaryButtonStyle())
                            Button("Zum Lehrplan") {
                                stopCountdown()
                                app.navigate(to: .lehrplan(tab: filter == .formen ? .formen : .grammatik))
                            }
                            .buttonStyle(AppSecondaryButtonStyle())
                        }
                        .padding(.top, 4)
                    }
                } side: {
                    EmptyView()
                }

            case .done(let stats, let todayErrors):
                doneView(width: width, stats: stats, todayErrors: todayErrors)
            }
        }
        .task(id: "\(filter.rawValue)|\(ahead)|\(formSet ?? "")") {
            bankSinceForms = 0
            undoStack.removeAll()
            syncUndoAction()
            await loadNext()
        }
        .onDisappear {
            stopCountdown()
            loadingDelayTask?.cancel()
            loadingDelayTask = nil
            undoStack.removeAll()
            app.undoAction = nil
        }
    }

    // MARK: - Header

    private var headerView: some View {
        PageHeader("Üben", subtitle: headerSubtitle) {
            SegmentedTabs(
                options: UebenFilter.allCases.map { ($0, $0.label) },
                selection: Binding(
                    get: { filter },
                    set: { newFilter in
                        app.navigate(to: .ueben(filter: newFilter, ahead: false, formSet: nil))
                    }
                )
            )

            if let formSet, !formSet.isEmpty {
                HStack(spacing: 4) {
                    DeleteIconButton(help: "Alle Formen") {
                        app.navigate(to: .ueben(filter: .formen))
                    }

                    if formSet == "wortschatz" {
                        Button("Bearbeiten") {
                            app.navigate(to: .wortschatz)
                        }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                    }
                }
            } else if ahead {
                DeleteIconButton(help: "Vorausüben beenden") {
                    app.navigate(to: .ueben(filter: filter, ahead: false, formSet: nil))
                }
            }
        } trailing: {
            UebenHeaderCountsView(badgeStore: app.badgeStore, filter: filter, formSet: formSet, listCounts: listCounts)
        }
    }

    private var headerSubtitle: String {
        if let formSet, !formSet.isEmpty {
            return listTitle.isEmpty ? formSet : listTitle
        }
        if ahead { return "Vorausüben" }
        return ""
    }

    @ViewBuilder
    private func workLayout<Main: View, Side: View>(width: CGFloat, @ViewBuilder main: () -> Main, @ViewBuilder side: () -> Side) -> some View {
        if width >= 920 {
            HStack(alignment: .top, spacing: 18) {
                main().frame(maxWidth: .infinity, alignment: .topLeading)
                side().frame(width: min(360, max(290, width * 0.34)), alignment: .topLeading)
            }
        } else {
            VStack(alignment: .leading, spacing: 16) {
                side()
                main()
            }
        }
    }

    private func itemMeta(_ area: String, isNew: Bool, learning: Bool, ai: Bool = false, dueDays: Int? = nil) -> String {
        [
            area,
            ai ? "KI-Aufgabe" : nil,
            isNew ? "neu" : (learning ? "Lernschritt" : "Wiederholung"),
            TextUtilities.formatDueDays(dueDays),
        ]
            .compactMap { $0 }
            .joined(separator: " · ")
    }

    // MARK: - Bank Topic Side Panel & Feedback

    @ViewBuilder
    private func bankTopicSide(card: CardInfo) -> some View {
        if bankResult != nil || (card.is_new == true) || hintStage >= 2 {
            GrammarCardPanel(
                card: card,
                initiallyExpanded: (card.is_new == true) || hintStage >= 2 || (bankResult != nil && bankResult?.verdict != "richtig")
            )
            .id("\(card.id)-\(bankResult?.attempt_id ?? 0)-\(hintStage)")
        } else if hintStage == 1 {
            HStack {
                (Text("Thema: ").foregroundStyle(Theme.muted) + Text(card.title).bold().foregroundStyle(Theme.text))
                    .font(.system(size: 14.5))
                Spacer()
                Button("Regel zeigen") { hintStage = 2 }
                    .buttonStyle(AppGhostButtonStyle(compact: true))
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 14)
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(style: StrokeStyle(lineWidth: 1, dash: [5, 4]))
                    .foregroundStyle(Theme.borderStrong)
            )
        } else {
            HStack {
                Button("Hinweis: Thema zeigen") { hintStage = 1 }
                    .buttonStyle(AppSecondaryButtonStyle(compact: true))
                Spacer()
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 14)
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(style: StrokeStyle(lineWidth: 1, dash: [5, 4]))
                    .foregroundStyle(Theme.borderStrong)
            )
        }
    }

    private func bankFeedbackCard(card: CardInfo, exercise: BankExercise, followUpID: Int64?, res: BankAnswerResponse) -> some View {
        let color: Color = res.verdict == "richtig" ? Theme.ok : (res.verdict == "fast" ? Theme.warn : Theme.bad)
        let label = res.verdict == "richtig" ? "Richtig" : (res.verdict == "fast" ? "Fast richtig" : "Leider falsch")

        return PanelCard {
            VStack(alignment: .leading, spacing: 10) {
                Text(label).font(.system(size: 16.5, weight: .bold)).foregroundStyle(color)

                if let note = res.note, !note.isEmpty {
                    Text(note)
                }

                SectionLabel("Lösung")
                HStack(spacing: 6) {
                    Text(res.solution).font(.system(size: 16.5)).textSelection(.enabled)
                    SpeakButton(text: res.solution)
                }

                if let alts = res.alternatives, !alts.isEmpty {
                    Text("Auch richtig: \(alts.joined(separator: " · "))")
                        .font(Theme.Typography.secondary)
                        .foregroundStyle(Theme.muted)
                }

                if let expl = res.explanation, !expl.isEmpty {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(expl)
                            .font(.system(size: 14))
                            .foregroundStyle(Theme.muted)
                            .lineSpacing(2)
                            .fixedSize(horizontal: false, vertical: true)
                        if let item = res.item, let title = item.title {
                            TagPill(tag: item.id, title: title)
                        }
                    }
                }

                if let ai = res.ai {
                    Divider()
                    SectionLabel("KI-Prüfung")
                    if res.aiAccepted == true {
                        Text("Deine Antwort ist auch richtig.").fontWeight(.semibold).foregroundStyle(Theme.ok)
                    } else {
                        CorrectionSectionView(
                            answer: res.aiAnswer ?? "",
                            corrected: ai.corrected ?? (res.aiAnswer ?? ""),
                            errors: ai.errors ?? [],
                            meaningOK: ai.meaning_ok,
                            meaningNote: ai.meaning_note
                        )
                    }
                    if let comment = ai.comment, !comment.isEmpty {
                        Text(comment)
                    }
                }

                if let credited = res.credited_forms, !credited.isEmpty {
                    Text("Zählt auch für Formen: \(credited.joined(separator: " · "))")
                        .font(Theme.Typography.caption)
                        .foregroundStyle(Theme.muted)
                }

                let canRecheck = (res.can_accept == true || res.can_recheck == true) && res.ai == nil
                let canManualAccept = followUpID == nil && res.can_accept == true
                if canRecheck || canManualAccept {
                    HStack(spacing: 6) {
                        if canRecheck {
                            Button(recheckBusy ? "Wird geprüft …" : "Mit KI prüfen") {
                                recheckBank(card: card, exercise: exercise, followUpID: followUpID, res: res)
                            }
                            .buttonStyle(AppGhostButtonStyle(compact: true))
                            .disabled(recheckBusy || acceptBusy || undoBusy)
                        }
                        if canManualAccept {
                            Spacer(minLength: 8)
                            Button("Meine Antwort war auch richtig") {
                                acceptBank(card: card, exercise: exercise, res: res)
                            }
                            .buttonStyle(AppGhostButtonStyle(compact: true))
                            .disabled(recheckBusy || acceptBusy || undoBusy)
                        }
                    }
                    .padding(.horizontal, -8)
                } else if res.manuallyAccepted == true {
                    HStack(spacing: 8) {
                        Text("Als richtig übernommen")
                            .font(Theme.Typography.caption)
                            .foregroundStyle(Theme.muted)
                        Spacer(minLength: 8)
                        // The accept is the newest undo step whenever its feedback is on screen
                        // (rating moves on; undoing the rating brings this screen back with it on top).
                        if isTopUndoAccept(res.attempt_id) {
                            Button(undoBusy ? "Wird rückgängig gemacht …" : "Rückgängig") { performUndo() }
                                .buttonStyle(AppGhostButtonStyle(compact: true))
                                .disabled(acceptBusy || undoBusy)
                                .padding(.trailing, -8)
                        }
                    }
                }

                RatingBarView(intervals: res.intervals, suggested: res.suggested, pace: res.pace ?? "", disabled: ratingBusy || acceptBusy || undoBusy) { r in
                    rateDrill(attemptID: res.attempt_id, rating: r)
                }
            }
        }
    }

    // MARK: - AI Drill Card & Feedback

    private func aiDrillCard(card: CardInfo, ex: AIDrillExercise, isAI: Bool) -> some View {
        let locked = aiResult != nil || aiGrading
        return PanelCard {
            VStack(alignment: .leading, spacing: 12) {
                Text(itemMeta("Grammatik", isNew: card.is_new ?? false, learning: card.learning ?? false, ai: isAI, dueDays: card.due_days))
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(Theme.muted)

                Text(ex.instruction)
                    .font(.system(size: 15))
                    .foregroundStyle(Theme.muted)

                PromptBox {
                    Text(ex.prompt)
                        .font(ex.task_type == "translate" ? .custom("Iowan Old Style", size: 17.5) : .system(size: 16.5))
                        .foregroundStyle(Theme.text)
                        .lineSpacing(3)
                        .textSelection(.enabled)
                }

                if let hint = ex.hint, !hint.isEmpty {
                    SimpleDisclosure("Hinweis") {
                        Text(hint).font(.system(size: 14)).foregroundStyle(Theme.muted)
                    }
                }

                StyledTextEditor(
                    text: $aiAnswer,
                    placeholder: "Deine Antwort auf Deutsch …",
                    minHeight: 78,
                    isDisabled: locked,
                    submitOnEnter: false,
                    submitOnCmdEnter: true,
                    focusTrigger: aiFocusTrigger,
                    insertRequest: aiInsertReq,
                    onSubmit: { submitAIDrill(ex) }
                )

                if !locked {
                    UmlautBar { ch in aiInsertReq = NativeTextEditor.InsertTextRequest(ch) }
                    HStack(spacing: 10) {
                        Button("Prüfen ⌘↵") { submitAIDrill(ex) }
                            .buttonStyle(AppPrimaryButtonStyle())
                            .disabled(aiAnswer.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        MicButton(targetID: "drill-ai-\(ex.id)", text: $aiAnswer)
                        Button("Andere Aufgabe") { skipAIDrill(ex) }
                            .buttonStyle(AppGhostButtonStyle())
                    }
                    .padding(.top, 2)
                }
            }
        }
    }

    private func aiDrillFeedbackCard(_ res: DrillAnswerResponse) -> some View {
        let fb = res.feedback
        let (color, label): (Color, String) = {
            switch fb.target {
            case "correct": return (Theme.ok, "Zielstruktur korrekt")
            case "partial": return (Theme.warn, "Teilweise richtig")
            case "incorrect": return (Theme.bad, "Zielstruktur fehlerhaft")
            case "avoided": return (Theme.warn, "Zielstruktur nicht verwendet")
            default: return (Theme.warn, "Bewertet")
            }
        }()

        return PanelCard {
            VStack(alignment: .leading, spacing: 10) {
                Text(label).font(.system(size: 16.5, weight: .bold)).foregroundStyle(color)

                CorrectionSectionView(
                    answer: aiAnswer,
                    corrected: fb.corrected ?? aiAnswer,
                    errors: fb.errors ?? [],
                    meaningOK: fb.meaning_ok,
                    meaningNote: fb.meaning_note
                )

                if let comment = fb.comment, !comment.isEmpty {
                    Text(comment)
                }

                ImprovementsSectionView(items: fb.improvements ?? [], context: fb.corrected ?? aiAnswer)

                if let ref = res.reference, !ref.isEmpty {
                    Divider()
                    HStack(alignment: .top, spacing: 6) {
                        SectionLabel("Musterlösung")
                        Text(ref).textSelection(.enabled)
                        SpeakButton(text: ref)
                    }
                }

                Button(recheckBusy ? "Wird geprüft …" : "Neu prüfen") {
                    recheckAIDrill(res)
                }
                .buttonStyle(AppGhostButtonStyle(compact: true))
                .padding(.leading, -8)
                .disabled(recheckBusy || undoBusy)

                RatingBarView(intervals: res.intervals, suggested: res.suggested, disabled: ratingBusy || undoBusy) { r in
                    rateDrill(attemptID: res.attempt_id, rating: r)
                }
            }
        }
    }

    // MARK: - Done Screen

    @ViewBuilder
    private func doneView(width: CGFloat, stats: StatsResponse?, todayErrors: [ErrorHistoryEntry]) -> some View {
        if filter == .formen, let formSet, !formSet.isEmpty {
            PanelCard {
                Text("Gerade nichts fällig").font(.system(size: 20, weight: .bold)).foregroundStyle(Theme.text)
                Text("In dieser Liste ist gerade nichts fällig.").font(.system(size: 14.5)).foregroundStyle(Theme.muted)
                HStack(spacing: 10) {
                    Button("Alle Formen") { app.navigate(to: .ueben(filter: .formen)) }
                        .buttonStyle(AppPrimaryButtonStyle())
                    Button("Zu den Listen") { app.navigate(to: .lehrplan(tab: .formen)) }
                        .buttonStyle(AppSecondaryButtonStyle())
                }
                .padding(.top, 4)
            }
        } else {
            let laterParts: [QueueCounts?] = {
                switch filter {
                case .grammatik: return [stats?.counts]
                case .formen: return [stats?.forms_counts]
                case .alles: return [stats?.counts, stats?.forms_counts]
                }
            }()
            let laterCount = laterParts.compactMap { $0?.later }.reduce(0, +)
            let laterFirst = laterParts.compactMap { $0?.later_first }.min()
            let aheadCount = laterParts.compactMap { $0?.ahead }.reduce(0, +)
            let what: String = {
                switch filter {
                case .alles: return "Wiederholungen und neuen Karten"
                case .grammatik: return "Grammatik-Wiederholungen und neuen Themen"
                case .formen: return "Formen-Wiederholungen und neuen Formen"
                }
            }()
            let moreTopics = filter != .formen && (stats?.counts.new_total ?? 0) > 0
            let moreForms = filter != .grammatik

            let mainStack = VStack(alignment: .leading, spacing: 16) {
                PanelCard {
                    Text(laterCount > 0 ? "Gerade alles erledigt" : "Für heute geschafft")
                        .font(.system(size: 20, weight: .bold))
                        .foregroundStyle(Theme.text)
                    if laterCount > 0, let first = laterFirst {
                        Text("\(laterCount == 1 ? "Heute kommt noch 1 Karte" : "Heute kommen noch \(laterCount) Karten") zurück – die erste um \(TextUtilities.formatTime(first)) Uhr.")
                            .font(.system(size: 14.5))
                            .foregroundStyle(Theme.text)
                    } else if ahead && aheadCount == 0 {
                        Text("Alle fälligen und heute vorausübbaren Aufgaben sind erledigt.")
                            .font(.system(size: 14.5))
                            .foregroundStyle(Theme.muted)
                    } else {
                        Text("Alle \(what) für heute sind erledigt.")
                            .font(.system(size: 14.5))
                            .foregroundStyle(Theme.muted)
                    }
                    HStack(spacing: 10) {
                        if let n = stats?.stubborn_open, n > 0 {
                            Button("Hartnäckig (\(n))") {
                                app.navigate(to: .fehler(tab: .hartnaeckig))
                            }
                            .buttonStyle(AppSecondaryButtonStyle())
                        }
                        if aheadCount > 0 {
                            Button("Vorausüben") {
                                app.navigate(to: .ueben(filter: filter, ahead: true))
                            }
                            .buttonStyle(AppSecondaryButtonStyle())
                        }
                        Button("Zum Lehrplan") {
                            app.navigate(to: .lehrplan(tab: filter == .formen ? .formen : .grammatik))
                        }
                        .buttonStyle(AppSecondaryButtonStyle())
                    }
                    .padding(.top, 4)
                }

                if moreTopics || moreForms {
                    PanelCard {
                        Text("Mehr Neues für heute")
                            .font(Theme.Typography.panelTitle)
                            .foregroundStyle(Theme.text)
                        HStack(alignment: .bottom, spacing: 14) {
                            if moreTopics {
                                VStack(alignment: .leading, spacing: 4) {
                                    Text("Grammatikthemen").font(.system(size: 13)).foregroundStyle(Theme.muted)
                                    AppIntField(value: $extraTopics, min: 0, max: 50)
                                        .frame(width: 88)
                                }
                            }
                            if moreForms {
                                VStack(alignment: .leading, spacing: 4) {
                                    Text("Formen").font(.system(size: 13)).foregroundStyle(Theme.muted)
                                    AppIntField(value: $extraForms, min: 0, max: 100)
                                        .frame(width: 88)
                                }
                            }
                            Button("Hinzufügen und weiter") {
                                addExtraNew(topics: moreTopics ? max(0, extraTopics) : 0, forms: moreForms ? max(0, extraForms) : 0)
                            }
                            .buttonStyle(AppPrimaryButtonStyle())
                        }
                    }
                }

                if let stats {
                    AnwendenCard(stats: stats)
                }
            }

            if !todayErrors.isEmpty && width >= 840 {
                HStack(alignment: .top, spacing: 16) {
                    mainStack.frame(maxWidth: .infinity)
                    todayErrorsCard(todayErrors).frame(width: min(390, width * 0.4))
                }
            } else {
                VStack(alignment: .leading, spacing: 16) {
                    mainStack
                    if !todayErrors.isEmpty {
                        todayErrorsCard(todayErrors)
                    }
                }
            }
        }
    }

    private func todayErrorsCard(_ errors: [ErrorHistoryEntry]) -> some View {
        PanelCard {
            Text("Zum Abschluss: deine Fehler von heute")
                .font(Theme.Typography.panelTitle)
                .foregroundStyle(Theme.text)
            ForEach(Array(errors.prefix(12).enumerated()), id: \.offset) { idx, e in
                if idx > 0 { Divider().overlay(Theme.border) }
                VStack(alignment: .leading, spacing: 3) {
                    Text("\(AppConstants.kindLabels[e.attempt_kind] ?? e.attempt_kind)\(e.count > 1 ? " · \(e.count)×" : "")")
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.muted)
                    HStack(spacing: 6) {
                        Text(e.wrong).foregroundStyle(Theme.bad).strikethrough()
                        Text("→").foregroundStyle(Theme.muted)
                        Text(e.right).foregroundStyle(Theme.ok).fontWeight(.semibold)
                        TagPill(tag: e.tag, title: e.tag_title)
                    }
                    .font(.system(size: 14.5))
                    if !e.explanation.isEmpty {
                        Text(e.explanation).font(.system(size: 13)).foregroundStyle(Theme.muted)
                    }
                }
            }
            if errors.count > 12 {
                Button("Alle \(errors.count) ansehen") {
                    app.navigate(to: .fehler(tab: .verlauf, presetDays: 1))
                }
                .buttonStyle(AppGhostButtonStyle(compact: true))
                .padding(.leading, -8)
            }
        }
    }

    // MARK: - Data Flow & Actions

    private var isShowingInteractiveCard: Bool {
        switch screen {
        case .bank, .aiDrill, .formRound, .waiting:
            return true
        case .loading, .error, .done:
            return false
        }
    }

    private func resetExerciseState() {
        bankResult = nil
        bankLastResponse = [:]
        aiResult = nil
        aiAnswer = ""
        hintStage = 0
        ratingBusy = false
        recheckBusy = false
        acceptBusy = false
    }

    private func beginDelayedLoading(_ message: String, generation: Int) {
        loadingDelayTask?.cancel()
        if !isShowingInteractiveCard {
            screen = .loading(message)
            return
        }
        loadingDelayTask = Task {
            try? await Task.sleep(nanoseconds: 160_000_000)
            guard !Task.isCancelled, generation == loadGeneration else { return }
            resetExerciseState()
            screen = .loading(message)
        }
    }

    private func cancelDelayedLoading() {
        loadingDelayTask?.cancel()
        loadingDelayTask = nil
    }

    private func loadNext() async {
        stopCountdown()
        app.keyHandler = nil
        loadGeneration += 1
        let gen = loadGeneration

        if filter == .formen {
            await loadForms(aheadPull: false, generation: gen)
            return
        }

        beginDelayedLoading("Übung wird vorbereitet …", generation: gen)

        if filter == .alles && app.formsEvery > 0 && bankSinceForms >= app.formsEvery {
            let path: String
            if ahead {
                path = "/api/forms/next?n=5&mode=ahead"
            } else {
                let grammarDue = app.badges?.topics.due ?? 0
                path = "/api/forms/next?n=5\(grammarDue > 0 ? "&reviews_only=true" : "")"
            }
            if let r: FormsNextResponse = try? await app.api.get(path), !r.items.isEmpty {
                guard gen == loadGeneration, !Task.isCancelled else { return }
                cancelDelayedLoading()
                resetExerciseState()
                bankSinceForms = 0
                screen = .formRound(id: UUID(), items: r.items, startIndex: 0)
                return
            }
            guard gen == loadGeneration, !Task.isCancelled else { return }
        }

        do {
            let path = ahead ? "/api/drill/next?mode=ahead" : "/api/drill/next"
            let data: DrillNextResponse = try await app.api.get(path)
            guard gen == loadGeneration, !Task.isCancelled else { return }

            if data.done == true {
                if filter == .alles {
                    let formsPath = ahead ? "/api/forms/next?n=10&mode=ahead" : "/api/forms/next?n=10"
                    if let r: FormsNextResponse = try? await app.api.get(formsPath) {
                        guard gen == loadGeneration, !Task.isCancelled else { return }
                        if !r.items.isEmpty {
                            cancelDelayedLoading()
                            resetExerciseState()
                            bankSinceForms = 0
                            screen = .formRound(id: UUID(), items: r.items, startIndex: 0)
                            return
                        }
                        if let nextIn = r.next_in, nextIn > 0 {
                            cancelDelayedLoading()
                            resetExerciseState()
                            startWaiting(seconds: nextIn, hold: r.hold ?? false) {
                                Task { await pullFormsAhead() }
                            } onDue: {
                                Task { await loadNext() }
                            }
                            return
                        }
                    }
                    guard gen == loadGeneration, !Task.isCancelled else { return }
                }
                cancelDelayedLoading()
                resetExerciseState()
                await showDone(generation: gen)
                return
            }

            if data.early == true {
                let formsPath = ahead ? "/api/forms/next?n=5&mode=ahead" : "/api/forms/next?n=5"
                let formsResp: FormsNextResponse? = filter == .alles ? (try? await app.api.get(formsPath)) : nil
                guard gen == loadGeneration, !Task.isCancelled else { return }
                if let items = formsResp?.items, !items.isEmpty {
                    cancelDelayedLoading()
                    resetExerciseState()
                    bankSinceForms = 0
                    screen = .formRound(id: UUID(), items: items, startIndex: 0)
                    return
                }
                if (data.bank != nil && data.follow_up_id == nil) || data.hold == true {
                    cancelDelayedLoading()
                    resetExerciseState()
                    let waitSecs = min(data.due_in ?? 60, formsResp?.next_in ?? Int.max)
                    startWaiting(seconds: waitSecs, hold: data.hold ?? false) {
                        presentDrillPayload(data, generation: gen)
                    } onDue: {
                        Task { await loadNext() }
                    }
                    return
                }
            }

            cancelDelayedLoading()
            resetExerciseState()
            presentDrillPayload(data, generation: gen)
        } catch {
            guard gen == loadGeneration, !Task.isCancelled else { return }
            cancelDelayedLoading()
            resetExerciseState()
            screen = .error(error)
        }
    }

    private func presentDrillPayload(_ data: DrillNextResponse, generation: Int) {
        bankSinceForms += 1
        if let card = data.card, let bank = data.bank {
            screen = .bank(id: UUID(), card: card, exercise: bank, followUpID: data.follow_up_id, initialResponse: nil)
        } else if let card = data.card, let ex = data.exercise {
            aiFocusTrigger += 1
            screen = .aiDrill(id: UUID(), card: card, exercise: ex, ai: data.ai ?? true)
        } else {
            Task { await showDone(generation: generation) }
        }
    }

    private func loadForms(aheadPull: Bool, generation: Int? = nil) async {
        let gen: Int
        if let generation {
            gen = generation
        } else {
            stopCountdown()
            app.keyHandler = nil
            loadGeneration += 1
            gen = loadGeneration
        }
        beginDelayedLoading("Lade Formen …", generation: gen)
        do {
            var q = "/api/forms/next?n=10"
            if aheadPull { q += "&ahead=true" }
            if ahead && (formSet == nil || formSet!.isEmpty) { q += "&mode=ahead" }
            if let formSet, !formSet.isEmpty, let enc = formSet.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) {
                q += "&set=\(enc)"
            }
            let query = q
            async let nextTask: FormsNextResponse = app.api.get(query)
            async let ovTask: FormsOverviewResponse? = (formSet != nil && !formSet!.isEmpty) ? (try? await app.api.get("/api/forms/overview")) : nil
            let r = try await nextTask
            let ov = await ovTask
            guard gen == loadGeneration, !Task.isCancelled else { return }
            if let ov, let formSet {
                listTitle = ov.sets.first(where: { $0.set == formSet })?.title ?? formSet
            }
            if formSet != nil && !formSet!.isEmpty {
                listCounts = r.counts
            }
            cancelDelayedLoading()
            resetExerciseState()
            if r.items.isEmpty, let nextIn = r.next_in, nextIn > 0, !aheadPull {
                startWaiting(seconds: nextIn, hold: r.hold ?? false) {
                    Task { await loadForms(aheadPull: true) }
                } onDue: {
                    Task { await loadForms(aheadPull: false) }
                }
                return
            }
            if r.items.isEmpty {
                await showDone(generation: gen)
                return
            }
            screen = .formRound(id: UUID(), items: r.items, startIndex: 0)
        } catch {
            guard gen == loadGeneration, !Task.isCancelled else { return }
            cancelDelayedLoading()
            resetExerciseState()
            screen = .error(error)
        }
    }

    private func pullFormsAhead() async {
        stopCountdown()
        app.keyHandler = nil
        loadGeneration += 1
        let gen = loadGeneration
        if let r: FormsNextResponse = try? await app.api.get("/api/forms/next?n=10&ahead=true"), !r.items.isEmpty {
            guard gen == loadGeneration, !Task.isCancelled else { return }
            cancelDelayedLoading()
            resetExerciseState()
            screen = .formRound(id: UUID(), items: r.items, startIndex: 0)
        } else {
            guard gen == loadGeneration, !Task.isCancelled else { return }
            await loadNext()
        }
    }

    private func refreshListCountsIfNeeded() async {
        guard let formSet, !formSet.isEmpty,
              let enc = formSet.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) else { return }
        if let r: FormsNextResponse = try? await app.api.get("/api/forms/next?n=0&set=\(enc)") {
            listCounts = r.counts
        }
    }

    private func showDone(generation: Int) async {
        let stats: StatsResponse? = try? await app.api.get("/api/stats")
        let hist: ErrorHistoryResponse? = try? await app.api.get("/api/errors/history?days=1&source=all")
        guard generation == loadGeneration, !Task.isCancelled else { return }
        if let stats { app.applyBadgesFromStats(stats) }
        let onlyErrors = (hist?.items ?? []).filter { $0.kind == "error" }
        screen = .done(stats: stats, todayErrors: onlyErrors)
    }

    private func startWaiting(seconds: Int, hold: Bool, onNow: @escaping () -> Void, onDue: @escaping () -> Void) {
        stopCountdown()
        countdownLeft = max(1, seconds)
        screen = .waiting(seconds: countdownLeft, hold: hold, onNow: onNow, onDue: onDue)
        if !hold {
            app.keyHandler = { event in
                let mods = event.modifierFlags.intersection([.command, .control, .option])
                if mods.isEmpty && !AppModel.isEditingText() && (event.keyCode == 36 || event.keyCode == 76) {
                    stopCountdown()
                    onNow()
                    return true
                }
                return false
            }
        }
        countdownTask = Task {
            while countdownLeft > 0 && !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                guard !Task.isCancelled else { return }
                countdownLeft -= 1
            }
            if !Task.isCancelled {
                onDue()
            }
        }
    }

    private func stopCountdown() {
        countdownTask?.cancel()
        countdownTask = nil
    }

    // MARK: - Submission, Rating & Multi-Step Undo

    private func pushUndo(_ step: UndoStep) {
        undoStack.append(step)
        if undoStack.count > Self.maxUndoDepth {
            undoStack.removeFirst()
        }
        syncUndoAction()
    }

    private func syncUndoAction() {
        if undoStack.isEmpty {
            app.undoAction = nil
        } else {
            app.undoAction = {
                performUndo()
            }
        }
    }

    private func showToastWithUndo(_ text: String) {
        let action = undoStack.isEmpty ? nil : ToastAction(label: "Rückgängig (⌃Z)") {
            performUndo()
        }
        app.showToast(text, action: action)
    }

    private func submitBank(card: CardInfo, exercise: BankExercise, followUpID: Int64?, response: [String: Any], ms: Int) {
        bankGrading = true
        let usedHint = hintStage
        NSApp.keyWindow?.makeFirstResponder(nil)
        Task {
            do {
                let res: BankAnswerResponse
                if let fuID = followUpID {
                    res = try await app.api.postJSONObject(
                        "/api/drill/answer",
                        object: ["exercise_id": fuID, "response": response, "hint": usedHint > 0, "ms": ms]
                    )
                } else {
                    res = try await app.api.postJSONObject(
                        "/api/bank/answer",
                        object: ["exercise_id": exercise.id, "response": response, "hint": usedHint > 0, "ms": ms]
                    )
                }
                bankLastResponse = response
                bankResult = res
                pushUndo(.bankAnswer(attemptID: res.attempt_id, card: card, exercise: exercise, followUpID: followUpID, hintStage: usedHint))
                wireRatingKeys(attemptID: res.attempt_id, suggested: res.suggested)
            } catch {
                app.showToast(error.localizedDescription)
            }
            bankGrading = false
        }
    }

    private func recheckBank(card: CardInfo, exercise: BankExercise, followUpID: Int64?, res: BankAnswerResponse) {
        recheckBusy = true
        let usedHint = hintStage
        let savedResponse = bankLastResponse
        Task {
            do {
                let r: BankRecheckResponse = try await app.api.post("/api/recheck", body: ["attempt_id": res.attempt_id])
                var preAccept = res
                preAccept.ai = r.ai
                preAccept.aiAnswer = r.answer
                var updated = preAccept
                if r.accepted {
                    updated.verdict = "richtig"
                    updated.note = ""
                    updated.suggested = r.suggested
                    updated.can_accept = false
                    updated.can_recheck = false
                    updated.aiAccepted = true
                    if followUpID == nil {
                        pushUndo(.bankAccept(
                            attemptID: res.attempt_id,
                            card: card,
                            exercise: exercise,
                            followUpID: nil,
                            hintStage: usedHint,
                            response: savedResponse,
                            previousResult: preAccept
                        ))
                    }
                }
                bankResult = updated
                wireRatingKeys(attemptID: updated.attempt_id, suggested: updated.suggested)
            } catch {
                app.showToast(error.localizedDescription)
            }
            recheckBusy = false
        }
    }

    private func acceptBank(card: CardInfo, exercise: BankExercise, res: BankAnswerResponse) {
        guard !acceptBusy, !undoBusy else { return }
        acceptBusy = true
        let snapshot = res
        let usedHint = hintStage
        let savedResponse = bankLastResponse
        Task {
            do {
                let _: BankAcceptResponse = try await app.api.post("/api/bank/accept", body: ["attempt_id": res.attempt_id])
                var updated = res
                updated.verdict = "richtig"
                updated.note = ""
                updated.suggested = 3
                updated.can_accept = false
                updated.manuallyAccepted = true
                bankResult = updated
                pushUndo(.bankAccept(
                    attemptID: res.attempt_id,
                    card: card,
                    exercise: exercise,
                    followUpID: nil,
                    hintStage: usedHint,
                    response: savedResponse,
                    previousResult: snapshot
                ))
                wireRatingKeys(attemptID: updated.attempt_id, suggested: 3)
                showToastWithUndo("Als richtig übernommen – Alternative für diese Übung gespeichert")
            } catch {
                app.showToast(error.localizedDescription)
            }
            acceptBusy = false
        }
    }

    private func isTopUndoAccept(_ attemptID: Int64) -> Bool {
        if case .bankAccept(let aid, _, _, _, _, _, _) = undoStack.last { return aid == attemptID }
        return false
    }

    private func skipFollowUp(_ exerciseID: Int64) {
        Task {
            let _: OKResponse? = try? await app.api.post("/api/drill/skip", body: ["exercise_id": exerciseID])
            await loadNext()
        }
    }

    private func submitAIDrill(_ ex: AIDrillExercise) {
        let trimmed = aiAnswer.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !aiGrading, aiResult == nil else { return }
        let aiContext: (CardInfo, Bool)? = {
            if case .aiDrill(_, let card, _, let isAI) = screen { return (card, isAI) }
            return nil
        }()
        app.dictation.cancel()
        aiGrading = true
        NSApp.keyWindow?.makeFirstResponder(nil)
        Task {
            do {
                struct Req: Encodable { let exercise_id: Int64; let answer: String }
                let res: DrillAnswerResponse = try await app.api.post("/api/drill/answer", body: Req(exercise_id: ex.id, answer: trimmed))
                aiResult = res
                if let (card, isAI) = aiContext {
                    pushUndo(.aiDrillAnswer(attemptID: res.attempt_id, card: card, exercise: ex, ai: isAI))
                }
                wireRatingKeys(attemptID: res.attempt_id, suggested: res.suggested)
            } catch {
                app.showToast(error.localizedDescription)
            }
            aiGrading = false
        }
    }

    private func recheckAIDrill(_ res: DrillAnswerResponse) {
        recheckBusy = true
        Task {
            do {
                let updated: DrillAnswerResponse = try await app.api.post("/api/recheck", body: ["attempt_id": res.attempt_id])
                aiResult = updated
                wireRatingKeys(attemptID: updated.attempt_id, suggested: updated.suggested)
            } catch {
                app.showToast(error.localizedDescription)
            }
            recheckBusy = false
        }
    }

    private func skipAIDrill(_ ex: AIDrillExercise) {
        Task {
            let _: OKResponse? = try? await app.api.post("/api/drill/skip", body: ["exercise_id": ex.id])
            await loadNext()
        }
    }

    private func wireRatingKeys(attemptID: Int64, suggested: Int) {
        app.keyHandler = { event in
            guard !ratingBusy, !acceptBusy, !undoBusy, !AppModel.isEditingText() else { return false }
            let mods = event.modifierFlags.intersection([.command, .control, .option])
            guard mods.isEmpty else { return false }
            if let ch = event.charactersIgnoringModifiers, ch.count == 1, let r = Int(ch), (1...4).contains(r) {
                rateDrill(attemptID: attemptID, rating: r)
                return true
            }
            if event.keyCode == 36 || event.keyCode == 76 {
                rateDrill(attemptID: attemptID, rating: suggested)
                return true
            }
            return false
        }
    }

    private func currentRatedSource() -> RatedDrillSource? {
        switch screen {
        case .bank(_, let card, let ex, let followUpID, _):
            if let res = bankResult {
                return .bank(card: card, exercise: ex, followUpID: followUpID, hintStage: hintStage, response: bankLastResponse, result: res)
            }
        case .aiDrill(_, let card, let ex, let isAI):
            if let res = aiResult {
                return .aiDrill(card: card, exercise: ex, ai: isAI, answer: aiAnswer, result: res)
            }
        default:
            break
        }
        return nil
    }

    private func rateDrill(attemptID: Int64, rating: Int) {
        guard !ratingBusy, !acceptBusy, !undoBusy else { return }
        let source = currentRatedSource()
        ratingBusy = true
        app.keyHandler = nil
        Task {
            do {
                struct Req: Encodable { let attempt_id: Int64; let rating: Int }
                let _: OKResponse = try await app.api.post("/api/drill/rate", body: Req(attempt_id: attemptID, rating: rating))
                if let source {
                    pushUndo(.drillRate(attemptID: attemptID, source: source))
                }
                showToastWithUndo("Bewertet: \(AppConstants.ratingLabels[rating] ?? "")")
                await loadNext()
            } catch {
                ratingBusy = false
                app.showToast(error.localizedDescription)
            }
        }
    }

    private func performUndo() {
        guard !undoBusy, !ratingBusy, !acceptBusy, !bankGrading, !aiGrading, !recheckBusy,
              let step = undoStack.popLast() else { return }
        undoBusy = true
        syncUndoAction()
        loadGeneration += 1
        cancelDelayedLoading()
        stopCountdown()
        app.keyHandler = nil
        NSApp.keyWindow?.makeFirstResponder(nil)

        Task {
            do {
                switch step {
                case .bankAccept(let attemptID, let card, let exercise, let followUpID, let usedHint, let savedResponse, let prev):
                    let r: BankUnacceptResponse = try await app.api.post("/api/bank/unaccept", body: ["attempt_id": attemptID])
                    var restored = prev
                    restored.verdict = r.verdict
                    restored.suggested = r.suggested
                    restored.can_accept = true
                    restored.manuallyAccepted = false
                    if bankResult?.attempt_id == attemptID {
                        bankResult = restored
                    } else {
                        resetExerciseState()
                        hintStage = usedHint
                        bankLastResponse = savedResponse
                        bankResult = restored
                        screen = .bank(id: UUID(), card: card, exercise: exercise, followUpID: followUpID, initialResponse: savedResponse)
                    }
                    wireRatingKeys(attemptID: restored.attempt_id, suggested: restored.suggested)
                    showToastWithUndo("Übernahme rückgängig gemacht")

                case .drillRate(let attemptID, let source):
                    let r: DrillUndoResponse = try await app.api.post("/api/drill/undo", body: ["attempt_id": attemptID])
                    resetExerciseState()
                    switch source {
                    case .bank(let card, let exercise, let followUpID, let usedHint, let savedResponse, var result):
                        result.intervals = r.intervals
                        hintStage = usedHint
                        bankLastResponse = savedResponse
                        bankResult = result
                        screen = .bank(id: UUID(), card: card, exercise: exercise, followUpID: followUpID, initialResponse: savedResponse)
                        wireRatingKeys(attemptID: attemptID, suggested: result.suggested)
                    case .aiDrill(let card, let exercise, let isAI, let answer, var result):
                        result.intervals = r.intervals
                        aiAnswer = answer
                        aiResult = result
                        screen = .aiDrill(id: UUID(), card: card, exercise: exercise, ai: isAI)
                        wireRatingKeys(attemptID: attemptID, suggested: result.suggested)
                    }
                    showToastWithUndo("Bewertung zurückgenommen")

                case .bankAnswer(let attemptID, let card, let exercise, let followUpID, let usedHint):
                    let undoPath = followUpID != nil ? "/api/drill/undo-answer" : "/api/bank/undo"
                    let _: OKResponse = try await app.api.post(undoPath, body: ["attempt_id": attemptID])
                    bankSinceForms = max(0, bankSinceForms - 1)
                    resetExerciseState()
                    hintStage = usedHint
                    screen = .bank(id: UUID(), card: card, exercise: exercise, followUpID: followUpID, initialResponse: nil)
                    Task { await refreshListCountsIfNeeded() }
                    showToastWithUndo("Antwort zurückgenommen")

                case .aiDrillAnswer(let attemptID, let card, let exercise, let isAI):
                    let _: OKResponse = try await app.api.post("/api/drill/undo-answer", body: ["attempt_id": attemptID])
                    bankSinceForms = max(0, bankSinceForms - 1)
                    resetExerciseState()
                    aiFocusTrigger += 1
                    screen = .aiDrill(id: UUID(), card: card, exercise: exercise, ai: isAI)
                    showToastWithUndo("Antwort zurückgenommen")

                case .formAnswer(let attemptID, let items, let idx):
                    let _: OKResponse = try await app.api.post("/api/forms/undo", body: ["attempt_id": attemptID])
                    resetExerciseState()
                    screen = .formRound(id: UUID(), items: items, startIndex: idx)
                    Task { await refreshListCountsIfNeeded() }
                    showToastWithUndo("Antwort zurückgenommen")
                }
            } catch {
                undoStack.append(step)
                app.showToast(error.localizedDescription)
            }
            undoBusy = false
            syncUndoAction()
        }
    }

    private func addExtraNew(topics: Int, forms: Int) {
        guard topics > 0 || forms > 0 else { return }
        Task {
            do {
                struct Req: Encodable { let topics: Int; let forms: Int }
                let _: OKResponse = try await app.api.post("/api/extra-new", body: Req(topics: topics, forms: forms))
                let parts = [
                    topics > 0 ? "\(topics) Grammatikthemen" : nil,
                    forms > 0 ? "\(forms) Formen" : nil
                ].compactMap { $0 }.joined(separator: ", ")
                app.showToast("Für heute freigegeben: \(parts)")
                if ahead {
                    app.navigate(to: .ueben(filter: filter, ahead: false, formSet: nil))
                } else {
                    await loadNext()
                }
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }
}

/// Isolated observer for Üben header counts so background badge updates never re-render the active exercise.
private struct UebenHeaderCountsView: View {
    @ObservedObject var badgeStore: BadgeStore
    let filter: UebenFilter
    let formSet: String?
    let listCounts: QueueCounts?

    var body: some View {
        if let formSet, !formSet.isEmpty {
            if let lc = listCounts {
                CountsStrip(newLeft: lc.new_left, learning: lc.learning, reviews: lc.reviews, flagged: lc.flagged ?? 0)
            }
        } else if let b = badgeStore.badges {
            switch filter {
            case .grammatik:
                CountsStrip(newLeft: b.topics.new_left, learning: b.topics.learning, reviews: b.topics.reviews)
            case .formen:
                CountsStrip(newLeft: b.forms.new_left, learning: b.forms.learning, reviews: b.forms.reviews, flagged: b.forms.flagged ?? 0)
            case .alles:
                let tip = "Grammatik: \(b.topics.new_left) neu, \(b.topics.learning) lernen, \(b.topics.reviews) wiederholen · Formen: \(b.forms.new_left) neu, \(b.forms.learning) lernen, \(b.forms.reviews) wiederholen"
                CountsStrip(
                    newLeft: b.topics.new_left + b.forms.new_left,
                    learning: b.topics.learning + b.forms.learning,
                    reviews: b.topics.reviews + b.forms.reviews,
                    flagged: b.forms.flagged ?? 0,
                    tooltip: tip
                )
            }
        }
    }
}
