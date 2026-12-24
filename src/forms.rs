//! Forms: word-level facts (verb forms, gender/plural, fixed prepositions, phrases) with
//! per-item FSRS scheduling, loaded from `data/formen/*.json`.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::curriculum::Curriculum;

pub const KINDS: [&str; 4] = ["verb", "nomen", "rektion", "satz"];

/// One form list loaded from a JSON file, linked to a grammar topic.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormSet {
    pub set: String,
    pub title: String,
    /// verb | nomen | rektion | satz
    pub kind: String,
    /// Curriculum topic id from `data/grammar.json`.
    pub item: String,
    /// Group heading in the overview (e.g. "Verben").
    #[serde(default)]
    pub gruppe: String,
    pub forms: Vec<Form>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Form {
    pub id: String,
    // verb
    pub inf: String,
    pub praet: String,
    pub part: String,
    /// "hat", "ist", or "hat/ist".
    pub aux: String,
    // noun
    pub art: String,
    pub wort: String,
    /// Plural without article ("-" = no common plural).
    pub plural: String,
    // rektion/satz: headword, cloze sentence (`___`), and accepted answers
    pub stichwort: String,
    pub satz: String,
    pub antworten: Vec<String>,
    /// Short note shown after answering.
    pub hinweis: String,
    /// Cue shown above the cloze sentence (concise German paraphrase or English meaning).
    pub englisch: String,
    /// Populated on load.
    #[serde(skip_deserializing)]
    pub set: String,
    #[serde(skip_deserializing)]
    pub kind: String,
    /// Automatic phrase card (see `phrases.rs`).
    #[serde(skip_deserializing)]
    pub auto: bool,
    /// Grammar topic override (empty inherits the list's topic).
    pub item: String,
}

impl Form {
    /// Short display label (e.g. "nehmen", "der See", "warten auf").
    pub fn label(&self) -> String {
        match self.kind.as_str() {
            "verb" => self.inf.clone(),
            "nomen" if self.hinweis.is_empty() => format!("{} {}", self.art, self.wort),
            "nomen" => format!("{} {} ({})", self.art, self.wort, self.hinweis),
            _ if self.hinweis.is_empty() => self.stichwort.clone(),
            _ => self.hinweis.clone(),
        }
    }
}

pub struct Forms {
    pub sets: Vec<FormSet>,
    pub all: Vec<Form>,
    index: HashMap<String, usize>,
    /// Verbs/nouns: lowercase word form -> matching form ids for answer crediting.
    by_word: HashMap<String, Vec<String>>,
    /// Prepositions/phrases: `(form_id, stem, whole_word_only, accepted_answers)`.
    keys: Vec<(String, String, bool, Vec<String>)>,
}

/// Virtual set id for personal vocabulary/custom cards.
pub const VOCAB_SET: &str = "wortschatz";

/// Converts active personal vocabulary rows into `Form` items without cloning static form lists.
pub fn personal_forms(vocab: &[crate::db::Vocab]) -> Vec<Form> {
    vocab.iter().map(vocab_to_form).collect()
}

pub fn vocab_to_form(v: &crate::db::Vocab) -> Form {
    Form {
        id: format!("{VOCAB_SET}:{}", v.id),
        stichwort: v.de.clone(),
        satz: v.satz.clone(),
        antworten: v.antworten.clone(),
        hinweis: v.hinweis.clone(),
        englisch: v.en.clone(),
        auto: v.auto_at.is_some(),
        set: VOCAB_SET.into(),
        kind: "satz".into(),
        item: VOCAB_SET.into(),
        ..Form::default()
    }
}

pub fn personal_set() -> FormSet {
    FormSet {
        set: VOCAB_SET.into(),
        title: "Eigene Karten".into(),
        kind: "satz".into(),
        item: VOCAB_SET.into(),
        gruppe: "Wendungen und Wortschatz".into(),
        forms: Vec::new(),
    }
}

fn words(text: &str) -> Vec<String> {
    crate::text::word_tokens(text)
}

/// Extracts the headword stem and whether it must match as a whole word (short prepositions).
fn stem(stichwort: &str) -> (String, bool) {
    const SKIP: [&str; 12] = ["sich", "eine", "ein", "einen", "zur", "zum", "in", "zu", "unter", "die", "der", "das"];
    let head = stichwort.split(" (").next().unwrap_or(stichwort);
    let word = head.split(' ').find(|w| !SKIP.contains(&w.to_lowercase().as_str())).unwrap_or(head);
    let lower = word.to_lowercase();
    let short = lower.chars().count() <= 4;
    if word.starts_with(char::is_lowercase) && !short {
        (lower.strip_suffix("en").or_else(|| lower.strip_suffix('n')).unwrap_or(&lower).to_string(), false)
    } else {
        (lower, short)
    }
}

/// Preposition and case of a fixed expression, read from its note ("neidisch auf + Akk" -> `("auf", "Akk")`).
fn prep_case(f: &Form) -> Option<(&str, &str)> {
    let (left, right) = f.hinweis.split_once(" + ")?;
    let case = ["Akk", "Dat"].into_iter().find(|c| right.starts_with(c))?;
    Some((left.split_whitespace().last()?, case))
}

/// Fixed forms with two gaps test preposition + case (`___ ___ (der) Bus` -> `auf | den`).
pub const PREP_CASE_GAPS: usize = 2;

fn validate(set: &FormSet, f: &Form) -> Result<(), String> {
    let filled = |s: &str| !s.trim().is_empty();
    let gaps = f.satz.matches("___").count();
    // Every accepted answer must fill every gap (`a | b` for two gaps).
    let slots_ok = || !f.antworten.is_empty() && f.antworten.iter().all(|a| a.split('|').count() == gaps && a.split('|').all(filled));
    match set.kind.as_str() {
        "verb" if filled(&f.inf) && filled(&f.praet) && filled(&f.part) && ["hat", "ist", "hat/ist"].contains(&f.aux.as_str()) => Ok(()),
        "nomen" if ["der", "die", "das"].contains(&f.art.as_str()) && filled(&f.wort) && filled(&f.plural) => Ok(()),
        "rektion" | "satz" if filled(&f.stichwort) && (1..=PREP_CASE_GAPS).contains(&gaps) && slots_ok() => Ok(()),
        kind if !KINDS.contains(&kind) => Err(format!("unbekannte Art '{kind}'")),
        _ => Err(format!("Form '{}' unvollständig für Art '{}'", f.id, set.kind)),
    }
}

impl Forms {
    /// Headwords of the other fixed expressions with the same preposition: `(same case, other case)`.
    fn case_neighbours<'a>(&'a self, f: &'a Form) -> Option<(&'a str, &'a str, Vec<&'a str>, Vec<&'a str>)> {
        let (prep, case) = prep_case(f).filter(|_| f.kind == "rektion")?;
        let (mut same, mut other) = (Vec::new(), Vec::new());
        for x in self.all.iter().filter(|x| x.kind == "rektion" && x.id != f.id) {
            if let Some((p, c)) = prep_case(x)
                && p == prep
            {
                let word = x.stichwort.split(" (").next().unwrap_or(&x.stichwort);
                let list = if c == case { &mut same } else { &mut other };
                if !list.contains(&word) {
                    list.push(word);
                }
            }
        }
        Some((prep, case, same, other))
    }

    /// One line for a right preposition with the wrong case: which fixed expressions share this case and
    /// which take the other one, so the learner sees the pattern instead of one more isolated fact.
    pub fn case_contrast(&self, f: &Form) -> Option<String> {
        let (prep, case, same, other) = self.case_neighbours(f)?;
        let quote = |words: &[&str]| words.iter().take(3).map(|w| format!("„{w}“")).collect::<Vec<_>>().join(", ");
        let other_case = if case == "Akk" { "Dat" } else { "Akk" };
        let name = |c: &str| if c == "Akk" { "Akkusativ" } else { "Dativ" };
        let (long, other_long) = (name(case), name(other_case));
        let two_way = ["an", "auf", "in", "über", "unter", "vor"].contains(&prep);
        match (same.len(), other.len()) {
            _ if !two_way => Some(format!("„{prep}“ steht immer mit {long}.")),
            (0..=1, 0) => None,
            (_, 0) => Some(format!("Feste Verbindungen mit „{prep}“ haben fast immer {long}, z. B. {}.", quote(&same))),
            (s, o) if s >= 5 * o => {
                Some(format!("Feste Verbindungen mit „{prep}“ haben fast immer {long}; Ausnahmen mit {other_long}: {}.", quote(&other)))
            }
            (s, o) if o >= 5 * s.max(1) => Some(format!(
                "Eine Ausnahme: Feste Verbindungen mit „{prep}“ haben sonst fast immer {other_long}, z. B. {}.",
                quote(&other)
            )),
            _ => Some(format!("{prep} + {case} wie {} – aber {prep} + {other_case} bei {}.", quote(&same), quote(&other))),
        }
    }

    /// The same neighbours as evidence for a Hartnäckig round (English, for the prompt).
    pub fn case_evidence(&self, f: &Form) -> Option<String> {
        let (prep, case, _, other) = self.case_neighbours(f)?;
        let other_case = if case == "Akk" { "Dat" } else { "Akk" };
        (!other.is_empty())
            .then(|| format!("Same preposition with the other case ({prep} + {other_case}): {}", other.iter().take(6).copied().collect::<Vec<_>>().join(", ")))
    }

    pub fn load(dir: &Path, cur: &Curriculum) -> Result<(Self, Vec<String>)> {
        let mut files: Vec<_> = match std::fs::read_dir(dir) {
            Ok(rd) => rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "json")).collect(),
            Err(_) => Vec::new(),
        };
        files.sort();
        let (mut sets, mut all, mut problems, mut seen) = (Vec::new(), Vec::new(), Vec::new(), HashSet::new());
        for file in files {
            let raw = std::fs::read_to_string(&file).with_context(|| format!("{}", file.display()))?;
            let set: FormSet = match serde_json::from_str(&raw) {
                Ok(s) => s,
                Err(e) => {
                    problems.push(format!("{}: {e}", file.display()));
                    continue;
                }
            };
            if cur.get(&set.item).is_none() {
                problems.push(format!("{}: unbekanntes Grammatikthema '{}'", set.set, set.item));
                continue;
            }
            for f in &set.forms {
                let id = format!("{}:{}", set.set, f.id);
                if !seen.insert(id.clone()) {
                    problems.push(format!("{}: doppelte id '{}'", set.set, f.id));
                } else if let Err(e) = validate(&set, f) {
                    problems.push(format!("{}: {e}", set.set));
                } else if !f.item.is_empty() && cur.get(&f.item).is_none() {
                    problems.push(format!("{}: unbekanntes Grammatikthema '{}' bei '{}'", set.set, f.item, f.id));
                } else {
                    let item = if f.item.is_empty() { set.item.clone() } else { f.item.clone() };
                    all.push(Form { id, set: set.set.clone(), kind: set.kind.clone(), item, ..f.clone() });
                }
            }
            sets.push(set);
        }
        // Fixed group display order; largest lists first within each group.
        const GROUPS: [&str; 5] = ["Verben", "Nomen", "Adjektive", "Präpositionen und Kasus", "Wendungen und Wortschatz"];
        sets.sort_by_key(|s: &FormSet| (GROUPS.iter().position(|g| *g == s.gruppe).unwrap_or(GROUPS.len()), std::cmp::Reverse(s.forms.len())));
        // Forms now live in `all`; clear the duplicate copy in `set.forms`.
        for s in &mut sets {
            s.forms.clear();
            s.forms.shrink_to_fit();
        }
        let index = all.iter().enumerate().map(|(i, f)| (f.id.clone(), i)).collect();
        let (mut by_word, mut keys): (HashMap<String, Vec<String>>, Vec<_>) = (HashMap::new(), Vec::new());
        for f in &all {
            let forms: Vec<&str> = match f.kind.as_str() {
                // Skip infinitives (common verbs like sein/haben appear everywhere).
                "verb" => vec![&f.praet, &f.part],
                "nomen" => vec![&f.wort, &f.plural],
                _ => {
                    // Index only the first slot (the preposition); an article alone does not prove the phrase.
                    let (stem, exact) = stem(&f.stichwort);
                    let first = |a: &String| a.split('|').next().unwrap_or(a).trim().to_lowercase();
                    keys.push((f.id.clone(), stem, exact, f.antworten.iter().map(first).collect()));
                    continue;
                }
            };
            let mut words: Vec<String> =
                forms.into_iter().flat_map(|w| w.split(['/', ' ', '('])).map(|w| w.trim_end_matches(')').to_lowercase()).collect();
            if f.kind == "verb" {
                // Also index plural and 2nd-person Präteritum forms.
                let p = f.praet.to_lowercase();
                let (plural, du) = if p.ends_with('e') { (format!("{p}n"), format!("{p}st")) } else { (format!("{p}en"), format!("{p}st")) };
                words.extend([plural, du]);
            }
            for w in words.into_iter().filter(|w| w.len() > 2) {
                let ids = by_word.entry(w).or_default();
                if !ids.contains(&f.id) {
                    ids.push(f.id.clone());
                }
            }
        }
        Ok((Self { sets, all, index, by_word, keys }, problems))
    }

    /// Credits forms used correctly in a typed grammar answer (starts single-fact forms,
    /// grades due/learning forms as Good, skips non-due cards). Returns `(labels, undo_entries)`.
    pub fn credit_answer(
        &self,
        conn: &rusqlite::Connection,
        context: &str,
        right: &str,
        topic: &str,
        now: i64,
        profile: &crate::fsrs::Profile,
    ) -> anyhow::Result<(Vec<String>, Vec<crate::db::FormCreditUndo>)> {
        const ARTICLES: [&str; 12] = ["der", "die", "das", "den", "dem", "des", "ein", "eine", "einen", "einem", "einer", "eines"];
        let matches = self.matching(context, right, topic);
        if matches.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let typed = words(right);
        let day_end = crate::util::day_bounds(now).1;
        let credit = crate::fsrs::Profile { easy_new_full: false, ..*profile };
        crate::db::with_tx(conn, || {
            let mut labels = Vec::new();
            let mut undos = Vec::new();
            for id in &matches {
                let Some(form) = self.get(id) else { continue };
                // Nouns only count when typed with an article or in plural form.
                if form.kind == "nomen" && !typed.iter().any(|w| ARTICLES.contains(&w.as_str()) || *w == form.plural.to_lowercase()) {
                    continue;
                }
                // Multi-part verbs/nouns are only credited if already started; single-fact forms can start new.
                let single_fact = matches!(form.kind.as_str(), "rektion" | "satz");
                let card = crate::db::form_card(conn, id)?.unwrap_or_default();
                let rating = match card.state {
                    crate::fsrs::NEW if single_fact => 4,
                    crate::fsrs::NEW => continue,
                    crate::fsrs::LEARN | crate::fsrs::RELEARN => 3,
                    // Reviews count when due today (from midnight).
                    _ if card.due.is_some_and(|d| d < day_end) => 3,
                    _ => continue,
                };
                let prev_snapshot = crate::db::card_snapshot(conn, "form", id)?;
                // Start newly credited forms with Good's stability rather than Easy's.
                let mut next = crate::fsrs::schedule(&card.memory(), rating, now, &credit);
                next.due = crate::db::balanced_due(conn, "form_cards", &next, now, crate::util::stable_hash(id, now))?;
                crate::db::save_form_review(conn, id, &next, now, false)?;
                let log_id = crate::db::log_review(conn, "form", id, now, rating, None)?;
                labels.push(form.label());
                undos.push(crate::db::FormCreditUndo { form_id: id.clone(), prev_snapshot, log_id });
            }
            Ok((labels, undos))
        })
    }

    pub fn get(&self, id: &str) -> Option<&Form> {
        self.index.get(id).map(|&i| &self.all[i])
    }

    /// Finds forms matching `right` in `context` for `topic`: verbs/nouns match by word in
    /// `right`; prepositions/phrases also require matching topic and headword stem in `context`.
    pub fn matching(&self, context: &str, right: &str, topic: &str) -> Vec<String> {
        let (ctx, fix) = (words(context), words(right));
        let mut out: Vec<String> = fix.iter().filter_map(|w| self.by_word.get(w)).flatten().cloned().collect();
        // A typed article points to the following noun (optionally after an adjective).
        const ARTICLES: [&str; 14] =
            ["der", "die", "das", "den", "dem", "des", "ein", "eine", "einen", "einem", "einer", "eines", "kein", "keine"];
        for (i, w) in ctx.iter().enumerate() {
            if ARTICLES.contains(&w.as_str()) && fix.contains(w) {
                let nouns = ctx[i + 1..].iter().take(2).filter_map(|n| self.by_word.get(n)).flatten();
                out.extend(nouns.filter(|id| self.get(id).is_some_and(|f| f.kind == "nomen")).cloned());
            }
        }
        for (id, stem, exact, answers) in &self.keys {
            if self.get(id).is_none_or(|f| f.item != topic) {
                continue;
            }
            let has_stem = ctx.iter().any(|w| {
                if *exact {
                    w == stem
                } else {
                    w.starts_with(stem.as_str()) || w.strip_prefix("ge").is_some_and(|r| r.starts_with(stem.as_str()))
                }
            });
            if has_stem && fix.iter().any(|w| answers.iter().any(|a| a.split(' ').any(|x| x == w))) {
                out.push(id.clone());
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Loads forms + bank once and validates list integrity, gap rules, leakage, prep+case, and bank dedup.
    #[test]
    fn form_data_is_valid() {
        const PREPS: [&str; 18] =
            ["an", "auf", "aus", "bei", "für", "gegen", "in", "mit", "nach", "über", "um", "unter", "von", "vor", "zu", "zwischen", "als", "durch"];
        fn similarity(a: &[String], b: &[String]) -> f64 {
            let mut lcs = vec![vec![0usize; b.len() + 1]; a.len() + 1];
            for i in (0..a.len()).rev() {
                for j in (0..b.len()).rev() {
                    lcs[i][j] = if a[i] == b[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
                }
            }
            2.0 * lcs[0][0] as f64 / (a.len() + b.len()).max(1) as f64
        }

        let cur = Curriculum::load().unwrap();
        let (forms, problems) = Forms::load(Path::new("data/formen"), &cur).unwrap();
        assert!(problems.is_empty(), "{} Probleme in den Formen:\n{}", problems.len(), problems.join("\n"));
        assert!(forms.all.len() >= 500, "nur {} Formen", forms.all.len());
        for kind in KINDS {
            assert!(forms.all.iter().any(|f| f.kind == kind), "keine Formen der Art {kind}");
        }

        // Gap-count validation rules.
        let set = FormSet { set: "x".into(), title: String::new(), kind: "rektion".into(), item: String::new(), gruppe: String::new(), forms: vec![] };
        let f = |satz: &str, a: &str| Form { id: "x".into(), stichwort: "x".into(), satz: satz.into(), antworten: vec![a.into()], ..Form::default() };
        assert!(validate(&set, &f("Ich warte ___ ___ (der) Bus.", "auf | den")).is_ok());
        assert!(validate(&set, &f("Ich warte ___ den Bus.", "auf")).is_ok());
        assert!(validate(&set, &f("Ich warte ___ ___ (der) Bus.", "auf den")).is_err());
        assert!(validate(&set, &f("Ich warte ___ ___ (der) Bus.", "auf | ")).is_err());
        assert!(validate(&set, &f("Ich warte ___ den Bus.", "auf | den")).is_err());
        assert!(validate(&set, &f("___ ___ ___", "a | b | c")).is_err());

        let (bank, _) = crate::bank::Bank::load(Path::new("data/uebungen"), &cur).unwrap();
        let strip = |s: &str| words(&s.split('(').map(|p| p.split_once(')').map_or(p, |(_, r)| r)).collect::<Vec<_>>().join(" "));
        let bank_sentences: Vec<(String, Vec<String>)> =
            bank.exercises.iter().map(|e| (e.id.clone(), strip(&crate::bank::grade(e, &serde_json::json!({})).solution))).collect();

        let (mut leaks, mut bad_prep, mut dups) = (Vec::new(), Vec::new(), Vec::new());
        for f in &forms.all {
            let gaps = f.satz.matches("___").count();
            if f.kind == "rektion" && gaps != PREP_CASE_GAPS {
                bad_prep.push(format!("{}: {gaps} Lücke(n) statt Präposition + Kasus", f.id));
            }
            if gaps == PREP_CASE_GAPS {
                if !f.satz.contains("___ ___ (") {
                    bad_prep.push(format!("{}: zweite Lücke ohne Grundform in Klammern", f.id));
                }
                if !["Akk", "Dat", "Gen", "Nom"].iter().any(|c| f.hinweis.contains(c)) {
                    bad_prep.push(format!("{}: Hinweis ohne Kasus – „{}“", f.id, f.hinweis));
                }
                for a in &f.antworten {
                    let prep = a.split('|').next().unwrap_or("").trim();
                    if !PREPS.contains(&prep) {
                        bad_prep.push(format!("{}: „{prep}“ ist keine Präposition", f.id));
                    }
                }
            }
            if !f.satz.is_empty() {
                let slots: Vec<(String, usize)> = f
                    .antworten
                    .iter()
                    .flat_map(|a| a.split('|').enumerate().map(|(i, s)| (s.trim().to_string(), if i == 0 { 1 } else { 4 })))
                    .collect();
                if let Some(a) = slots.iter().find_map(|(s, min)| crate::bank::answer_elsewhere(&f.satz, [s], *min)) {
                    leaks.push(format!("{}: „{a}“ – {}", f.id, f.satz));
                }
                let sentence = strip(&f.satz.replacen("___", &f.antworten[0], 1));
                if let Some((id, _)) = bank_sentences.iter().find(|(_, b)| similarity(&sentence, b) >= 0.8) {
                    dups.push(format!("{} ≈ {id}", f.id));
                }
            }
        }
        assert!(leaks.is_empty(), "{} Formen verraten ihre Lösung:\n{}", leaks.len(), leaks.join("\n"));
        assert!(bad_prep.is_empty(), "{}", bad_prep.join("\n"));
        assert!(dups.is_empty(), "Formen wiederholen Übungssätze:\n{}", dups.join("\n"));
    }

    #[test]
    fn form_error_mapping() {
        let cur = Curriculum::load().unwrap();
        let (forms, _) = Forms::load(Path::new("data/formen"), &cur).unwrap();
        assert!(forms.matching("Würden Sie bitte das Fenster zumachen?", "das", "konj2-hoeflichkeit").iter().any(|id| id == "nomen:fenster"));
        assert!(forms.matching("Würden Sie bitte das Fenster zumachen?", "zumachen", "konj2-hoeflichkeit").is_empty());
        assert!(forms.matching("Er nahm den Bus.", "nahm", "praeteritum").contains(&"verben:nehmen".to_string()));
        assert!(forms.matching("Wir trafen uns am Bahnhof.", "trafen", "praeteritum").contains(&"verben:treffen".to_string()));
        assert!(forms.matching("Ich warte auf dich.", "auf", "verben-praeposition").contains(&"rektion:warten".to_string()));
        assert!(forms.matching("Wir müssen eine Entscheidung treffen.", "treffen", "funktionsverbgefuege").contains(&"funktionsverben:eine-entscheidung".to_string()));
        assert!(forms.matching("Das ist das Ergebnis.", "das Ergebnis", "genus").contains(&"nomen:ergebnis".to_string()));
        assert!(forms.matching("Ich warte auf dich.", "dich", "verben-praeposition").is_empty());
        assert!(forms.matching("Ich warte auf den Bus.", "auf den", "verben-praeposition").contains(&"rektion:warten".to_string()));
        assert!(forms.matching("Ich warte auf einen Anruf.", "einen", "verben-praeposition").is_empty());
        assert!(forms.matching("Ich warte auf dich.", "auf", "kasus-praepositionen").is_empty());
        assert!(forms.matching("Das ist interessant, oder?", "der", "temporale-praepositionen").is_empty());
        assert!(forms.matching("Wir haben es geschafft.", "haben", "perfekt-hilfsverb").is_empty());
    }
}


