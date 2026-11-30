import SwiftUI
import AppKit

// MARK: - Shared pieces

/// First try per learning day (red = wrong, green = right), oldest first.
struct StubbornDayDots: View {
    let days: [StubbornDay]

    var body: some View {
        HStack(spacing: 4) {
            ForEach(Array(days.enumerated()), id: \.offset) { _, d in
                Circle()
                    .fill(d.ok ? Theme.ok : Theme.bad)
                    .frame(width: 8, height: 8)
                    .help("\(TextUtilities.formatShortDate(d.day)): erster Versuch \(d.ok ? "richtig" : "falsch")")
            }
        }
    }
}

/// One persistent wrong answer: wrong → right (count). Long sentences wrap onto two lines.
struct StubbornMissRow: View {
    let miss: StubbornMiss
    var showCount = true

    var body: some View {
        let long = miss.wrong.count + miss.right.count > 48
        let layout = long ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2)) : AnyLayout(HStackLayout(spacing: 6))
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            layout {
                Text(miss.wrong).foregroundStyle(Theme.bad).strikethrough()
                if !long { Text("→").foregroundStyle(Theme.muted) }
                Text(miss.right).foregroundStyle(Theme.ok).fontWeight(.semibold)
            }
            if showCount && miss.count > 1 {
                Text("\(miss.count)×").foregroundStyle(Theme.muted).monospacedDigit()
            }
        }
        .font(.system(size: 14.5))
        .textSelection(.enabled)
    }
}

// MARK: - Overview

struct StubbornOverviewView: View {
    @EnvironmentObject var app: AppModel
    @State private var data: StubbornOverviewResponse?
    @State private var loading = true
    @State private var error: Error?

    var body: some View {
        PageContainer { _ in
            let sub: String = {
                guard let d = data, !d.items.isEmpty else { return "" }
                return [
                    d.open > 0 ? "\(d.open) offen" : nil,
                    d.practiced_today > 0 ? "\(d.practiced_today) heute geübt" : nil
                ].compactMap { $0 }.joined(separator: " · ")
            }()

            PageHeader("Fehler", subtitle: sub) {
                SegmentedTabs(
                    options: FehlerTab.allCases.map { ($0, $0.label) },
                    selection: Binding(
                        get: { FehlerTab.hartnaeckig },
                        set: { t in app.navigate(to: .fehler(tab: t)) }
                    )
                )
            } trailing: {
                if let d = data, d.ai_ready, let first = d.items.first(where: { !$0.practiced_today }) {
                    Button("Alle üben (\(d.open))") {
                        app.navigate(to: .fehler(tab: .hartnaeckig, stubbornID: first.id))
                    }
                    .buttonStyle(AppPrimaryButtonStyle())
                }
            }

            if loading && data == nil {
                LoadingView("Lade Übersicht …")
            } else if let error, data == nil {
                ErrorBanner(error)
            } else if let d = data {
                if d.items.isEmpty {
                    PanelCard {
                        Text("Gerade nichts Hartnäckiges.").font(.system(size: 14.5)).foregroundStyle(Theme.muted)
                    }
                } else {
                    if !d.ai_ready {
                        PanelCard {
                            HStack(spacing: 6) {
                                Text("Für die Runden ist gerade keine KI eingerichtet.").font(.system(size: 14.5)).foregroundStyle(Theme.muted)
                                Button("Einstellungen") { app.navigate(to: .settings) }
                                    .buttonStyle(AppGhostButtonStyle(compact: true))
                            }
                        }
                    }
                    let open = d.items.filter { !$0.practiced_today }
                    let done = d.items.filter { $0.practiced_today }
                    if !open.isEmpty { section("Offen", open, canPractice: d.ai_ready) }
                    if !done.isEmpty { section("Heute geübt", done, canPractice: d.ai_ready) }
                }
            }
        }
        .onAppear {
            if data == nil, let cached = app.cachedStubborn {
                data = cached
                loading = false
            }
        }
        .task { await load() }
    }

    private func section(_ title: String, _ items: [StubbornItem], canPractice: Bool) -> some View {
        PanelCard {
            Text(title).font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
            VStack(spacing: 0) {
                ForEach(Array(items.enumerated()), id: \.element.id) { idx, it in
                    if idx > 0 { Divider().overlay(Theme.border) }
                    row(it, canPractice: canPractice)
                }
            }
        }
    }

    private func row(_ it: StubbornItem, canPractice: Bool) -> some View {
        let left = max(0, it.needed - it.ok_since_miss)
        return HStack(alignment: .center, spacing: 14) {
            VStack(alignment: .leading, spacing: 3) {
                Text(it.label).font(.system(size: 14.5, weight: .medium)).foregroundStyle(Theme.text)
                Text("\(it.group) · \(it.sub)").font(.system(size: 12.5)).foregroundStyle(Theme.muted)
                if let m = it.muster, !m.isEmpty {
                    Text(m).font(.system(size: 13.5)).foregroundStyle(Theme.text).lineLimit(1)
                } else if let t = it.typical.first {
                    HStack(spacing: 6) {
                        Text(t.wrong).foregroundStyle(Theme.bad).strikethrough()
                        Text("→").foregroundStyle(Theme.muted)
                        Text(t.right).foregroundStyle(Theme.ok)
                        if t.count > 1 { Text("\(t.count)×").foregroundStyle(Theme.muted).monospacedDigit() }
                    }
                    .font(.system(size: 13.5))
                    .lineLimit(1)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            VStack(alignment: .trailing, spacing: 4) {
                StubbornDayDots(days: it.days)
                Text(left == 1 ? "noch 1 Tag" : "noch \(left) Tage")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.muted)
                    .help("Tage mit richtigem ersten Versuch in Üben, bis der Eintrag erledigt ist")
            }

            Button("Üben") { app.navigate(to: .fehler(tab: .hartnaeckig, stubbornID: it.id)) }
                .buttonStyle(AppSecondaryButtonStyle(compact: true))
                .disabled(!canPractice)
            DeleteIconButton(help: "Ausblenden") { dismiss(it.id) }
        }
        .padding(.vertical, 9)
    }

    private func load() async {
        loading = data == nil
        error = nil
        do {
            let d: StubbornOverviewResponse = try await app.api.get("/api/stubborn")
            data = d
            app.cachedStubborn = d
        } catch {
            self.error = error
        }
        loading = false
    }

    private func dismiss(_ id: Int64) {
        Task {
            do {
                let _: OKResponse = try await app.api.post("/api/stubborn/\(id)/dismiss")
                app.showToast("Ausgeblendet")
                await load()
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }
}

// MARK: - Round

struct StubbornRoundView: View {
    @EnvironmentObject var app: AppModel
    let id: Int64

    @State private var round: StubbornRoundResponse?
    @State private var loading = true
    @State private var error: Error?
    /// 0 = Muster, 1…n = Aufgaben, n+1 = eigener Satz, n+2 = geschafft.
    @State private var step = 0
    @State private var result: StubbornAnswerResponse?
    @State private var grading = false
    @State private var recheckBusy = false
    @State private var correct = 0
    @State private var skipped = 0
    @State private var sentenceText = ""
    @State private var sentenceResult: StubbornSentenceResponse?
    @State private var sentenceBusy = false
    @State private var focusTrigger = 0
    @State private var insertReq: NativeTextEditor.InsertTextRequest?
    @State private var finished: StubbornFinishResponse?
    @State private var finishing = false

    private var taskCount: Int { round?.aufgaben.count ?? 0 }
    private var sentenceStep: Int { taskCount + 1 }
    private var doneStep: Int { taskCount + 2 }

    private var subtitle: String {
        guard round != nil else { return "" }
        if step == 0 { return "Muster" }
        if step <= taskCount { return "Aufgabe \(step) von \(taskCount)" }
        if step == sentenceStep { return "Eigener Satz" }
        return ""
    }

    var body: some View {
        PageContainer { width in
            PageHeader(round?.item.label ?? "Hartnäckig", subtitle: subtitle)
                .onBack { app.navigate(to: .fehler(tab: .hartnaeckig)) }

            if loading {
                LoadingView("Runde wird vorbereitet …")
            } else if let error {
                ErrorBanner(error)
                HStack(spacing: 10) {
                    Button("Nochmal versuchen") { Task { await load() } }.buttonStyle(AppPrimaryButtonStyle())
                    Button("Zur Übersicht") { app.navigate(to: .fehler(tab: .hartnaeckig)) }.buttonStyle(AppSecondaryButtonStyle())
                }
            } else if let r = round {
                let main = VStack(alignment: .leading, spacing: 14) { stepContent(r) }
                if width >= 920 {
                    HStack(alignment: .top, spacing: 18) {
                        main.frame(maxWidth: .infinity)
                        sideCard(r).frame(width: min(360, max(290, width * 0.34)))
                    }
                } else {
                    VStack(alignment: .leading, spacing: 16) {
                        main
                        sideCard(r)
                    }
                }
            }
        }
        .task(id: id) {
            step = 0
            correct = 0
            skipped = 0
            result = nil
            sentenceText = ""
            sentenceResult = nil
            finished = nil
            await load()
        }
    }

    @ViewBuilder
    private func stepContent(_ r: StubbornRoundResponse) -> some View {
        if step == 0 {
            musterCard(r)
        } else if step <= taskCount {
            let task = r.aufgaben[step - 1]
            BankExerciseView(
                exercise: task.exercise,
                metaLine: task.fokus == "kontrast" ? "Gegenstück" : r.item.group,
                isLocked: result != nil || grading,
                gapResults: result?.gaps,
                aiAccepted: result?.ai_accepted == true,
                expectedChoice: result?.expected,
                gradedVerdict: result?.verdict,
                onSubmit: { resp, _ in submit(task, resp) }
            ) {
                Button("Überspringen") { skip() }
                    .buttonStyle(AppGhostButtonStyle(tint: Theme.muted))
            }
            .id(task.exercise.id)
            if grading {
                LoadingView("Wird geprüft …")
            } else if let res = result {
                feedbackCard(res)
            }
        } else if step == sentenceStep {
            sentenceCard(r)
            if let s = sentenceResult { sentenceFeedbackCard(s) }
        } else {
            doneCard(r)
        }
    }

    // MARK: Steps

    private func musterCard(_ r: StubbornRoundResponse) -> some View {
        PanelCard {
            VStack(alignment: .leading, spacing: 12) {
                Text("Erster Versuch falsch an \(r.item.misses) von \(r.item.cold_days) Tagen")
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(Theme.muted)
                Text(r.muster).font(.system(size: 18, weight: .semibold)).foregroundStyle(Theme.text)
                if !r.item.typical.isEmpty {
                    VStack(alignment: .leading, spacing: 6) {
                        SectionLabel("Deine Antworten")
                        ForEach(Array(r.item.typical.prefix(3).enumerated()), id: \.offset) { _, m in
                            StubbornMissRow(miss: m)
                        }
                    }
                }
                Text(r.erklaerung)
                    .font(.system(size: 15))
                    .foregroundStyle(Theme.text)
                    .lineSpacing(3)
                    .fixedSize(horizontal: false, vertical: true)
                if !r.kontrast.isEmpty {
                    VStack(alignment: .leading, spacing: 6) {
                        SectionLabel("Nicht verwechseln")
                        contrastList(r.kontrast)
                    }
                }
                Button("Los ↵") { advance() }
                    .buttonStyle(AppPrimaryButtonStyle())
                    .padding(.top, 4)
            }
        }
    }

    private func contrastList(_ items: [StubbornContrast]) -> some View {
        ForEach(Array(items.enumerated()), id: \.offset) { _, c in
            VStack(alignment: .leading, spacing: 2) {
                Text(c.wendung).font(.system(size: 14.5, weight: .semibold)).foregroundStyle(Theme.text)
                if !c.beispiel.isEmpty {
                    HStack(spacing: 6) {
                        Text(c.beispiel).italic().font(.system(size: 14)).foregroundStyle(Theme.text)
                        SpeakButton(text: c.beispiel)
                    }
                }
            }
        }
    }

    private func feedbackCard(_ res: StubbornAnswerResponse) -> some View {
        let (color, label): (Color, String) = res.passed
            ? (Theme.ok, res.verdict == "fast" ? "Fast richtig" : "Richtig")
            : (res.verdict == "fast" ? Theme.warn : Theme.bad, "Noch nicht ganz")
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
                if res.can_recheck == true {
                    Button(recheckBusy ? "Wird geprüft …" : (res.ai != nil ? "Neu prüfen" : "Mit KI prüfen")) {
                        recheckAnswer(res)
                    }
                    .buttonStyle(AppGhostButtonStyle(compact: true))
                    .disabled(recheckBusy)
                    .padding(.leading, -8)
                }
                Button("Weiter ↵") { advance() }
                    .buttonStyle(AppPrimaryButtonStyle())
                    .padding(.top, 4)
            }
        }
    }

    private func sentenceCard(_ r: StubbornRoundResponse) -> some View {
        let locked = sentenceResult != nil || sentenceBusy
        let empty = sentenceText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return PanelCard {
            VStack(alignment: .leading, spacing: 12) {
                Text("Eigener Satz").font(.system(size: 12.5, weight: .semibold)).foregroundStyle(Theme.muted)

                PromptBox {
                    Text(r.eigener_satz)
                        .font(.system(size: 16.5))
                        .foregroundStyle(Theme.text)
                        .lineSpacing(3)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }

                StyledTextEditor(
                    text: $sentenceText,
                    placeholder: "Deine Antwort auf Deutsch …",
                    minHeight: 78,
                    isDisabled: locked,
                    submitOnEnter: false,
                    submitOnCmdEnter: true,
                    focusTrigger: focusTrigger,
                    insertRequest: insertReq,
                    onSubmit: { submitSentence() }
                )

                if !locked {
                    UmlautBar { ch in insertReq = NativeTextEditor.InsertTextRequest(ch) }
                }

                if sentenceResult == nil {
                    HStack(spacing: 10) {
                        Button {
                            submitSentence()
                        } label: {
                            if sentenceBusy {
                                HStack(spacing: 6) {
                                    ProgressView().controlSize(.mini)
                                    Text("Wird geprüft …")
                                }
                            } else {
                                Text("Prüfen ⌘↵")
                            }
                        }
                        .buttonStyle(AppPrimaryButtonStyle())
                        .disabled(empty || sentenceBusy)
                        MicButton(targetID: "stubborn-\(id)", text: $sentenceText, disabled: locked)
                        Button("Überspringen") {
                            app.dictation.cancel()
                            skipped += 1
                            finishRound()
                        }
                        .buttonStyle(AppGhostButtonStyle(tint: Theme.muted))
                        .disabled(sentenceBusy || finishing)
                    }
                    .padding(.top, 2)
                }
            }
        }
    }

    private func sentenceFeedbackCard(_ s: StubbornSentenceResponse) -> some View {
        PanelCard {
            VStack(alignment: .leading, spacing: 10) {
                Text(s.passed ? "Richtig" : "Noch nicht ganz")
                    .font(.system(size: 16.5, weight: .bold))
                    .foregroundStyle(s.passed ? Theme.ok : Theme.bad)
                CorrectionSectionView(
                    answer: s.answer,
                    corrected: s.ai.corrected ?? s.answer,
                    errors: s.ai.errors ?? [],
                    meaningOK: s.ai.meaning_ok,
                    meaningNote: s.ai.meaning_note
                )
                if let c = s.ai.comment, !c.isEmpty {
                    Text(c).fixedSize(horizontal: false, vertical: true)
                }
                if !s.passed, let b = s.beispiel, !b.isEmpty {
                    SectionLabel("Beispiel")
                    HStack(spacing: 6) {
                        Text(b).font(.system(size: 16)).textSelection(.enabled)
                        SpeakButton(text: b)
                    }
                }
                HStack(spacing: 6) {
                    Button(recheckBusy ? "Wird geprüft …" : "Neu prüfen") { recheckSentence(s) }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                        .disabled(recheckBusy)
                    if !s.passed {
                        Button("Überarbeiten") {
                            sentenceResult = nil
                            focusTrigger += 1
                            wireKeys()
                        }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                    }
                }
                .padding(.leading, -8)
                Button(finishing ? "Wird gespeichert …" : "Runde abschließen ↵") { finishRound() }
                    .buttonStyle(AppPrimaryButtonStyle())
                    .disabled(finishing)
                    .padding(.top, 4)
            }
        }
    }

    private func doneCard(_ r: StubbornRoundResponse) -> some View {
        let left = max(0, r.item.needed - r.item.ok_since_miss)
        return PanelCard {
            Text("Runde geschafft").font(.system(size: 20, weight: .bold)).foregroundStyle(Theme.text)
            Text("\(correct) von \(taskCount) Aufgaben richtig\(skipped > 0 ? " · \(skipped) übersprungen" : "") · erledigt nach \(left) \(left == 1 ? "Tag" : "Tagen") mit richtigem ersten Versuch in Üben")
                .font(.system(size: 14.5))
                .foregroundStyle(Theme.muted)
            HStack(spacing: 10) {
                if let next = finished?.next_id {
                    Button("Weiter: \(finished?.next_label ?? "nächster Eintrag") ↵") {
                        app.navigate(to: .fehler(tab: .hartnaeckig, stubbornID: next))
                    }
                    .buttonStyle(AppPrimaryButtonStyle())
                    Button("Zur Übersicht") { app.navigate(to: .fehler(tab: .hartnaeckig)) }
                        .buttonStyle(AppSecondaryButtonStyle())
                } else {
                    Button("Zur Übersicht") { app.navigate(to: .fehler(tab: .hartnaeckig)) }
                        .buttonStyle(AppPrimaryButtonStyle())
                }
            }
            .padding(.top, 4)
        }
    }

    private func sideCard(_ r: StubbornRoundResponse) -> some View {
        PanelCard {
            VStack(alignment: .leading, spacing: 10) {
                Text(r.item.label).font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                Text("\(r.item.group) · \(r.item.sub)").font(.system(size: 13.5)).foregroundStyle(Theme.muted)
                StubbornDayDots(days: r.item.days)
                if step > 0 {
                    SimpleDisclosure("Muster und Erklärung") {
                        VStack(alignment: .leading, spacing: 8) {
                            Text(r.muster).font(.system(size: 14, weight: .semibold)).foregroundStyle(Theme.text)
                            Text(r.erklaerung).font(.system(size: 14)).foregroundStyle(Theme.text).lineSpacing(2)
                                .fixedSize(horizontal: false, vertical: true)
                            contrastList(r.kontrast)
                        }
                    }
                }
                if let card = r.card {
                    SimpleDisclosure("Regel und Beispiele") {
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
                if let f = r.form {
                    SimpleDisclosure("Karte in Üben") {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(f.solution).font(.system(size: 14.5)).foregroundStyle(Theme.text).textSelection(.enabled)
                            if let h = f.hinweis, !h.isEmpty {
                                Text(h).font(.system(size: 13.5)).foregroundStyle(Theme.muted)
                            }
                        }
                    }
                }
            }
        }
    }

    // MARK: Actions

    private func load() async {
        app.keyHandler = nil
        loading = true
        error = nil
        do {
            let r: StubbornRoundResponse = try await app.api.get("/api/stubborn/\(id)/round")
            round = r
            loading = false
            wireKeys()
        } catch {
            self.error = error
            loading = false
        }
    }

    private func skip() {
        guard result == nil, !grading else { return }
        skipped += 1
        advance()
    }

    private func advance() {
        guard round != nil, step < doneStep else { return }
        result = nil
        recheckBusy = false
        step += 1
        if step == sentenceStep { focusTrigger += 1 }
        wireKeys()
    }

    /// Enter continues on the Muster card, after feedback and on the done card (never while typing).
    private func wireKeys() {
        let onEnter: (() -> Void)? = {
            if step == 0 { return { advance() } }
            if step <= taskCount { return result != nil ? { advance() } : nil }
            if step == sentenceStep { return sentenceResult != nil ? { finishRound() } : nil }
            if let next = finished?.next_id { return { app.navigate(to: .fehler(tab: .hartnaeckig, stubbornID: next)) } }
            return nil
        }()
        guard let onEnter else {
            app.keyHandler = nil
            return
        }
        app.keyHandler = { event in
            let mods = event.modifierFlags.intersection([.command, .control, .option])
            if mods.isEmpty && !AppModel.isEditingText() && (event.keyCode == 36 || event.keyCode == 76) {
                onEnter()
                return true
            }
            return false
        }
    }

    private func submit(_ task: StubbornTask, _ response: [String: Any]) {
        NSApp.keyWindow?.makeFirstResponder(nil)
        grading = true
        Task {
            do {
                let res: StubbornAnswerResponse = try await app.api.postJSONObject(
                    "/api/stubborn/\(id)/answer",
                    object: ["index": task.index, "response": response]
                )
                result = res
                if res.passed { correct += 1 }
                wireKeys()
            } catch {
                app.showToast(error.localizedDescription)
            }
            grading = false
        }
    }

    private func recheckAnswer(_ res: StubbornAnswerResponse) {
        recheckBusy = true
        Task {
            do {
                let updated: StubbornAnswerResponse = try await app.api.post("/api/recheck", body: ["attempt_id": res.attempt_id])
                if updated.passed && !res.passed { correct += 1 }
                result = updated
                wireKeys()
            } catch {
                app.showToast(error.localizedDescription)
            }
            recheckBusy = false
        }
    }

    private func submitSentence() {
        let text = sentenceText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !sentenceBusy, sentenceResult == nil else { return }
        app.dictation.cancel()
        NSApp.keyWindow?.makeFirstResponder(nil)
        sentenceBusy = true
        Task {
            do {
                let res: StubbornSentenceResponse = try await app.api.post("/api/stubborn/\(id)/sentence", body: ["text": text])
                sentenceResult = res
                wireKeys()
            } catch {
                app.showToast(error.localizedDescription)
            }
            sentenceBusy = false
        }
    }

    private func recheckSentence(_ s: StubbornSentenceResponse) {
        recheckBusy = true
        Task {
            do {
                let updated: StubbornSentenceResponse = try await app.api.post("/api/recheck", body: ["attempt_id": s.attempt_id])
                sentenceResult = updated
                wireKeys()
            } catch {
                app.showToast(error.localizedDescription)
            }
            recheckBusy = false
        }
    }

    private func finishRound() {
        guard !finishing else { return }
        finishing = true
        Task {
            do {
                let res: StubbornFinishResponse = try await app.api.post("/api/stubborn/\(id)/finish")
                finished = res
                app.cachedStubborn = nil
                step = doneStep
                wireKeys()
            } catch {
                app.showToast(error.localizedDescription)
            }
            finishing = false
        }
    }
}
