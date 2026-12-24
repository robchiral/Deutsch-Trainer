import SwiftUI
import AppKit

struct EinstellungenView: View {
    @EnvironmentObject var app: AppModel

    private static let apiProviders: [(id: String, label: String, placeholder: String)] = [
        ("openai", "OpenAI", "sk-…"),
        ("gemini", "Gemini", "AIza…"),
        ("groq", "Groq", "gsk_…"),
        ("openrouter", "OpenRouter", "sk-or-…"),
    ]

    private static let aiPracticeOptions: [(String, String)] = [
        ("off", "Aus"),
        ("exhausted", "Nach Fehlern"),
        ("sometimes", "Nach Fehlern + gelegentlich (gut sitzende Themen)"),
        ("often", "Nach Fehlern + oft (gut sitzende Themen)"),
    ]

    private static let retentionOptions: [Double] = [0.85, 0.88, 0.90, 0.92, 0.95]
    private static let maxIntervalOptions: [(Int, String)] = [
        (90, "3 Monate"), (180, "6 Monate"), (365, "1 Jahr"), (730, "2 Jahre"), (1825, "5 Jahre")
    ]
    private static let speechRateOptions: [(Double, String)] = [
        (0.8, "Langsamer"), (1.0, "Normal"), (1.2, "Schneller")
    ]

    @State private var loading = true
    @State private var error: Error?
    @State private var saving = false

    // Loaded metadata
    @State private var allLevels: [String] = AppConstants.cefrLevels
    @State private var articleSources: [ArticleSourceMeta] = []
    @State private var usage: UsageReport?
    @State private var apiKeysStatus: [String: APIKeyStatus] = [:]
    @State private var icloudAvailable = true
    @State private var plan: FsrsStatusResponse?
    @State private var avgReviewsPerDay = 0
    @State private var chatgpt: ChatGptStatusResponse = ChatGptStatusResponse(connected: false, registered: false, email: nil, plan: false)
    @State private var chatgptModels: [ChatGptModelInfo]?
    @State private var loadingChatGptModels = false
    @State private var chatgptModelsError: Error?
    @State private var backups: [BackupInfo] = []
    @State private var selectedBackupID: String = ""

    // Editable fields
    @State private var newPerDay = 2
    @State private var newFormsPerDay = 10
    @State private var selectedLevels: Set<String> = []
    @State private var aiInPractice = "sometimes"
    @State private var formsEvery = 6
    @State private var speechRate = 1.0
    @State private var selectedSources: Set<String> = []
    @State private var originalSources: [String] = []

    @State private var retentionTopic = 0.90
    @State private var retentionForm = 0.90
    @State private var maxIntervalTopic = 365
    @State private var maxIntervalForm = 365

    @State private var modelsText = ""
    @State private var cardModel = ""
    @State private var budgetsText = ""
    @State private var keyInputs: [String: String] = [:]
    @State private var keysToClear: Set<String> = []

    @State private var backupsKeep = 14
    @State private var icloudBackup = true

    // Action states
    @State private var optimizingKind: String?
    @State private var backingUpNow = false
    @State private var restoring = false
    @State private var confirmReset = false
    @State private var pendingRestore: (label: String, run: () async throws -> BackupRestoreResponse)?

    var body: some View {
        StickyHeaderPageContainer {
            PageHeader("Einstellungen") {
                Button {
                    saveSettings()
                } label: {
                    if saving {
                        HStack(spacing: 6) {
                            ProgressView().controlSize(.mini)
                            Text("Speichere …")
                        }
                    } else {
                        Text("Speichern ⌘S")
                    }
                }
                .buttonStyle(AppPrimaryButtonStyle())
                .disabled(loading || saving)
                .keyboardShortcut("s", modifiers: .command)
            }
        } content: { width in

            if loading {
                LoadingView("Lade Einstellungen …")
            } else if let error {
                ErrorBanner(error)
            } else {
                if width >= 820 {
                    HStack(alignment: .top, spacing: 16) {
                        VStack(spacing: 16) {
                            lernenPanel
                            wiederholungsplanPanel
                        }
                        .frame(maxWidth: .infinity)

                        VStack(spacing: 16) {
                            kiPanel
                            datenPanel
                        }
                        .frame(maxWidth: .infinity)
                    }
                } else {
                    VStack(spacing: 16) {
                        lernenPanel
                        wiederholungsplanPanel
                        kiPanel
                        datenPanel
                    }
                }
            }
        }
        .task { await load() }
        .onChange(of: app.chatgptRefreshToken) { _, _ in
            Task { await refreshChatGptStatus() }
        }
        .alert("Sicherung wiederherstellen?", isPresented: Binding(get: { pendingRestore != nil }, set: { if !$0 { pendingRestore = nil } })) {
            Button("Abbrechen", role: .cancel) { pendingRestore = nil }
            Button("Wiederherstellen", role: .destructive) {
                if let job = pendingRestore {
                    pendingRestore = nil
                    executeRestore(job.run)
                }
            }
        } message: {
            Text("Aktuelle Datenbank durch „\(pendingRestore?.label ?? "")“ ersetzen?\n\nVorher wird automatisch eine Sicherung des aktuellen Stands angelegt.")
        }
        .alert("Lernfortschritt zurücksetzen?", isPresented: $confirmReset) {
            Button("Abbrechen", role: .cancel) {}
            Button("Zurücksetzen", role: .destructive) { resetProgress() }
        } message: {
            Text("Wirklich den gesamten Lernfortschritt löschen? Vorher wird automatisch eine Sicherung angelegt.")
        }
    }

    // MARK: - Lernen

    private var lernenPanel: some View {
        PanelCard(spacing: 16) {
            Text("Lernen")
                .font(Theme.Typography.panelTitle)
                .foregroundStyle(Theme.text)

            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .top, spacing: 14) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Neue Grammatik pro Tag")
                            .font(Theme.Typography.fieldLabel)
                            .foregroundStyle(Theme.text)
                        AppIntField(value: $newPerDay, min: 0, max: 99)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)

                    VStack(alignment: .leading, spacing: 6) {
                        Text("Neue Formen pro Tag")
                            .font(Theme.Typography.fieldLabel)
                            .foregroundStyle(Theme.text)
                        AppIntField(value: $newFormsPerDay, min: 0, max: 200)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }

                Text("Nächste 7 Tage: ⌀ \(avgReviewsPerDay) Wiederholungen/Tag")
                    .font(Theme.Typography.secondary)
                    .foregroundStyle(Theme.muted)
                    .monospacedDigit()
            }

            VStack(alignment: .leading, spacing: 8) {
                Text("Niveaus")
                    .font(Theme.Typography.fieldLabel)
                    .foregroundStyle(Theme.text)
                HStack(spacing: 18) {
                    ForEach(allLevels, id: \.self) { lvl in
                        Toggle(lvl, isOn: Binding(
                            get: { selectedLevels.contains(lvl) },
                            set: { on in if on { selectedLevels.insert(lvl) } else { selectedLevels.remove(lvl) } }
                        ))
                        .toggleStyle(AppCheckboxToggleStyle())
                    }
                }
            }

            VStack(alignment: .leading, spacing: 6) {
                Text("KI-Aufgaben in „Üben“")
                    .font(Theme.Typography.fieldLabel)
                    .foregroundStyle(Theme.text)
                AppDropdown(
                    options: Self.aiPracticeOptions.map { ($0.0, $0.1) },
                    selection: $aiInPractice
                )
            }

            HStack(alignment: .top, spacing: 14) {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Formenrunde in „Üben“")
                        .font(Theme.Typography.fieldLabel)
                        .foregroundStyle(Theme.text)
                    HStack(spacing: 8) {
                        Text("alle")
                            .font(Theme.Typography.body)
                            .foregroundStyle(Theme.text)
                        AppIntField(value: $formsEvery, min: 0, max: 99)
                            .frame(width: 68)
                            .help("0 = keine Zwischenrunden")
                        Text("Aufgaben")
                            .font(Theme.Typography.body)
                            .foregroundStyle(Theme.text)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)

                VStack(alignment: .leading, spacing: 6) {
                    Text("Vorlesen")
                        .font(Theme.Typography.fieldLabel)
                        .foregroundStyle(Theme.text)
                    AppDropdown(
                        options: Self.speechRateOptions.map { ($0.0, $0.1) },
                        selection: $speechRate
                    )
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            Divider().overlay(Theme.border)

            SimpleDisclosure(
                "Artikelquellen für „Lesen“",
                secondary: "(\(selectedSources.count) von \(articleSources.count))",
                tintLabel: false
            ) {
                LazyVGrid(
                    columns: [
                        GridItem(.flexible(), alignment: .leading),
                        GridItem(.flexible(), alignment: .leading),
                    ],
                    alignment: .leading,
                    spacing: 10
                ) {
                    ForEach(articleSources) { src in
                        Toggle(src.name, isOn: Binding(
                            get: { selectedSources.contains(src.id) },
                            set: { on in if on { selectedSources.insert(src.id) } else { selectedSources.remove(src.id) } }
                        ))
                        .toggleStyle(AppCheckboxToggleStyle(compact: true))
                    }
                }
            }
        }
    }

    // MARK: - Wiederholungsplan

    private var wiederholungsplanPanel: some View {
        let planSummary: String = {
            guard let p = plan else { return "" }
            let t = p.topic.fit.map { "\(Int($0.improvement)) %" } ?? "\(min(p.topic.reviews, p.topic.needed))/\(p.topic.needed)"
            let f = p.form.fit.map { "\(Int($0.improvement)) %" } ?? "\(min(p.form.reviews, p.form.needed))/\(p.form.needed)"
            return "Grammatik \(t) · Formen \(f)"
        }()

        return PanelCard(spacing: 16) {
            Text("Wiederholungsplan")
                .font(Theme.Typography.panelTitle)
                .foregroundStyle(Theme.text)

            Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 10) {
                GridRow {
                    Text("")
                    Text("Grammatik")
                        .font(Theme.Typography.captionSemibold)
                        .foregroundStyle(Theme.muted)
                    Text("Formen")
                        .font(Theme.Typography.captionSemibold)
                        .foregroundStyle(Theme.muted)
                }
                GridRow {
                    Text("Erinnerungsziel")
                        .font(Theme.Typography.fieldLabel)
                        .foregroundStyle(Theme.text)
                        .frame(minWidth: 126, alignment: .leading)
                    AppDropdown(
                        options: Self.retentionOptions.map { ($0, "\(Int(($0 * 100).rounded())) %") },
                        selection: $retentionTopic
                    )
                    AppDropdown(
                        options: Self.retentionOptions.map { ($0, "\(Int(($0 * 100).rounded())) %") },
                        selection: $retentionForm
                    )
                }
                GridRow {
                    Text("Längster Abstand")
                        .font(Theme.Typography.fieldLabel)
                        .foregroundStyle(Theme.text)
                        .frame(minWidth: 126, alignment: .leading)
                    AppDropdown(
                        options: Self.maxIntervalOptions.map { ($0.0, $0.1) },
                        selection: $maxIntervalTopic
                    )
                    AppDropdown(
                        options: Self.maxIntervalOptions.map { ($0.0, $0.1) },
                        selection: $maxIntervalForm
                    )
                }
            }

            if let plan {
                Divider().overlay(Theme.border)
                SimpleDisclosure("An dich anpassen", secondary: "(\(planSummary))", tintLabel: false) {
                    VStack(alignment: .leading, spacing: 14) {
                        fsrsRow(kind: "topic", label: "Grammatik", status: plan.topic)
                        fsrsRow(kind: "form", label: "Formen", status: plan.form)
                    }
                }
            }
        }
    }

    private func fsrsRow(kind: String, label: String, status p: FsrsKindStatus) -> some View {
        let days = p.days ?? 0
        let neededDays = p.needed_days ?? 21
        let ready = p.reviews >= p.needed && days >= neededDays
        let msg: String = {
            if let fit = p.fit {
                return "Angepasst am \(TextUtilities.formatShortDate(fit.fitted_at)) (\(fit.reviews) Wiederholungen, \(Int(fit.improvement)) % genauer)."
            }
            if p.reviews < p.needed && days < neededDays {
                return "Standardwerte · \(p.reviews) von \(p.needed) Wiederholungen · \(days) von \(neededDays) Tagen"
            }
            if p.reviews < p.needed {
                return "Standardwerte · \(p.reviews) von \(p.needed) Wiederholungen"
            }
            if days < neededDays {
                return "Standardwerte · \(days) von \(neededDays) Tagen"
            }
            return "Bereit – wird beim nächsten Start angepasst."
        }()

        return VStack(alignment: .leading, spacing: 6) {
            Text(label)
                .font(Theme.Typography.fieldLabel)
                .foregroundStyle(Theme.text)
            if p.fit == nil {
                let (val, tot) = p.reviews < p.needed ? (min(p.reviews, p.needed), max(1, p.needed)) : (min(days, neededDays), max(1, neededDays))
                StackedMeterBar(
                    segments: [StackedMeterSegment(value: val, color: Theme.accent, label: "")],
                    total: tot
                )
            }
            Text(msg)
                .font(Theme.Typography.secondary)
                .foregroundStyle(Theme.muted)
            HStack(spacing: 8) {
                Button(optimizingKind == kind ? "Wird angepasst …" : "Jetzt anpassen") {
                    optimizeFsrs(kind)
                }
                .buttonStyle(AppSecondaryButtonStyle(compact: true))
                .disabled(!ready || optimizingKind != nil)

                if p.fit != nil {
                    Button("Zurücksetzen") { resetFsrs(kind) }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                }
            }
            .padding(.top, 2)
        }
    }

    // MARK: - KI

    private var kiPanel: some View {
        let savedKeyCount = Self.apiProviders.filter { apiKeysStatus[$0.id]?.set == true }.count
        let firstModel = modelsText.split(separator: "\n").map { $0.trimmingCharacters(in: .whitespaces) }.first(where: { !$0.isEmpty }) ?? "—"
        let usesPlan = modelsText.split(separator: "\n").contains { $0.trimmingCharacters(in: .whitespaces).hasPrefix("chatgpt:") }

        return PanelCard(spacing: 16) {
            Text("KI")
                .font(Theme.Typography.panelTitle)
                .foregroundStyle(Theme.text)

            if chatgpt.connected {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 4) {
                        Text("ChatGPT verbunden").foregroundStyle(Theme.text)
                        if let email = chatgpt.email, !email.isEmpty {
                            Text("·").foregroundStyle(Theme.muted)
                            Text(email).fontWeight(.semibold).foregroundStyle(Theme.text)
                        }
                        if chatgpt.plan != true {
                            Text("· Plan nicht freigegeben").foregroundStyle(Theme.bad)
                        }
                    }
                    .font(Theme.Typography.body)

                    HStack(spacing: 5) {
                        Text("Aktives Modell:").foregroundStyle(Theme.muted)
                        Text(firstModel).font(Theme.Typography.mono).foregroundStyle(Theme.text)
                        if chatgpt.plan == true && !usesPlan {
                            Text("(nicht aus ChatGPT-Plan)").foregroundStyle(Theme.muted)
                        }
                    }
                    .font(Theme.Typography.secondary)

                    HStack(spacing: 8) {
                        if chatgpt.plan == true {
                            Button("Modelle wählen") { loadChatGptModels() }
                                .buttonStyle(AppSecondaryButtonStyle(compact: true))
                                .disabled(loadingChatGptModels)
                        } else {
                            Button("Erneut anmelden") { loginChatGpt() }
                                .buttonStyle(AppSecondaryButtonStyle(compact: true))
                        }
                        Button("Nutzung in ChatGPT") {
                            if let url = URL(string: "https://chatgpt.com/settings/usage") {
                                NSWorkspace.shared.open(url)
                            }
                        }
                        .buttonStyle(AppGhostButtonStyle(compact: true))

                        Button("Abmelden") { logoutChatGpt() }
                            .buttonStyle(AppGhostButtonStyle(compact: true, tint: Theme.muted))
                    }
                    .padding(.top, 4)

                    if loadingChatGptModels {
                        LoadingView("Lade Modelle …")
                    } else if let chatgptModelsError {
                        ErrorBanner(chatgptModelsError)
                    } else if let models = chatgptModels {
                        if models.isEmpty {
                            Text("Keine Modelle verfügbar.").font(Theme.Typography.secondary).foregroundStyle(Theme.muted)
                        } else {
                            VStack(spacing: 0) {
                                ForEach(models) { m in
                                    Divider().overlay(Theme.border)
                                    HStack(spacing: 8) {
                                        Text(m.name).font(Theme.Typography.secondary).foregroundStyle(Theme.text)
                                        Text(m.slug).font(Theme.Typography.mono).foregroundStyle(Theme.muted)
                                        Spacer()
                                        Button("Als erstes Modell") {
                                            promoteChatGptModel(slug: m.slug)
                                        }
                                        .buttonStyle(AppSecondaryButtonStyle(compact: true))
                                    }
                                    .padding(.vertical, 6)
                                }
                            }
                            .padding(.top, 4)
                        }
                    }
                }
            } else {
                VStack(alignment: .leading, spacing: 10) {
                    Text("ChatGPT Plus/Pro statt API-Schlüssel verwenden.")
                        .font(Theme.Typography.secondary)
                        .foregroundStyle(Theme.muted)
                    Button("Mit ChatGPT anmelden") { loginChatGpt() }
                        .buttonStyle(AppPrimaryButtonStyle())
                }
            }

            Divider().overlay(Theme.border)

            SimpleDisclosure(
                "API-Schlüssel",
                secondary: "(\(savedKeyCount > 0 ? "\(savedKeyCount) gespeichert" : "keiner"))",
                tintLabel: false
            ) {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(Self.apiProviders, id: \.id) { prov in
                        let st = apiKeysStatus[prov.id]
                        let clearing = keysToClear.contains(prov.id)
                        let ph = clearing ? "Wird beim Speichern entfernt" : (st?.set == true ? "Gespeichert (\(st?.hint ?? "…"))" : prov.placeholder)
                        HStack(spacing: 10) {
                            Text(prov.label)
                                .font(Theme.Typography.fieldLabel)
                                .foregroundStyle(Theme.text)
                                .frame(width: 84, alignment: .leading)
                            SecureField(ph, text: Binding(
                                get: { keyInputs[prov.id] ?? "" },
                                set: { val in
                                    keyInputs[prov.id] = val
                                    if !val.isEmpty { keysToClear.remove(prov.id) }
                                }
                            ))
                            .textFieldStyle(AppTextFieldStyle())
                            if st?.set == true {
                                Button(clearing ? "Behalten" : "Entfernen") {
                                    if clearing {
                                        keysToClear.remove(prov.id)
                                    } else {
                                        keysToClear.insert(prov.id)
                                        keyInputs[prov.id] = ""
                                    }
                                }
                                .buttonStyle(AppGhostButtonStyle(compact: true))
                                .frame(minWidth: 76, alignment: .trailing)
                            }
                        }
                    }
                    Text("Lokal in api-keys.json gespeichert (nicht in Sicherungen).")
                        .font(Theme.Typography.caption)
                        .foregroundStyle(Theme.muted)
                        .padding(.top, 2)
                }
            }

            Divider().overlay(Theme.border)

            SimpleDisclosure("Modelle und Tagesbudgets", tintLabel: false) {
                VStack(alignment: .leading, spacing: 14) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Modelle (eins pro Zeile, Reihenfolge = Priorität)")
                            .font(Theme.Typography.fieldLabel)
                            .foregroundStyle(Theme.text)
                        StyledTextEditor(
                            text: $modelsText,
                            minHeight: 96,
                            fontSize: 13,
                            monospaced: true,
                            submitOnCmdEnter: false
                        )
                        Text("anbieter:modell, optional #reasoning=medium")
                            .font(Theme.Typography.caption)
                            .foregroundStyle(Theme.muted)
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        Text("Modell für automatische Karten und Drei Sätze")
                            .font(Theme.Typography.fieldLabel)
                            .foregroundStyle(Theme.text)
                        TextField("", text: $cardModel)
                            .textFieldStyle(AppTextFieldStyle())
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        Text("Token-Budgets pro Tag")
                            .font(Theme.Typography.fieldLabel)
                            .foregroundStyle(Theme.text)
                        StyledTextEditor(
                            text: $budgetsText,
                            minHeight: 56,
                            fontSize: 13,
                            monospaced: true,
                            submitOnCmdEnter: false
                        )
                        Text("z. B. openai = 950000")
                            .font(Theme.Typography.caption)
                            .foregroundStyle(Theme.muted)
                    }
                }
            }

            Divider().overlay(Theme.border)

            SimpleDisclosure("Nutzung heute", tintLabel: false) {
                usageView
            }
        }
    }

    @ViewBuilder
    private var usageView: some View {
        if let u = usage {
            let budgetFor: (String) -> UsageBudgetRow? = { m in
                u.budgets.first { m == $0.key || m.hasPrefix("\($0.key):") }
            }
            let modelRows = u.models.map { ($0.model, $0.requests, $0.tokens, budgetFor($0.model)) }
            let extraBudgets = u.budgets.filter { b in !modelRows.contains(where: { $0.3?.key == b.key }) }
                .map { ($0.key, 0, 0, Optional($0)) }
            let allRows = modelRows + extraBudgets

            VStack(alignment: .leading, spacing: 8) {
                if allRows.isEmpty {
                    Text("Heute noch keine Anfragen.")
                        .font(Theme.Typography.secondary)
                        .foregroundStyle(Theme.muted)
                } else {
                    VStack(spacing: 0) {
                        HStack(spacing: 8) {
                            Text("Modell")
                                .frame(maxWidth: .infinity, alignment: .leading)
                            Text("Anfragen")
                                .frame(width: 64, alignment: .trailing)
                            Text("Tokens")
                                .frame(width: 78, alignment: .trailing)
                            Text("Tagesbudget")
                                .frame(width: 112, alignment: .trailing)
                        }
                        .font(Theme.Typography.captionSemibold)
                        .foregroundStyle(Theme.muted)
                        .padding(.bottom, 6)

                        ForEach(Array(allRows.enumerated()), id: \.offset) { _, r in
                            Divider().overlay(Theme.border)
                            HStack(spacing: 8) {
                                Text(r.0)
                                    .font(Theme.Typography.mono)
                                    .foregroundStyle(Theme.text)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                Text("\(r.1)")
                                    .font(Theme.Typography.secondary)
                                    .foregroundStyle(Theme.text)
                                    .monospacedDigit()
                                    .frame(width: 64, alignment: .trailing)
                                Text(r.2.formatted(.number.locale(Locale(identifier: "de_DE"))))
                                    .font(Theme.Typography.secondary)
                                    .foregroundStyle(Theme.text)
                                    .monospacedDigit()
                                    .frame(width: 78, alignment: .trailing)
                                Group {
                                    if let b = r.3 {
                                        if b.active {
                                            Text("\(TextUtilities.sharePercent(b.used, b.budget)) % von \(shortTokens(b.budget))")
                                                .foregroundStyle(Theme.muted)
                                        } else {
                                            Text("aufgebraucht").foregroundStyle(Theme.bad)
                                        }
                                    } else {
                                        Text("")
                                    }
                                }
                                .font(Theme.Typography.secondary)
                                .monospacedDigit()
                                .frame(width: 112, alignment: .trailing)
                            }
                            .padding(.vertical, 6)
                        }
                    }
                }
                Text("Reset: Gemini Mitternacht Pazifikzeit, sonst UTC.")
                    .font(Theme.Typography.caption)
                    .foregroundStyle(Theme.muted)
            }
        }
    }

    private func shortTokens(_ n: Int) -> String {
        if n >= 1_000_000 { return String(format: "%.1f Mio.", Double(n) / 1_000_000.0) }
        if n >= 1_000 { return "\(Int((Double(n) / 1_000.0).rounded()))k" }
        return "\(n)"
    }

    // MARK: - Daten

    private var datenPanel: some View {
        PanelCard(spacing: 16) {
            HStack {
                Text("Daten")
                    .font(Theme.Typography.panelTitle)
                    .foregroundStyle(Theme.text)
                Spacer()
                Button(backingUpNow ? "Sichere …" : "Jetzt sichern") { createBackupNow() }
                    .buttonStyle(AppSecondaryButtonStyle(compact: true))
                    .disabled(backingUpNow)
            }

            HStack(alignment: .bottom, spacing: 16) {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Sicherungen behalten")
                        .font(Theme.Typography.fieldLabel)
                        .foregroundStyle(Theme.text)
                    HStack(spacing: 8) {
                        AppIntField(value: $backupsKeep, min: 1, max: 365)
                            .frame(width: 72)
                        Text("Stück")
                            .font(Theme.Typography.body)
                            .foregroundStyle(Theme.text)
                    }
                }
                Spacer()
                if icloudAvailable {
                    Toggle("Auch in iCloud Drive", isOn: $icloudBackup)
                        .toggleStyle(AppCheckboxToggleStyle())
                        .padding(.bottom, 9)
                }
            }

            Divider().overlay(Theme.border)

            VStack(alignment: .leading, spacing: 10) {
                Text("Sicherung wiederherstellen")
                    .font(Theme.Typography.fieldLabel)
                    .foregroundStyle(Theme.text)
                if backups.isEmpty {
                    Text("Noch keine Sicherungen vorhanden.")
                        .font(Theme.Typography.secondary)
                        .foregroundStyle(Theme.muted)
                } else {
                    AppDropdown(
                        options: backups.map { ($0.id, TextUtilities.formatBackupLabel($0)) },
                        selection: $selectedBackupID,
                        disabled: restoring
                    )
                }
                HStack(spacing: 8) {
                    Button(restoring ? "Stelle wieder her …" : "Wiederherstellen …") {
                        guard let item = backups.first(where: { $0.id == selectedBackupID }) else { return }
                        pendingRestore = (TextUtilities.formatBackupLabel(item), {
                            struct Req: Encodable { let name: String; let source: String }
                            return try await app.api.post("/api/backups/restore", body: Req(name: item.name, source: item.source))
                        })
                    }
                    .buttonStyle(AppSecondaryButtonStyle(compact: true))
                    .disabled(backups.isEmpty || restoring)

                    Button("Aus Datei …") { chooseRestoreFile() }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                        .disabled(restoring)
                }
            }

            Divider().overlay(Theme.border)

            VStack(alignment: .leading, spacing: 6) {
                Text("Lernfortschritt zurücksetzen")
                    .font(Theme.Typography.fieldLabel)
                    .foregroundStyle(Theme.text)
                Text("Löscht Wiederholungsplan, Antworten und Fehler; vorher wird gesichert.")
                    .font(Theme.Typography.secondary)
                    .foregroundStyle(Theme.muted)
                Button("Fortschritt zurücksetzen …") { confirmReset = true }
                    .buttonStyle(AppSecondaryButtonStyle(compact: true, danger: true))
                    .padding(.top, 4)
            }
        }
    }

    // MARK: - Actions

    private func load() async {
        loading = true
        error = nil
        if let cachedStats = app.cachedStats {
            let first7 = cachedStats.forecast.prefix(7).reduce(0, +)
            avgReviewsPerDay = Int((Double(first7) / 7.0).rounded())
        }
        // Fire all requests in parallel; /api/settings reveals the UI immediately so iCloud backup
        // listing or FSRS review-log counting never blocks opening Settings.
        await withTaskGroup(of: Void.self) { group in
            group.addTask { @MainActor in
                do {
                    let setRes: SettingsResponse = try await app.api.get("/api/settings")
                    applySettingsResponse(setRes)
                } catch {
                    self.error = error
                }
                loading = false
            }
            group.addTask { @MainActor in
                if let fsrsRes: FsrsStatusResponse = try? await app.api.get("/api/fsrs") {
                    plan = fsrsRes
                }
            }
            group.addTask { @MainActor in
                if let statsRes: StatsResponse = try? await app.api.get("/api/stats") {
                    let first7 = statsRes.forecast.prefix(7).reduce(0, +)
                    avgReviewsPerDay = Int((Double(first7) / 7.0).rounded())
                    app.applyBadgesFromStats(statsRes)
                }
            }
            group.addTask { @MainActor in
                if let cgRes: ChatGptStatusResponse = try? await app.api.get("/api/chatgpt") {
                    chatgpt = cgRes
                }
            }
            group.addTask { @MainActor in
                if let bkRes: BackupsListResponse = try? await app.api.get("/api/backups") {
                    backups = bkRes.backups
                    if selectedBackupID.isEmpty || !backups.contains(where: { $0.id == selectedBackupID }) {
                        selectedBackupID = backups.first?.id ?? ""
                    }
                }
            }
        }
    }

    private func applySettingsResponse(_ res: SettingsResponse) {
        let s = res.settings
        allLevels = res.levels
        articleSources = res.article_sources
        usage = res.usage
        apiKeysStatus = res.api_keys
        icloudAvailable = res.icloud_available

        newPerDay = s.new_per_day
        newFormsPerDay = s.new_forms_per_day
        selectedLevels = Set(s.levels)
        aiInPractice = s.ai_in_practice
        formsEvery = s.forms_every
        speechRate = closestOption(s.speech_rate, in: Self.speechRateOptions.map(\.0))
        selectedSources = Set(s.article_sources)
        originalSources = s.article_sources
        retentionTopic = closestOption(s.retention_topic, in: Self.retentionOptions)
        retentionForm = closestOption(s.retention_form, in: Self.retentionOptions)
        maxIntervalTopic = s.max_interval_topic
        maxIntervalForm = s.max_interval_form
        modelsText = s.models.joined(separator: "\n")
        cardModel = s.card_model
        budgetsText = s.token_budgets.sorted(by: { $0.key < $1.key }).map { "\($0.key) = \($0.value)" }.joined(separator: "\n")
        backupsKeep = s.backups_keep
        icloudBackup = s.icloud_backup
        keyInputs = [:]
        keysToClear = []
    }

    private func closestOption(_ val: Double, in list: [Double]) -> Double {
        list.min(by: { abs($0 - val) < abs($1 - val) }) ?? val
    }

    private func refreshChatGptStatus() async {
        if let cg: ChatGptStatusResponse = try? await app.api.get("/api/chatgpt") {
            chatgpt = cg
        }
    }

    private func saveSettings() {
        guard !saving else { return }
        NSApp.keyWindow?.makeFirstResponder(nil)
        saving = true

        let models = modelsText.split(separator: "\n").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        var budgets: [String: Int] = [:]
        for line in budgetsText.split(separator: "\n") {
            let parts = line.split(separator: "=", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
            if parts.count == 2, !parts[0].isEmpty {
                let digits = parts[1].replacingOccurrences(of: "[._\\s]", with: "", options: .regularExpression)
                if let n = Int(digits) { budgets[parts[0]] = n }
            }
        }
        var keyPatch: [String: String] = [:]
        for p in Self.apiProviders {
            let val = (keyInputs[p.id] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            if !val.isEmpty { keyPatch[p.id] = val }
            else if keysToClear.contains(p.id) { keyPatch[p.id] = "" }
        }
        let orderedLevels = allLevels.filter { selectedLevels.contains($0) }
        let orderedSources = articleSources.map(\.id).filter { selectedSources.contains($0) }
        let sourcesChanged = orderedSources != originalSources

        let req = SettingsPutRequest(
            new_per_day: newPerDay,
            new_forms_per_day: newFormsPerDay,
            levels: orderedLevels,
            models: models,
            card_model: cardModel.trimmingCharacters(in: .whitespacesAndNewlines),
            token_budgets: budgets,
            retention_topic: retentionTopic,
            retention_form: retentionForm,
            max_interval_topic: maxIntervalTopic,
            max_interval_form: maxIntervalForm,
            forms_every: formsEvery,
            ai_in_practice: aiInPractice,
            speech_rate: speechRate,
            article_sources: orderedSources,
            backups_keep: backupsKeep,
            icloud_backup: icloudBackup,
            api_keys: keyPatch.isEmpty ? nil : keyPatch
        )

        Task {
            do {
                let updated: SettingsResponse = try await app.api.put("/api/settings", body: req)
                applySettingsResponse(updated)
                app.applySettings(updated.settings)
                if sourcesChanged { app.invalidateArticlesCache() }
                app.showToast("Gespeichert")
            } catch {
                app.showToast(error.localizedDescription, duration: 4.5)
            }
            saving = false
        }
    }

    private func loginChatGpt() {
        Task {
            do {
                let r: ChatGptLoginResponse = try await app.api.post("/api/chatgpt/login")
                if let url = URL(string: r.url) {
                    NSWorkspace.shared.open(url)
                }
            } catch {
                app.showToast(error.localizedDescription, duration: 4.5)
            }
        }
    }

    private func logoutChatGpt() {
        Task {
            do {
                let r: ChatGptLogoutResponse = try await app.api.post("/api/chatgpt/logout")
                app.showToast(r.revoked == true ? "Abgemeldet" : "Abgemeldet (Widerruf bei OpenAI nicht bestätigt)", duration: 4.0)
                chatgptModels = nil
                await refreshChatGptStatus()
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }

    private func loadChatGptModels() {
        loadingChatGptModels = true
        chatgptModelsError = nil
        Task {
            do {
                let r: ChatGptModelsResponse = try await app.api.get("/api/chatgpt/models")
                chatgptModels = r.models
            } catch {
                chatgptModelsError = error
            }
            loadingChatGptModels = false
        }
    }

    private func promoteChatGptModel(slug: String) {
        let spec = "chatgpt:\(slug)"
        let lines = modelsText.split(separator: "\n")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty && $0 != spec }
        modelsText = ([spec] + lines).joined(separator: "\n")
        saveSettings()
    }

    private func optimizeFsrs(_ kind: String) {
        optimizingKind = kind
        Task {
            do {
                let r: FsrsOptimizeResponse = try await app.api.post("/api/fsrs/optimize", body: ["kind": kind])
                app.showToast(r.message, duration: 6.0)
                plan = try? await app.api.get("/api/fsrs")
            } catch {
                app.showToast(error.localizedDescription)
            }
            optimizingKind = nil
        }
    }

    private func resetFsrs(_ kind: String) {
        Task {
            do {
                let _: OKResponse = try await app.api.post("/api/fsrs/reset", body: ["kind": kind])
                app.showToast("Standardwerte werden wieder verwendet")
                plan = try? await app.api.get("/api/fsrs")
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }

    private func createBackupNow() {
        backingUpNow = true
        Task {
            do {
                let r: BackupCreateResponse = try await app.api.post("/api/backups")
                backups = r.backups
                if selectedBackupID.isEmpty || !backups.contains(where: { $0.id == selectedBackupID }) {
                    selectedBackupID = backups.first?.id ?? ""
                }
                app.showToast(r.name.map { "Gesichert: \($0)" } ?? "Sicherung erstellt")
            } catch {
                app.showToast(error.localizedDescription)
            }
            backingUpNow = false
        }
    }

    private func chooseRestoreFile() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        let bdir = BackendManager.backupsDirectoryURL
        if FileManager.default.fileExists(atPath: bdir.path) {
            panel.directoryURL = bdir
        }
        guard panel.runModal() == .OK, let url = panel.url else { return }
        pendingRestore = (url.lastPathComponent, {
            let data = try Data(contentsOf: url)
            return try await app.api.postRaw("/api/backups/restore-file", data: data)
        })
    }

    private func executeRestore(_ run: @escaping () async throws -> BackupRestoreResponse) {
        restoring = true
        Task {
            do {
                let r = try await run()
                app.clearViewCaches()
                app.saveWriteDraft(nil)
                app.saveSentenceDraft(nil)
                await app.refreshSavedVocab()
                await app.loadSettingsMirror()
                app.scheduleRefreshBadges()
                let msg = r.backup.map { "Sicherung wiederhergestellt · vorher gesichert: \($0)" } ?? "Sicherung wiederhergestellt"
                app.showToast(msg, duration: 6.0)
                await load()
            } catch {
                app.showToast(error.localizedDescription, duration: 6.0)
            }
            restoring = false
        }
    }

    private func resetProgress() {
        Task {
            do {
                let r: ResetProgressResponse = try await app.api.post("/api/reset")
                app.clearViewCaches()
                app.saveWriteDraft(nil)
                app.saveSentenceDraft(nil)
                let msg = r.backup.map { "Zurückgesetzt · Sicherung: \($0)" } ?? "Fortschritt zurückgesetzt"
                app.showToast(msg, duration: 6.0)
                app.navigate(to: .start)
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }
}
