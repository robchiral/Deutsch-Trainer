import Foundation
import Testing
@testable import DeutschTrainer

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
        ErrorHistoryEntry(kind: "error", source_id: id, attempt_kind: "talk", created_at: day, day: day,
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

@Test func aiSettingsSurviveEditing() {
    var ki = KIDraft()
    ki.main = ModelSpec("chatgpt:gpt-6.1-terra#reasoning=medium")
    ki.fallbacks = ["openai:gpt-6-luna#reasoning=low", "openrouter:baidu/ernie:free"]
    ki.limits = ["openai": KIDraft.format(950_000), "groq": ""]
    #expect(ki.models == ["chatgpt:gpt-6.1-terra#reasoning=medium", "openai:gpt-6-luna#reasoning=low", "openrouter:baidu/ernie:free"])
    #expect(ki.budgets == ["openai": 950_000])

    // Another plan model replaces the first one and keeps its effort.
    ki.chooseMain("chatgpt:gpt-6.2-sol")
    #expect(ki.models.first == "chatgpt:gpt-6.2-sol#reasoning=medium" && ki.fallbacks.count == 2)

    // An API model in first place becomes a fallback instead of getting lost.
    ki.main = ModelSpec("groq:qwen")
    ki.chooseMain("chatgpt:gpt-6.2-sol")
    #expect(ki.models.prefix(2) == ["chatgpt:gpt-6.2-sol", "groq:qwen"])

    #expect(!ki.addFallback("gpt-6") && !ki.addFallback("openai:"))
    #expect(ki.addFallback(" gemini:flash#reasoning=low ") && ki.fallbacks.last == "gemini:flash#reasoning=low")
    let count = ki.fallbacks.count
    #expect(ki.addFallback("gemini:flash") && ki.fallbacks.count == count)

    ki.keyInputs["openai"] = " sk-1 "
    ki.keysToClear = ["groq"]
    #expect(ki.keyPatch == ["openai": "sk-1", "groq": ""])
}
