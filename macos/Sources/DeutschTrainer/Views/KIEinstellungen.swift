import SwiftUI
import AppKit

/// A model entry of the engine: `provider:model#reasoning=effort`.
struct ModelSpec: Equatable {
    var base: String
    var effort: String

    init(base: String = "", effort: String = "") {
        self.base = base
        self.effort = effort
    }

    init(_ spec: String) {
        let parts = spec.split(separator: "#", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
        base = parts.first ?? ""
        let options = parts.count > 1 ? parts[1].split(separator: "&") : []
        effort = options.first { $0.hasPrefix("reasoning=") }.map { String($0.dropFirst("reasoning=".count)) } ?? ""
    }

    var spec: String { base.isEmpty || effort.isEmpty ? base : "\(base)#reasoning=\(effort)" }
    private var prefix: String? { ["chatgpt", "openai", "gemini", "groq", "openrouter"].first { base.hasPrefix("\($0):") } }
    /// Without a known prefix the engine takes `org/model` as OpenRouter and anything else as Gemini.
    var provider: String { prefix ?? (base.contains("/") ? "openrouter" : "gemini") }
    var name: String { prefix.map { String(base.dropFirst($0.count + 1)) } ?? base }
    var usesPlan: Bool { provider == "chatgpt" }
}

/// Editable AI settings; `EinstellungenView` loads and saves them with everything else.
struct KIDraft {
    static let providers: [(id: String, label: String, placeholder: String)] = [
        ("openai", "OpenAI", "sk-…"),
        ("gemini", "Gemini", "AIza…"),
        ("groq", "Groq", "gsk_…"),
        ("openrouter", "OpenRouter", "sk-or-…"),
    ]

    var main = ModelSpec()
    var card = ModelSpec()
    var fallbacks: [String] = []
    /// Daily token limits as typed, keyed like the engine's budgets (provider or single model).
    var limits: [String: String] = [:]
    var keyInputs: [String: String] = [:]
    var keysToClear: Set<String> = []
    var practice = "sometimes"

    init() {}

    init(_ s: AppSettings) {
        main = ModelSpec(s.models.first ?? "")
        card = ModelSpec(s.card_model)
        fallbacks = Array(s.models.dropFirst())
        limits = s.token_budgets.mapValues { Self.format($0) }
        practice = s.ai_in_practice
    }

    /// The chain as the engine tries it.
    var models: [String] {
        ([main.spec] + fallbacks).filter { !$0.isEmpty }
    }

    var budgets: [String: Int] {
        limits.compactMapValues { Int($0.filter(\.isNumber)) }
    }

    var keyPatch: [String: String] {
        var patch: [String: String] = [:]
        for p in Self.providers {
            let val = (keyInputs[p.id] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            if !val.isEmpty { patch[p.id] = val } else if keysToClear.contains(p.id) { patch[p.id] = "" }
        }
        return patch
    }

    /// Changes the first model, keeping its effort. An API model that stood there stays available as a fallback.
    mutating func chooseMain(_ base: String) {
        guard base != main.base else { return }
        fallbacks.removeAll { ModelSpec($0).base == base }
        if !main.usesPlan, !main.base.isEmpty { fallbacks.insert(main.spec, at: 0) }
        main.base = base
    }

    mutating func addFallback(_ text: String) -> Bool {
        let new = ModelSpec(text)
        guard !new.name.isEmpty, new.base != new.name else { return false }
        if !models.contains(where: { ModelSpec($0).base == new.base }) { fallbacks.append(new.spec) }
        return true
    }

    static func format(_ n: Int) -> String {
        n.formatted(.number.locale(Locale(identifier: "de_DE")))
    }
}

struct KISettingsPanel: View {
    @EnvironmentObject var app: AppModel
    @Binding var draft: KIDraft
    let usage: UsageReport?
    let keys: [String: APIKeyStatus]

    private static let practiceOptions: [(String, String)] = [
        ("off", "Nie"),
        ("exhausted", "Nach Fehlern"),
        ("sometimes", "Nach Fehlern, manchmal auch bei sicheren Themen"),
        ("often", "Nach Fehlern, oft auch bei sicheren Themen"),
    ]
    private static let efforts: [(String, String)] = [("low", "Niedrig"), ("medium", "Mittel"), ("high", "Hoch")]

    @State private var chatgpt: ChatGptStatusResponse?
    @State private var planModels: [ChatGptModelInfo] = []
    @State private var modelsError: String?
    @State private var newFallback = ""

    private var signedIn: Bool { chatgpt?.connected == true && chatgpt?.plan == true }

    var body: some View {
        PanelCard(spacing: 16) {
            Text("KI")
                .font(Theme.Typography.panelTitle)
                .foregroundStyle(Theme.text)

            account

            if signedIn || !draft.main.usesPlan {
                modelGrid
            }

            VStack(alignment: .leading, spacing: 6) {
                label("KI-Aufgaben in „Üben“")
                AppDropdown(options: Self.practiceOptions.map { ($0.0, $0.1) }, selection: $draft.practice)
            }

            Divider().overlay(Theme.border)

            SimpleDisclosure("Ersatz ohne ChatGPT", secondary: "(\(readyFallbacks) von \(draft.fallbacks.count) bereit)", tintLabel: false) {
                VStack(alignment: .leading, spacing: 18) {
                    fallbackList
                    keyGrid
                }
            }
        }
        .task(id: app.chatgptRefreshToken) { await refresh() }
    }

    private func label(_ s: String) -> some View {
        Text(s).font(Theme.Typography.fieldLabel).foregroundStyle(Theme.text)
    }

    private func caption(_ s: String) -> some View {
        Text(s).font(Theme.Typography.captionSemibold).foregroundStyle(Theme.muted)
    }

    // MARK: Account

    @ViewBuilder
    private var account: some View {
        if let chatgpt, !chatgpt.connected {
            Button("Mit ChatGPT anmelden") { login() }
                .buttonStyle(AppPrimaryButtonStyle())
        } else {
            HStack(spacing: 8) {
                Text("ChatGPT").font(Theme.Typography.fieldLabel).foregroundStyle(Theme.text)
                if let chatgpt {
                    Text(chatgpt.plan == true ? (chatgpt.email ?? "verbunden") : "Plan nicht freigegeben")
                        .font(Theme.Typography.secondary)
                        .foregroundStyle(chatgpt.plan == true ? Theme.muted : Theme.bad)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                Spacer(minLength: 8)
                if chatgpt?.plan == false {
                    Button("Erneut anmelden") { login() }
                        .buttonStyle(AppSecondaryButtonStyle(compact: true))
                }
                Button("Nutzung") {
                    if let url = URL(string: "https://chatgpt.com/settings/usage") { NSWorkspace.shared.open(url) }
                }
                .buttonStyle(AppGhostButtonStyle(compact: true))
                Button("Abmelden") { logout() }
                    .buttonStyle(AppGhostButtonStyle(compact: true, tint: Theme.muted))
            }
        }
    }

    // MARK: Models

    private var modelGrid: some View {
        VStack(alignment: .leading, spacing: 8) {
            Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 10) {
                GridRow {
                    Text("")
                    caption("Modell")
                    caption("Denkaufwand")
                }
                modelRow(
                    "Korrekturen und Aufgaben",
                    help: "Auch Schreiben und Erklärungen. Der Denkaufwand gilt für Korrekturen; alles andere läuft zugunsten der Wartezeit mit niedrigem.",
                    spec: $draft.main,
                    base: Binding(get: { draft.main.base }, set: { draft.chooseMain($0) })
                )
                modelRow(
                    "Automatische Karten und Drei Sätze",
                    help: "Läuft im Hintergrund.",
                    spec: $draft.card,
                    base: $draft.card.base
                )
            }
            if let modelsError {
                HStack(spacing: 8) {
                    Text(modelsError).font(Theme.Typography.secondary).foregroundStyle(Theme.bad)
                    Button("Nochmal") { Task { await loadModels() } }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                }
            }
        }
    }

    private func modelRow(_ title: String, help: String, spec: Binding<ModelSpec>, base: Binding<String>) -> some View {
        GridRow {
            label(title)
                .fixedSize(horizontal: false, vertical: true)
                .frame(width: 150, alignment: .leading)
                .help(help)
            AppDropdown(options: modelOptions(current: spec.wrappedValue), selection: base)
            AppDropdown(options: effortOptions(current: spec.wrappedValue.effort), selection: spec.effort)
                .frame(width: 118)
        }
    }

    /// The plan's models; the current choice is always listed, whatever it is.
    private func modelOptions(current: ModelSpec) -> [(value: String, label: String)] {
        let plan = planModels.map { (value: "chatgpt:\($0.slug)", label: $0.name) }
        guard !plan.contains(where: { $0.value == current.base }) else { return plan }
        return [(value: current.base, label: current.base.isEmpty ? "Wie oben" : current.name)] + plan
    }

    private func effortOptions(current: String) -> [(value: String, label: String)] {
        let known = Self.efforts.map { (value: $0.0, label: $0.1) }
        guard !known.contains(where: { $0.value == current }) else { return known }
        return [(value: current, label: current.isEmpty ? "Standard" : current)] + known
    }

    // MARK: Fallbacks

    private var fallbackList: some View {
        VStack(alignment: .leading, spacing: 8) {
            VStack(spacing: 0) {
                ForEach(Array(draft.fallbacks.enumerated()), id: \.element) { i, spec in
                    let m = ModelSpec(spec)
                    if i > 0 { Divider().overlay(Theme.border) }
                    HStack(spacing: 8) {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(m.name).font(Theme.Typography.secondary).foregroundStyle(Theme.text)
                                .lineLimit(1).truncationMode(.middle)
                            Text(providerLabel(m)).font(Theme.Typography.caption).foregroundStyle(Theme.muted)
                        }
                        Spacer(minLength: 8)
                        let st = state(of: m)
                        Text(st.text).font(Theme.Typography.secondary).foregroundStyle(st.ready ? Theme.muted : Theme.bad).monospacedDigit()
                        Button { draft.fallbacks.swapAt(i, i - 1) } label: { Image(systemName: "arrow.up") }
                            .buttonStyle(AppGhostButtonStyle(compact: true, tint: Theme.muted))
                            .help("Früher verwenden")
                            .disabled(i == 0)
                            .opacity(i == 0 ? 0.35 : 1)
                        DeleteIconButton(help: "Entfernen") { draft.fallbacks.remove(at: i) }
                    }
                    .padding(.vertical, 6)
                }
            }
            HStack(spacing: 8) {
                TextField("anbieter:modell", text: $newFallback)
                    .textFieldStyle(AppTextFieldStyle())
                    .onSubmit(addFallback)
                Button("Hinzufügen", action: addFallback)
                    .buttonStyle(AppSecondaryButtonStyle(compact: true))
                    .disabled(newFallback.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
    }

    private func addFallback() {
        if draft.addFallback(newFallback) {
            newFallback = ""
        } else {
            app.showToast("Bitte so eingeben: openai:modell, gemini:…, groq:… oder openrouter:…")
        }
    }

    private func providerLabel(_ m: ModelSpec) -> String {
        let provider = m.usesPlan ? "ChatGPT" : (KIDraft.providers.first { $0.id == m.provider }?.label ?? m.provider)
        guard !m.effort.isEmpty else { return provider }
        let effort = Self.efforts.first { $0.0 == m.effort }?.1.lowercased() ?? m.effort
        return "\(provider) · Denkaufwand \(effort)"
    }

    private func hasKey(_ id: String) -> Bool {
        !(draft.keyInputs[id] ?? "").isEmpty || (keys[id]?.set == true && !draft.keysToClear.contains(id))
    }

    private func state(of m: ModelSpec) -> (text: String, ready: Bool) {
        if m.usesPlan { return signedIn ? ("bereit", true) : ("nicht angemeldet", false) }
        guard hasKey(m.provider) else { return ("kein Schlüssel", false) }
        if let b = usage?.budgets.first(where: { m.base == $0.key || m.provider == $0.key }) {
            if !b.active { return ("heute aufgebraucht", false) }
            if b.used > 0 { return ("\(TextUtilities.sharePercent(b.used, b.budget)) % verbraucht", true) }
        }
        return ("bereit", true)
    }

    private var readyFallbacks: Int {
        draft.fallbacks.filter { state(of: ModelSpec($0)).ready }.count
    }

    // MARK: Keys and limits

    /// Providers, plus limits set for a single model.
    private var limitRows: [(id: String, label: String, placeholder: String?)] {
        KIDraft.providers.map { ($0.id, $0.label, Optional($0.placeholder)) }
            + draft.limits.keys.filter { k in !KIDraft.providers.contains { $0.id == k } }.sorted().map { ($0, $0, nil) }
    }

    private var keyGrid: some View {
        Grid(alignment: .leading, horizontalSpacing: 10, verticalSpacing: 8) {
            GridRow {
                Text("")
                caption("API-Schlüssel").help("Lokal in api-keys.json gespeichert, nicht in Sicherungen")
                caption("Tokens pro Tag").help("Neuer Tag: Gemini um Mitternacht Pazifikzeit, sonst UTC")
            }
            ForEach(limitRows, id: \.id) { row in
                GridRow {
                    label(row.label)
                    if let placeholder = row.placeholder {
                        keyField(row.id, placeholder: placeholder)
                    } else {
                        Text("")
                    }
                    TextField("unbegrenzt", text: Binding(
                        get: { draft.limits[row.id] ?? "" },
                        set: { draft.limits[row.id] = $0 }
                    ))
                    .textFieldStyle(AppTextFieldStyle())
                    .frame(width: 112)
                }
            }
        }
    }

    private func keyField(_ id: String, placeholder: String) -> some View {
        let saved = keys[id]?.set == true
        let clearing = draft.keysToClear.contains(id)
        let text = clearing ? "Wird beim Speichern entfernt" : (saved ? "Gespeichert (\(keys[id]?.hint ?? "…"))" : placeholder)
        return HStack(spacing: 4) {
            SecureField(text, text: Binding(
                get: { draft.keyInputs[id] ?? "" },
                set: { val in
                    draft.keyInputs[id] = val
                    if !val.isEmpty { draft.keysToClear.remove(id) }
                }
            ))
            .textFieldStyle(AppTextFieldStyle())
            if saved {
                Button {
                    if clearing {
                        draft.keysToClear.remove(id)
                    } else {
                        draft.keysToClear.insert(id)
                        draft.keyInputs[id] = ""
                    }
                } label: {
                    Image(systemName: clearing ? "arrow.uturn.backward" : "xmark")
                }
                .buttonStyle(AppGhostButtonStyle(compact: true, tint: Theme.muted))
                .help(clearing ? "Behalten" : "Schlüssel entfernen")
            }
        }
    }

    // MARK: Actions

    private func refresh() async {
        if let s: ChatGptStatusResponse = try? await app.api.get("/api/chatgpt") { chatgpt = s }
        if signedIn { await loadModels() }
    }

    private func loadModels() async {
        do {
            let r: ChatGptModelsResponse = try await app.api.get("/api/chatgpt/models")
            planModels = r.models
            modelsError = nil
        } catch {
            if !Task.isCancelled, planModels.isEmpty { modelsError = error.localizedDescription }
        }
    }

    private func login() {
        Task {
            do {
                let r: ChatGptLoginResponse = try await app.api.post("/api/chatgpt/login")
                if let url = URL(string: r.url) { NSWorkspace.shared.open(url) }
            } catch {
                app.showToast(error.localizedDescription, duration: 4.5)
            }
        }
    }

    private func logout() {
        Task {
            do {
                let r: ChatGptLogoutResponse = try await app.api.post("/api/chatgpt/logout")
                app.showToast(r.revoked == true ? "Abgemeldet" : "Abgemeldet (Widerruf bei OpenAI nicht bestätigt)", duration: 4.0)
                planModels = []
                await refresh()
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }
}
