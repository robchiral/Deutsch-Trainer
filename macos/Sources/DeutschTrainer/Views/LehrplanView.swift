import SwiftUI

struct LehrplanView: View {
    @EnvironmentObject var app: AppModel
    let tab: LehrplanTab
    let focusItemID: String?

    var body: some View {
        if tab == .formen {
            FormListsView()
        } else {
            GrammarCurriculumView(focusItemID: focusItemID)
        }
    }
}

private struct GrammarCurriculumView: View {
    @EnvironmentObject var app: AppModel
    let focusItemID: String?

    @State private var items: [CurriculumItem] = []
    @State private var linkedSetsByItem: [String: [FormSetSummary]] = [:]
    @State private var loading = true
    @State private var error: Error?

    @State private var levelFilter = ""
    @State private var statusFilter = ""
    @State private var searchText = ""
    @State private var expandedIDs: Set<String> = []
    @State private var busyIDs: Set<String> = []

    private func filteredGroups() -> (total: Int, groups: [(String, [CurriculumItem])]) {
        let q = searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        var order: [String] = []
        var byCat: [String: [CurriculumItem]] = [:]
        var count = 0
        for i in items {
            if !levelFilter.isEmpty && i.level != levelFilter { continue }
            switch statusFilter {
            case "new": if !(i.state == 0 && !i.suspended) { continue }
            case "started": if i.state == 0 { continue }
            case "errors": if i.errors <= 0 { continue }
            case "suspended": if !i.suspended { continue }
            default: break
            }
            if !q.isEmpty && !"\(i.title) \(i.kurz) \(i.rule)".lowercased().contains(q) { continue }
            count += 1
            if byCat[i.category] == nil { order.append(i.category) }
            byCat[i.category, default: []].append(i)
        }
        return (count, order.compactMap { cat in byCat[cat].map { (cat, $0) } })
    }

    var body: some View {
        PageContainer { _ in
            let filtered = filteredGroups()
            let countSub = loading && items.isEmpty ? "" : (filtered.total == items.count ? "\(items.count) Themen" : "\(filtered.total) von \(items.count) Themen")
            PageHeader("Lehrplan", subtitle: countSub) {
                SegmentedTabs(
                    options: LehrplanTab.allCases.map { ($0, $0.label) },
                    selection: Binding(
                        get: { LehrplanTab.grammatik },
                        set: { t in app.navigate(to: .lehrplan(tab: t)) }
                    )
                )
            } trailing: {
                HStack(spacing: 8) {
                    AppDropdown(
                        options: [("", "Alle Niveaus")] + AppConstants.cefrLevels.map { ($0, $0) },
                        selection: $levelFilter,
                        compact: true,
                        fullWidth: false
                    )

                    AppDropdown(
                        options: [
                            ("", "Alle Themen"),
                            ("new", "Neu"),
                            ("started", "Begonnen"),
                            ("errors", "Mit Fehlern"),
                            ("suspended", "Ausgesetzt"),
                        ],
                        selection: $statusFilter,
                        compact: true,
                        fullWidth: false
                    )

                    TextField("Suchen …", text: $searchText)
                        .textFieldStyle(AppTextFieldStyle(compact: true))
                        .frame(width: 196)
                }
            }

            if loading && items.isEmpty {
                LoadingView("Lade Lehrplan …")
            } else if let error, items.isEmpty {
                ErrorBanner(error)
            } else {
                ScrollViewReader { proxy in
                    PanelCard {
                        if filtered.groups.isEmpty {
                            Text("Keine Treffer.").font(Theme.Typography.body).foregroundStyle(Theme.muted)
                        } else {
                            LazyVStack(alignment: .leading, spacing: 18) {
                                ForEach(filtered.groups, id: \.0) { cat, list in
                                    VStack(alignment: .leading, spacing: 0) {
                                        Text(cat)
                                            .font(Theme.Typography.fieldLabel)
                                            .foregroundStyle(Theme.muted)
                                            .padding(.bottom, 6)

                                        ForEach(list) { item in
                                            Divider()
                                            curriculumRow(item)
                                                .id(item.id)
                                        }
                                    }
                                }
                            }
                        }
                    }
                    .onAppear {
                        if let focus = focusItemID {
                            expandedIDs.insert(focus)
                            DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) {
                                proxy.scrollTo(focus, anchor: .center)
                            }
                        }
                    }
                }
            }
        }
        .onAppear {
            if items.isEmpty, let cached = app.cachedCurriculum {
                items = cached
                if let sets = app.cachedFormSets { rebuildLinkedSets(sets) }
                loading = false
            }
        }
        .task(id: focusItemID ?? "") { await load() }
    }

    private func curriculumRow(_ item: CurriculumItem) -> some View {
        let isFocused = focusItemID == item.id
        let isOpen = Binding(
            get: { expandedIDs.contains(item.id) },
            set: { on in if on { expandedIDs.insert(item.id) } else { expandedIDs.remove(item.id) } }
        )
        let linkedSets = linkedSetsByItem[item.id] ?? []

        return AppDisclosure(isExpanded: isOpen, tintLabel: false) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                LevelBadge(level: item.level)
                HStack(spacing: 5) {
                    Text(item.title)
                        .font(.system(size: 15, weight: .medium))
                        .foregroundStyle(Theme.text)
                    Text("· \(item.kurz)")
                        .font(.system(size: 13.5))
                        .foregroundStyle(Theme.muted)
                        .lineLimit(1)
                }
                Spacer(minLength: 8)
                Text(statusMeta(item))
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.muted)
                    .monospacedDigit()
            }
            .padding(.vertical, 8)
        } content: {
            VStack(alignment: .leading, spacing: 8) {
                Text(item.rule)
                    .font(.system(size: 14.5))
                    .foregroundStyle(Theme.text)
                    .lineSpacing(3)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(item.examples, id: \.self) { ex in
                        HStack(alignment: .top, spacing: 6) {
                            Text("•").foregroundStyle(Theme.muted)
                            Text(ex).italic().font(.system(size: 14)).foregroundStyle(Theme.text).textSelection(.enabled)
                        }
                    }
                }
                .padding(.leading, 4)
                HStack(spacing: 8) {
                    ForEach(linkedSets) { fs in
                        Button("Formen: \(fs.title) (\(fs.total))") {
                            app.navigate(to: .ueben(filter: .formen, formSet: fs.set))
                        }
                        .buttonStyle(AppSecondaryButtonStyle(compact: true))
                    }
                    Button("Als Nächstes einplanen") { prioritize(item) }
                        .buttonStyle(AppSecondaryButtonStyle(compact: true))
                        .disabled(busyIDs.contains(item.id))
                        .help("Kommt als nächstes neues Thema dran")
                    Button(item.suspended ? "Fortsetzen" : "Aussetzen") { toggleSuspend(item) }
                        .buttonStyle(AppGhostButtonStyle(compact: true))
                        .disabled(busyIDs.contains(item.id))
                }
                .padding(.top, 4)
            }
            .padding(.leading, 46)
            .padding(.bottom, 10)
        }
        .padding(.horizontal, isFocused ? 10 : 0)
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(isFocused ? Theme.accentSoft : .clear))
    }

    private func statusMeta(_ i: CurriculumItem) -> String {
        let base: String = {
            if i.suspended { return "ausgesetzt" }
            if i.state == 0 { return i.priority > 0 ? "neu · vorgemerkt" : "neu" }
            if i.state == 2 || i.state == 3 { return "lernen" }
            if let due = i.due { return "fällig \(TextUtilities.formatShortDate(due))" }
            return "aktiv"
        }()
        return [base, i.bank > 0 ? "\(i.bank) Üb." : nil, i.errors > 0 ? "\(i.errors) Fehler" : nil]
            .compactMap { $0 }
            .joined(separator: " · ")
    }

    private func rebuildLinkedSets(_ sets: [FormSetSummary]) {
        var map: [String: [FormSetSummary]] = [:]
        for fs in sets {
            for id in fs.items ?? [] {
                map[id, default: []].append(fs)
            }
        }
        linkedSetsByItem = map
    }

    private func load() async {
        if items.isEmpty, let cached = app.cachedCurriculum {
            items = cached
            if let sets = app.cachedFormSets { rebuildLinkedSets(sets) }
        }
        loading = items.isEmpty
        error = nil
        do {
            async let curTask: CurriculumResponse = app.api.get("/api/curriculum")
            async let formsTask: FormsOverviewResponse = app.api.get("/api/forms/overview")
            let (cur, ov) = try await (curTask, formsTask)
            items = cur.items
            app.cachedCurriculum = cur.items
            app.cachedFormSets = ov.sets
            rebuildLinkedSets(ov.sets)
            if let focus = focusItemID { expandedIDs.insert(focus) }
        } catch {
            self.error = error
        }
        loading = false
    }

    private func prioritize(_ item: CurriculumItem) {
        busyIDs.insert(item.id)
        Task {
            do {
                let _: OKResponse = try await app.api.post("/api/cards/\(item.id)/prioritize")
                if let idx = items.firstIndex(where: { $0.id == item.id }) {
                    items[idx].suspended = false
                    if items[idx].state == 0 { items[idx].priority = 1 }
                    app.cachedCurriculum = items
                }
                app.showToast("Vorgemerkt – kommt als Nächstes dran")
            } catch {
                app.showToast(error.localizedDescription)
            }
            busyIDs.remove(item.id)
        }
    }

    private func toggleSuspend(_ item: CurriculumItem) {
        let nextVal = !item.suspended
        busyIDs.insert(item.id)
        Task {
            do {
                let _: OKResponse = try await app.api.post("/api/cards/\(item.id)/suspend", body: ["suspended": nextVal])
                if let idx = items.firstIndex(where: { $0.id == item.id }) {
                    items[idx].suspended = nextVal
                    app.cachedCurriculum = items
                }
                app.showToast(nextVal ? "Ausgesetzt" : "Fortgesetzt")
            } catch {
                app.showToast(error.localizedDescription)
            }
            busyIDs.remove(item.id)
        }
    }
}

private struct FormListsView: View {
    @EnvironmentObject var app: AppModel
    @State private var sets: [FormSetSummary] = []
    @State private var loading = true
    @State private var error: Error?

    var body: some View {
        PageContainer { _ in
            let regular = sets.filter { $0.hard != true }
            let totalForms = regular.reduce(0) { $0 + $1.total }
            let sub = loading ? "" : "\(regular.count) Listen · \(totalForms) Formen"

            PageHeader("Lehrplan", subtitle: sub) {
                SegmentedTabs(
                    options: LehrplanTab.allCases.map { ($0, $0.label) },
                    selection: Binding(
                        get: { LehrplanTab.formen },
                        set: { t in app.navigate(to: .lehrplan(tab: t)) }
                    )
                )
            } trailing: {
                EmptyView()
            }

            if loading {
                LoadingView("Lade Listen …")
            } else if let error {
                ErrorBanner(error)
            } else {
                PanelCard {
                    VStack(spacing: 0) {
                        HStack {
                            Text("Liste").font(Theme.Typography.captionSemibold).foregroundStyle(Theme.muted).frame(maxWidth: .infinity, alignment: .leading)
                            Text("Gelernt").font(Theme.Typography.captionSemibold).foregroundStyle(Theme.muted).frame(width: 280, alignment: .leading)
                            Text("Fällig").font(Theme.Typography.captionSemibold).foregroundStyle(Theme.muted).frame(width: 64, alignment: .trailing)
                        }
                        .padding(.bottom, 6)

                        ForEach(Array(sets.enumerated()), id: \.element.id) { idx, s in
                            let prevGroup = idx > 0 ? sets[idx - 1].gruppe : nil
                            if let grp = s.gruppe, !grp.isEmpty, grp != prevGroup {
                                HStack {
                                    Text(grp)
                                        .font(Theme.Typography.fieldLabel)
                                        .foregroundStyle(Theme.muted)
                                    Spacer()
                                }
                                .padding(.top, idx == 0 ? 4 : 16)
                                .padding(.bottom, 6)
                            }
                            Divider()
                            HStack(spacing: 12) {
                                HStack(spacing: 8) {
                                    Button(s.title) {
                                        app.navigate(to: .ueben(filter: .formen, formSet: s.set))
                                    }
                                    .buttonStyle(.plain)
                                    .font(.system(size: 14.5, weight: .medium))
                                    .foregroundStyle(Theme.accent)
                                    .pointingHandCursor()

                                    if s.set == "wortschatz" {
                                        Button("bearbeiten") {
                                            app.navigate(to: .wortschatz)
                                        }
                                        .buttonStyle(AppGhostButtonStyle(compact: true, tint: Theme.muted))
                                    }
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)

                                Group {
                                    if s.hard == true {
                                        Text("\(s.total) zuletzt mehrfach falsch")
                                            .font(.system(size: 13))
                                            .foregroundStyle(Theme.muted)
                                    } else {
                                        HStack(spacing: 14) {
                                            StackedMeterBar(
                                                segments: [StackedMeterSegment(value: s.learned, color: Theme.accent, label: "")],
                                                total: max(1, s.total)
                                            )
                                            Text("\(s.learned) / \(s.total)")
                                                .font(.system(size: 13))
                                                .foregroundStyle(Theme.muted)
                                                .monospacedDigit()
                                                .frame(width: 72, alignment: .trailing)
                                        }
                                    }
                                }
                                .frame(width: 290, alignment: .leading)

                                Text(s.due > 0 ? "\(s.due)" : "")
                                    .font(.system(size: 13.5, weight: .medium))
                                    .monospacedDigit()
                                    .foregroundStyle(Theme.muted)
                                    .frame(width: 64, alignment: .trailing)
                            }
                            .padding(.vertical, 8)
                        }
                    }
                }
            }
        }
        .onAppear {
            if sets.isEmpty, let cached = app.cachedFormSets {
                sets = cached
                loading = false
            }
        }
        .task { await load() }
    }

    private func load() async {
        if sets.isEmpty, let cached = app.cachedFormSets {
            sets = cached
        }
        loading = sets.isEmpty
        error = nil
        do {
            let res: FormsOverviewResponse = try await app.api.get("/api/forms/overview")
            sets = res.sets
            app.cachedFormSets = res.sets
        } catch {
            self.error = error
        }
        loading = false
    }
}
