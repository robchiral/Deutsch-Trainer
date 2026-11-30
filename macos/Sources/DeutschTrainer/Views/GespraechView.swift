import SwiftUI

struct GespraechView: View {
    @EnvironmentObject var app: AppModel
    let conversationID: Int64?

    var body: some View {
        if let id = conversationID {
            GespraechChatView(conversationID: id)
        } else {
            GespraechSetupView()
        }
    }
}

private struct GespraechSetupView: View {
    @EnvironmentObject var app: AppModel
    @State private var categories: [TalkCategory] = []
    @State private var conversations: [TalkSummaryRow] = []
    @State private var selectedCategory: String = UserDefaults.standard.string(forKey: "gespraech-kategorie") ?? ""
    @State private var topic = ""
    @State private var cefr: String = UserDefaults.standard.string(forKey: "gespraech-niveau") ?? "B2"
    @State private var loading = true
    @State private var starting = false
    @State private var startError: Error?
    @State private var deleteTarget: TalkSummaryRow?

    var body: some View {
        PageContainer { width in
            let sub = conversations.isEmpty ? "" : "\(conversations.count) \(conversations.count == 1 ? "Gespräch" : "Gespräche")"
            PageHeader("Gespräch", subtitle: sub) {
                CEFRPicker(selection: $cefr)
            }

            if loading {
                LoadingView("Lade Gespräche …")
            } else {
                if width >= 840 {
                    HStack(alignment: .top, spacing: 16) {
                        newTalkPanel.frame(maxWidth: .infinity)
                        listPanel.frame(width: min(350, max(280, width * 0.31)))
                    }
                } else {
                    VStack(alignment: .leading, spacing: 16) {
                        newTalkPanel
                        listPanel
                    }
                }
            }
        }
        .onChange(of: cefr) { _, v in app.saveString(v, forKey: "gespraech-niveau") }
        .onChange(of: selectedCategory) { _, v in app.saveString(v, forKey: "gespraech-kategorie") }
        .task { await load() }
        .alert("Dieses Gespräch löschen?", isPresented: Binding(get: { deleteTarget != nil }, set: { if !$0 { deleteTarget = nil } })) {
            Button("Abbrechen", role: .cancel) { deleteTarget = nil }
            Button("Löschen", role: .destructive) {
                if let c = deleteTarget { deleteConversation(c) }
                deleteTarget = nil
            }
        }
    }

    private var newTalkPanel: some View {
        PanelCard {
            Text("Neues Gespräch").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
            HStack(spacing: 10) {
                AppDropdown(
                    options: [("", "Kategorie: Zufällig")] + categories.map { ($0.id, $0.title) },
                    selection: $selectedCategory,
                    disabled: starting
                )
                .frame(width: 214)

                TextField("… oder Thema / Situation (↵)", text: $topic)
                    .textFieldStyle(AppTextFieldStyle())
                    .disabled(starting)
                    .onSubmit { startConversation() }
            }

            Button {
                startConversation()
            } label: {
                if starting {
                    HStack(spacing: 6) {
                        ProgressView().controlSize(.mini)
                        Text("Wird vorbereitet …")
                    }
                } else {
                    Text("Gespräch starten")
                }
            }
            .buttonStyle(AppPrimaryButtonStyle())
            .disabled(starting)
            .padding(.top, 2)

            if let startError {
                ErrorBanner(startError)
            }
        }
    }

    private var listPanel: some View {
        PanelCard {
            Text("Frühere Gespräche").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
            if conversations.isEmpty {
                Text("Noch keine.").font(.system(size: 14)).foregroundStyle(Theme.muted)
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(conversations.enumerated()), id: \.element.id) { idx, c in
                        if idx > 0 { Divider().overlay(Theme.border) }
                        HStack(alignment: .center, spacing: 8) {
                            Button {
                                app.navigate(to: .gespraech(id: c.id))
                            } label: {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(c.title)
                                        .font(.system(size: 14, weight: .medium))
                                        .foregroundStyle(Theme.accent)
                                        .lineLimit(2)
                                        .multilineTextAlignment(.leading)
                                    Text("\(TextUtilities.formatShortDate(c.created_at)) · \(c.turns) \(c.turns == 1 ? "Nachricht" : "Nachrichten")")
                                        .font(.system(size: 12))
                                        .foregroundStyle(Theme.muted)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .buttonStyle(.plain)
                            .pointingHandCursor()

                            Text(c.done ? "fertig" : "offen")
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(c.done ? Theme.ok : Theme.muted)

                            DeleteIconButton { deleteTarget = c }
                        }
                        .padding(.vertical, 8)
                    }
                }
            }
        }
    }

    private func load() async {
        loading = true
        async let catTask: TalkScenariosResponse? = try? await app.api.get("/api/talk/scenarios")
        async let listTask: TalkListResponse? = try? await app.api.get("/api/talk")
        categories = (await catTask)?.categories ?? []
        conversations = (await listTask)?.conversations ?? []
        loading = false
    }

    private func startConversation() {
        guard !starting else { return }
        starting = true
        startError = nil
        Task {
            do {
                struct Req: Encodable { let category: String; let topic: String; let cefr: String }
                let res: TalkStartResponse = try await app.api.post(
                    "/api/talk",
                    body: Req(category: selectedCategory, topic: topic, cefr: cefr)
                )
                app.navigate(to: .gespraech(id: res.id))
            } catch {
                startError = error
            }
            starting = false
        }
    }

    private func deleteConversation(_ c: TalkSummaryRow) {
        Task {
            do {
                let _: OKResponse = try await app.api.delete("/api/talk/\(c.id)")
                if let res: TalkListResponse = try? await app.api.get("/api/talk") {
                    conversations = res.conversations
                }
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }
}

private struct GespraechChatView: View {
    @EnvironmentObject var app: AppModel
    let conversationID: Int64

    struct FailedTurn {
        let text: String
        let error: Error
    }

    @State private var conv: TalkDetailResponse?
    @State private var loading = true
    @State private var error: Error?

    @State private var draft = ""
    @State private var insertReq: NativeTextEditor.InsertTextRequest?
    @State private var focusTrigger = 0
    @State private var autoReadAloud = false

    @State private var sending = false
    @State private var pendingUserText: String?
    @State private var slowNote = false
    @State private var slowTask: Task<Void, Never>?
    @State private var failedTurn: FailedTurn?

    @State private var ending = false
    @State private var confirmEndUnsent = false
    @State private var recheckingAttemptID: Int64?

    private var draftKey: String { "gespraech-entwurf-\(conversationID)" }

    var body: some View {
        PageContainer { _ in
            let ended = conv?.summary != nil
            PageHeader("Gespräch", subtitle: conv.map { "\($0.title) · \($0.cefr)" } ?? "") {
                if conv != nil && !ended {
                    Toggle("Antworten vorlesen", isOn: $autoReadAloud)
                        .toggleStyle(AppCheckboxToggleStyle(compact: true))
                        .onChange(of: autoReadAloud) { _, on in
                            UserDefaults.standard.set(on, forKey: "gespraech-vorlesen")
                        }

                    Button {
                        requestEnd()
                    } label: {
                        if ending {
                            HStack(spacing: 6) {
                                ProgressView().controlSize(.mini)
                                Text("Wird ausgewertet …")
                            }
                        } else {
                            Text("Beenden und auswerten")
                        }
                    }
                    .buttonStyle(AppSecondaryButtonStyle(compact: true))
                    .disabled(sending || ending)
                }
            }
            .onBack { app.navigate(to: .gespraech()) }

            if loading {
                LoadingView("Lade Gespräch …")
            } else if let error {
                ErrorBanner(error)
            } else if let conv {
                PanelCard {
                    if let ctx = conv.context, !ctx.isEmpty {
                        Text(ctx)
                            .font(.system(size: 14.5))
                            .foregroundStyle(Theme.muted)
                            .lineSpacing(3)
                        Divider().overlay(Theme.border)
                    }

                    VStack(spacing: 12) {
                        ForEach(Array(conv.messages.enumerated()), id: \.offset) { idx, msg in
                            messageRow(msg, index: idx)
                        }

                        if let pending = pendingUserText {
                            HStack {
                                Spacer(minLength: 80)
                                Text(pending)
                                    .font(.system(size: 15.5))
                                    .foregroundStyle(Theme.text)
                                    .padding(.horizontal, 14)
                                    .padding(.vertical, 9.5)
                                    .background(
                                        UnevenRoundedRectangle(
                                            topLeadingRadius: 16,
                                            bottomLeadingRadius: 16,
                                            bottomTrailingRadius: 5,
                                            topTrailingRadius: 16,
                                            style: .continuous
                                        )
                                        .fill(Theme.accentSoft)
                                    )
                            }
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

                        if let failed = failedTurn {
                            VStack(alignment: .trailing, spacing: 6) {
                                Text(failed.text)
                                    .font(.system(size: 15.5))
                                    .foregroundStyle(Theme.text)
                                    .padding(.horizontal, 14)
                                    .padding(.vertical, 9.5)
                                    .background(
                                        UnevenRoundedRectangle(
                                            topLeadingRadius: 16,
                                            bottomLeadingRadius: 16,
                                            bottomTrailingRadius: 5,
                                            topTrailingRadius: 16,
                                            style: .continuous
                                        )
                                        .fill(Theme.badSoft)
                                    )
                                ErrorBanner(failed.error)
                                    .frame(maxWidth: 520)
                                HStack(spacing: 8) {
                                    Button("Nochmal senden") { send(retryText: failed.text) }
                                        .buttonStyle(AppSecondaryButtonStyle(compact: true))
                                    Button("Bearbeiten") {
                                        let combined = [failed.text, draft.trimmingCharacters(in: .whitespacesAndNewlines)]
                                            .filter { !$0.isEmpty }
                                            .joined(separator: " ")
                                        failedTurn = nil
                                        draft = combined
                                        app.saveString(combined, forKey: draftKey)
                                        focusTrigger += 1
                                    }
                                    .buttonStyle(AppGhostButtonStyle(compact: true))
                                }
                            }
                            .frame(maxWidth: .infinity, alignment: .trailing)
                        }
                    }

                    if !ended {
                        Divider().overlay(Theme.border).padding(.top, 6)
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
                            .onChange(of: draft) { _, val in app.saveString(val, forKey: draftKey) }

                            UmlautBar { ch in insertReq = NativeTextEditor.InsertTextRequest(ch) }

                            HStack(spacing: 10) {
                                Button("Senden ↵") { send() }
                                    .buttonStyle(AppPrimaryButtonStyle())
                                    .disabled(sending || ending || draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                                MicButton(targetID: "talk-\(conversationID)", text: $draft, disabled: sending || ending)
                            }
                            .padding(.top, 2)
                        }
                    }
                }

                if let summary = conv.summary {
                    summaryCard(summary)
                }
            }
        }
        .onAppear {
            autoReadAloud = UserDefaults.standard.bool(forKey: "gespraech-vorlesen")
            draft = app.savedString(draftKey)
        }
        .onDisappear { slowTask?.cancel() }
        .task(id: conversationID) { await load() }
        .alert("Ungesendete Nachricht", isPresented: $confirmEndUnsent) {
            Button("Abbrechen", role: .cancel) {}
            Button("Trotzdem beenden", role: .destructive) { endConversation() }
        } message: {
            Text("Du hast noch eine ungesendete Nachricht. Gespräch trotzdem beenden?")
        }
    }

    @ViewBuilder
    private func messageRow(_ msg: TalkMessage, index: Int) -> some View {
        let partnerShape = UnevenRoundedRectangle(
            topLeadingRadius: 16,
            bottomLeadingRadius: 5,
            bottomTrailingRadius: 16,
            topTrailingRadius: 16,
            style: .continuous
        )
        let learnerShape = UnevenRoundedRectangle(
            topLeadingRadius: 16,
            bottomLeadingRadius: 16,
            bottomTrailingRadius: 5,
            topTrailingRadius: 16,
            style: .continuous
        )

        if msg.role == "partner" {
            HStack {
                HStack(alignment: .top, spacing: 6) {
                    Text(msg.text)
                        .font(.system(size: 15.5))
                        .foregroundStyle(Theme.text)
                        .lineSpacing(3)
                        .textSelection(.enabled)
                    SpeakButton(text: msg.text)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 9.5)
                .background(partnerShape.fill(Theme.field))
                .overlay(partnerShape.stroke(Theme.border, lineWidth: 1))
                .frame(maxWidth: 680, alignment: .leading)
                Spacer(minLength: 60)
            }
        } else {
            HStack {
                Spacer(minLength: 60)
                VStack(alignment: .trailing, spacing: 6) {
                    Text(msg.text)
                        .font(.system(size: 15.5))
                        .foregroundStyle(Theme.text)
                        .lineSpacing(3)
                        .textSelection(.enabled)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 9.5)
                        .background(learnerShape.fill(Theme.accentSoft))

                    if let fb = msg.feedback {
                        learnerFeedbackBox(text: msg.text, fb: fb, msgIndex: index)
                    }
                }
                .frame(maxWidth: 680, alignment: .trailing)
            }
        }
    }

    private func learnerFeedbackBox(text: String, fb: TalkMessageFeedback, msgIndex: Int) -> some View {
        let corrected = fb.corrected ?? text
        let errors = fb.errors ?? []
        let clean = TextUtilities.normalizeWhitespace(text) == TextUtilities.normalizeWhitespace(corrected) && errors.isEmpty

        return VStack(alignment: .leading, spacing: 6) {
            if clean {
                HStack(spacing: 8) {
                    Text("Keine Fehler.").font(.system(size: 14, weight: .semibold)).foregroundStyle(Theme.ok)
                    if let aid = fb.attempt_id {
                        Button(recheckingAttemptID == aid ? "Wird geprüft …" : "Neu prüfen") {
                            recheckMessage(attemptID: aid, msgIndex: msgIndex)
                        }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                        .disabled(recheckingAttemptID != nil)
                    }
                }
            } else {
                CorrectionSectionView(answer: text, corrected: corrected, errors: errors)
                if let aid = fb.attempt_id {
                    Button(recheckingAttemptID == aid ? "Wird geprüft …" : "Neu prüfen") {
                        recheckMessage(attemptID: aid, msgIndex: msgIndex)
                    }
                    .buttonStyle(AppGhostButtonStyle(compact: true))
                    .padding(.leading, -8)
                    .disabled(recheckingAttemptID != nil)
                }
            }

            if let better = fb.better, !better.isEmpty {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    SectionLabel("Natürlicher")
                    Text(better).font(.system(size: 14)).foregroundStyle(Theme.text).textSelection(.enabled)
                    SpeakButton(text: better)
                    AddAIVocabButton(
                        wrong: corrected,
                        right: better,
                        sentence: better,
                        tag: "",
                        explanation: "Natürlicher im Gespräch"
                    )
                }
            }
        }
        .font(.system(size: 14))
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .frame(maxWidth: 660, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Theme.field))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Theme.border, lineWidth: 1))
    }

    private func summaryCard(_ s: TalkSummary) -> some View {
        PanelCard {
            Text("Zusammenfassung").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
            if let text = s.summary, !text.isEmpty {
                Text(text).font(.system(size: 15)).foregroundStyle(Theme.text).lineSpacing(3)
            }
            if let focus = s.focus, !focus.isEmpty {
                SectionLabel("Daran arbeiten")
                VStack(alignment: .leading, spacing: 5) {
                    ForEach(focus, id: \.self) { f in
                        HStack(alignment: .top, spacing: 6) {
                            Text("•").foregroundStyle(Theme.muted)
                            Text(f).font(.system(size: 14.5)).foregroundStyle(Theme.text)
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
            Button("Neues Gespräch") {
                app.navigate(to: .gespraech())
            }
            .buttonStyle(AppPrimaryButtonStyle())
            .padding(.top, 4)
        }
    }

    private func load() async {
        loading = true
        error = nil
        do {
            let c: TalkDetailResponse = try await app.api.get("/api/talk/\(conversationID)")
            conv = c
            focusTrigger += 1
            if c.summary == nil, autoReadAloud, let last = c.messages.last {
                app.speaker.speak(last.text)
            }
        } catch {
            self.error = error
        }
        loading = false
    }

    private func send(retryText: String? = nil) {
        let text = (retryText ?? draft).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !sending, !ending else { return }
        app.dictation.cancel()
        sending = true
        failedTurn = nil
        if retryText == nil {
            draft = ""
            app.saveString("", forKey: draftKey)
        }
        pendingUserText = text
        slowNote = false
        slowTask?.cancel()
        slowTask = Task {
            try? await Task.sleep(nanoseconds: 20_000_000_000)
            if !Task.isCancelled { slowNote = true }
        }

        Task {
            do {
                let res: TalkSayResponse = try await app.api.post("/api/talk/\(conversationID)/say", body: ["text": text])
                conv?.messages.append(TalkMessage(localID: UUID().uuidString, role: "learner", text: text, feedback: res.feedback))
                conv?.messages.append(TalkMessage(localID: UUID().uuidString, role: "partner", text: res.reply, feedback: nil))
                pendingUserText = nil
                if autoReadAloud { app.speaker.speak(res.reply) }
            } catch {
                pendingUserText = nil
                failedTurn = FailedTurn(text: text, error: error)
            }
            slowTask?.cancel()
            slowNote = false
            sending = false
            focusTrigger += 1
        }
    }

    private func recheckMessage(attemptID: Int64, msgIndex: Int) {
        recheckingAttemptID = attemptID
        Task {
            do {
                let r: TalkRecheckResponse = try await app.api.post("/api/recheck", body: ["attempt_id": attemptID])
                if var c = conv, msgIndex < c.messages.count {
                    c.messages[msgIndex].feedback = r.feedback
                    conv = c
                }
            } catch {
                app.showToast(error.localizedDescription)
            }
            recheckingAttemptID = nil
        }
    }

    private func requestEnd() {
        if !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || failedTurn != nil {
            confirmEndUnsent = true
        } else {
            endConversation()
        }
    }

    private func endConversation() {
        app.dictation.cancel()
        ending = true
        Task {
            do {
                let res: TalkEndResponse = try await app.api.post("/api/talk/\(conversationID)/end")
                app.saveString("", forKey: draftKey)
                if res.deleted == true {
                    app.navigate(to: .gespraech())
                    return
                }
                conv?.summary = res.summary
            } catch {
                app.showToast(error.localizedDescription, duration: 4.5)
            }
            ending = false
        }
    }
}

private struct TypingDotsBubble: View {
    @State private var phase = 0

    var body: some View {
        let shape = UnevenRoundedRectangle(
            topLeadingRadius: 16,
            bottomLeadingRadius: 5,
            bottomTrailingRadius: 16,
            topTrailingRadius: 16,
            style: .continuous
        )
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
        .background(shape.fill(Theme.field))
        .overlay(shape.stroke(Theme.border, lineWidth: 1))
        .task {
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 300_000_000)
                withAnimation(.easeInOut(duration: 0.24)) {
                    phase = (phase + 1) % 3
                }
            }
        }
    }
}
