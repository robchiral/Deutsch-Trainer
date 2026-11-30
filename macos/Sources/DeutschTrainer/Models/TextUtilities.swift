import Foundation
import SwiftUI

enum AppConstants {
    static let extraTags: Set<String> = ["wortwahl", "rechtschreibung", "bedeutung", "sonstiges"]
    static let noVocabTags: Set<String> = ["rechtschreibung"]
    static let cefrLevels: [String] = ["B1", "B2", "C1", "C2"]
    static let umlauts: [String] = ["ä", "ö", "ü", "ß", "Ä", "Ö", "Ü", "„", "“"]
    static let textTypes: [String] = [
        "Zeitungsartikel", "Kommentar / Meinungsartikel", "Blogbeitrag", "Erzählung",
        "Sachtext / Wissenschaft", "Formelle E-Mail", "Interview", "Rede"
    ]
    static let ratingLabels: [Int: String] = [1: "Nochmal", 2: "Schwer", 3: "Gut", 4: "Leicht"]
    static let kindLabels: [String: String] = [
        "drill": "KI-Aufgabe", "bank": "Üben", "translate": "Rückübersetzung",
        "form": "Formen", "write": "Schreiben", "sentence": "Schreiben",
        "read": "Lesen", "talk": "Gespräch", "repair": "Gezielt üben", "stubborn": "Hartnäckig"
    ]
    static let sentenceLabels: [String: String] = [
        "ausdruck": "Ausdrücke einbauen",
        "anfang": "Satzanfang weiterführen",
        "bausteine": "Bausteine verbinden",
        "reaktion": "Kurzreaktion",
        "umschreiben": "Umschreiben"
    ]
    static let sentenceShort: [String: String] = [
        "ausdruck": "Ausdruck", "anfang": "Satzanfang", "bausteine": "Bausteine",
        "reaktion": "Reaktion", "umschreiben": "Umschreiben"
    ]
}

enum TextUtilities {
    static func normalizeWhitespace(_ s: String) -> String {
        s.split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
    }

    static func wordCount(_ s: String) -> Int {
        s.split(whereSeparator: { $0.isWhitespace }).count
    }

    static func hasWord(_ s: String) -> Bool {
        s.range(of: #"[A-Za-zÄÖÜäöüß]{2,}"#, options: .regularExpression) != nil
    }

    static func vocabKey(wrong: String, right: String, sentence: String, tag: String) -> String {
        let r = right.trimmingCharacters(in: .whitespacesAndNewlines)
        if tag.isEmpty { return r }
        let w = wrong.trimmingCharacters(in: .whitespacesAndNewlines)
        let ctx = String(sentence.trimmingCharacters(in: .whitespacesAndNewlines).prefix(60))
        return "\(tag)|\(w)→\(r)|\(ctx)"
    }

    static func sentenceContaining(_ text: String, phrase: String) -> String {
        guard !phrase.isEmpty, !text.isEmpty else { return "" }
        let parts = text.components(separatedBy: "\n")
            .flatMap { splitSentences($0) }
        return parts.first(where: { $0.contains(phrase) })?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    }

    private static let abbrEndRegex = try! NSRegularExpression(
        pattern: #"(?:^|\s)(?:z\.?\s*B|d\.?\s*h|u\.?\s*a|usw|bzw|ca|Dr|Prof|Nr|St|Mio|Mrd|\d{1,2})\.$"#,
        options: [.caseInsensitive]
    )
    private static let sentenceSplitRegex = try! NSRegularExpression(pattern: #"(?<=[.!?…]["“”»«]?)\s+"#)

    static func splitSentences(_ para: String) -> [String] {
        let trimmed = para.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return [] }
        let ns = trimmed as NSString
        let matches = sentenceSplitRegex.matches(in: trimmed, range: NSRange(location: 0, length: ns.length))
        var rawParts: [String] = []
        var last = 0
        for m in matches {
            rawParts.append(ns.substring(with: NSRange(location: last, length: m.range.location - last)))
            last = m.range.location + m.range.length
        }
        rawParts.append(ns.substring(from: last))

        var merged: [String] = []
        for p in rawParts {
            if let prev = merged.last {
                let r = NSRange(location: 0, length: (prev as NSString).length)
                if abbrEndRegex.firstMatch(in: prev, range: r) != nil {
                    merged[merged.count - 1] = prev + " " + p
                    continue
                }
            }
            merged.append(p)
        }
        return merged
    }

    static func extractReadSentence(paragraph: String, phrase: String) -> String {
        let sentences = splitSentences(paragraph)
        return sentences.first {
            findPhraseRange(in: $0, phrase: phrase) != nil || $0.contains(phrase)
        }?.trimmingCharacters(in: .whitespacesAndNewlines) ?? paragraph
    }

    private static func isWordChar(_ ch: Character?) -> Bool {
        guard let ch else { return false }
        return ch.isLetter || ch.isNumber
    }

    /// Finds `phrase` inside `text` on word boundaries when it starts/ends with a letter or digit.
    static func findPhraseRange(in text: String, phrase: String) -> Range<String.Index>? {
        guard !text.isEmpty, !phrase.isEmpty else { return nil }
        let needLeft = isWordChar(phrase.first)
        let needRight = isWordChar(phrase.last)
        var searchStart = text.startIndex
        while searchStart < text.endIndex {
            guard let range = text.range(of: phrase, range: searchStart..<text.endIndex) else {
                return nil
            }
            let leftOk = !needLeft || range.lowerBound == text.startIndex || !isWordChar(text[text.index(before: range.lowerBound)])
            let rightOk = !needRight || range.upperBound == text.endIndex || !isWordChar(text[range.upperBound])
            if leftOk && rightOk {
                return range
            }
            searchStart = text.index(after: range.lowerBound)
        }
        return nil
    }

    // MARK: - Word-level LCS Diff

    private static let tokenRegex = try! NSRegularExpression(pattern: #"[\p{L}\p{N}’'-]+|[^\s\p{L}\p{N}]"#)
    private static let noSpaceBefore = Set<Character>([".", ",", ";", ":", "!", "?", ")", "]", "“", "%", "…"])
    private static let noSpaceAfter = Set<Character>(["„", "(", "["])

    static func tokenize(_ s: String) -> [String] {
        let ns = s as NSString
        return tokenRegex.matches(in: s, range: NSRange(location: 0, length: ns.length)).map { ns.substring(with: $0.range) }
    }

    enum DiffOp {
        case equal(String)
        case delete(String)
        case insert(String)
    }

    static func diffTokens(_ a: String, _ b: String) -> [DiffOp] {
        let A = tokenize(a)
        let B = tokenize(b)
        let n = A.count
        let m = B.count
        var dp = Array(repeating: Array(repeating: 0, count: m + 1), count: n + 1)
        if n > 0 && m > 0 {
            for i in stride(from: n - 1, through: 0, by: -1) {
                for j in stride(from: m - 1, through: 0, by: -1) {
                    if A[i] == B[j] {
                        dp[i][j] = dp[i + 1][j + 1] + 1
                    } else {
                        dp[i][j] = max(dp[i + 1][j], dp[i][j + 1])
                    }
                }
            }
        }
        var ops: [DiffOp] = []
        var i = 0, j = 0
        while i < n || j < m {
            if i < n && j < m && A[i] == B[j] {
                ops.append(.equal(A[i]))
                i += 1; j += 1
            } else if i < n && (j == m || dp[i + 1][j] >= dp[i][j + 1]) {
                ops.append(.delete(A[i]))
                i += 1
            } else {
                ops.append(.insert(B[j]))
                j += 1
            }
        }
        return ops
    }

    static func diffAttributedString(from original: String, to corrected: String) -> AttributedString {
        let ops = diffTokens(original, corrected)
        var result = AttributedString()
        var prev: String?
        for op in ops {
            let tok: String
            switch op {
            case .equal(let t), .delete(let t), .insert(let t): tok = t
            }
            let omitSpace = prev == nil
                || (tok.count == 1 && noSpaceBefore.contains(tok.first!))
                || (prev?.count == 1 && noSpaceAfter.contains(prev!.first!))
            if !omitSpace {
                result.append(AttributedString(" "))
            }
            var piece = AttributedString(tok)
            switch op {
            case .equal:
                break
            case .delete:
                piece.foregroundColor = Theme.bad
                piece.backgroundColor = Theme.badSoft
                piece.strikethroughStyle = .single
            case .insert:
                piece.foregroundColor = Theme.ok
                piece.backgroundColor = Theme.okSoft
                piece.inlinePresentationIntent = .stronglyEmphasized
            }
            result.append(piece)
            prev = tok
        }
        return result
    }

    // MARK: - Redemittel phrase matching

    private static let chipSkip: Set<String> = [
        "sich", "etwas", "jemand", "jemandem", "jemanden", "etw", "jdm", "jdn",
        "ein", "eine", "einen", "einem", "einer", "der", "die", "das", "den", "dem", "des", "zu"
    ]
    private static let chipLightVerbs: Set<String> = [
        "nehmen", "stellen", "treffen", "spielen", "machen", "ziehen", "haben", "sein",
        "werden", "geben", "kommen", "bringen", "gehen", "lassen", "stehen", "halten",
        "finden", "bleiben", "sehen", "denken"
    ]
    private static let alphaNumRegex = try! NSRegularExpression(pattern: #"[\p{L}\p{N}]+"#)

    private static func wordsLower(_ s: String) -> [String] {
        let low = s.lowercased()
        let ns = low as NSString
        return alphaNumRegex.matches(in: low, range: NSRange(location: 0, length: ns.length)).map { ns.substring(with: $0.range) }
    }

    static func phraseUsed(in text: String, phrase: String) -> Bool {
        let words = wordsLower(text)
        guard !words.isEmpty else { return false }
        let raw = wordsLower(phrase)
        var tokens = raw.filter { !chipSkip.contains($0) }
        if tokens.isEmpty { tokens = raw }
        guard !tokens.isEmpty else { return false }
        if tokens.count > 1 {
            let heavy = tokens.filter { !chipLightVerbs.contains($0) }
            if !heavy.isEmpty { tokens = heavy }
        }
        return tokens.allSatisfy { t in
            if t.count <= 4 { return words.contains(t) }
            let stem: String
            if t.hasSuffix("en") && t.count >= 6 {
                stem = String(t.dropLast(2))
            } else if (t.hasSuffix("e") || t.hasSuffix("n") || t.hasSuffix("s")) && t.count >= 6 {
                stem = String(t.dropLast(1))
            } else {
                stem = t
            }
            return words.contains { w in w.hasPrefix(stem) || (stem.count >= 5 && w.contains(stem)) }
        }
    }

    // MARK: - Formatting

    private static let shortDateFormatter: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "de_DE")
        f.dateFormat = "dd.MM."
        return f
    }()

    private static let longHomeDateFormatter: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "de_DE")
        f.dateFormat = "EEEE, d. MMMM"
        return f
    }()

    private static let weekdayDateFormatter: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "de_DE")
        f.dateFormat = "E, dd.MM."
        return f
    }()

    private static let timeFormatter: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "de_DE")
        f.dateFormat = "HH:mm"
        return f
    }()

    private static let backupDateFormatter: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "de_DE")
        f.dateFormat = "dd.MM.yyyy, HH:mm"
        return f
    }()

    static func formatShortDate(_ ts: Int64) -> String {
        shortDateFormatter.string(from: Date(timeIntervalSince1970: TimeInterval(ts)))
    }

    static func formatHomeToday() -> String {
        longHomeDateFormatter.string(from: Date())
    }

    static func formatTime(_ ts: Int64) -> String {
        timeFormatter.string(from: Date(timeIntervalSince1970: TimeInterval(ts)))
    }

    static func formatDueDays(_ days: Int?) -> String? {
        guard let d = days, d >= 1 else { return nil }
        return d == 1 ? "fällig morgen" : "fällig in \(d) Tagen"
    }

    static func formatHistoryDay(_ dayTs: Int64) -> String {
        let cal = Calendar.current
        let todayStart = Int64(cal.startOfDay(for: Date()).timeIntervalSince1970)
        if dayTs >= todayStart { return "Heute" }
        if dayTs >= todayStart - 86_400 { return "Gestern" }
        return weekdayDateFormatter.string(from: Date(timeIntervalSince1970: TimeInterval(dayTs)))
    }

    static func formatByteSize(_ size: UInt64) -> String {
        if size >= 1024 * 1024 {
            let mb = Double(size) / (1024.0 * 1024.0)
            return String(format: "%.1f MB", mb).replacingOccurrences(of: ".", with: ",")
        }
        return "\(max(1, Int((Double(size) / 1024.0).rounded()))) KB"
    }

    static func formatBackupLabel(_ b: BackupInfo) -> String {
        let when = b.modified > 0
            ? backupDateFormatter.string(from: Date(timeIntervalSince1970: TimeInterval(b.modified)))
            : b.name
        let tag: String
        if b.name.contains("-vor-restore-") { tag = "vor Wiederherstellung" }
        else if b.name.contains("-vor-reset-") { tag = "vor Reset" }
        else if b.name.contains("-manuell-") { tag = "manuell" }
        else { tag = "" }
        return [when, tag, formatByteSize(b.size), b.source == "icloud" ? "iCloud" : ""]
            .filter { !$0.isEmpty }
            .joined(separator: " · ")
    }

    static func sharePercent(_ part: Int, _ whole: Int) -> Int {
        guard whole > 0 else { return 0 }
        return Int((Double(part) / Double(whole) * 100.0).rounded())
    }

    static func formatCountdown(_ seconds: Int) -> String {
        let s = max(0, seconds)
        return String(format: "%d:%02d", s / 60, s % 60)
    }

    static func hasTypedBeyond(_ value: String, prefill: String) -> Bool {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        if prefill.isEmpty { return true }
        return normalizeWhitespace(value) != normalizeWhitespace(prefill)
    }
}
