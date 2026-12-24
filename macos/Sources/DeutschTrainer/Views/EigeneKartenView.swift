import SwiftUI

struct VocabIndex {
    private let rows: [(card: VocabCard, text: String)]
    let activeCount: Int
    var archivedCount: Int { rows.count - activeCount }
    var isEmpty: Bool { rows.isEmpty }

    init(_ cards: [VocabCard]) {
        activeCount = cards.count { $0.archived != true }
        rows = cards.map { card in
            (card, "\(card.de) \(card.en) \(card.satz) \(card.hinweis)".lowercased())
        }
    }

    func matching(_ search: String) -> (active: [VocabCard], archived: [VocabCard]) {
        let query = search.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        var active: [VocabCard] = []
        var archived: [VocabCard] = []
        for (card, text) in rows where query.isEmpty || text.contains(query) {
            if card.archived == true {
                archived.append(card)
            } else {
                active.append(card)
            }
        }
        return (active, archived)
    }
}

struct EigeneKartenView: View {
    @EnvironmentObject var app: AppModel
    @State private var cards = VocabIndex([])
    @State private var visible: (active: [VocabCard], archived: [VocabCard]) = ([], [])
    @State private var loading = true
    @State private var error: Error?
    @State private var search = ""

    // New card form
    @State private var newEn = ""
    @State private var newDe = ""
    @State private var newSatz = ""
    @State private var newAns = ""
    @State private var newNote = ""
    @State private var adding = false

    // Inline editing
    @State private var editingID: Int64?
    @State private var editEn = ""
    @State private var editDe = ""
    @State private var editSatz = ""
    @State private var editAns = ""
    @State private var editNote = ""
    @State private var savingEdit = false

    // Delete confirmation
    @State private var deleteCandidate: VocabCard?

    var body: some View {
        PageContainer { width in
            let sub = "\(cards.activeCount) aktiv\(cards.archivedCount == 0 ? "" : " · \(cards.archivedCount) sicher gelernt")"
            PageHeader("Eigene Karten", subtitle: loading ? "" : sub) {
                if cards.activeCount > 0 {
                    Button("Üben") {
                        app.navigate(to: .ueben(filter: .formen, formSet: "wortschatz"))
                    }
                    .buttonStyle(AppPrimaryButtonStyle())
                }
            }

            if loading && cards.isEmpty {
                LoadingView("Lade Karten …")
            } else if let error, cards.isEmpty {
                ErrorBanner(error)
            } else {
                if width >= 820 {
                    HStack(alignment: .top, spacing: 16) {
                        cardsListPanel.frame(maxWidth: .infinity)
                        newCardPanel.frame(width: min(410, max(320, width * 0.38)))
                    }
                } else {
                    VStack(alignment: .leading, spacing: 16) {
                        cardsListPanel
                        newCardPanel
                    }
                }
            }
        }
        .onChange(of: search) { _, value in visible = cards.matching(value) }
        .task { await load() }
        .alert("Karte löschen?", isPresented: Binding(get: { deleteCandidate != nil }, set: { if !$0 { deleteCandidate = nil } })) {
            Button("Abbrechen", role: .cancel) { deleteCandidate = nil }
            Button("Löschen", role: .destructive) {
                if let c = deleteCandidate { deleteCard(c) }
                deleteCandidate = nil
            }
        } message: {
            Text("Der Lernstand dazu geht verloren.")
        }
    }

    private var cardsListPanel: some View {
        PanelCard {
            HStack {
                Text("Karten").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
                Spacer()
                if !cards.isEmpty {
                    TextField("Suchen …", text: $search)
                        .textFieldStyle(AppTextFieldStyle(compact: true))
                        .frame(width: 215)
                }
            }

            if visible.active.isEmpty {
                Text(cards.activeCount == 0 ? "Noch keine Karten." : "Keine Treffer.")
                    .font(.system(size: 14))
                    .foregroundStyle(Theme.muted)
            } else {
                LazyVStack(spacing: 0) {
                    ForEach(visible.active) { card in
                        if card.id != visible.active.first?.id { Divider().overlay(Theme.border) }
                        if editingID == card.id {
                            VStack(alignment: .leading, spacing: 10) {
                                VocabFormFields(en: $editEn, de: $editDe, satz: $editSatz, ans: $editAns, note: $editNote, showPlaceholders: false)
                                HStack(spacing: 8) {
                                    Button("Speichern") { saveEdit(card) }
                                        .buttonStyle(AppPrimaryButtonStyle(compact: true))
                                        .disabled(savingEdit)
                                    Button("Abbrechen") { editingID = nil }
                                        .buttonStyle(AppGhostButtonStyle(compact: true))
                                }
                                .padding(.top, 2)
                            }
                            .padding(.vertical, 10)
                        } else {
                            HStack(alignment: .top, spacing: 12) {
                                Text(card.en.isEmpty ? "–" : card.en)
                                    .font(.system(size: 14.5))
                                    .foregroundStyle(card.en.isEmpty ? Theme.muted : Theme.text)
                                    .frame(width: 160, alignment: .leading)
                                VStack(alignment: .leading, spacing: 3) {
                                    titleLine(card)
                                    if card.satz != "___" && !card.satz.isEmpty {
                                        Text(card.satz).font(.system(size: 13.5)).foregroundStyle(Theme.muted)
                                    }
                                    if !card.hinweis.isEmpty {
                                        Text(card.hinweis).font(.system(size: 13.5)).foregroundStyle(Theme.muted)
                                    }
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                HStack(spacing: 2) {
                                    Button("Bearbeiten") { startEdit(card) }
                                        .buttonStyle(AppGhostButtonStyle(compact: true))
                                    Button("Löschen") { deleteCandidate = card }
                                        .buttonStyle(AppGhostButtonStyle(compact: true, tint: Theme.muted))
                                }
                            }
                            .padding(.vertical, 9)
                        }
                    }
                }
            }

            if !visible.archived.isEmpty {
                Divider().overlay(Theme.border).padding(.top, 4)
                SimpleDisclosure("Sicher gelernt (\(visible.archived.count))") {
                    VStack(spacing: 0) {
                        ForEach(visible.archived) { card in
                            if card.id != visible.archived.first?.id { Divider().overlay(Theme.border) }
                            HStack(alignment: .center, spacing: 12) {
                                Text(card.en.isEmpty ? "–" : card.en)
                                    .font(.system(size: 14))
                                    .foregroundStyle(Theme.muted)
                                    .frame(width: 150, alignment: .leading)
                                Text(card.de).font(.system(size: 14.5, weight: .semibold)).foregroundStyle(Theme.text)
                                Spacer()
                                Button("Wieder aufnehmen") { restore(card) }
                                    .buttonStyle(AppGhostButtonStyle(compact: true))
                                Button("Löschen") { deleteCandidate = card }
                                    .buttonStyle(AppGhostButtonStyle(compact: true, tint: Theme.muted))
                            }
                            .padding(.vertical, 8)
                        }
                    }
                }
                .help("Nächste Wiederholung erst in über zwei Monaten – automatisch ausgesetzt")
            }
        }
    }

    /// One flowing text, so a long phrase wraps at words instead of being squeezed by its status.
    private func titleLine(_ card: VocabCard) -> Text {
        func meta(_ s: String, _ color: Color) -> Text {
            Text("  ·\u{00A0}\(s.replacingOccurrences(of: " ", with: "\u{00A0}"))").font(.system(size: 12, weight: .medium)).foregroundColor(color)
        }
        var line = Text(card.de).font(.system(size: 14.5, weight: .semibold)).foregroundColor(Theme.text)
        if let status = card.status, !status.isEmpty { line = line + meta(status, status == "fällig" ? Theme.accent : Theme.muted) }
        if card.auto_at != nil { line = line + meta("automatisch", Theme.muted) }
        return line
    }

    private var newCardPanel: some View {
        PanelCard {
            Text("Neue Karte").font(Theme.Typography.panelTitle).foregroundStyle(Theme.text)
            VStack(alignment: .leading, spacing: 12) {
                field("Hinweis (optional)", text: $newEn, ph: "z. B. (der Regen) oder Bedeutung")
                field("Ausdruck / Regel", text: $newDe, ph: "trotz + Genitiv · oder Wendung")
                field("Satz mit ___", text: $newSatz, ph: "Wir gingen trotz ___ spazieren.")
                field("Antwort", text: $newAns, ph: "des Regens · bei 2 Lücken: auf | angewiesen")
                field("Erklärung (optional)", text: $newNote, ph: "„trotz“ verlangt den Genitiv")
            }
            Button("Hinzufügen") { addCard() }
                .buttonStyle(AppPrimaryButtonStyle())
                .disabled(adding)
                .padding(.top, 6)
        }
    }

    private func field(_ label: String, text: Binding<String>, ph: String) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(label).font(.system(size: 13.5, weight: .medium)).foregroundStyle(Theme.text)
            TextField(ph, text: text).textFieldStyle(AppTextFieldStyle())
        }
    }

    private func showCards(_ list: [VocabCard]) {
        cards = VocabIndex(list)
        visible = cards.matching(search)
    }

    private func load() async {
        if cards.isEmpty, let cached = app.cachedVocab {
            showCards(cached)
        }
        loading = cards.isEmpty
        error = nil
        do {
            let res: VocabListResponse = try await app.api.get("/api/vocab")
            guard !Task.isCancelled else { return }
            showCards(res.vocab)
            app.cachedVocab = res.vocab
            app.setSavedVocab(res.vocab)
        } catch {
            self.error = error
        }
        loading = false
    }

    private func startEdit(_ c: VocabCard) {
        editingID = c.id
        editEn = c.en
        editDe = c.de
        editSatz = c.satz == "___" ? "" : c.satz
        editAns = c.antworten.joined(separator: ", ")
        editNote = c.hinweis
    }

    private func addCard() {
        adding = true
        Task {
            do {
                struct Req: Encodable { let en: String; let de: String; let satz: String; let antworten: [String]; let hinweis: String }
                let ans = newAns.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
                let r: VocabSaveResponse = try await app.api.post("/api/vocab", body: Req(en: newEn, de: newDe, satz: newSatz, antworten: ans, hinweis: newNote))
                app.showToast(r.new ? "Hinzugefügt – kommt gleich dran" : "Aktualisiert")
                newEn = ""; newDe = ""; newSatz = ""; newAns = ""; newNote = ""
                await load()
            } catch {
                app.showToast(error.localizedDescription)
            }
            adding = false
        }
    }

    private func saveEdit(_ c: VocabCard) {
        savingEdit = true
        Task {
            do {
                struct Req: Encodable { let id: Int64; let en: String; let de: String; let satz: String; let antworten: [String]; let hinweis: String }
                let ans = editAns.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
                let _: VocabSaveResponse = try await app.api.post("/api/vocab", body: Req(id: c.id, en: editEn, de: editDe, satz: editSatz, antworten: ans, hinweis: editNote))
                app.showToast("Gespeichert")
                editingID = nil
                await load()
            } catch {
                app.showToast(error.localizedDescription)
            }
            savingEdit = false
        }
    }

    private func restore(_ c: VocabCard) {
        Task {
            do {
                let _: OKResponse = try await app.api.post("/api/vocab/\(c.id)/archive", body: ["archived": false])
                app.showToast("Wieder aufgenommen – kommt gleich dran")
                await load()
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }

    private func deleteCard(_ c: VocabCard) {
        Task {
            do {
                let _: OKResponse = try await app.api.delete("/api/vocab/\(c.id)")
                await load()
            } catch {
                app.showToast(error.localizedDescription)
            }
        }
    }
}
