import Foundation

/// A single set of UTF-16 ranges drives both the article links and the phrase list.
final class ReadingArticle {
    struct Paragraph {
        let text: String
        let range: NSRange
    }

    let reading: ReadingDetailResponse
    let paragraphs: [Paragraph]
    let minutes: Int
    let marks: [(index: Int, range: NSRange)]

    init(_ reading: ReadingDetailResponse) {
        self.reading = reading
        let source: [String]
        if let paragraphs = reading.paragraphs, !paragraphs.isEmpty {
            source = paragraphs
        } else {
            source = reading.text.components(separatedBy: "\n\n")
                .map(TextUtilities.normalizeWhitespace)
                .filter { !$0.isEmpty }
        }

        let dropped = Set(reading.prep?.drop_paragraphs ?? [])
        var kept: [Paragraph] = []
        var offset = 0
        var words = 0
        for (i, text) in source.enumerated() where !dropped.contains(i) {
            let range = NSRange(location: offset, length: text.utf16.count)
            kept.append(Paragraph(text: text, range: range))
            offset = NSMaxRange(range) + 1 // One newline between paragraphs.
            words += TextUtilities.wordCount(text)
        }
        paragraphs = kept
        minutes = max(1, Int((Double(words) / 200).rounded()))

        var found: [(index: Int, range: NSRange)] = []
        glossLoop: for (index, gloss) in (reading.prep?.glosses ?? []).enumerated() {
            for candidate in [gloss.stelle, gloss.de] {
                guard let phrase = candidate?.trimmingCharacters(in: .whitespacesAndNewlines),
                      !phrase.isEmpty else { continue }
                for paragraph in kept {
                    guard let match = TextUtilities.findPhraseRange(in: paragraph.text, phrase: phrase) else { continue }
                    var range = NSRange(match, in: paragraph.text)
                    range.location += paragraph.range.location
                    guard !found.contains(where: { NSIntersectionRange($0.range, range).length > 0 }) else { continue }
                    found.append((index, range))
                    continue glossLoop
                }
            }
        }
        marks = found
    }
}
