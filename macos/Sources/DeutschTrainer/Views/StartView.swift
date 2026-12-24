import SwiftUI

struct StartView: View {
    @EnvironmentObject var app: AppModel
    @State private var stats: StatsResponse?
    @State private var level: LevelResponse?
    @State private var error: Error?
    @State private var loading = true
    @State private var levelBusy = false
    @State private var levelExpanded = false

    var body: some View {
        PageContainer { width in
            PageHeader("Start", subtitle: TextUtilities.formatHomeToday())

            if loading && stats == nil {
                LoadingView("Lade Übersicht …")
            } else if let error, stats == nil {
                ErrorBanner(error)
                Button("Nochmal versuchen") { Task { await load() } }
                    .buttonStyle(AppPrimaryButtonStyle())
            } else if let stats {
                let twoCol = width >= 820
                let colWidth = (width - 16) / 2

                equalGridRow(twoCol: twoCol, colWidth: colWidth) {
                    todayCard(stats)
                } right: {
                    AnwendenCard(stats: stats, stretchHeight: twoCol)
                }

                if let level {
                    levelCard(level)
                }

                let hasActivity = stats.activity.contains { $0.total > 0 }
                let hasForecast = stats.forecast.contains { $0 > 0 }
                if hasActivity && hasForecast {
                    equalGridRow(twoCol: twoCol, colWidth: colWidth) {
                        ActivityChartCard(stats: stats)
                    } right: {
                        ForecastChartCard(stats: stats)
                    }
                } else if hasActivity {
                    ActivityChartCard(stats: stats)
                } else if hasForecast {
                    ForecastChartCard(stats: stats)
                }

                equalGridRow(twoCol: twoCol, colWidth: colWidth) {
                    grammarProgressCard(stats)
                } right: {
                    formsProgressCard(stats)
                }
            }
        }
        .task { await load() }
    }

    @ViewBuilder
    private func equalGridRow<Left: View, Right: View>(
        twoCol: Bool,
        colWidth: CGFloat,
        @ViewBuilder left: () -> Left,
        @ViewBuilder right: () -> Right
    ) -> some View {
        if twoCol {
            Grid(alignment: .topLeading, horizontalSpacing: 16, verticalSpacing: 16) {
                GridRow {
                    left().frame(width: colWidth)
                    right().frame(width: colWidth)
                }
            }
        } else {
            VStack(alignment: .leading, spacing: 16) {
                left()
                right()
            }
        }
    }

    private func load() async {
        if stats == nil, let cached = app.cachedStats {
            stats = cached
            level = app.cachedLevel
        }
        loading = stats == nil
        error = nil
        do {
            async let statsTask: StatsResponse = app.api.get("/api/stats")
            async let levelTask: LevelResponse? = try? await app.api.get("/api/level")
            let s = try await statsTask
            guard !Task.isCancelled else { return }
            stats = s
            loading = false
            app.applyBadgesFromStats(s)
            if let lv = await levelTask, !Task.isCancelled {
                level = lv
                app.cachedLevel = lv
            }
        } catch {
            guard !Task.isCancelled else { return }
            self.error = error
            loading = false
        }
    }

    // MARK: - Today Card

    private func todayCard(_ s: StatsResponse) -> some View {
        let newLeft = s.counts.new_left + s.forms_counts.new_left
        let learning = s.counts.learning + s.forms_counts.learning
        let reviews = s.counts.reviews + s.forms_counts.reviews
        let flagged = s.forms_counts.flagged ?? 0
        let todo = newLeft + learning + reviews + flagged
        let aheadCount = (s.counts.ahead ?? 0) + (s.forms_counts.ahead ?? 0)
        let laterCount = (s.counts.later ?? 0) + (s.forms_counts.later ?? 0)
        let laterFirst = [s.counts.later_first, s.forms_counts.later_first].compactMap { $0 }.min()

        return PanelCard(stretchHeight: true) {
            VStack(alignment: .leading, spacing: 14) {
                Text(todo > 0 ? "Heute üben" : (laterCount > 0 ? "Gerade alles erledigt" : "Für heute geschafft"))
                    .font(Theme.Typography.panelTitle)
                    .foregroundStyle(Theme.text)

                HStack(spacing: 32) {
                    bigStat("Wiederholen", reviews, Theme.ok)
                    bigStat("Lernen", learning, Theme.bad)
                    bigStat("Neu", newLeft, Theme.accent)
                    if flagged > 0 {
                        bigStat("Eigene", flagged, Theme.warn)
                    }
                }
                .padding(.top, 2)

                if todo == 0, laterCount > 0, let first = laterFirst {
                    Text(laterLineText(count: laterCount, first: first))
                        .font(.system(size: 14))
                        .foregroundStyle(Theme.text)
                }

                let t = s.today
                let summary: String = {
                    var parts: [String] = []
                    if t.total > 0 {
                        let mins = t.minutes > 0 ? " in \(t.minutes) min" : ""
                        parts.append("Heute \(t.total) Aufgaben\(mins), \(TextUtilities.sharePercent(t.correct, t.total)) % richtig")
                    } else {
                        parts.append("Heute noch nichts geübt")
                    }
                    if t.streak > 1 { parts.append("\(t.streak) Tage in Folge") }
                    parts.append("morgen fällig: \(s.forecast.first ?? 0)")
                    return parts.joined(separator: " · ")
                }()
                Text(summary)
                    .font(.system(size: 13.5))
                    .foregroundStyle(Theme.muted)

                Spacer(minLength: 2)

                HStack(spacing: 8) {
                    let buttonLabel = todo > 0 ? "Üben starten" : (aheadCount > 0 ? "Vorausüben" : "Üben öffnen")
                    let goAhead = todo == 0 && aheadCount > 0
                    Button(buttonLabel) {
                        app.navigate(to: .ueben(filter: .alles, ahead: goAhead))
                    }
                    .buttonStyle(AppPrimaryButtonStyle())

                    if s.error_practice_open > 0 {
                        Button("Fehler üben (\(s.error_practice_open))") {
                            app.navigate(to: .fehler(tab: .ueben))
                        }
                        .buttonStyle(AppGhostButtonStyle())
                    }
                }
            }
            .frame(maxHeight: .infinity, alignment: .topLeading)
        }
    }

    private func bigStat(_ label: String, _ value: Int, _ color: Color) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text("\(value)")
                .font(.system(size: 32, weight: .bold))
                .tracking(-0.6)
                .monospacedDigit()
                .foregroundStyle(value > 0 ? color : Theme.muted)
            Text(label)
                .font(.system(size: 13.5))
                .foregroundStyle(Theme.muted)
        }
    }

    private func laterLineText(count: Int, first: Int64) -> AttributedString {
        var bold = AttributedString(count == 1 ? "Heute kommt noch 1 Karte zurück" : "Heute kommen noch \(count) Karten zurück")
        bold.inlinePresentationIntent = .stronglyEmphasized
        let rest = AttributedString(" – die erste um \(TextUtilities.formatTime(first)) Uhr.")
        return bold + rest
    }

    // MARK: - Level Card

    private func levelCard(_ lv: LevelResponse) -> some View {
        let latest = lv.history.first
        let previous = lv.history.count > 1 ? lv.history[1] : nil

        func rank(_ l: String) -> Int? { lv.scale.firstIndex(of: l) }
        func domainTitle(_ id: String) -> String {
            (lv.domains.first(where: { $0.id == id })?.title ?? id).replacingOccurrences(of: "Schreiben: ", with: "")
        }
        func prevScore(_ id: String) -> String? {
            previous?.result.domains?.first(where: { $0.id == id })?.level
        }

        return PanelCard {
            HStack(alignment: .center) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text("Dein Niveau")
                        .font(Theme.Typography.panelTitle)
                        .foregroundStyle(Theme.text)
                    if let latest {
                        Text("· \(TextUtilities.formatShortDate(latest.created_at))")
                            .font(.system(size: 13.5))
                            .foregroundStyle(Theme.muted)
                    }
                }
                Spacer()
                if lv.enough {
                    if lv.due {
                        levelEstimateButton(hasLatest: latest != nil)
                            .buttonStyle(AppPrimaryButtonStyle(compact: true))
                    } else {
                        levelEstimateButton(hasLatest: latest != nil)
                            .buttonStyle(AppSecondaryButtonStyle(compact: true))
                    }
                }
            }

            if let latest, let domains = latest.result.domains, !domains.isEmpty {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 185), spacing: 8)], spacing: 8) {
                    ForEach(domains) { d in
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Text(domainTitle(d.id))
                                .font(.system(size: 13.5))
                                .foregroundStyle(Theme.muted)
                                .lineLimit(1)
                            Spacer()
                            HStack(spacing: 3) {
                                Text(d.level)
                                    .font(.system(size: 15.5, weight: .bold))
                                    .foregroundStyle(Theme.text)
                                    .monospacedDigit()
                                if let p = prevScore(d.id), let curR = rank(d.level), let prevR = rank(p), curR != prevR {
                                    Text(curR > prevR ? "↑" : "↓")
                                        .font(.system(size: 13, weight: .bold))
                                        .foregroundStyle(curR > prevR ? Theme.ok : Theme.bad)
                                        .help("vorher \(p)")
                                }
                            }
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8.5)
                        .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(Theme.field))
                        .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).stroke(Theme.border, lineWidth: 1))
                    }
                }

                AppDisclosure(isExpanded: $levelExpanded) {
                    Text("Begründung & nächste Schritte")
                        .font(.system(size: 13.5, weight: .medium))
                } content: {
                    VStack(alignment: .leading, spacing: 12) {
                        if let summary = latest.result.summary, !summary.isEmpty {
                            Text(summary)
                                .font(.system(size: 14.5))
                                .foregroundStyle(Theme.text)
                                .lineSpacing(3)
                        }
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 225), spacing: 12)], alignment: .leading, spacing: 12) {
                            ForEach(domains) { d in
                                VStack(alignment: .leading, spacing: 8) {
                                    HStack(alignment: .top) {
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(domainTitle(d.id))
                                                .font(.system(size: 14.5, weight: .semibold))
                                                .foregroundStyle(Theme.text)
                                            if let conf = d.confidence, !conf.isEmpty {
                                                Text("Sicherheit: \(conf)")
                                                    .font(.system(size: 12))
                                                    .foregroundStyle(Theme.muted)
                                            }
                                        }
                                        Spacer()
                                        Text(d.level)
                                            .font(.system(size: 20, weight: .bold))
                                            .foregroundStyle(Theme.text)
                                            .monospacedDigit()
                                    }
                                    if let ev = d.evidence, !ev.isEmpty {
                                        Text(ev)
                                            .font(.system(size: 13.5))
                                            .foregroundStyle(Theme.muted)
                                            .lineSpacing(2)
                                    }
                                    if let next = d.next_step, !next.isEmpty {
                                        Rectangle()
                                            .fill(.clear)
                                            .frame(height: 1)
                                            .overlay(
                                                Rectangle()
                                                    .stroke(style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
                                                    .foregroundStyle(Theme.borderStrong)
                                            )
                                            .padding(.vertical, 2)
                                        (Text("Nächster Schritt: ").bold().foregroundStyle(Theme.text) + Text(next).foregroundStyle(Theme.text))
                                            .font(.system(size: 13.5))
                                            .lineSpacing(2)
                                    }
                                }
                                .padding(14)
                                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Theme.field))
                                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Theme.border, lineWidth: 1))
                            }
                        }

                        if lv.history.count > 1 {
                            SimpleDisclosure("Verlauf (\(lv.history.count) Einschätzungen)") {
                                VStack(spacing: 0) {
                                    HStack {
                                        Text("Datum").font(.system(size: 12, weight: .semibold)).foregroundStyle(Theme.muted).frame(width: 70, alignment: .leading)
                                        ForEach(lv.domains) { dm in
                                            Text(domainTitle(dm.id))
                                                .font(.system(size: 12, weight: .semibold))
                                                .foregroundStyle(Theme.muted)
                                                .frame(maxWidth: .infinity, alignment: .trailing)
                                                .lineLimit(1)
                                        }
                                    }
                                    .padding(.vertical, 6)
                                    Divider().overlay(Theme.border)
                                    ForEach(Array(lv.history.enumerated()), id: \.element.id) { idx, h in
                                        if idx > 0 { Divider().overlay(Theme.border) }
                                        HStack {
                                            Text(TextUtilities.formatShortDate(h.created_at))
                                                .font(.system(size: 13.5))
                                                .foregroundStyle(Theme.text)
                                                .frame(width: 70, alignment: .leading)
                                            ForEach(lv.domains) { dm in
                                                let score = h.result.domains?.first(where: { $0.id == dm.id })?.level ?? "–"
                                                Text(score)
                                                    .font(.system(size: 13.5))
                                                    .foregroundStyle(Theme.text)
                                                    .monospacedDigit()
                                                    .frame(maxWidth: .infinity, alignment: .trailing)
                                            }
                                        }
                                        .padding(.vertical, 6)
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                Text(lv.enough ? "Noch keine Einschätzung." : "Ab \(lv.min_texts) eigenen Texten in 30 Tagen – bisher \(lv.own_texts).")
                    .font(.system(size: 14))
                    .foregroundStyle(Theme.muted)
            }
        }
    }

    private func levelEstimateButton(hasLatest: Bool) -> some View {
        Button {
            runEstimate()
        } label: {
            if levelBusy {
                HStack(spacing: 5) {
                    ProgressView().controlSize(.mini)
                    Text("Wird eingeschätzt …")
                }
            } else {
                Text(hasLatest ? "Neu einschätzen" : "Einschätzen")
            }
        }
        .disabled(levelBusy)
    }

    private func runEstimate() {
        levelBusy = true
        Task {
            do {
                let _: OKResponse = try await app.api.post("/api/level")
                level = try await app.api.get("/api/level")
                levelExpanded = true
            } catch {
                app.showToast(error.localizedDescription, duration: 5.0)
            }
            levelBusy = false
        }
    }

    // MARK: - Progress Cards

    private func grammarProgressCard(_ s: StatsResponse) -> some View {
        let mature = s.levels.reduce(0) { $0 + $1.mature }
        let started = s.structures.started
        return PanelCard(stretchHeight: true) {
            VStack(alignment: .leading, spacing: 14) {
                Text("Grammatik")
                    .font(Theme.Typography.panelTitle)
                    .foregroundStyle(Theme.text)
                progressRow(
                    "Aufgaben",
                    segments: [
                        StackedMeterSegment(value: s.bank.last_right, color: Theme.ok, label: "zuletzt richtig"),
                        StackedMeterSegment(value: s.bank.last_wrong, color: Theme.bad, label: "zuletzt falsch"),
                    ],
                    total: s.bank.exercises
                )
                progressRow(
                    "Themen",
                    segments: [
                        StackedMeterSegment(value: mature, color: Theme.accent, label: "gefestigt"),
                        StackedMeterSegment(value: max(0, started - mature), color: Theme.accent.opacity(0.48), label: "noch jung"),
                    ],
                    total: s.structures.total
                )
                SimpleDisclosure("Nach Niveau") {
                    VStack(spacing: 0) {
                        HStack {
                            Text("Niveau").font(.system(size: 12, weight: .semibold)).foregroundStyle(Theme.muted)
                            Spacer()
                            Text("Aufgaben").font(.system(size: 12, weight: .semibold)).foregroundStyle(Theme.muted).frame(width: 92, alignment: .trailing)
                            Text("Themen").font(.system(size: 12, weight: .semibold)).foregroundStyle(Theme.muted).frame(width: 92, alignment: .trailing)
                        }
                        .padding(.bottom, 6)
                        Divider().overlay(Theme.border)
                        ForEach(Array(s.coverage.enumerated()), id: \.element.id) { idx, c in
                            if idx > 0 { Divider().overlay(Theme.border) }
                            HStack {
                                Text(c.level).font(.system(size: 14)).foregroundStyle(Theme.text)
                                Spacer()
                                Text("\(c.seen) / \(c.exercises)").font(.system(size: 14)).foregroundStyle(Theme.text).monospacedDigit().frame(width: 92, alignment: .trailing)
                                Text("\(c.started) / \(c.structures)").font(.system(size: 14)).foregroundStyle(Theme.text).monospacedDigit().frame(width: 92, alignment: .trailing)
                            }
                            .padding(.vertical, 6)
                        }
                    }
                }
            }
        }
    }

    private func formsProgressCard(_ s: StatsResponse) -> some View {
        let fp = s.forms_progress
        return PanelCard(stretchHeight: true) {
            VStack(alignment: .leading, spacing: 14) {
                Text("Formen")
                    .font(Theme.Typography.panelTitle)
                    .foregroundStyle(Theme.text)
                progressRow(
                    "Gelernt",
                    segments: [
                        StackedMeterSegment(value: fp.mature, color: Theme.accent, label: "gefestigt"),
                        StackedMeterSegment(value: max(0, fp.learned - fp.mature), color: Theme.accent.opacity(0.48), label: "noch jung"),
                    ],
                    total: fp.total
                )
                SimpleDisclosure("Nach Bereich") {
                    VStack(spacing: 0) {
                        HStack {
                            Text("Bereich").font(.system(size: 12, weight: .semibold)).foregroundStyle(Theme.muted)
                            Spacer()
                            Text("Gelernt").font(.system(size: 12, weight: .semibold)).foregroundStyle(Theme.muted)
                        }
                        .padding(.bottom, 6)
                        Divider().overlay(Theme.border)
                        ForEach(Array(fp.areas.enumerated()), id: \.element.id) { idx, a in
                            if idx > 0 { Divider().overlay(Theme.border) }
                            HStack {
                                Text(a.name).font(.system(size: 14)).foregroundStyle(Theme.text)
                                Spacer()
                                Text("\(a.learned) / \(a.total)").font(.system(size: 14)).foregroundStyle(Theme.text).monospacedDigit()
                            }
                            .padding(.vertical, 6)
                        }
                    }
                }
            }
        }
    }

    private func progressRow(_ label: String, segments: [StackedMeterSegment], total: Int) -> some View {
        let done = segments.reduce(0) { $0 + $1.value }
        return VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(label).font(.system(size: 14.5)).foregroundStyle(Theme.text)
                Spacer()
                Text("\(done) von \(total)")
                    .font(.system(size: 14.5, weight: .semibold))
                    .foregroundStyle(Theme.text)
                    .monospacedDigit()
            }
            StackedMeterBar(segments: segments, total: total)
            HStack(spacing: 12) {
                ForEach(Array(segments.enumerated()), id: \.offset) { _, seg in
                    HStack(spacing: 5) {
                        RoundedRectangle(cornerRadius: 2).fill(seg.color).frame(width: 9, height: 9)
                        Text("\(seg.value) \(seg.label)")
                            .font(.system(size: 12))
                            .foregroundStyle(Theme.muted)
                    }
                }
            }
        }
    }
}

// MARK: - Deterministic Native Stacked Column Chart

/// Isolated chart cards so hovering bars never re-renders the rest of StartView.
private struct ActivityChartCard: View {
    let stats: StatsResponse
    @State private var hoveredIdx: Int?

    private static let series: [(String, Color)] = [
        ("Grammatik", Theme.ok),
        ("Formen", Theme.warn),
        ("KI-Aufgaben", Theme.accent),
        ("Schreiben", Theme.pink),
        ("Gespräch", Theme.teal),
        ("Rückübersetzung", Theme.purple),
    ]

    var body: some View {
        let columns: [StackedBarColumn] = stats.activity.enumerated().map { idx, d in
            let dayStr = idx == stats.activity.count - 1 ? "Heute" : TextUtilities.formatShortDate(d.day)
            let segs: [StackedBarSegment] = [
                StackedBarSegment(value: d.bank ?? 0, color: Theme.ok, label: "Grammatik"),
                StackedBarSegment(value: d.form ?? 0, color: Theme.warn, label: "Formen"),
                StackedBarSegment(value: d.drillTotal, color: Theme.accent, label: "KI-Aufgaben"),
                StackedBarSegment(value: d.writeTotal, color: Theme.pink, label: "Schreiben"),
                StackedBarSegment(value: d.talk ?? 0, color: Theme.teal, label: "Gespräch"),
                StackedBarSegment(value: d.translate ?? 0, color: Theme.purple, label: "Rückübersetzung"),
            ].filter { $0.value > 0 }
            let breakdown = segs.map { "\($0.value) \($0.label)" }.joined(separator: ", ")
            let tip = d.total > 0 ? "\(dayStr): \(d.total) (\(breakdown))" : "\(dayStr): 0 Aufgaben"
            return StackedBarColumn(id: idx, label: dayStr, segments: segs, tooltip: tip)
        }

        let hoverText: String = {
            guard let idx = hoveredIdx, columns.indices.contains(idx) else { return "" }
            let col = columns[idx]
            return "· \(col.label): \(col.total) \(col.total == 1 ? "Aufgabe" : "Aufgaben")"
        }()

        PanelCard(stretchHeight: true) {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text("Letzte 14 Tage")
                        .font(Theme.Typography.panelTitle)
                        .foregroundStyle(Theme.text)
                    if !hoverText.isEmpty {
                        Text(hoverText)
                            .font(.system(size: 13))
                            .foregroundStyle(Theme.muted)
                            .monospacedDigit()
                            .lineLimit(1)
                    }
                }

                StackedBarChartView(columns: columns, hoveredIndex: $hoveredIdx)

                HStack {
                    Text(stats.activity.first.map { TextUtilities.formatShortDate($0.day) } ?? "")
                    Spacer()
                    Text("heute")
                }
                .font(.system(size: 12))
                .foregroundStyle(Theme.muted)
                .monospacedDigit()

                FlowLayout(spacing: 12, lineSpacing: 4) {
                    ForEach(Self.series, id: \.0) { name, col in
                        ChartLegendDot(name: name, color: col)
                    }
                }
            }
        }
    }
}

private struct ForecastChartCard: View {
    let stats: StatsResponse
    @State private var hoveredIdx: Int?

    var body: some View {
        let count = min(14, stats.forecast.count)
        let sum = stats.forecast.prefix(count).reduce(0, +)
        let avg = Int((Double(sum) / 14.0).rounded())
        let columns: [StackedBarColumn] = (0..<count).map { i in
            let t = i < stats.forecast_split.topics.count ? stats.forecast_split.topics[i] : 0
            let f = i < stats.forecast_split.forms.count ? stats.forecast_split.forms[i] : 0
            let dayLabel = i == 0 ? "Morgen" : (stats.activity.last.map { TextUtilities.formatShortDate($0.day + Int64(i + 1) * 86_400) } ?? "+\(i + 1)d")
            let segs: [StackedBarSegment] = [
                StackedBarSegment(value: t, color: Theme.ok, label: "Grammatik"),
                StackedBarSegment(value: f, color: Theme.warn, label: "Formen"),
            ].filter { $0.value > 0 }
            let tot = t + f
            let tip = tot > 0 ? "\(dayLabel): \(tot) fällig (\(t) Grammatik, \(f) Formen)" : "\(dayLabel): 0 fällig"
            return StackedBarColumn(id: i, label: dayLabel, segments: segs, tooltip: tip)
        }
        let endLabel = stats.activity.last.map { TextUtilities.formatShortDate($0.day + 14 * 86_400) } ?? ""
        let subtitle: String = {
            if let idx = hoveredIdx, columns.indices.contains(idx) {
                let col = columns[idx]
                return "· \(col.label): \(col.total) fällig"
            }
            return "· \(sum) Wiederholungen, ⌀ \(avg)/Tag"
        }()

        PanelCard(stretchHeight: true) {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text("Nächste 14 Tage")
                        .font(Theme.Typography.panelTitle)
                        .foregroundStyle(Theme.text)
                    Text(subtitle)
                        .font(.system(size: 13))
                        .foregroundStyle(Theme.muted)
                        .monospacedDigit()
                        .lineLimit(1)
                }

                StackedBarChartView(columns: columns, hoveredIndex: $hoveredIdx)

                HStack {
                    Text("morgen")
                    Spacer()
                    Text(endLabel)
                }
                .font(.system(size: 12))
                .foregroundStyle(Theme.muted)
                .monospacedDigit()

                HStack(spacing: 12) {
                    ChartLegendDot(name: "Grammatik", color: Theme.ok)
                    ChartLegendDot(name: "Formen", color: Theme.warn)
                }
            }
        }
    }
}

private struct ChartLegendDot: View {
    let name: String
    let color: Color

    var body: some View {
        HStack(spacing: 5) {
            RoundedRectangle(cornerRadius: 2).fill(color).frame(width: 9, height: 9)
            Text(name).font(.system(size: 12)).foregroundStyle(Theme.muted)
        }
    }
}

private struct StackedBarSegment {
    let value: Int
    let color: Color
    let label: String
}

private struct StackedBarColumn: Identifiable {
    let id: Int
    let label: String
    let segments: [StackedBarSegment]
    let tooltip: String

    var total: Int { segments.reduce(0) { $0 + $1.value } }
}

private struct StackedBarChartView: View {
    let columns: [StackedBarColumn]
    @Binding var hoveredIndex: Int?

    private var maxTotal: Int {
        max(1, columns.map(\.total).max() ?? 1)
    }

    var body: some View {
        let topMax = maxTotal
        let midVal = topMax > 1 ? Int((Double(topMax) / 2.0).rounded()) : 0

        HStack(alignment: .bottom, spacing: 8) {
            // Subtle Y-axis scale labels
            VStack(alignment: .trailing) {
                Text("\(topMax)")
                Spacer()
                if midVal > 0 && midVal < topMax {
                    Text("\(midVal)")
                    Spacer()
                }
                Text("0")
            }
            .font(.system(size: 10.5))
            .monospacedDigit()
            .foregroundStyle(Theme.muted.opacity(0.8))
            .frame(minWidth: 20, alignment: .trailing)
            .frame(height: 124)

            // Plot area
            GeometryReader { geo in
                let plotH = geo.size.height
                ZStack(alignment: .bottom) {
                    // Subtle horizontal dashed guide lines + baseline
                    VStack(spacing: 0) {
                        dashedLine
                        Spacer()
                        dashedLine
                        Spacer()
                        Rectangle().fill(Theme.border).frame(height: 1)
                    }

                    // 14 equal-width stacked bar columns
                    HStack(alignment: .bottom, spacing: 4) {
                        ForEach(columns) { col in
                            let isHovered = hoveredIndex == col.id
                            let dimmed = hoveredIndex != nil && !isHovered
                            let segHeights = segmentHeights(for: col.segments, total: col.total, topMax: topMax, plotH: plotH)

                            VStack(spacing: 1) {
                                Spacer(minLength: 0)
                                ForEach(Array(col.segments.reversed().enumerated()), id: \.offset) { revIdx, seg in
                                    let origIdx = col.segments.count - 1 - revIdx
                                    RoundedRectangle(cornerRadius: 2.5, style: .continuous)
                                        .fill(seg.color)
                                        .frame(height: segHeights[origIdx])
                                }
                            }
                            .frame(maxWidth: .infinity, maxHeight: plotH, alignment: .bottom)
                            .padding(.horizontal, 1)
                            .background(
                                RoundedRectangle(cornerRadius: 4, style: .continuous)
                                    .fill(isHovered ? Theme.hover : .clear)
                            )
                            .opacity(dimmed ? 0.52 : 1.0)
                            .contentShape(Rectangle())
                            .onHover { inside in
                                if inside {
                                    hoveredIndex = col.id
                                } else if hoveredIndex == col.id {
                                    hoveredIndex = nil
                                }
                            }
                            .help(col.tooltip)
                        }
                    }
                }
            }
            .frame(height: 124)
        }
        .padding(.top, 4)
    }

    private func segmentHeights(
        for segments: [StackedBarSegment],
        total: Int,
        topMax: Int,
        plotH: CGFloat
    ) -> [CGFloat] {
        guard total > 0, !segments.isEmpty, plotH > 0 else {
            return Array(repeating: 0, count: segments.count)
        }
        let totalBarH = min(plotH, max(4, plotH * CGFloat(total) / CGFloat(max(1, topMax))))
        let gapsTotal = CGFloat(max(0, segments.count - 1))
        let usableH = max(0, totalBarH - gapsTotal)
        let minSeg = min(2.0, usableH / CGFloat(segments.count))
        var heights = segments.map { max(minSeg, usableH * CGFloat($0.value) / CGFloat(total)) }
        let sum = heights.reduce(0, +)
        if sum > usableH, sum > 0 {
            let excess = sum - usableH
            let flexTotal = heights.reduce(0) { $0 + max(0, $1 - minSeg) }
            if flexTotal > 0 {
                heights = heights.map { h in
                    let flex = max(0, h - minSeg)
                    return h - excess * (flex / flexTotal)
                }
            } else {
                let scale = usableH / sum
                heights = heights.map { $0 * scale }
            }
        }
        return heights
    }

    private var dashedLine: some View {
        Rectangle()
            .fill(.clear)
            .frame(height: 1)
            .overlay(
                Rectangle()
                    .stroke(style: StrokeStyle(lineWidth: 0.7, dash: [3, 3]))
                    .foregroundStyle(Theme.border.opacity(0.85))
            )
    }
}

/// The daily sentences at the end of Üben; waits for them while they are still being written.
/// Starts with a loaded state: SwiftUI never runs `.task` on a view without content.
struct DailySentencesCard: View {
    @EnvironmentObject var app: AppModel
    @State private var daily: DailySentences

    init(daily: DailySentences) {
        _daily = State(initialValue: daily)
    }

    var body: some View {
        Group {
            if daily.state == "ready" || daily.state == "preparing" {
                PanelCard {
                    HStack(spacing: 12) {
                        Text("Drei Sätze zum Abschluss")
                            .font(Theme.Typography.panelTitle)
                            .foregroundStyle(Theme.text)
                        Spacer()
                        Button(daily.state == "preparing" ? "Wird vorbereitet …" : (daily.done > 0 ? "Weiter · \(daily.done)/\(daily.total)" : "Übersetzen")) {
                            app.navigate(to: .translate(id: daily.id))
                        }
                        .buttonStyle(AppPrimaryButtonStyle())
                        .disabled(daily.state == "preparing")
                    }
                }
            }
        }
        .task {
            while daily.state == "preparing" {
                try? await Task.sleep(nanoseconds: 3_000_000_000)
                guard !Task.isCancelled else { return }
                if let next: DailySentences = try? await app.api.get("/api/daily") { daily = next }
            }
        }
    }
}

/// Reusable "Anwenden" quick-launch panel used on both Start and the Üben done screen.
struct AnwendenCard: View {
    @EnvironmentObject var app: AppModel
    let stats: StatsResponse
    var stretchHeight: Bool = false

    var body: some View {
        let today = stats.activity.last
        let writeDraft = app.loadWriteDraft()
        let sentenceDraft = app.loadSentenceDraft()
        let openPassage = stats.open_passage
        let daily = stats.daily?.state == "ready" ? stats.daily : nil

        let writeParts: [String] = [
            (today?.write ?? 0) > 0 ? "\(today?.write ?? 0) \((today?.write ?? 0) == 1 ? "Text" : "Texte")" : nil,
            (today?.sentence ?? 0) > 0 ? "\(today?.sentence ?? 0) \((today?.sentence ?? 0) == 1 ? "Kurzübung" : "Kurzübungen")" : nil,
        ].compactMap { $0 }

        let writeSub: (String, Bool) = {
            if let d = writeDraft { return ("Entwurf: \(d.title)", false) }
            if let sd = sentenceDraft { return ("Entwurf: \(sd.task.title ?? "Sätze")", false) }
            if !writeParts.isEmpty { return ("Heute \(writeParts.joined(separator: " · "))", true) }
            return ("Heute noch nicht", false)
        }()

        let talkN = today?.talk ?? 0
        let talkSub = (talkN > 0 ? "Heute \(talkN) \(talkN == 1 ? "Nachricht" : "Nachrichten")" : "Heute noch nicht", talkN > 0)

        let transN = today?.translate ?? 0
        let transSub: (String, Bool) = {
            if let op = openPassage { return ("Weiter: \(op.title) · \(op.done)/\(op.total)", false) }
            if let daily { return ("Drei Sätze · \(daily.done)/\(daily.total)", false) }
            return (transN > 0 ? "Heute \(transN) \(transN == 1 ? "Abschnitt" : "Abschnitte")" : "Heute noch nicht", transN > 0)
        }()

        let readN = today?.read ?? 0
        let readSub = (readN > 0 ? "Heute \(readN) \(readN == 1 ? "Reaktion" : "Reaktionen")" : "Neue Artikel", readN > 0)

        PanelCard(stretchHeight: stretchHeight) {
            VStack(alignment: .leading, spacing: 12) {
                Text("Anwenden")
                    .font(Theme.Typography.panelTitle)
                    .foregroundStyle(Theme.text)
                LazyVGrid(columns: [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)], spacing: 10) {
                    AnwendenTile(icon: SidebarArea.schreiben.symbol, title: "Schreiben", sub: writeSub.0, done: writeSub.1) {
                        app.navigate(to: .schreiben(tab: writeDraft != nil ? .texte : .saetze))
                    }
                    AnwendenTile(icon: SidebarArea.gespraech.symbol, title: "Gespräch", sub: talkSub.0, done: talkSub.1) {
                        app.navigate(to: .gespraech())
                    }
                    AnwendenTile(icon: SidebarArea.translate.symbol, title: "Rückübersetzung", sub: transSub.0, done: transSub.1) {
                        app.navigate(to: .translate(id: openPassage?.id ?? daily?.id))
                    }
                    AnwendenTile(icon: SidebarArea.lesen.symbol, title: "Lesen", sub: readSub.0, done: readSub.1) {
                        app.navigate(to: .lesen())
                    }
                }
            }
        }
    }

    private struct AnwendenTile: View {
        let icon: String
        let title: String
        let sub: String
        let done: Bool
        let action: () -> Void
        @State private var hovered = false

        var body: some View {
            Button(action: action) {
                HStack(alignment: .top, spacing: 12) {
                    Image(systemName: icon)
                        .font(.system(size: 17.5, weight: .regular))
                        .foregroundStyle(Theme.accent)
                        .frame(width: 22)
                        .padding(.top, 1)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(title)
                            .font(.system(size: 14.5, weight: .semibold))
                            .foregroundStyle(Theme.text)
                        Text(sub)
                            .font(.system(size: 13))
                            .foregroundStyle(done ? Theme.ok : Theme.muted)
                            .lineLimit(1)
                            .truncationMode(.tail)
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 12.5)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(hovered ? Theme.accentSoft.opacity(0.45) : Theme.panel)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .stroke(hovered ? Theme.accent : Theme.border, lineWidth: 1)
                )
                .contentShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .hoverCursor { hovered = $0 }
        }
    }
}
