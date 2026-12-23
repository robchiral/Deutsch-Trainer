//! Exercise bank: fixed grammar drills graded locally without AI (loaded from `data/uebungen/`).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::curriculum::Curriculum;
use crate::util;

pub const TYPES: [&str; 6] = ["luecke", "auswahl", "satzbau", "fehler", "umformen", "komma"];
pub const GAP: &str = "___";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Exercise {
    pub id: String,
    /// Grammar topic id from `data/grammar.json`.
    pub item: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// Optional custom prompt; falls back to a default per exercise kind.
    pub instruction: String,
    /// Sentence for `luecke`, `auswahl`, and `fehler` (gaps marked `___`).
    pub text: String,
    /// `luecke`: accepted answers per gap.
    pub answers: Vec<Vec<String>>,
    /// `auswahl`: answer choices and the correct option.
    pub options: Vec<String>,
    pub answer: String,
    /// `satzbau`: fixed prefix/suffix, word tiles, and accepted orders.
    pub prefix: String,
    pub suffix: String,
    pub tiles: Vec<String>,
    /// `satzbau` / `umformen`: accepted full-sentence solutions.
    pub solutions: Vec<String>,
    /// `fehler`: wrong word/span (`None` = sentence is already correct) and accepted fixes.
    pub wrong: Option<String>,
    pub correct: Vec<String>,
    /// `umformen`: transformation prompt and source sentence.
    pub task: String,
    pub source: String,
    /// Short German explanation shown after answering.
    pub explanation: String,
}

pub struct Bank {
    pub exercises: Vec<Exercise>,
    index: HashMap<String, usize>,
    by_item: HashMap<String, Vec<usize>>,
}

/// Splits a sentence into whitespace tokens (preserving attached punctuation) for `fehler`.
pub fn words(text: &str) -> Vec<&str> {
    text.split_whitespace().collect()
}

fn bare(word: &str) -> &str {
    word.trim_matches(|c: char| !c.is_alphanumeric())
}

/// Returns `(start, len)` of `phrase` in `text` if it occurs uniquely.
fn find_span(text: &str, phrase: &str) -> Option<(usize, usize)> {
    let ws: Vec<&str> = words(text).into_iter().map(bare).collect();
    let ps: Vec<&str> = words(phrase).into_iter().map(bare).collect();
    if ps.is_empty() {
        return None;
    }
    let hits: Vec<usize> = (0..ws.len().saturating_sub(ps.len() - 1)).filter(|&i| ws[i..i + ps.len()] == ps[..]).collect();
    (hits.len() == 1).then(|| (hits[0], ps.len()))
}

fn sentence_tokens(s: &str) -> Vec<String> {
    words(&clean(s)).into_iter().map(|w| bare(w).to_lowercase()).filter(|w| !w.is_empty()).collect()
}

/// `komma`: returns words stripped of commas and word indices followed by a comma.
pub fn comma_words(text: &str) -> (Vec<String>, Vec<usize>) {
    let mut out = Vec::new();
    let mut commas = Vec::new();
    for (i, w) in words(text).into_iter().enumerate() {
        if let Some(stripped) = w.strip_suffix(',') {
            commas.push(i);
            out.push(stripped.to_string());
        } else {
            out.push(w.to_string());
        }
    }
    (out, commas)
}

/// Validates exercise structure and solvability independent of bank IDs or curriculum.
pub fn validate_shape(ex: &Exercise) -> Result<(), String> {
    let nonempty = |v: &[String]| !v.is_empty() && v.iter().all(|s| !s.trim().is_empty());
    if ex.explanation.trim().is_empty() {
        return Err("explanation fehlt".into());
    }
    if !TYPES.contains(&ex.kind.as_str()) {
        return Err(format!("unbekannter Typ '{}' (erlaubt: {})", ex.kind, TYPES.join(", ")));
    }
    match ex.kind.as_str() {
        "luecke" => {
            let gaps = ex.text.matches(GAP).count();
            if gaps == 0 || gaps != ex.answers.len() || !ex.answers.iter().all(|a| nonempty(a)) {
                return Err(format!("{gaps} Lücke(n) im Text, aber {} Antwortlisten", ex.answers.len()));
            }
        }
        "auswahl" => {
            let unique: HashSet<&String> = ex.options.iter().collect();
            if ex.text.matches(GAP).count() != 1 || ex.options.len() < 2 || unique.len() != ex.options.len() {
                return Err("auswahl braucht genau eine Lücke und mindestens zwei verschiedene Optionen".into());
            }
            if !ex.options.contains(&ex.answer) {
                return Err(format!("Antwort '{}' ist keine Option", ex.answer));
            }
        }
        "satzbau" => {
            if ex.tiles.len() < 3 || !nonempty(&ex.solutions) {
                return Err("satzbau braucht mindestens drei Wortkarten und eine Lösung".into());
            }
            let mut tiles: Vec<String> = ex.tiles.iter().flat_map(|t| sentence_tokens(t)).collect();
            tiles.sort();
            for s in &ex.solutions {
                let mut sol = sentence_tokens(s);
                sol.sort();
                if sol != tiles {
                    return Err(format!("Lösung '{s}' passt nicht zu den Wortkarten"));
                }
            }
        }
        "fehler" => match &ex.wrong {
            Some(wrong) => {
                if find_span(&ex.text, wrong).is_none() {
                    return Err(format!("'{wrong}' kommt nicht genau einmal im Text vor"));
                }
                if !nonempty(&ex.correct) || ex.correct.iter().any(|c| c == wrong) {
                    return Err("correct fehlt oder ist gleich dem Fehler".into());
                }
            }
            None if !ex.correct.is_empty() => return Err("ohne Fehler darf correct nicht gesetzt sein".into()),
            None => {}
        },
        "umformen" => {
            if ex.task.trim().is_empty() || ex.source.trim().is_empty() || !nonempty(&ex.solutions) {
                return Err("umformen braucht task, source und solutions".into());
            }
        }
        "komma" => {
            if comma_words(&ex.text).0.len() < 3 {
                return Err("komma braucht einen Satz mit mindestens drei Wörtern".into());
            }
        }
        other => return Err(format!("unbekannter Typ '{other}'")),
    }
    Ok(())
}

pub fn validate(ex: &Exercise, cur: &Curriculum) -> Result<(), String> {
    if ex.id.trim().is_empty() {
        return Err("id fehlt".into());
    }
    if cur.get(&ex.item).is_none() {
        return Err(format!("unbekanntes Grammatikthema '{}'", ex.item));
    }
    validate_shape(ex)
}

impl Bank {
    /// Loads all `*.json` files in `dir`, skipping and reporting invalid exercises.
    pub fn load(dir: &Path, cur: &Curriculum) -> Result<(Self, Vec<String>)> {
        let mut exercises = Vec::new();
        let mut problems = Vec::new();
        let mut files: Vec<_> = match std::fs::read_dir(dir) {
            Ok(rd) => rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "json")).collect(),
            Err(_) => Vec::new(),
        };
        files.sort();
        let mut seen = HashSet::new();
        for file in files {
            let raw = std::fs::read_to_string(&file).with_context(|| format!("{}", file.display()))?;
            let list: Vec<Exercise> = match serde_json::from_str(&raw) {
                Ok(l) => l,
                Err(e) => {
                    problems.push(format!("{}: {e}", file.display()));
                    continue;
                }
            };
            for ex in list {
                let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if !seen.insert(ex.id.clone()) {
                    problems.push(format!("{name}: doppelte id '{}'", ex.id));
                } else if let Err(e) = validate(&ex, cur) {
                    problems.push(format!("{name}: {}: {e}", ex.id));
                } else {
                    exercises.push(ex);
                }
            }
        }
        let index = exercises.iter().enumerate().map(|(i, e)| (e.id.clone(), i)).collect();
        let mut by_item: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, e) in exercises.iter().enumerate() {
            by_item.entry(e.item.clone()).or_default().push(i);
        }
        Ok((Self { exercises, index, by_item }, problems))
    }

    pub fn get(&self, id: &str) -> Option<&Exercise> {
        self.index.get(id).map(|&i| &self.exercises[i])
    }

    pub fn for_item(&self, item: &str) -> Vec<&Exercise> {
        self.by_item.get(item).map(|v| v.iter().map(|&i| &self.exercises[i]).collect()).unwrap_or_default()
    }

    pub fn count(&self, item: &str) -> usize {
        self.by_item.get(item).map_or(0, Vec::len)
    }
}

fn default_instruction(kind: &str, gaps: usize) -> &'static str {
    match kind {
        "luecke" if gaps > 1 => "Ergänzen Sie die Lücken.",
        "luecke" => "Ergänzen Sie die Lücke.",
        "auswahl" => "Wählen Sie die richtige Form.",
        "satzbau" => "Bringen Sie die Wörter in die richtige Reihenfolge.",
        "fehler" => "Markieren Sie den Fehler (mehrere Wörter: Umschalt-Klick oder Ziehen) und korrigieren Sie ihn – oder wählen Sie „Kein Fehler“.",
        "komma" => "Setzen Sie die fehlenden Kommas (zwischen die Wörter klicken). Manchmal ist kein Komma nötig.",
        _ => "Formen Sie den Satz um.",
    }
}

fn shuffled<T: Clone>(items: &[T]) -> Vec<T> {
    let mut v = items.to_vec();
    for i in (1..v.len()).rev() {
        v.swap(i, util::rand_below(i + 1));
    }
    v
}

/// Display instruction for an exercise.
pub fn instruction(ex: &Exercise) -> &str {
    if !ex.instruction.is_empty() {
        ex.instruction.as_str()
    } else if ex.kind == "umformen" {
        ex.task.as_str()
    } else {
        default_instruction(&ex.kind, ex.text.matches(GAP).count())
    }
}

/// Single-line summary of the exercise as shown, used to seed AI follow-ups.
pub fn task_text(ex: &Exercise) -> String {
    match ex.kind.as_str() {
        "luecke" => format!("Lücke: {}", ex.text),
        "auswahl" => format!("Auswahl ({}): {}", ex.options.join(" / "), ex.text),
        "satzbau" => format!("Satzbau: {} [{}] {}", ex.prefix, ex.tiles.join(" "), ex.suffix).replace("  ", " "),
        "fehler" => format!("Fehler finden: {}", ex.text),
        "komma" => format!("Kommas setzen: {}", comma_words(&ex.text).0.join(" ")),
        _ => format!("{} {}", ex.task, ex.source),
    }
}

/// Public exercise payload with solutions stripped.
pub fn public_json(ex: &Exercise) -> Value {
    let gaps = ex.text.matches(GAP).count();
    let mut v = json!({ "id": ex.id, "type": ex.kind, "instruction": instruction(ex) });
    match ex.kind.as_str() {
        "luecke" => {
            v["text"] = json!(ex.text);
            v["gaps"] = json!(gaps);
        }
        "auswahl" => {
            v["text"] = json!(ex.text);
            v["options"] = json!(shuffled(&ex.options));
        }
        "satzbau" => {
            // Shuffle until the tile order is not already a valid solution.
            let mut tiles = shuffled(&ex.tiles);
            for _ in 0..10 {
                let joined = tiles.join(" ");
                if !ex.solutions.iter().any(|s| sentence_tokens(s) == sentence_tokens(&joined)) {
                    break;
                }
                tiles = shuffled(&ex.tiles);
            }
            v["prefix"] = json!(ex.prefix);
            v["suffix"] = json!(ex.suffix);
            v["tiles"] = json!(tiles);
        }
        "fehler" => {
            v["text"] = json!(ex.text);
            v["words"] = json!(words(&ex.text));
        }
        "komma" => v["words"] = json!(comma_words(&ex.text).0),
        _ => {
            v["task"] = json!(ex.task);
            v["source"] = json!(ex.source);
        }
    }
    v
}

// ---------- grading ----------

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Richtig,
    Fast,
    Falsch,
}

#[derive(Debug)]
pub struct Graded {
    pub verdict: Verdict,
    /// Note shown for near-misses or partial answers.
    pub note: String,
    /// Model solution as a full sentence.
    pub solution: String,
    /// Additional accepted solutions.
    pub alternatives: Vec<String>,
    /// `luecke`: per-gap grading results.
    pub gaps: Vec<GapResult>,
    /// Wrong vs. expected snippets recorded for error history.
    pub wrong: String,
    pub right: String,
    /// True when the only mismatch is spelling/punctuation, not grammar.
    pub spelling_only: bool,
}

#[derive(Debug, Serialize)]
pub struct GapResult {
    pub given: String,
    pub expected: String,
    pub verdict: Verdict,
}

fn clean(s: &str) -> String {
    crate::text::squash_ws(&s.replace(['„', '“', '”', '»', '«'], "\"").replace(['‚', '‘', '’'], "'"))
}

fn translit(s: &str) -> String {
    s.to_lowercase().replace('ä', "ae").replace('ö', "oe").replace('ü', "ue").replace('ß', "ss")
}

fn translit_case(s: &str) -> String {
    s.replace('Ä', "Ae").replace('Ö', "Oe").replace('Ü', "Ue").replace('ä', "ae").replace('ö', "oe").replace('ü', "ue").replace('ß', "ss")
}

fn strip_punct(s: &str) -> String {
    words(&clean(s))
        .into_iter()
        .map(|w| w.trim_matches(|c: char| ".,;:!?\"'()–-…".contains(c)))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Adverbs that may open a clause after a comma or a new sentence alike ("…, trotzdem gingen wir" = "…. Trotzdem gingen wir").
/// Without "damit", "dadurch" etc.: those also introduce or announce subordinate clauses, which cannot stand alone.
const CLAUSE_OPENERS: [&str; 19] = [
    "trotzdem", "dennoch", "deshalb", "deswegen", "daher", "darum", "folglich", "somit", "demnach", "infolgedessen",
    "nichtsdestotrotz", "allerdings", "jedoch", "sonst", "andernfalls", "stattdessen", "außerdem", "dann", "danach",
];

/// Lowercases a clause opener after a sentence end, so both punctuations compare equal.
fn join_clauses(s: &str) -> String {
    let mut after_stop = false;
    let mut out: Vec<String> = Vec::new();
    for w in words(s) {
        let lower = lower_first(w);
        let opener = after_stop && CLAUSE_OPENERS.contains(&lower.trim_end_matches(|c: char| !c.is_alphanumeric()));
        after_stop = w.ends_with(['.', '!', '?']);
        out.push(if opener { lower } else { w.to_string() });
    }
    out.join(" ")
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_lowercase().chain(c).collect()).unwrap_or_default()
}

/// Compares `given` against `accepted`; `sentence` ignores outer punctuation and (unless `case_strict`) leading case.
fn compare_with(given: &str, accepted: &[String], sentence: bool, case_strict: bool) -> (Verdict, &'static str) {
    let prep = |s: &str| {
        if sentence {
            if case_strict { strip_punct(s) } else { lower_first(&strip_punct(&join_clauses(s))) }
        } else {
            clean(s)
        }
    };
    let g = prep(given);
    if g.is_empty() {
        return (Verdict::Falsch, "");
    }
    let acc: Vec<String> = accepted.iter().map(|a| prep(a)).collect();
    if acc.contains(&g) {
        (Verdict::Richtig, "")
    } else if !case_strict && acc.iter().any(|a| a.to_lowercase() == g.to_lowercase()) {
        (Verdict::Fast, "Fast richtig – achten Sie auf die Groß- und Kleinschreibung.")
    } else if acc.iter().any(|a| if case_strict { translit_case(a) == translit_case(&g) } else { translit(a) == translit(&g) }) {
        (Verdict::Fast, "Fast richtig – achten Sie auf Umlaute und ß.")
    } else {
        (Verdict::Falsch, "")
    }
}

fn compare(given: &str, accepted: &[String], sentence: bool) -> (Verdict, &'static str) {
    compare_with(given, accepted, sentence, false)
}

/// Tolerates one typo in a word copied from `source`, returning `(typed, meant)`.
/// Newly formed words stay strict because a single letter often carries grammar.
fn copy_typo(given: &str, accepted: &[String], source: &str) -> Option<(String, String)> {
    let tokens = |s: &str| lower_first(&strip_punct(s)).split_whitespace().map(str::to_string).collect::<Vec<_>>();
    let copied: HashSet<String> = tokens(source).iter().map(|w| w.to_lowercase()).collect();
    let given = tokens(given);
    accepted.iter().find_map(|a| {
        let a = tokens(a);
        if a.len() != given.len() {
            return None;
        }
        let mut diff = given.iter().zip(&a).filter(|(x, y)| x != y);
        let (typed, meant) = diff.next()?;
        let ok = diff.next().is_none()
            && copied.contains(&meant.to_lowercase())
            && !copied.contains(&typed.to_lowercase())
            && is_typo(typed, meant);
        ok.then(|| (typed.clone(), meant.clone()))
    })
}

/// Single edit (swap/delete/insert/sub), excluding short words, the last two letters
/// (case/plural endings), and vowel-for-vowel changes (ablaut/umlaut).
fn is_typo(typed: &str, meant: &str) -> bool {
    let t: Vec<char> = typed.chars().collect();
    let m: Vec<char> = meant.chars().collect();
    let n = m.len();
    let vowel = |c: char| "aeiouyäöü".contains(c.to_lowercase().next().unwrap_or(c));
    let vowels = |a: char, b: char| vowel(a) && vowel(b);
    let ending = |i: usize| i + 2 >= n;
    let i = t.iter().zip(&m).take_while(|(a, b)| a == b).count();
    if n < 5 || t == m {
        return false;
    }
    match t.len() as i64 - n as i64 {
        0 if t[i + 1..] == m[i + 1..] => !ending(i) && !vowels(t[i], m[i]),
        0 => i + 2 < n && t[i] == m[i + 1] && t[i + 1] == m[i] && t[i + 2..] == m[i + 2..] && !vowels(m[i], m[i + 1]),
        1 => t[i + 1..] == m[i..] && !ending(i),
        -1 => t[i..] == m[i + 1..] && !ending(i),
        _ => false,
    }
}

/// Compares a `luecke` gap; ignores first-letter capitalization on sentence-initial gaps (unless testing `gross-klein`).
fn compare_gap(given: &str, accepted: &[String], initial: bool, case_strict: bool) -> (Verdict, &'static str) {
    let res = compare_with(given, accepted, false, case_strict);
    if initial && !case_strict && res.0 == Verdict::Fast {
        let g = lower_first(&clean(given));
        if accepted.iter().any(|a| lower_first(&clean(a)) == g) {
            return (Verdict::Richtig, "");
        }
    }
    res
}

/// Fills gaps and strips parenthetical cues (`___ (cue)`) to form a clean sentence for display and AI checks.
pub(crate) fn fill_gaps_clean(text: &str, fills: &[&str]) -> String {
    let mut out = String::new();
    for (i, part) in text.split(GAP).enumerate() {
        let part = if i > 0 {
            let trimmed = part.trim_start();
            if let Some(rest) = trimmed.strip_prefix('(')
                && let Some(end) = rest.find(')')
            {
                &rest[end + 1..]
            } else {
                part
            }
        } else {
            part
        };
        out.push_str(part);
        if let Some(f) = fills.get(i) {
            out.push_str(f.trim());
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Extracts a `fehler` selection as `(start, len)` from `start`/`end` or single `pick`.
pub fn selection(text: &str, response: &Value) -> Option<(usize, usize)> {
    let n = words(text).len();
    let start = response["start"].as_u64().or(response["pick"].as_u64())? as usize;
    let end = response["end"].as_u64().map_or(start, |e| e as usize);
    let (a, b) = (start.min(end), start.max(end).min(n.saturating_sub(1)));
    (a < n).then_some((a, b - a + 1))
}

pub(crate) fn replace_span(text: &str, span: (usize, usize), replacement: &str) -> String {
    let ws = words(text);
    let (start, len) = span;
    let first = ws[start];
    let last = ws[start + len - 1];
    let lead: String = first.chars().take_while(|c| !c.is_alphanumeric()).collect();
    let trail: String = last.chars().rev().take_while(|c| !c.is_alphanumeric()).collect::<Vec<_>>().into_iter().rev().collect();
    let mut out: Vec<String> = ws[..start].iter().map(|s| s.to_string()).collect();
    out.push(format!("{lead}{replacement}{trail}"));
    out.extend(ws[start + len..].iter().map(|s| s.to_string()));
    out.join(" ")
}

fn typo_note(typed: &str, meant: &str) -> String {
    format!("Ein Tippfehler: „{typed}“ statt „{meant}“.")
}

pub fn grade(ex: &Exercise, response: &Value) -> Graded {
    grade_with_alternatives(ex, response, &[])
}

/// Grades an exercise, also accepting previously learner/AI-approved `extra` alternatives (`bank_alternatives`).
pub fn grade_with_alternatives(ex: &Exercise, response: &Value, extra: &[String]) -> Graded {
    let case_strict = ex.item == "gross-klein";
    let mut g = Graded {
        verdict: Verdict::Falsch,
        note: String::new(),
        solution: String::new(),
        alternatives: Vec::new(),
        gaps: Vec::new(),
        wrong: String::new(),
        right: String::new(),
        spelling_only: false,
    };
    match ex.kind.as_str() {
        "luecke" => {
            let given: Vec<String> = response["gaps"]
                .as_array()
                .map(|a| a.iter().map(|v| v.as_str().unwrap_or_default().to_string()).collect())
                .unwrap_or_default();
            let mut worst = Verdict::Richtig;
            let starts_with_gap = ex.text.trim_start().starts_with(GAP) && !case_strict;
            for (i, accepted) in ex.answers.iter().enumerate() {
                let given_i = given.get(i).cloned().unwrap_or_default();
                let (v, note) = compare_gap(&given_i, accepted, i == 0 && starts_with_gap, case_strict);
                if v != Verdict::Richtig && g.note.is_empty() {
                    g.note = note.to_string();
                }
                worst = match (worst, v) {
                    (Verdict::Falsch, _) | (_, Verdict::Falsch) => Verdict::Falsch,
                    (Verdict::Fast, _) | (_, Verdict::Fast) => Verdict::Fast,
                    _ => Verdict::Richtig,
                };
                if v != Verdict::Richtig {
                    g.wrong.push_str(&format!("{} ", given_i.trim()));
                    g.right.push_str(&format!("{} ", accepted[0]));
                }
                g.gaps.push(GapResult { given: given_i, expected: accepted[0].clone(), verdict: v });
            }
            g.verdict = worst;
            if g.verdict != Verdict::Richtig && !extra.is_empty() {
                let matched_alt = extra.iter().any(|alt| {
                    let parts: Vec<String> = alt.split(" | ").map(|s| s.trim().to_string()).collect();
                    parts.len() == ex.answers.len()
                        && parts.iter().enumerate().all(|(i, expected)| {
                            let given_i = given.get(i).map(String::as_str).unwrap_or_default();
                            compare_gap(given_i, std::slice::from_ref(expected), i == 0 && starts_with_gap, case_strict).0 == Verdict::Richtig
                        })
                });
                if matched_alt {
                    g.verdict = Verdict::Richtig;
                    g.note.clear();
                    g.wrong.clear();
                    g.right.clear();
                    for gap in &mut g.gaps {
                        gap.verdict = Verdict::Richtig;
                    }
                }
            }
            let firsts: Vec<&str> = ex.answers.iter().map(|a| a[0].as_str()).collect();
            g.solution = fill_gaps_clean(&ex.text, &firsts);
        }
        "auswahl" => {
            let choice = response["choice"].as_str().unwrap_or_default();
            g.verdict = if choice == ex.answer { Verdict::Richtig } else { Verdict::Falsch };
            g.solution = fill_gaps_clean(&ex.text, &[&ex.answer]);
            g.wrong = choice.to_string();
            g.right = ex.answer.clone();
        }
        "satzbau" => {
            let order: Vec<String> = response["order"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let given = order.join(" ");
            let ok = ex.solutions.iter().any(|s| sentence_tokens(s) == sentence_tokens(&given));
            g.verdict = if ok { Verdict::Richtig } else { Verdict::Falsch };
            let full = |s: &str| {
                let joined = format!("{} {} {}", ex.prefix, s, ex.suffix);
                [" .", " ?", " !", " ,"].iter().fold(joined.trim().to_string(), |acc, p| acc.replace(p, &p[1..]))
            };
            g.solution = full(&ex.solutions[0]);
            g.alternatives = ex.solutions[1..].iter().map(|s| full(s)).collect();
            g.wrong = given;
            g.right = ex.solutions[0].clone();
        }
        "fehler" => {
            // Splice the fix into the selected span and grade the resulting sentence.
            let selection = selection(&ex.text, response);
            let fix = response["fix"].as_str().unwrap_or_default();
            let result = selection.map(|sel| replace_span(&ex.text, sel, fix));
            match &ex.wrong {
                None => {
                    g.solution = ex.text.clone();
                    let unchanged = result.as_ref().is_none_or(|r| compare(r, std::slice::from_ref(&ex.text), true).0 == Verdict::Richtig);
                    if unchanged {
                        g.verdict = Verdict::Richtig;
                    } else {
                        g.note = "Der Satz war korrekt – hier gab es nichts zu verbessern.".into();
                        g.wrong = result.unwrap_or_default();
                        g.right = ex.text.clone();
                    }
                }
                Some(wrong) => {
                    let span = find_span(&ex.text, wrong).unwrap_or((0, 1));
                    g.solution = replace_span(&ex.text, span, &ex.correct[0]);
                    g.wrong = wrong.clone();
                    g.right = ex.correct[0].clone();
                    match (selection, result) {
                        (Some(sel), Some(result)) => {
                            let accepted: Vec<String> = ex.correct.iter().map(|c| replace_span(&ex.text, span, c)).collect();
                            let (v, note) = compare_with(&result, &accepted, true, case_strict);
                            let typo = (v == Verdict::Falsch).then(|| copy_typo(&result, &accepted, &ex.text)).flatten();
                            let (v, note) = match &typo {
                                Some((typed, meant)) => (Verdict::Richtig, typo_note(typed, meant)),
                                None => (v, note.to_string()),
                            };
                            let overlaps = sel.0 < span.0 + span.1 && span.0 < sel.0 + sel.1;
                            g.verdict = v;
                            g.note = match v {
                                Verdict::Falsch if !overlaps => "Der Fehler steckt an einer anderen Stelle.".into(),
                                Verdict::Falsch => "Richtige Stelle – aber so stimmt der Satz noch nicht. Gehören weitere Wörter dazu? \
                                                    Mit Umschalt-Klick oder Ziehen lassen sich mehrere Wörter markieren."
                                    .into(),
                                _ => note,
                            };
                            if v == Verdict::Fast {
                                g.wrong = fix.to_string();
                            }
                        }
                        _ => g.note = "Der Satz enthält einen Fehler.".into(),
                    }
                }
            }
        }
        "komma" => {
            let (ws, expected) = comma_words(&ex.text);
            let mut given: Vec<usize> =
                response["commas"].as_array().map(|a| a.iter().filter_map(|v| v.as_u64().map(|n| n as usize)).collect()).unwrap_or_default();
            given.sort_unstable();
            given.dedup();
            let missing = expected.iter().filter(|i| !given.contains(i)).count();
            let extra = given.iter().filter(|i| !expected.contains(i)).count();
            g.verdict = if missing + extra == 0 { Verdict::Richtig } else { Verdict::Falsch };
            g.note = match (missing, extra) {
                (0, 0) => String::new(),
                (m, 0) => format!("Fehlende Kommas: {m}."),
                (0, e) => format!("Überflüssige Kommas: {e}."),
                (m, e) => format!("Fehlende Kommas: {m}, überflüssige Kommas: {e}."),
            };
            g.solution = ex.text.clone();
            g.wrong = ws.iter().enumerate().map(|(i, w)| if given.contains(&i) { format!("{w},") } else { w.clone() }).collect::<Vec<_>>().join(" ");
            g.right = ex.text.clone();
        }
        _ => {
            let text = response["text"].as_str().unwrap_or_default();
            let (mut v, mut note) = compare_with(text, &ex.solutions, true, case_strict);
            if v != Verdict::Richtig && !extra.is_empty() && compare_with(text, extra, true, case_strict).0 == Verdict::Richtig {
                v = Verdict::Richtig;
                note = "";
            }
            let typo = (v == Verdict::Falsch).then(|| copy_typo(text, &ex.solutions, &ex.source)).flatten();
            (g.verdict, g.note) = match &typo {
                Some((typed, meant)) => (Verdict::Richtig, typo_note(typed, meant)),
                None => (v, note.to_string()),
            };
            g.solution = ex.solutions[0].clone();
            g.alternatives = ex.solutions[1..].to_vec();
            g.wrong = text.to_string();
            g.right = ex.solutions[0].clone();
        }
    }
    g.spelling_only = g.verdict == Verdict::Fast;
    g.wrong = g.wrong.trim().to_string();
    g.right = g.right.trim().to_string();
    g
}

/// Returns the cue text if a `luecke` gap offers slash-separated choices (`___ (a/b)`),
/// which should be an `auswahl` exercise instead of a typed fill-in-the-blank.
pub(crate) fn choice_parenthetical_cue(text: &str) -> Option<String> {
    let mut s = text;
    while let Some(i) = s.find(GAP) {
        s = &s[i + GAP.len()..];
        let t = s.trim_start();
        if let Some(rest) = t.strip_prefix('(')
            && let Some(end) = rest.find(')')
        {
            let cue = rest[..end].trim();
            if cue.contains('/') {
                return Some(cue.to_string());
            }
            s = &rest[end + 1..];
        }
    }
    None
}

/// Checks whether any answer (`len >= min_chars`) leaks elsewhere in `text`, ignoring
/// gaps and their immediate parenthetical hints.
pub(crate) fn answer_elsewhere<'a>(text: &str, answers: impl IntoIterator<Item = &'a String>, min_chars: usize) -> Option<&'a String> {
    let mut rest = String::new();
    let mut s = text;
    while let Some(i) = s.find(GAP) {
        rest.push_str(&s[..i]);
        rest.push(' ');
        s = &s[i + GAP.len()..];
        let t = s.trim_start();
        if let Some(j) = t.strip_prefix('(').and_then(|t| t.find(')')) {
            s = &t[j + 2..];
        }
    }
    rest.push_str(s);
    let hay = crate::text::word_tokens(&rest);
    answers.into_iter().find(|a| {
        let p = crate::text::word_tokens(a);
        a.chars().count() >= min_chars && !p.is_empty() && hay.windows(p.len()).any(|w| w == &p[..])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(json: Value) -> Exercise {
        serde_json::from_value(json).unwrap()
    }

    fn similarity(a: &str, b: &str) -> f64 {
        let (x, y): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
        let mut lcs = vec![vec![0usize; y.len() + 1]; x.len() + 1];
        for i in (0..x.len()).rev() {
            for j in (0..y.len()).rev() {
                lcs[i][j] = if x[i] == y[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
            }
        }
        2.0 * lcs[0][0] as f64 / (x.len() + y.len()).max(1) as f64
    }

    fn norm(s: &str) -> String {
        let mut out = String::new();
        let mut depth = 0;
        for c in s.chars() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ if depth > 0 => {}
                c if c.is_alphanumeric() => out.extend(c.to_lowercase()),
                _ => out.push(' '),
            }
        }
        crate::text::squash_ws(&out)
    }

    #[test]
    fn clause_openers_after_comma_or_full_stop() {
        let e = ex(json!({ "id": "t", "item": "konzessiv", "type": "umformen", "task": "Formulieren Sie mit „trotzdem“.",
            "source": "Obwohl es regnete, gingen wir spazieren.", "solutions": ["Es regnete, trotzdem gingen wir spazieren."], "explanation": "" }));
        let verdict = |t: &str| grade(&e, &json!({ "text": t })).verdict;
        assert_eq!(verdict("Es regnete. Trotzdem gingen wir spazieren."), Verdict::Richtig);
        assert_eq!(verdict("Es regnete; trotzdem gingen wir spazieren."), Verdict::Richtig);
        // Capitalised after a comma stays a capitalisation slip; word order still counts.
        assert_eq!(verdict("Es regnete, Trotzdem gingen wir spazieren."), Verdict::Fast);
        assert_eq!(verdict("Es regnete. Trotzdem wir gingen spazieren."), Verdict::Falsch);
        // A subordinate clause does not become a sentence of its own.
        let damit = ex(json!({ "id": "t2", "item": "final", "type": "umformen", "task": "Verbinden Sie mit „damit“.", "source": "",
            "solutions": ["Ich erkläre es dir, damit du es verstehst."], "explanation": "" }));
        assert_eq!(grade(&damit, &json!({ "text": "Ich erkläre es dir. Damit du es verstehst." })).verdict, Verdict::Fast);
    }

    /// Loads the exercise bank once and validates schema, topic depth, leakage, rule copies, and duplicates.
    #[test]
    fn bank_data_is_valid() {
        const MIN_PER_TOPIC: usize = 10;
        let cur = Curriculum::load().unwrap();
        let (bank, problems) = Bank::load(Path::new("data/uebungen"), &cur).unwrap();
        assert!(problems.is_empty(), "Probleme in der Übungsbank:\n{}", problems.join("\n"));
        assert!(!bank.exercises.is_empty());

        let thin: Vec<String> = cur
            .items
            .iter()
            .filter(|i| bank.count(&i.id) < MIN_PER_TOPIC)
            .map(|i| format!("{} ({}/{MIN_PER_TOPIC})", i.id, bank.count(&i.id)))
            .collect();
        assert!(thin.is_empty(), "Themen mit zu wenigen Übungen: {}", thin.join(", "));

        let (mut sentences, mut copies, mut leaks, mut choice_gaps) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for ex in &bank.exercises {
            if ex.kind == "luecke"
                && let Some(cue) = choice_parenthetical_cue(&ex.text)
            {
                choice_gaps.push(format!("{}: ({cue}) in „{}“ – sollte auswahl sein", ex.id, ex.text));
            }
            let g = grade(ex, &json!({}));
            if ex.kind != "komma" {
                let s = norm(&g.solution);
                let n = s.split(' ').count();
                sentences.push((ex.id.as_str(), s, n));
            }
            let item = cur.get(&ex.item).unwrap();
            let examples: Vec<String> = item.examples.iter().map(|e| norm(e)).collect();
            let rule = norm(&item.rule);
            let mut cands = vec![g.solution];
            cands.extend(g.alternatives);
            if !ex.source.is_empty() {
                cands.push(ex.source.clone());
            }
            for c in cands.iter().map(|c| norm(c)) {
                if examples.iter().any(|e| similarity(&c, e) >= 0.8) || (c.split(' ').count() >= 4 && rule.contains(&c)) {
                    copies.push(format!("{}: {c}", ex.id));
                    break;
                }
            }
            let leak = match ex.kind.as_str() {
                "luecke" => ex.answers.iter().find_map(|gap| answer_elsewhere(&ex.text, gap, 4)),
                "auswahl" => answer_elsewhere(&ex.text, [&ex.answer], 4),
                _ => None,
            };
            if let Some(a) = leak {
                leaks.push(format!("{}: „{a}“ steht schon im Satz – {}", ex.id, ex.text));
            }
        }
        let mut dups = Vec::new();
        for (i, (a_id, a, na)) in sentences.iter().enumerate() {
            for (b_id, b, nb) in &sentences[i + 1..] {
                let (short, long) = (*na.min(nb), *na.max(nb));
                if 3 * short >= 2 * long && similarity(a, b) >= 0.8 {
                    dups.push(format!("{a_id} ≈ {b_id}: {a} | {b}"));
                }
            }
        }
        assert!(dups.is_empty(), "{} Übungen wiederholen einander:\n{}", dups.len(), dups.join("\n"));
        assert!(copies.is_empty(), "{} Übungen wiederholen Beispiele/Regeltext:\n{}", copies.len(), copies.join("\n"));
        assert!(leaks.is_empty(), "{} Lücken verraten ihre Lösung:\n{}", leaks.len(), leaks.join("\n"));
        assert!(choice_gaps.is_empty(), "{} Lücken geben Auswahl per Schrägstrich vor:\n{}", choice_gaps.len(), choice_gaps.join("\n"));
    }

    #[test]
    fn grading_and_validation() {
        // Gap leakage helper ignores gaps and their immediate hints.
        let leaks = |text: &str, answer: &str| answer_elsewhere(text, [&answer.to_string()], 1).is_some();
        assert!(leaks("Auf ihn kann man sich verlassen – ich verlasse mich ___ dich.", "auf"));
        assert!(!leaks("Hast du ___ (mein) Schlüssel gesehen?", "mein"));
        assert!(!leaks("Ich warte darauf ___ dich.", "auf"));

        // `luecke`: exact, near-miss, parenthetical cue stripping, sentence-initial case, `gross-klein`, alternatives.
        let e = ex(json!({"id": "t1", "item": "kasus-artikel", "type": "luecke", "text": "Ich habe ___ Ausweis und ___ Pass.",
            "answers": [["meinen"], ["meinen"]], "explanation": "x"}));
        assert_eq!(grade(&e, &json!({"gaps": ["meinen", "meinen"]})).verdict, Verdict::Richtig);
        assert_eq!(grade(&e, &json!({"gaps": ["Meinen", "meinen"]})).verdict, Verdict::Fast);
        let g = grade(&e, &json!({"gaps": ["mein", "meinen"]}));
        assert_eq!((g.verdict, g.solution.as_str()), (Verdict::Falsch, "Ich habe meinen Ausweis und meinen Pass."));
        let uml = ex(json!({"id": "t2", "item": "genus", "type": "luecke", "text": "Das ist ___.", "answers": [["schön"]], "explanation": "x"}));
        assert_eq!(grade(&uml, &json!({"gaps": ["schoen"]})).verdict, Verdict::Fast);
        let cue = ex(json!({"id": "t2b", "item": "adjektivdeklination", "type": "luecke",
            "text": "Nach einem ___ (anstrengend) Arbeitstag freue ich mich auf ___ (= Feierabend).",
            "answers": [["anstrengenden"], ["den Feierabend"]], "explanation": "x"}));
        assert_eq!(
            grade(&cue, &json!({"gaps": ["anstrengenden", "den Feierabend"]})).solution,
            "Nach einem anstrengenden Arbeitstag freue ich mich auf den Feierabend."
        );
        let init = ex(json!({"id": "t2c", "item": "konditional", "type": "luecke",
            "text": "___ du Hilfe brauchst, ruf mich an.", "answers": [["Falls", "Wenn"]], "explanation": "x"}));
        assert_eq!(grade(&init, &json!({"gaps": ["falls"]})).verdict, Verdict::Richtig);
        assert_eq!(grade(&init, &json!({"gaps": ["fALLS"]})).verdict, Verdict::Fast);
        let gk_gap = ex(json!({"id": "t2d", "item": "gross-klein", "type": "luecke", "text": "___ Lesen macht Spaß.", "answers": [["Das"]], "explanation": "x"}));
        assert_eq!(grade(&gk_gap, &json!({"gaps": ["das"]})).verdict, Verdict::Falsch);
        let gk_err = ex(json!({"id": "gk1", "item": "gross-klein", "type": "fehler",
            "text": "Er hat heute etwas gutes erlebt.", "wrong": "gutes", "correct": ["Gutes"], "explanation": "x"}));
        assert_eq!(grade(&gk_err, &json!({"start": 4, "end": 4, "fix": "gutes"})).verdict, Verdict::Falsch);
        assert_eq!(grade(&gk_err, &json!({"start": 4, "end": 4, "fix": "Gutes"})).verdict, Verdict::Richtig);

        let multi = ex(json!({"id": "l1", "item": "konjunktiv2", "type": "luecke",
            "text": "Wenn ich Zeit ___, ___ ich mit.", "answers": [["hätte"], ["käme"]], "explanation": "x"}));
        assert_eq!(grade(&multi, &json!({"gaps": ["hätte", "ginge"]})).verdict, Verdict::Falsch);
        assert_eq!(grade_with_alternatives(&multi, &json!({"gaps": ["hätte", "ginge"]}), &["hätte | ginge".into()]).verdict, Verdict::Richtig);

        // `umformen`: lenient punctuation, stored alternatives, and single copy-typo tolerance only in copied words.
        let umf = ex(json!({"id": "t5", "item": "passiv-grundformen", "type": "umformen", "task": "Passiv", "source": "Man baut die Brücke.",
            "solutions": ["Die Brücke wird gebaut."], "explanation": "x"}));
        assert_eq!(grade(&umf, &json!({"text": "die Brücke wird gebaut"})).verdict, Verdict::Richtig);
        assert_eq!(grade(&umf, &json!({"text": "Die Bruecke wird gebaut."})).verdict, Verdict::Fast);
        assert_eq!(grade(&umf, &json!({"text": "Die Brücke wurde gebaut."})).verdict, Verdict::Falsch);
        assert_eq!(grade_with_alternatives(&umf, &json!({"text": "Es wird die Brücke gebaut."}), &["Es wird die Brücke gebaut.".into()]).verdict, Verdict::Richtig);

        let typo_ex = ex(json!({"id": "t9", "item": "konj2-vergangenheit", "type": "umformen", "task": "Irrealer Bedingungssatz.",
            "source": "Ich hatte keinen Schirm dabei, deshalb bin ich nass geworden.",
            "solutions": ["Wenn ich einen Schirm dabeigehabt hätte, wäre ich nicht nass geworden."], "explanation": "x"}));
        let g_typo = grade(&typo_ex, &json!({ "text": "Wenn ich einen Schrim dabeigehabt hätte, wäre ich nicht nass geworden." }));
        assert_eq!((g_typo.verdict, g_typo.note.as_str()), (Verdict::Richtig, "Ein Tippfehler: „Schrim“ statt „Schirm“."));
        assert_eq!(grade(&typo_ex, &json!({ "text": "Wenn ich einen Schirm dabelgehabt hätte, wäre ich nicht nass geworden." })).verdict, Verdict::Falsch);
        assert!(!is_typo("wurden", "worden") && !is_typo("einem", "einen") && !is_typo("Kindern", "Kinder"));
        assert!(is_typo("Schrim", "Schirm") && !is_typo("Hsau", "Haus"));

        // `satzbau`, `fehler` (single/multi-word/no-error + copy-typo), and `komma`.
        let sb = ex(json!({"id": "t3", "item": "verbalkomplex-nebensatz", "type": "satzbau", "prefix": "Ich weiß nicht,",
            "tiles": ["ob", "er", "es", "wird", "schaffen", "können"], "suffix": ".",
            "solutions": ["ob er es wird schaffen können"], "explanation": "x"}));
        assert_eq!(grade(&sb, &json!({"order": ["ob", "er", "es", "wird", "schaffen", "können"]})).verdict, Verdict::Richtig);
        assert_eq!(grade(&sb, &json!({"order": ["ob", "er", "es", "schaffen", "können", "wird"]})).verdict, Verdict::Falsch);
        assert_eq!(grade(&sb, &json!({})).solution, "Ich weiß nicht, ob er es wird schaffen können.");

        let f_multi = ex(json!({"id": "t8", "item": "zu-infinitiv", "type": "fehler", "text": "Ich habe vergessen, die Heizung zu ausschalten.",
            "wrong": "zu ausschalten", "correct": ["auszuschalten"], "explanation": "x"}));
        assert_eq!(grade(&f_multi, &json!({"start": 5, "end": 6, "fix": "auszuschalten"})).verdict, Verdict::Richtig);
        assert_eq!(grade(&f_multi, &json!({"start": 3, "end": 6, "fix": "die Hezung auszuschalten"})).verdict, Verdict::Richtig);
        assert_eq!(grade(&f_multi, &json!({"start": 3, "end": 6, "fix": "die Heizung auszuschlaten"})).verdict, Verdict::Falsch);
        assert!(grade(&f_multi, &json!({"start": 6, "end": 6, "fix": "auszuschalten"})).note.contains("weitere Wörter"));
        let f_ok = ex(json!({"id": "t9b", "item": "zu-infinitiv", "type": "fehler", "text": "Er versucht zu helfen.", "wrong": null, "explanation": "x"}));
        assert_eq!(grade(&f_ok, &json!({"start": 1, "end": 1, "fix": "versucht"})).verdict, Verdict::Richtig);
        assert_eq!(grade(&f_ok, &json!({"start": 1, "end": 1, "fix": "versuchte"})).verdict, Verdict::Falsch);

        let k = ex(json!({"id": "t6", "item": "kommasetzung", "type": "komma",
            "text": "Ich weiß, dass du recht hast, aber ich bleibe.", "explanation": "x"}));
        assert_eq!(public_json(&k)["words"][1], "weiß");
        assert_eq!(grade(&k, &json!({"commas": [1, 5]})).verdict, Verdict::Richtig);
        assert_eq!(grade(&k, &json!({"commas": [1, 3]})).note, "Fehlende Kommas: 1, überflüssige Kommas: 1.");

        // Broken exercises fail validation.
        let cur = Curriculum::load().unwrap();
        assert!(validate(&ex(json!({"id": "b", "item": "kasus-artikel", "type": "satzbau", "tiles": ["a", "b", "c"], "solutions": ["a b d"], "explanation": "x"})), &cur).is_err());
        assert!(validate(&ex(json!({"id": "b", "item": "kasus-artikel", "type": "fehler", "text": "Ich sehe ihn und ihn.", "wrong": "ihn", "correct": ["sie"], "explanation": "x"})), &cur).is_err());
    }
}
