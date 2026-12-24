import SwiftUI

/// Short written conversations: a question is already waiting; the side column starts an own topic or opens earlier ones.
struct SchreibenView: View {
    @EnvironmentObject var app: AppModel
    /// An own topic or earlier conversation; nil shows the waiting question.
    let conversationID: Int64?

    private struct FailedTurn {
        let text: String
        let error: Error
    }

    @State private var conv: TalkDetail?
    /// State of the waiting question: `ready`, `preparing` or `off`.
    @State private var questionState = "ready"
    @State private var loading = true
    @State private var error: Error?

    @State private var draft = ""
    @State private var insertReq: NativeTextEditor.InsertTextRequest?
    @State private var focusTrigger = 0
    @State private var readAloud = UserDefaults.standard.bool(forKey: "gespraech-vorlesen")

    @State private var sending = false
    @State private var pendingText: String?
    @State private var slowNote = false
    @State private var slowTask: Task<Void, Never>?
    @State private var failedTurn: FailedTurn?
    @State private var ending = false
    @State private var recheckingAttemptID: Int64?

    @State private var topic = ""
    @State private var starting = false
    @State private var topicError: Error?
    @State private var earlier: [TalkSummaryRow] = []
    @State private var showAll = false
    @State private var deleteTarget: TalkSummaryRow?

    private var answered: Int { conv?.messages.filter { $0.role == "learner" }.count ?? 0 }
    private var busy: Bool { sending || ending }

    var body: some View {
        PageContainer { width in
            header

            if width >= 840 {
                HStack(alignment: .top, spacing: 16) {
                    main.frame(maxWidth: .infinity)
                    VStack(spacing: 16) {
                        topicPanel
                        earlierPanel
                    }
                    .frame(width: min(340, max(280, width * 0.3)))
                }
            } else {
                main
                topicPanel
                earlierPanel
            }
        }
        .task(id: conversationID) { await load() }
        .onDisappear { slowTask?.cancel() }
        .alert("Unterhaltung löschen?", isPresented: Binding(get: { deleteTarget != nil }, set: { if !$0 { deleteTarget = nil } })) {
            Button("Abbrechen", role: .cancel) { deleteTarget = nil }
            Button("Löschen", role: .destructive) {
                if let c = deleteTarget { delete(c) }
                deleteTarget = nil
            }
        }
    }

    private var header: some View {
        let header = PageHeader("Schreiben") {
            Toggle("Antworten vorlesen", isOn: $readAloud)
                .toggleStyle(AppCheckboxToggleStyle(compact: true))
                .onChange(of: readAloud) { _, on in UserDefaults.standard.set(on, forKey: "gespraech-vorlesen") }
        }
        return conversationID == nil ? header : header.onBack { app.navigate(to: .schreiben()) }
    }

    @ViewBuilder
    private var main: some View {
        VStack(alignment: .leading, spacing: 16) {
            if loading {
                LoadingView("Lade …")
            } else if let error {
                ErrorBanner(error)
            } else if let conv {
                chatPanel(conv)
                if let summary = conv.summary {
                    summaryCard(summary)
                }
            } else if questionState == "preparing" {
                LoadingView("Frage wird vorbereitet …")
            } else {
                PanelCard {
                    Text("Gerade ist keine Frage verfügbar.")
                        .font(.system(size: 15))
                        .foregroundStyle(Theme.text)
                    HStack(spacing: 10) {
                        Button("Nochmal versuchen") { Task { await loadQuestion("/api/talk/question?retry=true") } }
                            .buttonStyle(AppSecondaryButtonStyle())
                        Button("Einstellungen") { app.navigate(to: .settings) }
                            .buttonStyle(AppGhostButtonStyle())
                    }
                }
            }
        }
    }

    // MARK: - Conversation

    private func chatPanel(_ conv: TalkDetail) -> some View {
        PanelCard {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(conv.title)
                    .font(Theme.Typography.panelTitle)
                    .foregroundStyle(Theme.text)
                if let role = conv.role, !role.isEmpty {
                    Text(role).font(.system(size: 13.5)).foregroundStyle(Theme.muted)
                }
            }
            if let context = conv.context, !context.isEmpty {
                Text(context)
                    .font(.system(size: 14.5))
                    .foregroundStyle(Theme.muted)
                    .lineSpacing(3)
            }

            VStack(spacing: 12) {
                ForEach(Array(conv.messages.enumerated()), id: \.offset) { idx, msg in
                    messageRow(msg, index: idx)
                }
                if let pendingText {
                    LearnerBubble(text: pendingText)
                    HStack {
                        VStack(alignment: .leading, spacing: 4) {
                            TypingDotsBubble()
                            if slowNote {
                                Text("Dauert etwas länger …")
                                    .font(.system(size: 12))
                                    .foregroundStyle(Theme.muted)
                                    .padding(.leading, 4)
                            }
                        }
                        Spacer(minLength: 80)
                    }
                }
                if let failedTurn {
                    failedRow(failedTurn)
                }
            }
            .padding(.top, 2)

            if conv.summary == nil {
                composer
            }
        }
    }

    private var composer: some View {
        VStack(alignment: .leading, spacing: 8) {
            StyledTextEditor(
                text: $draft,
                placeholder: "Deine Antwort … (↵ senden, ⇧↵ neue Zeile)",
                minHeight: 58,
                isDisabled: ending,
                submitOnEnter: true,
                submitOnCmdEnter: true,
                focusTrigger: focusTrigger,
                insertRequest: insertReq,
                onSubmit: { send() }
            )
            .onChange(of: draft) { _, val in
                if let id = conv?.id { app.saveString(val, forKey: draftKey(id)) }
            }

            UmlautBar { ch in insertReq = NativeTextEditor.InsertTextRequest(ch) }

            HStack(spacing: 10) {
                Button("Senden ↵") { send() }
                    .buttonStyle(AppPrimaryButtonStyle())
                    .disabled(busy || draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                MicButton(targetID: "talk-\(conv?.id ?? 0)", text: $draft, disabled: busy)
                Spacer(minLength: 8)
                if answered >= 2 {
                    Button(ending ? "Wird ausgewertet …" : "Auswerten") { evaluate() }
                        .buttonStyle(AppGhostButtonStyle())
                        .disabled(busy || failedTurn != nil || !draft.isEmpty)
                }
                if answered > 0 {
                    nextButton
                } else if conversationID == nil {
                    Button("Andere Frage") { skip() }
                        .buttonStyle(AppGhostButtonStyle())
                        .disabled(busy)
                }
            }
            .padding(.top, 2)
        }
        .padding(.top, 6)
    }

    private var nextButton: some View {
        Button("Nächste Frage") {
            if conversationID == nil {
                Task { await loadQuestion() }
            } else {
                app.navigate(to: .schreiben())
            }
        }
        .buttonStyle(AppSecondaryButtonStyle())
        .disabled(busy)
    }

    @ViewBuilder
    private func messageRow(_ msg: TalkMessage, index: Int) -> some View {
        if msg.role == "partner" {
            HStack {
                HStack(alignment: .top, spacing: 6) {
                    Text(msg.text)
                        .font(.system(size: 15.5))
                        .foregroundStyle(Theme.text)
                        .lineSpacing(3)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                    SpeakButton(text: msg.text)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 9.5)
                .background(BubbleShape.partner.fill(Theme.field))
                .overlay(BubbleShape.partner.stroke(Theme.border, lineWidth: 1))
                .frame(maxWidth: 680, alignment: .leading)
                Spacer(minLength: 60)
            }
        } else {
            VStack(alignment: .trailing, spacing: 6) {
                LearnerBubble(text: msg.text)
                if let fb = msg.feedback {
                    HStack {
                        Spacer(minLength: 60)
                        feedbackBox(text: msg.text, fb: fb, index: index)
                    }
                }
            }
        }
    }

    private func feedbackBox(text: String, fb: TalkMessageFeedback, index: Int) -> some View {
        let corrected = fb.corrected ?? text
        let errors = fb.errors ?? []
        let clean = TextUtilities.normalizeWhitespace(text) == TextUtilities.normalizeWhitespace(corrected) && errors.isEmpty

        return VStack(alignment: .leading, spacing: 6) {
            if let better = fb.better, !better.isEmpty {
                SectionLabel("Natürlicher")
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(better)
                        .font(.system(size: 15))
                        .foregroundStyle(Theme.text)
                        .lineSpacing(3)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                    SpeakButton(text: better)
                    Spacer(minLength: 8)
                    AddAIVocabButton(wrong: corrected, right: better, sentence: better, tag: "", explanation: "Natürlicher formuliert")
                }
            }
            if clean {
                HStack(spacing: 8) {
                    Text("Keine Fehler.").font(.system(size: 14, weight: .semibold)).foregroundStyle(Theme.ok)
                    recheckButton(fb, index: index)
                }
            } else {
                CorrectionSectionView(answer: text, corrected: corrected, errors: errors)
                    .padding(.top, fb.better?.isEmpty == false ? 8 : 0)
                recheckButton(fb, index: index).padding(.leading, -8)
            }
        }
        .font(.system(size: 14))
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .frame(maxWidth: 660, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Theme.field))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Theme.border, lineWidth: 1))
    }

    @ViewBuilder
    private func recheckButton(_ fb: TalkMessageFeedback, index: Int) -> some View {
        if let id = fb.attempt_id {
            Button(recheckingAttemptID == id ? "Wird geprüft …" : "Neu prüfen") { recheck(attemptID: id, index: index) }
                .buttonStyle(AppGhostButtonStyle(compact: true))
                .disabled(recheckingAttemptID != nil)
        }
    }

    private func failedRow(_ failed: FailedTurn) -> some View {
        VStack(alignment: .trailing, spacing: 6) {
            LearnerBubble(text: failed.text, color: Theme.badSoft)
            ErrorBanner(failed.error).frame(maxWidth: 520)
            HStack(spacing: 8) {
                Button("Nochmal senden") { send(retry: failed.text) }
                    .buttonStyle(AppSecondaryButtonStyle(compact: true))
                Button("Bearbeiten") {
                    draft = [failed.text, draft.trimmingCharacters(in: .whitespacesAndNewlines)].filter { !$0.isEmpty }.joined(separator: " ")
                    failedTurn = nil
                    focusTrigger += 1
                }
                .buttonStyle(AppGhostButtonStyle(compact: true))
            }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
    }

    private func summaryCard(_ s: TalkSummary) -> some View {
        PanelCard {
            Text("Auswertung").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
            if let text = s.summary, !text.isEmpty {
                Text(text).font(.system(size: 15)).foregroundStyle(Theme.text).lineSpacing(3)
            }
            if let focus = s.focus, !focus.isEmpty {
                SectionLabel("Daran arbeiten")
                VStack(alignment: .leading, spacing: 5) {
                    ForEach(focus, id: \.self) { f in
                        HStack(alignment: .top, spacing: 6) {
                            Text("•").foregroundStyle(Theme.muted)
                            Text(f).font(.system(size: 14.5)).foregroundStyle(Theme.text).textSelection(.enabled)
                        }
                    }
                }
            }
            if let phrases = s.phrases, !phrases.isEmpty {
                SectionLabel("Nützliche Wendungen")
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(phrases) { p in
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Text(p.de).font(.system(size: 14.5, weight: .semibold)).foregroundStyle(Theme.text)
                            Text(p.en).font(.system(size: 13.5)).foregroundStyle(Theme.muted)
                            Spacer()
                            AddGlossVocabButton(gloss: p)
                        }
                    }
                }
            }
            nextButton.padding(.top, 4)
        }
    }

    // MARK: - Side column

    private var topicPanel: some View {
        PanelCard {
            Text("Eigenes Thema").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
            TextField("Thema oder Situation (↵)", text: $topic)
                .textFieldStyle(AppTextFieldStyle())
                .disabled(starting)
                .onSubmit { startTopic() }
            Button(starting ? "Wird vorbereitet …" : "Starten") { startTopic() }
                .buttonStyle(AppSecondaryButtonStyle())
                .disabled(starting || busy || topic.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            if let topicError {
                ErrorBanner(topicError)
            }
        }
    }

    @ViewBuilder
    private var earlierPanel: some View {
        // The one on screen is not "earlier" yet.
        let rows = earlier.filter { $0.id != conv?.id || conversationID != nil }
        if !rows.isEmpty {
            PanelCard {
                Text("Frühere").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                VStack(spacing: 0) {
                    ForEach(Array(rows.prefix(showAll ? rows.count : 6).enumerated()), id: \.element.id) { idx, c in
                        if idx > 0 { Divider().overlay(Theme.border) }
                        earlierRow(c)
                    }
                }
                if rows.count > 6 && !showAll {
                    Button("Alle anzeigen (\(rows.count))") { showAll = true }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                        .padding(.leading, -8)
                }
            }
        }
    }

    private func earlierRow(_ c: TalkSummaryRow) -> some View {
        HStack(alignment: .center, spacing: 8) {
            Button {
                app.navigate(to: .schreiben(id: c.id))
            } label: {
                VStack(alignment: .leading, spacing: 2) {
                    Text(c.title)
                        .font(.system(size: 14, weight: c.id == conversationID ? .semibold : .medium))
                        .foregroundStyle(c.id == conversationID ? Theme.text : Theme.accent)
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                    Text("\(TextUtilities.formatShortDate(c.created_at)) · \(c.turns == 0 ? "noch keine Antwort" : "\(c.turns) \(c.turns == 1 ? "Antwort" : "Antworten")")")
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.muted)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .pointingHandCursor()
            DeleteIconButton { deleteTarget = c }
        }
        .padding(.vertical, 8)
    }

    // MARK: - Actions

    private func draftKey(_ id: Int64) -> String { "schreiben-entwurf-\(id)" }

    private func load() async {
        async let rows: TalkListResponse? = try? await app.api.get("/api/talk")
        if let id = conversationID {
            loading = true
            error = nil
            do {
                show(try await app.api.get("/api/talk/\(id)"))
            } catch {
                self.error = error
            }
            loading = false
        } else {
            await loadQuestion()
        }
        if let rows = await rows { earlier = rows.conversations }
    }

    /// Shows the waiting question; waits for it while it is still being written.
    private func loadQuestion(_ path: String = "/api/talk/question") async {
        if conv == nil { loading = true }
        error = nil
        do {
            var res: TalkQuestion = try await app.api.get(path)
            while true {
                questionState = res.state
                show(res.talk)
                loading = false
                guard res.state == "preparing" else { break }
                try await Task.sleep(nanoseconds: 2_000_000_000)
                res = try await app.api.get("/api/talk/question")
            }
        } catch is CancellationError {
        } catch {
            if !Task.isCancelled { self.error = error }
        }
        loading = false
    }

    private func show(_ talk: TalkDetail?) {
        conv = talk
        failedTurn = nil
        draft = talk.map { app.savedString(draftKey($0.id)) } ?? ""
        focusTrigger += 1
        if readAloud, let talk, talk.summary == nil, let last = talk.messages.last {
            app.speaker.speak(last.text)
        }
    }

    private func skip() {
        guard let id = conv?.id else { return }
        app.dictation.cancel()
        app.saveString("", forKey: draftKey(id))
        Task {
            do {
                let res: TalkQuestion = try await app.api.post("/api/talk/\(id)/skip")
                questionState = res.state
                show(res.talk)
                if res.state == "preparing" { await loadQuestion() }
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }

    private func startTopic() {
        let text = topic.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !starting, !busy else { return }
        starting = true
        topicError = nil
        Task {
            do {
                let res: TalkDetail = try await app.api.post("/api/talk", body: ["topic": text])
                topic = ""
                app.navigate(to: .schreiben(id: res.id))
            } catch {
                topicError = error
            }
            starting = false
        }
    }

    private func send(retry: String? = nil) {
        let text = (retry ?? draft).trimmingCharacters(in: .whitespacesAndNewlines)
        guard let id = conv?.id, !text.isEmpty, !busy else { return }
        app.dictation.cancel()
        sending = true
        failedTurn = nil
        if retry == nil { draft = "" }
        pendingText = text
        slowNote = false
        slowTask?.cancel()
        slowTask = Task {
            try? await Task.sleep(nanoseconds: 20_000_000_000)
            if !Task.isCancelled { slowNote = true }
        }
        Task {
            do {
                let res: TalkSayResponse = try await app.api.post("/api/talk/\(id)/say", body: ["text": text])
                if conv?.id == id {
                    conv?.messages.append(TalkMessage(localID: UUID().uuidString, role: "learner", text: text, feedback: res.feedback))
                    conv?.messages.append(TalkMessage(localID: UUID().uuidString, role: "partner", text: res.reply, feedback: nil))
                    if readAloud { app.speaker.speak(res.reply) }
                }
                if let rows: TalkListResponse = try? await app.api.get("/api/talk") { earlier = rows.conversations }
            } catch {
                if conv?.id == id { failedTurn = FailedTurn(text: text, error: error) }
            }
            pendingText = nil
            slowTask?.cancel()
            slowNote = false
            sending = false
            focusTrigger += 1
        }
    }

    private func recheck(attemptID: Int64, index: Int) {
        guard let id = conv?.id else { return }
        recheckingAttemptID = attemptID
        Task {
            do {
                let r: TalkRecheckResponse = try await app.api.post("/api/recheck", body: ["attempt_id": attemptID])
                if var c = conv, c.id == id, index < c.messages.count {
                    c.messages[index].feedback = r.feedback
                    conv = c
                }
            } catch {
                app.showToast(error.localizedDescription)
            }
            recheckingAttemptID = nil
        }
    }

    private func evaluate() {
        guard let id = conv?.id, !busy else { return }
        app.dictation.cancel()
        ending = true
        Task {
            do {
                let res: TalkEndResponse = try await app.api.post("/api/talk/\(id)/end")
                if conv?.id == id { conv?.summary = res.summary }
                app.saveString("", forKey: draftKey(id))
            } catch {
                app.showToast(error.localizedDescription, duration: 4.5)
            }
            ending = false
        }
    }

    private func delete(_ c: TalkSummaryRow) {
        Task {
            do {
                let _: OKResponse = try await app.api.delete("/api/talk/\(c.id)")
                app.saveString("", forKey: draftKey(c.id))
                earlier.removeAll { $0.id == c.id }
                if c.id == conversationID { app.navigate(to: .schreiben()) }
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }
}

// MARK: - Bubbles

private enum BubbleShape {
    static let partner = UnevenRoundedRectangle(
        topLeadingRadius: 16, bottomLeadingRadius: 5, bottomTrailingRadius: 16, topTrailingRadius: 16, style: .continuous
    )
    static let learner = UnevenRoundedRectangle(
        topLeadingRadius: 16, bottomLeadingRadius: 16, bottomTrailingRadius: 5, topTrailingRadius: 16, style: .continuous
    )
}

private struct LearnerBubble: View {
    let text: String
    var color: Color = Theme.accentSoft

    var body: some View {
        HStack {
            Spacer(minLength: 60)
            Text(text)
                .font(.system(size: 15.5))
                .foregroundStyle(Theme.text)
                .lineSpacing(3)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 14)
                .padding(.vertical, 9.5)
                .background(BubbleShape.learner.fill(color))
                .frame(maxWidth: 680, alignment: .trailing)
        }
    }
}

private struct TypingDotsBubble: View {
    @State private var phase = 0

    var body: some View {
        HStack(spacing: 5) {
            ForEach(0..<3, id: \.self) { idx in
                Circle()
                    .fill(Theme.muted)
                    .frame(width: 7, height: 7)
                    .opacity(phase == idx ? 1.0 : 0.32)
                    .offset(y: phase == idx ? -2.5 : 0)
            }
        }
        .padding(.horizontal, 15)
        .padding(.vertical, 13)
        .background(BubbleShape.partner.fill(Theme.field))
        .overlay(BubbleShape.partner.stroke(Theme.border, lineWidth: 1))
        .task {
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 300_000_000)
                withAnimation(.easeInOut(duration: 0.24)) { phase = (phase + 1) % 3 }
            }
        }
    }
}
