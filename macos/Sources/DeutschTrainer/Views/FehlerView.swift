import SwiftUI
import AppKit

struct FehlerView: View {
    @EnvironmentObject var app: AppModel
    let tab: FehlerTab
    let presetDays: Int?
    let sessionCategory: String?
    let extraRound: Bool
    let stubbornID: Int64?
    var stubbornChain: Bool = false

    var body: some View {
        if let sid = stubbornID {
            StubbornRoundView(id: sid, chain: stubbornChain)
        } else if let cat = sessionCategory {
            ErrorPracticeSessionView(category: cat, extraRound: extraRound)
        } else if tab == .verlauf {
            ErrorHistoryView(presetDays: presetDays)
        } else if tab == .hartnaeckig {
            StubbornOverviewView()
        } else {
            ErrorPracticeOverviewView()
        }
    }
}

// MARK: - Gezielt üben Overview

private struct ErrorPracticeOverviewView: View {
    @EnvironmentObject var app: AppModel
    @State private var data: ErrorPracticeOverviewResponse?
    @State private var loading = true
    @State private var syncing = false
    @State private var error: Error?
    @State private var pollTask: Task<Void, Never>?

    var body: some View {
        PageContainer { width in
            let sub: String = {
                guard let d = data else { return "" }
                return [
                    d.total_open > 0 ? "\(d.total_open) offen" : nil,
                    d.cleared_14d > 0 ? "\(d.cleared_14d) erledigt" : nil
                ].compactMap { $0 }.joined(separator: " · ")
            }()

            PageHeader("Fehler", subtitle: sub) {
                SegmentedTabs(
                    options: FehlerTab.allCases.map { ($0, $0.label) },
                    selection: Binding(
                        get: { FehlerTab.ueben },
                        set: { t in app.navigate(to: .fehler(tab: t)) }
                    )
                )
            } trailing: {
                if let d = data {
                    if !syncing && !d.curating && d.uncurated > 0 && d.ai_ready {
                        Button("Neue auswerten (\(d.uncurated))") { runCurate() }
                            .buttonStyle(AppGhostButtonStyle())
                    }
                    if d.total_open > 0 && d.extra_available > 0 && d.ai_ready {
                        Button("Extra-Runde") {
                            app.navigate(to: .fehler(tab: .ueben, sessionCategory: "alle", extraRound: true))
                        }
                        .buttonStyle(AppGhostButtonStyle())
                    }
                    if d.total_open > 0 {
                        Button("Alle üben (\(d.total_open))") {
                            app.navigate(to: .fehler(tab: .ueben, sessionCategory: "alle", extraRound: false))
                        }
                        .buttonStyle(AppPrimaryButtonStyle())
                    }
                }
            }

            if loading && data == nil {
                LoadingView(syncing ? "Wähle die wichtigsten Fehler aus …" : "Lade Übersicht …")
            } else if let error, data == nil {
                ErrorBanner(error)
            } else if let d = data {
                if syncing || d.curating {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text("Neue Einträge werden ausgewählt …")
                            .font(.system(size: 14))
                            .foregroundStyle(Theme.muted)
                    }
                }

                if !d.categories.isEmpty {
                    let cols = width >= 820
                        ? [GridItem(.flexible(), spacing: 16, alignment: .top), GridItem(.flexible(), spacing: 16, alignment: .top)]
                        : [GridItem(.flexible(), alignment: .top)]
                    LazyVGrid(columns: cols, alignment: .leading, spacing: 16) {
                        ForEach(d.categories) { cat in
                            PanelCard {
                                HStack {
                                    Text(cat.name).font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                                    Spacer()
                                    Button("Üben (\(cat.count))") {
                                        app.navigate(to: .fehler(tab: .ueben, sessionCategory: cat.name, extraRound: false))
                                    }
                                    .buttonStyle(AppSecondaryButtonStyle(compact: true))
                                }

                                VStack(spacing: 0) {
                                    ForEach(Array(cat.items.enumerated()), id: \.element.id) { idx, t in
                                        if idx > 0 { Divider().overlay(Theme.border) }
                                        HStack(alignment: .top, spacing: 10) {
                                            VStack(alignment: .leading, spacing: 2) {
                                                Text(t.focus).font(.system(size: 14.5)).foregroundStyle(Theme.text)
                                                let meta = [
                                                    t.tag_title != cat.name ? t.tag_title : nil,
                                                    t.hits > 1 ? "\(t.hits)×" : nil,
                                                    TextUtilities.formatShortDate(t.source_created_at),
                                                    t.attempts > 0 ? "\(t.attempts)× versucht" : nil
                                                ].compactMap { $0 }.joined(separator: " · ")
                                                if !meta.isEmpty {
                                                    Text(meta).font(.system(size: 12.5)).foregroundStyle(Theme.muted)
                                                }
                                            }
                                            Spacer()
                                            DeleteIconButton(help: "Entfernen") { dismissTarget(t.id) }
                                        }
                                        .padding(.vertical, 8)
                                    }
                                }
                            }
                        }
                    }
                } else if !d.ai_ready && d.uncurated > 0 {
                    PanelCard {
                        HStack(spacing: 6) {
                            Text("Für die Auswahl ist gerade keine KI eingerichtet.").font(.system(size: 14.5)).foregroundStyle(Theme.muted)
                            Button("Einstellungen") { app.navigate(to: .settings) }
                                .buttonStyle(AppGhostButtonStyle(compact: true))
                        }
                    }
                } else {
                    PanelCard {
                        Text("Gerade keine offenen Fehler aus den letzten 14 Tagen.").font(.system(size: 14.5)).foregroundStyle(Theme.muted)
                        if d.extra_available > 0 && d.ai_ready {
                            Button("Extra-Runde") {
                                app.navigate(to: .fehler(tab: .ueben, sessionCategory: "alle", extraRound: true))
                            }
                            .buttonStyle(AppPrimaryButtonStyle())
                            .padding(.top, 2)
                        }
                    }
                }
            }
        }
        .onAppear {
            if data == nil, let cached = app.cachedErrorOverview {
                data = cached
                loading = false
            }
        }
        .task { await loadInitial() }
        .onDisappear { pollTask?.cancel() }
    }

    private func loadInitial() async {
        if data == nil, let cached = app.cachedErrorOverview {
            data = cached
        }
        loading = data == nil
        error = nil
        do {
            var d: ErrorPracticeOverviewResponse = try await app.api.get("/api/error-practice/overview")
            if d.total_open == 0 && d.uncurated > 0 && d.ai_ready && !d.curating {
                syncing = true
                d = try await app.api.post("/api/error-practice/curate")
                syncing = false
            }
            data = d
            app.cachedErrorOverview = d
            schedulePollIfCurating(d)
        } catch {
            self.error = error
        }
        loading = false
    }

    private func runCurate() {
        syncing = true
        Task {
            do {
                let updated: ErrorPracticeOverviewResponse = try await app.api.post("/api/error-practice/curate")
                data = updated
                app.cachedErrorOverview = updated
                schedulePollIfCurating(updated)
            } catch {
                app.showToast(error.localizedDescription, duration: 4.5)
            }
            syncing = false
        }
    }

    private func schedulePollIfCurating(_ d: ErrorPracticeOverviewResponse) {
        pollTask?.cancel()
        guard d.curating else { return }
        pollTask = Task {
            try? await Task.sleep(nanoseconds: 2_500_000_000)
            guard !Task.isCancelled else { return }
            if let fresh: ErrorPracticeOverviewResponse = try? await app.api.get("/api/error-practice/overview") {
                data = fresh
                app.cachedErrorOverview = fresh
                schedulePollIfCurating(fresh)
            }
        }
    }

    private func dismissTarget(_ id: Int64) {
        Task {
            do {
                let _: OKResponse = try await app.api.post("/api/error-practice/\(id)/dismiss")
                app.showToast("Entfernt")
                if let fresh: ErrorPracticeOverviewResponse = try? await app.api.get("/api/error-practice/overview") {
                    data = fresh
                    app.cachedErrorOverview = fresh
                }
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }
}

// MARK: - Targeted Error Practice Session

private struct ErrorPracticeSessionView: View {
    @EnvironmentObject var app: AppModel
    let category: String
    let extraRound: Bool

    private static let extraRoundSize = 5

    @State private var loading = true
    @State private var error: Error?
    @State private var current: ErrorPracticeNextResponse?

    // Extra round state
    @State private var roundDone = 0
    @State private var roundTotal: Int?
    @State private var roundSeen: [Int64] = []
    @State private var activeTargetID: Int64?

    // Answer & feedback state
    @State private var grading = false
    @State private var result: ErrorPracticeAnswerResponse?
    @State private var originExpanded = false
    @State private var forcedCleared = false
    @State private var reopened = false
    @State private var remainingOverride: Int?
    @State private var recheckBusy = false

    private var isAll: Bool { category.isEmpty || category == "alle" }
    private var isExtra: Bool { extraRound || activeTargetID != nil }

    private var pageTitle: String {
        if extraRound { return isAll ? "Extra-Runde" : "\(category) · Extra" }
        return isAll ? "Fehler üben" : category
    }

    private var subtitleText: String {
        if extraRound, let tot = roundTotal {
            return activeTargetID != nil ? "\(roundDone) / \(tot) · Zusatz" : "\(min(roundDone + 1, tot)) / \(tot)"
        }
        if let rem = remainingOverride ?? current?.remaining, current?.done == false {
            return "\(rem) offen"
        }
        return ""
    }

    var body: some View {
        PageContainer { width in
            PageHeader(pageTitle, subtitle: subtitleText)
                .onBack { app.navigate(to: .fehler(tab: .ueben)) }

            if loading {
                LoadingView("Aufgabe wird vorbereitet …")
            } else if let error {
                ErrorBanner(error)
                HStack(spacing: 10) {
                    Button("Nochmal versuchen") { Task { await loadNext() } }.buttonStyle(AppPrimaryButtonStyle())
                    Button("Zur Übersicht") { app.navigate(to: .fehler(tab: .ueben)) }.buttonStyle(AppSecondaryButtonStyle())
                }
            } else if extraRound && activeTargetID == nil, let tot = roundTotal, roundDone >= tot {
                extraDoneCard
            } else if let cur = current, cur.done {
                doneCard(cur)
            } else if let cur = current, let target = cur.target, let ex = cur.exercise {
                let mainCol = VStack(alignment: .leading, spacing: 14) {
                    let isImp = target.kind == "improvement"
                    let stateStr = isExtra ? "Extra" : (target.attempts > 0 ? "Wiederholung" : "offen")
                    let meta = "\(isImp ? "Idiomatischer" : target.category) · \(stateStr)"

                    BankExerciseView(
                        exercise: ex,
                        metaLine: meta,
                        isLocked: result != nil || grading,
                        gapResults: result?.gaps,
                        aiAccepted: result?.ai_accepted == true,
                        expectedChoice: result?.expected,
                        gradedVerdict: result?.verdict,
                        onSubmit: { resp, _ in submitAnswer(target: target, response: resp) }
                    ) {
                        if activeTargetID != nil {
                            Button("Zurück") {
                                activeTargetID = nil
                                Task { await loadNext() }
                            }
                            .buttonStyle(AppGhostButtonStyle())
                        } else if extraRound {
                            if cur.remaining > 1 {
                                Button("Überspringen") { Task { await loadNext(skipID: target.id) } }
                                    .buttonStyle(AppGhostButtonStyle(tint: Theme.muted))
                            }
                        } else {
                            if cur.remaining > 1 {
                                Button("Später") { Task { await loadNext(skipID: target.id) } }
                                    .buttonStyle(AppGhostButtonStyle(tint: Theme.muted))
                            }
                            Button("Erledigt") { dismissCurrent(target.id) }
                                .buttonStyle(AppGhostButtonStyle(tint: Theme.muted))
                        }
                    }
                    .id("\(target.id)-\(ex.id)")

                    if grading {
                        LoadingView("Wird geprüft …")
                    } else if let res = result {
                        feedbackCard(res)
                    }
                }

                let sideCol = sideInfoCard(target: target, card: cur.card)

                if width >= 920 {
                    HStack(alignment: .top, spacing: 18) {
                        mainCol.frame(maxWidth: .infinity)
                        sideCol.frame(width: min(360, max(290, width * 0.34)))
                    }
                } else {
                    VStack(alignment: .leading, spacing: 16) {
                        sideCol
                        mainCol
                    }
                }
            }
        }
        .task(id: "\(category)|\(extraRound)") {
            roundDone = 0
            roundTotal = nil
            roundSeen = []
            activeTargetID = nil
            await loadNext()
        }
    }

    private func sideInfoCard(target: ErrorTargetItem, card: CardInfo?) -> some View {
        let isImp = target.kind == "improvement"
        let sub = [
            target.tag_title != target.category ? target.tag_title : nil,
            target.hits > 1 ? "\(target.hits)×" : nil,
            TextUtilities.formatShortDate(target.source_created_at),
            !isExtra && target.attempts > 0 ? "Versuch \(target.attempts + 1)" : nil
        ].compactMap { $0 }.joined(separator: " · ")

        return PanelCard {
            Text(target.category).font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
            if !sub.isEmpty {
                Text(sub).font(.system(size: 13.5)).foregroundStyle(Theme.muted)
            }
            AppDisclosure(isExpanded: $originExpanded) {
                Text("Ursprünglicher Eintrag").font(.system(size: 14, weight: .medium))
            } content: {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 6) {
                        Text(target.wrong.isEmpty ? "(fehlt)" : target.wrong)
                            .foregroundStyle(isImp ? Theme.muted : Theme.bad)
                            .strikethrough(!isImp && !target.wrong.isEmpty)
                        Text("→").foregroundStyle(Theme.muted)
                        Text(target.right).foregroundStyle(Theme.ok).fontWeight(.semibold)
                    }
                    .font(.system(size: 14.5))
                    if !target.explanation.isEmpty {
                        Text(target.explanation).font(.system(size: 13.5)).foregroundStyle(Theme.muted)
                    }
                }
            }
            if let card {
                SimpleDisclosure("Regel & Beispiele") {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(card.rule).font(.system(size: 14)).foregroundStyle(Theme.text).lineSpacing(2)
                        ForEach(card.examples, id: \.self) { ex in
                            HStack(alignment: .top, spacing: 6) {
                                Text("•").foregroundStyle(Theme.muted)
                                Text(ex).italic().font(.system(size: 13.5)).foregroundStyle(Theme.text)
                            }
                        }
                    }
                }
            }
        }
    }

    private func feedbackCard(_ res: ErrorPracticeAnswerResponse) -> some View {
        let isCleared = res.passed || forcedCleared
        let left = remainingOverride ?? res.remaining
        let (color, label): (Color, String) = {
            if forcedCleared { return (Theme.ok, "Als erledigt markiert") }
            if res.extra {
                if res.passed { return (Theme.ok, res.verdict == "fast" ? "Fast richtig" : "Richtig") }
                return res.verdict == "fast" ? (Theme.warn, "Fast richtig") : (Theme.bad, "Noch nicht ganz")
            } else {
                if res.passed { return (Theme.ok, res.verdict == "fast" ? "Fast richtig – erledigt" : "Richtig – erledigt") }
                return res.verdict == "fast" ? (Theme.warn, "Fast richtig – kommt nochmal") : (Theme.bad, "Noch nicht ganz – kommt nochmal")
            }
        }()
        let isLast = extraRound ? (roundTotal != nil && roundDone >= roundTotal!) : (left == 0)
        let nextLabel = isLast ? "Abschließen" : "Weiter"

        return PanelCard {
            VStack(alignment: .leading, spacing: 10) {
                Text(label).font(.system(size: 16.5, weight: .bold)).foregroundStyle(color)

                if res.ai_accepted == true {
                    Text("Von der KI als gültige Alternative bestätigt.")
                        .font(Theme.Typography.caption)
                        .foregroundStyle(Theme.muted)
                }
                if let note = res.note, !note.isEmpty {
                    Text(note)
                }

                SectionLabel("Musterlösung")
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
                    Text(expl).font(Theme.Typography.secondary).foregroundStyle(Theme.muted)
                }

                if let ai = res.ai {
                    if res.ai_accepted != true {
                        Divider()
                        SectionLabel("KI-Rückmeldung")
                        CorrectionSectionView(
                            answer: res.ai_answer ?? "",
                            corrected: ai.corrected ?? (res.ai_answer ?? ""),
                            errors: ai.errors ?? [],
                            meaningOK: ai.meaning_ok,
                            meaningNote: ai.meaning_note
                        )
                    }
                    if let c = ai.comment, !c.isEmpty {
                        Text(c)
                    }
                }

                HStack(spacing: 6) {
                    if res.can_recheck == true {
                        Button(recheckBusy ? "Wird geprüft …" : (res.ai != nil ? "Neu prüfen" : "Mit KI prüfen")) {
                            recheck(res)
                        }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                        .disabled(recheckBusy)
                    }
                    if !res.extra && !isCleared {
                        Button("Trotzdem erledigt") { forceDone(res) }
                            .buttonStyle(AppGhostButtonStyle(compact: true))
                    }
                    if res.extra && !res.passed {
                        if reopened {
                            Text("Wieder eingeplant").font(.system(size: 13)).foregroundStyle(Theme.muted)
                        } else {
                            Button("Wieder einplanen") { reopenTarget(res) }
                                .buttonStyle(AppGhostButtonStyle(compact: true))
                        }
                    }
                }
                .padding(.leading, -8)

                HStack(spacing: 10) {
                    Button("\(nextLabel) ↵") {
                        goAfterFeedback(res, cleared: isCleared)
                    }
                    .buttonStyle(AppPrimaryButtonStyle())

                    if res.passed || res.extra {
                        Button("Noch eine Aufgabe") {
                            activeTargetID = res.target.id
                            Task { await loadNext() }
                        }
                        .buttonStyle(AppSecondaryButtonStyle())
                    }
                }
                .padding(.top, 4)
            }
        }
    }

    private var extraDoneCard: some View {
        PanelCard {
            Text("Extra-Runde geschafft").font(.system(size: 20, weight: .bold)).foregroundStyle(Theme.text)
            Text("\(roundDone) \(roundDone == 1 ? "Aufgabe" : "Aufgaben") zusätzlich geübt.").font(.system(size: 14.5)).foregroundStyle(Theme.muted)
            HStack(spacing: 10) {
                Button("Noch eine Extra-Runde") {
                    roundDone = 0
                    roundTotal = nil
                    roundSeen = []
                    activeTargetID = nil
                    Task { await loadNext() }
                }
                .buttonStyle(AppPrimaryButtonStyle())
                Button("Zur Übersicht") { app.navigate(to: .fehler(tab: .ueben)) }
                    .buttonStyle(AppSecondaryButtonStyle())
            }
            .padding(.top, 4)
        }
    }

    private func doneCard(_ cur: ErrorPracticeNextResponse) -> some View {
        PanelCard {
            if extraRound {
                Text("Keine erledigten Punkte").font(.system(size: 20, weight: .bold)).foregroundStyle(Theme.text)
                Text("In den letzten 30 Tagen wurden \(isAll ? "noch keine Fehler" : "in „\(category)“ noch keine Fehler") abgeschlossen.")
                    .font(.system(size: 14.5))
                    .foregroundStyle(Theme.muted)
                HStack(spacing: 10) {
                    Button("Zur Übersicht") { app.navigate(to: .fehler(tab: .ueben)) }.buttonStyle(AppPrimaryButtonStyle())
                    Button("Zum Verlauf") { app.navigate(to: .fehler(tab: .verlauf)) }.buttonStyle(AppSecondaryButtonStyle())
                }
                .padding(.top, 4)
            } else {
                Text("Geschafft").font(.system(size: 20, weight: .bold)).foregroundStyle(Theme.text)
                Text("Alle offenen Punkte \(isAll ? "der letzten 14 Tage" : "in „\(category)“") sind erledigt.")
                    .font(.system(size: 14.5))
                    .foregroundStyle(Theme.muted)
                HStack(spacing: 10) {
                    Button("Zur Übersicht") { app.navigate(to: .fehler(tab: .ueben)) }.buttonStyle(AppPrimaryButtonStyle())
                    if (cur.extra_available ?? 0) > 0 {
                        Button("Extra-Runde") {
                            app.navigate(to: .fehler(tab: .ueben, sessionCategory: isAll ? "alle" : category, extraRound: true))
                        }
                        .buttonStyle(AppSecondaryButtonStyle())
                    }
                    Button("Zum Verlauf") { app.navigate(to: .fehler(tab: .verlauf)) }
                        .buttonStyle(AppGhostButtonStyle())
                }
                .padding(.top, 4)
            }
        }
    }

    // MARK: - Actions

    private func loadNext(skipID: Int64? = nil) async {
        app.keyHandler = nil
        result = nil
        originExpanded = false
        forcedCleared = false
        reopened = false
        remainingOverride = nil
        recheckBusy = false

        if extraRound && activeTargetID == nil, let tot = roundTotal, roundDone >= tot {
            loading = false
            return
        }

        loading = true
        error = nil
        do {
            var params: [String] = []
            if !isAll, let enc = category.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) {
                params.append("category=\(enc)")
            }
            if let skipID { params.append("skip=\(skipID)") }
            if isExtra { params.append("extra=true") }
            if let tid = activeTargetID { params.append("target_id=\(tid)") }
            if extraRound && activeTargetID == nil && !roundSeen.isEmpty {
                params.append("seen=\(roundSeen.map(String.init).joined(separator: ","))")
            }
            let path = params.isEmpty ? "/api/error-practice/next" : "/api/error-practice/next?\(params.joined(separator: "&"))"
            let res: ErrorPracticeNextResponse = try await app.api.get(path)
            if extraRound && activeTargetID == nil && roundTotal == nil && !res.done {
                roundTotal = min(Self.extraRoundSize, res.remaining)
            }
            current = res
        } catch {
            self.error = error
        }
        loading = false
    }

    private func submitAnswer(target: ErrorTargetItem, response: [String: Any]) {
        NSApp.keyWindow?.makeFirstResponder(nil)
        grading = true
        Task {
            do {
                let res: ErrorPracticeAnswerResponse = try await app.api.postJSONObject(
                    "/api/error-practice/answer",
                    object: [
                        "target_id": target.id,
                        "response": response,
                        "category": isAll ? "" : category,
                        "extra": isExtra
                    ]
                )
                originExpanded = true
                if extraRound && activeTargetID == nil {
                    roundDone += 1
                    roundSeen.append(target.id)
                }
                result = res
                remainingOverride = res.remaining
                wireEnterToContinue(res)
            } catch {
                app.showToast(error.localizedDescription)
            }
            grading = false
        }
    }

    private func wireEnterToContinue(_ res: ErrorPracticeAnswerResponse) {
        app.keyHandler = { event in
            let mods = event.modifierFlags.intersection([.command, .control, .option])
            if mods.isEmpty && !AppModel.isEditingText() && (event.keyCode == 36 || event.keyCode == 76) {
                goAfterFeedback(res, cleared: res.passed || forcedCleared)
                return true
            }
            return false
        }
    }

    private func goAfterFeedback(_ res: ErrorPracticeAnswerResponse, cleared: Bool) {
        activeTargetID = nil
        let skip = (!extraRound && (!cleared || reopened)) ? res.target.id : nil
        Task { await loadNext(skipID: skip) }
    }

    private func recheck(_ res: ErrorPracticeAnswerResponse) {
        recheckBusy = true
        Task {
            do {
                let updated: ErrorPracticeAnswerResponse = try await app.api.post("/api/recheck", body: ["attempt_id": res.attempt_id])
                result = updated
                remainingOverride = updated.remaining
                wireEnterToContinue(updated)
            } catch {
                app.showToast(error.localizedDescription)
            }
            recheckBusy = false
        }
    }

    private func dismissCurrent(_ id: Int64) {
        Task {
            do {
                let _: OKResponse = try await app.api.post("/api/error-practice/\(id)/dismiss")
                app.showToast("Als erledigt markiert")
                await loadNext()
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }

    private func forceDone(_ res: ErrorPracticeAnswerResponse) {
        Task {
            do {
                let _: OKResponse = try await app.api.post("/api/error-practice/\(res.target.id)/dismiss")
                forcedCleared = true
                remainingOverride = max(0, (remainingOverride ?? res.remaining) - 1)
                app.showToast("Als erledigt markiert")
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }

    private func reopenTarget(_ res: ErrorPracticeAnswerResponse) {
        Task {
            do {
                let r: ErrorPracticeReopenResponse = try await app.api.post(
                    "/api/error-practice/\(res.target.id)/reopen",
                    body: ["category": isAll ? "" : category]
                )
                reopened = true
                remainingOverride = r.remaining
                app.showToast("Wieder in „Gezielt üben“ eingeplant")
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }
}

// MARK: - Fehler Verlauf

private struct ErrorHistoryView: View {
    @EnvironmentObject var app: AppModel
    let presetDays: Int?

    @State private var days: Int
    @State private var source: String
    @State private var groupBy: String
    @State private var data: ErrorHistoryResponse?
    @State private var loading = true
    @State private var error: Error?
    @State private var addedManualKeys: Set<String> = []
    @State private var expandedGroups: Set<String> = []

    init(presetDays: Int?) {
        self.presetDays = presetDays
        let savedDays = UserDefaults.standard.integer(forKey: "fehler-verlauf-days")
        let initialDays = presetDays ?? ([1, 7, 14, 30].contains(savedDays) ? savedDays : 7)
        let savedSrc = UserDefaults.standard.string(forKey: "fehler-verlauf-source") ?? "free"
        let initialSrc = ["free", "idiomatic", "all"].contains(savedSrc) ? savedSrc : "free"
        let savedGrp = UserDefaults.standard.string(forKey: "fehler-verlauf-group") ?? "category"
        let initialGrp = ["category", "day"].contains(savedGrp) ? savedGrp : "category"
        self._days = State(initialValue: initialDays)
        self._source = State(initialValue: initialSrc)
        self._groupBy = State(initialValue: initialGrp)
    }

    var body: some View {
        PageContainer { width in
            let count = data?.items.count ?? 0
            let sub = loading || count == 0 ? "" : "\(count) \(count == 1 ? "Eintrag" : "Einträge")"
            PageHeader("Fehler", subtitle: sub) {
                SegmentedTabs(
                    options: FehlerTab.allCases.map { ($0, $0.label) },
                    selection: Binding(
                        get: { FehlerTab.verlauf },
                        set: { t in app.navigate(to: .fehler(tab: t)) }
                    )
                )
            } trailing: {
                EmptyView()
            }

            HStack(spacing: 10) {
                AppDropdown(
                    options: [
                        (1, "Heute"),
                        (7, "Letzte 7 Tage"),
                        (14, "Letzte 14 Tage"),
                        (30, "Letzte 30 Tage"),
                    ],
                    selection: $days,
                    compact: true,
                    fullWidth: false
                )

                AppDropdown(
                    options: [
                        ("free", "Freie Produktion"),
                        ("idiomatic", "Nur Idiomatischer"),
                        ("all", "Alle (inkl. Üben & Formen)"),
                    ],
                    selection: $source,
                    compact: true,
                    fullWidth: false
                )

                AppDropdown(
                    options: [
                        ("category", "Nach Kategorie"),
                        ("day", "Nach Tag"),
                    ],
                    selection: $groupBy,
                    compact: true,
                    fullWidth: false
                )
            }

            if loading {
                LoadingView("Lade Verlauf …")
            } else if let error {
                ErrorBanner(error)
            } else if let data {
                if data.items.isEmpty {
                    PanelCard {
                        Text("Keine Einträge für diesen Filter.").foregroundStyle(.secondary)
                    }
                } else if groupBy == "day" {
                    let dayGroups = groupedByDay(data.items)
                    ForEach(dayGroups, id: \.0) { dayTs, items in
                        let key = "day-\(dayTs)"
                        groupPanel(
                            key: key,
                            title: TextUtilities.formatHistoryDay(dayTs),
                            count: items.count,
                            practiceCategory: nil,
                            openCount: 0,
                            items: items,
                            showCategory: true,
                            twoCol: width >= 820
                        )
                    }
                } else {
                    let catGroups = groupedByCategory(data.items)
                    ForEach(catGroups, id: \.0) { cat, items in
                        let key = "cat-\(cat)"
                        groupPanel(
                            key: key,
                            title: cat,
                            count: items.count,
                            practiceCategory: cat,
                            openCount: data.open_by_category[cat] ?? 0,
                            items: items,
                            showCategory: false,
                            twoCol: width >= 820
                        )
                    }
                }
            }
        }
        .onChange(of: days) { _, v in
            UserDefaults.standard.set(v, forKey: "fehler-verlauf-days")
            Task { await load() }
        }
        .onChange(of: source) { _, v in
            app.saveString(v, forKey: "fehler-verlauf-source")
            Task { await load() }
        }
        .onChange(of: groupBy) { _, v in
            app.saveString(v, forKey: "fehler-verlauf-group")
            resetDefaultExpansion()
        }
        .task { await load() }
    }

    private func groupPanel(
        key: String,
        title: String,
        count: Int,
        practiceCategory: String?,
        openCount: Int,
        items: [ErrorHistoryEntry],
        showCategory: Bool,
        twoCol: Bool
    ) -> some View {
        let isOpen = Binding(
            get: { expandedGroups.contains(key) },
            set: { on in if on { expandedGroups.insert(key) } else { expandedGroups.remove(key) } }
        )

        return PanelCard {
            AppDisclosure(isExpanded: isOpen, tintLabel: false) {
                HStack(spacing: 8) {
                    Text(title).font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                    Text("\(count)").font(.system(size: 13)).foregroundStyle(Theme.muted).monospacedDigit()
                    Spacer()
                    if let cat = practiceCategory, openCount > 0 {
                        Button("Üben (\(openCount))") {
                            app.navigate(to: .fehler(tab: .ueben, sessionCategory: cat, extraRound: false))
                        }
                        .buttonStyle(AppSecondaryButtonStyle(compact: true))
                    }
                }
            } content: {
                let cols = twoCol
                    ? [GridItem(.flexible(), spacing: 28, alignment: .top), GridItem(.flexible(), spacing: 28, alignment: .top)]
                    : [GridItem(.flexible(), alignment: .top)]
                LazyVGrid(columns: cols, alignment: .leading, spacing: 14) {
                    ForEach(items) { e in
                        historyEntryCard(e, showCategory: showCategory)
                    }
                }
                .padding(.top, 4)
            }
        }
    }

    private func historyEntryCard(_ e: ErrorHistoryEntry, showCategory: Bool) -> some View {
        let isImp = e.kind == "improvement"
        let manualKey = "\(e.kind)|\(e.source_id)"
        let status = addedManualKeys.contains(manualKey) ? "open" : e.practice_status
        let ctxSentence: String = {
            guard let s = e.sentence, !s.isEmpty else { return "" }
            return e.wrong.isEmpty ? s : s.replacingOccurrences(of: e.wrong, with: e.right)
        }()

        return VStack(alignment: .leading, spacing: 4) {
            Divider().overlay(Theme.border).padding(.bottom, 4)
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                HStack(spacing: 4) {
                    Text("\(AppConstants.kindLabels[e.attempt_kind] ?? e.attempt_kind) · \(TextUtilities.formatShortDate(e.created_at))")
                    if showCategory && !e.category.isEmpty {
                        Text("· \(e.category)")
                    } else if !isImp {
                        if AppConstants.extraTags.contains(e.tag) {
                            Text("· \(e.tag_title)")
                        } else {
                            Text("·")
                            Button(e.tag_title) {
                                app.navigate(to: .lehrplan(tab: .grammatik, focusItemID: e.tag))
                            }
                            .buttonStyle(.plain)
                            .foregroundStyle(Theme.accent)
                            .pointingHandCursor()
                        }
                    }
                    if e.count > 1 { Text("· \(e.count)×") }
                }
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.muted)
                .lineLimit(1)

                Spacer(minLength: 4)

                AddAIVocabButton(
                    wrong: e.wrong,
                    right: e.right,
                    sentence: ctxSentence,
                    tag: isImp ? "" : e.tag,
                    explanation: e.explanation
                )

                if status == "open" {
                    Text("In Übung")
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(Theme.accent)
                        .padding(.horizontal, 7.5)
                        .padding(.vertical, 1.5)
                        .background(Capsule().fill(Theme.accentSoft))
                } else if status == "cleared" {
                    Text("Geübt")
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(Theme.ok)
                        .padding(.horizontal, 7.5)
                        .padding(.vertical, 1.5)
                        .background(Capsule().fill(Theme.okSoft))
                } else {
                    Button("+ Üben") { addManual(e) }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                }
            }

            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if !e.wrong.isEmpty {
                    Text(e.wrong)
                        .foregroundStyle(isImp ? Theme.muted : Theme.bad)
                        .strikethrough(!isImp)
                    Text("→").foregroundStyle(Theme.muted)
                } else {
                    Text("fehlt:").foregroundStyle(Theme.muted)
                }
                Text(e.right)
                    .foregroundStyle(Theme.ok)
                    .fontWeight(.semibold)
            }
            .font(.system(size: 15.5))
            .textSelection(.enabled)

            if !e.explanation.isEmpty {
                Text(e.explanation)
                    .font(.system(size: 13.5))
                    .foregroundStyle(Theme.muted)
                    .lineSpacing(2)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let sent = e.sentence, !sent.isEmpty {
                Text(highlightedSentence(sent, needle: e.wrong, isImp: isImp))
                    .font(.system(size: 13.5))
                    .foregroundStyle(Theme.muted)
                    .italic()
                    .textSelection(.enabled)
            }
        }
    }

    private func highlightedSentence(_ sentence: String, needle: String, isImp: Bool) -> AttributedString {
        var full = AttributedString("„\(sentence)“")
        let trimmed = needle.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let r = full.range(of: trimmed) else { return full }
        full[r].foregroundColor = Theme.text
        full[r].backgroundColor = isImp ? Theme.accentSoft : Theme.badSoft
        return full
    }

    private func groupedByDay(_ items: [ErrorHistoryEntry]) -> [(Int64, [ErrorHistoryEntry])] {
        var order: [Int64] = []
        var map: [Int64: [ErrorHistoryEntry]] = [:]
        for it in items {
            if map[it.day] == nil { order.append(it.day) }
            map[it.day, default: []].append(it)
        }
        return order.map { ($0, map[$0] ?? []) }
    }

    private func groupedByCategory(_ items: [ErrorHistoryEntry]) -> [(String, [ErrorHistoryEntry])] {
        var map: [String: [ErrorHistoryEntry]] = [:]
        for it in items { map[it.category, default: []].append(it) }
        return map.sorted { a, b in
            if a.value.count != b.value.count { return a.value.count > b.value.count }
            return a.key.localizedCompare(b.key) == .orderedAscending
        }
    }

    private func resetDefaultExpansion() {
        expandedGroups.removeAll()
        guard let items = data?.items, !items.isEmpty else { return }
        if groupBy == "day", let first = groupedByDay(items).first {
            expandedGroups.insert("day-\(first.0)")
        } else if let first = groupedByCategory(items).first {
            expandedGroups.insert("cat-\(first.0)")
        }
    }

    private func load() async {
        loading = true
        error = nil
        do {
            let res: ErrorHistoryResponse = try await app.api.get("/api/errors/history?days=\(days)&source=\(source)")
            data = res
            resetDefaultExpansion()
        } catch {
            self.error = error
        }
        loading = false
    }

    private func addManual(_ e: ErrorHistoryEntry) {
        let key = "\(e.kind)|\(e.source_id)"
        addedManualKeys.insert(key)
        Task {
            do {
                struct Req: Encodable { let kind: String; let source_id: Int64 }
                let _: OKResponse = try await app.api.post("/api/error-practice/add", body: Req(kind: e.kind, source_id: e.source_id))
                app.showToast("Zu „Gezielt üben“ hinzugefügt")
            } catch {
                addedManualKeys.remove(key)
                app.showToast(error.localizedDescription)
            }
        }
    }
}
