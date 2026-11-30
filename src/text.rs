//! Splitting German text into practice chunks of about 25–40 words.

use std::ops::Range;

const ABBREVIATIONS: [&str; 28] = [
    "z", "b", "d", "h", "u", "a", "usw", "bzw", "ca", "vgl", "dr", "prof", "nr", "st", "ggf", "inkl", "evtl", "mio",
    "mrd", "jh", "bspw", "sog", "zb", "dh", "ua", "etc", "abs", "geb",
];
const MIN_CHUNK_WORDS: usize = 25;
const MAX_CHUNK_WORDS: usize = 40;
const SHORT_CHUNK_WORDS: usize = 12;
const MAX_CHUNKS: usize = 80;

pub fn split_sentences(paragraph: &str) -> Vec<String> {
    let chars: Vec<char> = paragraph.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '.' | '!' | '?' | '…') {
            // Include trailing punctuation and closing quotes/brackets.
            let mut end = i + 1;
            while end < chars.len() && matches!(chars[end], '.' | '!' | '?' | '“' | '"' | '»' | '«' | ')' | '\'' | '’') {
                end += 1;
            }
            let next = chars[end..].iter().position(|c| !c.is_whitespace()).map(|p| end + p);
            let boundary = match next {
                None => true,
                Some(n) => {
                    end < chars.len()
                        && chars[end].is_whitespace()
                        && (chars[n].is_uppercase() || matches!(chars[n], '„' | '"' | '»' | '«' | '(' | '–' | '-'))
                        && !(c == '.' && is_abbreviation_or_ordinal(&chars[start..i]))
                }
            };
            if boundary {
                let s: String = chars[start..end].iter().collect();
                if !s.trim().is_empty() {
                    out.push(s.trim().to_string());
                }
                start = end;
                i = end;
                continue;
            }
        }
        i += 1;
    }
    let rest: String = chars[start..].iter().collect();
    if !rest.trim().is_empty() {
        out.push(rest.trim().to_string());
    }
    out
}

fn is_abbreviation_or_ordinal(before: &[char]) -> bool {
    let word: String = before.iter().rev().take_while(|c| c.is_alphanumeric()).collect::<Vec<_>>().into_iter().rev().collect();
    if word.is_empty() {
        return false;
    }
    if word.chars().all(|c| c.is_ascii_digit()) {
        // Dates ("3. Mai"), centuries ("20. Jahrhundert") and list items are 1–2 digits; 4-digit years end sentences.
        return word.len() <= 2;
    }
    ABBREVIATIONS.contains(&word.to_lowercase().as_str()) || (word.chars().count() == 1 && word.chars().all(char::is_uppercase))
}

fn ends_sentence(s: &str) -> bool {
    s.trim_end().trim_end_matches(['“', '"', '»', '«', ')', '\'', '’']).ends_with(['.', '!', '?', '…'])
}

/// Groups pieces into 25–40 word index ranges, keeping long sentences whole. Respects paragraph
/// breaks (`para_end[i]`) once a chunk has >=12 words; shorter pieces and non-sentences
/// (headings, salutations, closings) merge into an adjacent chunk instead of standing alone.
pub fn group(pieces: &[&str], para_end: &[bool]) -> Vec<Range<usize>> {
    let words: Vec<usize> = pieces.iter().map(|p| p.split_whitespace().count()).collect();
    let mut out: Vec<Range<usize>> = Vec::new();
    let (mut start, mut have, mut para_start) = (0, 0, 0);
    for i in 0..pieces.len() {
        if i > start && have >= SHORT_CHUNK_WORDS && (have >= MIN_CHUNK_WORDS || have + words[i] > MAX_CHUNK_WORDS) {
            out.push(start..i);
            (start, have) = (i, 0);
        }
        have += words[i];
        let last = i + 1 == pieces.len();
        if !(last || para_end[i]) {
            continue;
        }
        let short = have < SHORT_CHUNK_WORDS || !ends_sentence(pieces[i]);
        match out.last_mut() {
            Some(prev) if short && (last || prev.start >= para_start) => prev.end = i + 1,
            _ if short && !last => continue, // carried into the next paragraph
            _ => out.push(start..i + 1),
        }
        (start, have, para_start) = (i + 1, 0, i + 1);
    }
    out
}

/// Paragraph-aware chunking of a pasted text by length (see `group`), normalizing CRLF and blank lines.
pub fn split_chunks(text: &str) -> Vec<String> {
    let (mut pieces, mut para_end) = (Vec::new(), Vec::new());
    let mut cur: Vec<&str> = Vec::new();
    let mut flush = |cur: &mut Vec<&str>| {
        if cur.is_empty() {
            return;
        }
        let paragraph = squash_ws(&cur.join(" "));
        cur.clear();
        if paragraph.is_empty() {
            return;
        }
        let sentences = split_sentences(&paragraph);
        para_end.extend((0..sentences.len()).map(|i| i + 1 == sentences.len()));
        pieces.extend(sentences);
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(&mut cur);
        } else {
            cur.push(trimmed);
        }
    }
    flush(&mut cur);
    let refs: Vec<&str> = pieces.iter().map(String::as_str).collect();
    let mut chunks: Vec<String> = group(&refs, &para_end).into_iter().map(|r| refs[r].join(" ")).collect();
    chunks.truncate(MAX_CHUNKS);
    chunks
}

/// Word-level differences between `a` and `b` as (old, new) hunks, in order (LCS over words).
pub fn diff_hunks(a: &str, b: &str) -> Vec<(String, String)> {
    let x: Vec<&str> = a.split_whitespace().collect();
    let y: Vec<&str> = b.split_whitespace().collect();
    let (n, m) = (x.len(), y.len());
    let mut lcs = vec![vec![0u16; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if x[i] == y[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut hunks = Vec::new();
    let (mut old, mut new): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    let mut flush = |old: &mut Vec<&str>, new: &mut Vec<&str>| {
        if !old.is_empty() || !new.is_empty() {
            hunks.push((old.join(" "), new.join(" ")));
            old.clear();
            new.clear();
        }
    };
    while i < n || j < m {
        if i < n && j < m && x[i] == y[j] {
            flush(&mut old, &mut new);
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
            new.push(y[j]);
            j += 1;
        } else {
            old.push(x[i]);
            i += 1;
        }
    }
    flush(&mut old, &mut new);
    hunks
}

/// Collapses internal whitespace runs to single ASCII spaces.
pub fn squash_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Lowercased alphanumeric word tokens in order.
pub fn word_tokens(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// Returns true when `needle` occurs in `haystack` on word boundaries for any alphanumeric edge.
pub fn contains_whole_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let starts_word = needle.chars().next().is_some_and(char::is_alphanumeric);
    let ends_word = needle.chars().last().is_some_and(char::is_alphanumeric);
    if !starts_word && !ends_word {
        return haystack.contains(needle);
    }
    haystack.match_indices(needle).any(|(idx, _)| {
        let left_ok = !starts_word || haystack[..idx].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let right_ok = !ends_word || haystack[idx + needle.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        left_ok && right_ok
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(n: usize) -> String {
        format!("Hier{} Ende.", " wort".repeat(n - 2))
    }

    #[test]
    fn chunking_splitting_and_diffing() {
        // Word-level diff hunks.
        assert_eq!(
            diff_hunks("Ich mache das Fenster zu wenn es zieht.", "Ich mache das Fenster zu, wenn es zieht."),
            vec![("zu".to_string(), "zu,".to_string())]
        );
        assert!(diff_hunks("gleich", "gleich").is_empty());

        // Sentence boundaries keep abbreviations/ordinals intact while splitting after 4-digit years.
        let s = split_sentences("Das ist z. B. ein Test. Am 3. Mai kam er an! Das dauerte bis 2024. Danach „ging“ er. Fertig");
        assert_eq!(s, vec!["Das ist z. B. ein Test.", "Am 3. Mai kam er an!", "Das dauerte bis 2024.", "Danach „ging“ er.", "Fertig"]);

        // Length-based chunking (25-40 words, long sentences whole, nothing under 12 words alone).
        let short = "Das ist ein kurzer Satz mit acht Wörtern hier.";
        let long = "Dieser Satz ist absichtlich so lang, dass er allein schon mehr als vierzig Wörter enthält, weil er viele \
            Nebensätze hat, die immer weiter gehen, obwohl man eigentlich längst aufhören könnte, aber er geht trotzdem \
            noch ein bisschen weiter, bis er wirklich lang genug ist.";
        let counts = |t: &str| split_chunks(t).iter().map(|c| c.split_whitespace().count()).collect::<Vec<_>>();
        assert_eq!(counts(&format!("{short} {short} {short} {long}")), [27, 44], "a long sentence stays whole");
        assert_eq!(counts(&format!("{short} {short} {short} {short} {long}")), [27, 53], "nothing under 12 words alone");
        assert_eq!(counts(&format!("{} {}", sent(15), sent(30))), [15, 30], "at most 40 words when joining");

        // Paragraph boundaries (LF and CRLF) and merging headings/salutations/short tails.
        assert_eq!(counts(&format!("{}\n\n{}", sent(15), sent(15))), [15, 15]);
        assert_eq!(counts(&format!("{}\r\n\r\n{}", sent(15), sent(15))), [15, 15]);
        let text = format!("Überschrift ohne Punkt\n\n{}\n\n{} {}\n\nKurz.", sent(20), sent(30), sent(5));
        assert_eq!(counts(&text), [23, 36]);
        assert_eq!(split_chunks("Kurz. Auch kurz."), ["Kurz. Auch kurz."]);

        let letter_sents: Vec<String> = [24, 14, 21, 13, 10, 12].map(sent).into();
        let mut pieces = vec!["Sehr geehrte Damen und Herren,"];
        pieces.extend(letter_sents.iter().map(String::as_str));
        pieces.push("Mit freundlichen Grüßen\nAnna Weber");
        assert_eq!(group(&pieces, &[false; 8]), [0..2, 2..4, 4..8]);
    }
}
