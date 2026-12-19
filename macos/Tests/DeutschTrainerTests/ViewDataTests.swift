import Foundation
import Testing
@testable import DeutschTrainer

@Test func articleLinksUseVisibleTextAndOriginalGlossIndices() {
    let prep = ReadingPrep(drop_paragraphs: [1], glosses: [
        GlossItem(en: "", de: "Werbung"),
        GlossItem(en: "", de: "lernen", stelle: "Deutsch lernen"),
        GlossItem(en: "", de: "Deutsch"),
        GlossItem(en: "", de: "Käse", stelle: "fehlt"),
        GlossItem(en: "", de: "Haus")
    ])
    let reading = ReadingDetailResponse(
        id: 1, title: "", text: "", paragraphs: ["📖 Hausaufgaben", "Werbung", "Deutsch lernen. Käse."],
        created_at: 0, prep: prep
    )
    let article = ReadingArticle(reading)
    let text = article.paragraphs.map(\.text).joined(separator: "\n") as NSString
    #expect(text as String == "📖 Hausaufgaben\nDeutsch lernen. Käse.")
    #expect(article.marks.map(\.index) == [1, 3])
    #expect(article.marks.map { text.substring(with: $0.range) } == ["Deutsch lernen", "Käse"])
}

@Test func preparationUpdatesReadingTime() {
    var reading = ReadingDetailResponse(
        id: 2, title: "", text: "Hallo.\n\n" + String(repeating: "Wort ", count: 400), created_at: 0
    )
    #expect(ReadingArticle(reading).minutes == 2)
    reading.prep = ReadingPrep(drop_paragraphs: [1])
    #expect(ReadingArticle(reading).minutes == 1)
}

@Test func feedKeepsSourcesAndSortsByDate() {
    let feed = ArticleFeed([
        ArticleSourceFeed(id: "a", name: "A", items: [ArticleFeedItem(title: "", link: "x")]),
        ArticleSourceFeed(id: "b", name: "B", items: [ArticleFeedItem(title: "", link: "x", date: 12)])
    ])
    #expect(feed.items.map(\.id) == ["b|x", "a|x"])
    #expect(!ArticleFeed([]).hasSources)
    #expect(ArticleFeed([ArticleSourceFeed(id: "a", name: "A", items: [])]).hasSources)
}

@Test func cardSearchKeepsArchiveStatusAndOrder() {
    let index = VocabIndex([
        VocabCard(id: 4, en: "", de: "Übung", satz: "", antworten: [], hinweis: ""),
        VocabCard(id: 3, en: "", de: "", satz: "Eine Übung", antworten: [], hinweis: "", archived: true),
        VocabCard(id: 2, en: "task", de: "", satz: "", antworten: [], hinweis: "Übung", archived: false)
    ])
    let results = index.matching("  ÜBUNG\n")
    #expect(results.active.map(\.id) == [4, 2])
    #expect(results.archived.map(\.id) == [3])
    #expect(index.matching("task").active.map(\.id) == [2])
    #expect(index.matching(" ").active.count == index.activeCount)
    #expect(index.archivedCount == 1)
}

@Test func historyPreservesDayOrderAndRanksCategories() {
    func entry(_ id: Int64, day: Int64, category: String) -> ErrorHistoryEntry {
        ErrorHistoryEntry(kind: "error", source_id: id, attempt_kind: "write", created_at: day, day: day,
                          category: category, tag: "", tag_title: "", wrong: "", right: "", explanation: "", count: 1)
    }
    let entries = [
        entry(1, day: 200, category: "B"), entry(2, day: 100, category: "C"),
        entry(3, day: 200, category: "A"), entry(4, day: 100, category: "C")
    ]
    let days = HistoryGroup.groups(entries, byDay: true)
    #expect(days.map(\.id) == ["day-200", "day-100"])
    #expect(days.first?.items.map(\.source_id) == [1, 3])
    #expect(HistoryGroup.groups(entries, byDay: false).map(\.title) == ["C", "A", "B"])
}

@Test func practiceLinesWrapWhenGapGrows() {
    let flow = FlowLayout(spacing: 5, lineSpacing: 12)
    let word = CGSize(width: 40, height: 20)
    let gap = CGSize(width: 95, height: 30)
    let wideGap = CGSize(width: 110, height: 30)
    #expect(flow.layout([word, gap, word], width: 185) == CGSize(width: 185, height: 30))
    var lines: [Range<Int>] = []
    var offsets: [CGFloat] = []
    let wrapped = flow.layout([word, wideGap, word], width: 185) { indices, y, _ in
        lines.append(indices)
        offsets.append(y)
    }
    #expect(lines == [0..<2, 2..<3])
    #expect(offsets == [0, 42])
    #expect(wrapped == CGSize(width: 155, height: 62))
    #expect(flow.layout([], width: 185) == .zero)
}
