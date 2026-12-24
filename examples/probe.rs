//! Benchmark candidate models on the app's real grading prompts.
//!
//!     cargo run --release --example probe -- gemini:gemini-3.5-flash-lite openrouter:baidu/ernie-5.5-flash-preview:free
//!
//! Each case has a known answer (real errors, valid-but-unusual German that must NOT be
//! "corrected", missing content). Models run concurrently; so do the
//! cases of plan and paid models (free tiers stay sequential because of their rate limits).
//! `PROBE_ONLY=<substr>` runs matching cases with full output; `samples` prints generation
//! samples only; `folgeaufgaben` prints post-miss follow-up tasks only; `hartnaeckig` prints Hartnäckig rounds only;
//! `aufgaben` prints AI tasks in Üben only; `ausdruecke` scores automatic phrase cards (selection, duplicates, blind check);
//! `fragen` prints waiting questions and openings for the Schreiben page.

#![allow(dead_code)]

#[path = "../src/bank.rs"]
mod bank;
#[path = "../src/curriculum.rs"]
mod curriculum;
#[path = "../src/chatgpt.rs"]
mod chatgpt;
#[path = "../src/llm.rs"]
mod llm;
#[path = "../src/prompts.rs"]
mod prompts;
#[path = "../src/text.rs"]
mod text;
#[path = "../src/util.rs"]
mod util;

use std::sync::Arc;
use std::time::{Duration, Instant};

use prompts::{BacktranslationFeedback, DrillFeedback, ErrorItem, GeneratedExercise, GeneratedPassage, PhraseCard, TalkCheck, TalkQuestions, TalkSetup};

enum Kind {
    Drill { item: &'static str, prompt: &'static str, reference: &'static str },
    Back { english: &'static str, original: &'static str },
    /// Schreiben (one message): every change in `corrected` must be explained by an error entry.
    Talk { scenario: &'static str, history: &'static str },
    /// Hartnäckig: the own sentence closing a round.
    Stubborn { muster: &'static str, erklaerung: &'static str, task: &'static str, beispiel: &'static str },
}

const BITTEN_UM: Kind = Kind::Stubborn {
    muster: "„bitten nach“ statt „bitten um“",
    erklaerung: "Man bittet jemanden um etwas (Akkusativ); „nach“ kommt von „fragen nach“.",
    task: "Schreib einen Satz, in dem du deine Nachbarin um Hilfe beim Umzug bittest.",
    beispiel: "Ich bitte meine Nachbarin um Hilfe beim Umzug.",
};

struct Case {
    name: &'static str,
    kind: Kind,
    answer: &'static str,
    /// Some(true): target must be judged "correct"; Some(false): must not be.
    target_correct: Option<bool>,
    meaning_ok: Option<bool>,
    contains: &'static [&'static str],
    not_contains: &'static [&'static str],
    /// No errors and `corrected` identical to the answer.
    unchanged: bool,
    /// Required error tags ("a|b" means either); grammar errors must not hide in other entries.
    tags: &'static [&'static str],
}

const fn drill(item: &'static str, prompt: &'static str, reference: &'static str) -> Kind {
    Kind::Drill { item, prompt, reference }
}

fn cases() -> Vec<Case> {
    let c = |name, kind, answer, target_correct, contains, not_contains, unchanged| Case {
        name,
        kind,
        answer,
        target_correct,
        meaning_ok: None,
        contains,
        not_contains,
        unchanged,
        tags: &[],
    };
    let mut v = vec![
        c("doppelinf-falsch", drill("verbalkomplex-nebensatz", "I am annoyed that I had to wait so long.", "Ich ärgere mich, dass ich so lange habe warten müssen."),
          "Ich ärgere mich, dass ich so lange warten habe müssen.", Some(false), &["habe warten müssen"], &["warten habe müssen"], false),
        c("doppelinf-richtig", drill("verbalkomplex-nebensatz", "I don't know whether he will be able to do it.", "Ich weiß nicht, ob er es wird schaffen können."),
          "Ich weiß nicht, ob er es wird schaffen können.", Some(true), &[], &[], true),
        c("akk-mask", drill("kasus-artikel", "I renewed my ID card yesterday.", "Ich habe gestern meinen Ausweis verlängert."),
          "Ich habe gestern mein Ausweis verlängert.", Some(false), &["meinen Ausweis"], &[], false),
        c("wechselpraep", drill("wechselpraepositionen", "I put the book on the table.", "Ich habe das Buch auf den Tisch gelegt."),
          "Ich habe das Buch auf dem Tisch gelegt.", Some(false), &["auf den Tisch"], &[], false),
        c("als-wenn", drill("temporal-als-wenn", "When I was a child, we lived in Cologne.", "Als ich ein Kind war, wohnten wir in Köln."),
          "Wenn ich ein Kind war, wohnten wir in Köln.", Some(false), &["Als ich ein Kind war"], &[], false),
        c("topikalisierung-ok", drill("vorfeld-topik", "Emphasize the object: I have already seen that film.", "Den Film habe ich schon gesehen."),
          "Den Film habe ich schon gesehen.", Some(true), &[], &[], true),
        c("konj1", drill("konj1-vergangenheit", "Der Minister: „Ich bin nicht informiert worden.“ – Geben Sie das in indirekter Rede wieder.", "Der Minister sagte, er sei nicht informiert worden."),
          "Der Minister sagte, er ist nicht informiert worden.", Some(false), &["sei nicht informiert worden"], &[], false),
        c("relativ-dativ", drill("relativ-kasus", "The man I helped thanked me.", "Der Mann, dem ich geholfen habe, hat sich bei mir bedankt."),
          "Der Mann, den ich geholfen habe, hat sich bei mir bedankt.", Some(false), &["dem ich geholfen habe"], &[], false),
        c("trennbar-nebensatz", drill("verbletzt", "I'm nervous because he arrives tomorrow.", "Ich bin nervös, weil er morgen ankommt."),
          "Ich bin nervös, weil er morgen kommt an.", Some(false), &["morgen ankommt"], &[], false),
        c("konj2-ok", drill("konj2-modal-vergangenheit", "You should have called me.", "Du hättest mich anrufen sollen."),
          "Du hättest mich anrufen sollen.", Some(true), &[], &[], true),
        c("perfekt-sein", drill("perfekt-hilfsverb", "Yesterday I drove to Leipzig for the first time.", "Gestern bin ich zum ersten Mal nach Leipzig gefahren."),
          "Gestern habe ich zum ersten Mal nach Leipzig gefahren.", Some(false), &["bin ich"], &[], false),
        c("adjektiv-endung", drill("adjektivdeklination", "We bought a small house with a big garden.", "Wir haben ein kleines Haus mit einem großen Garten gekauft."),
          "Wir haben ein kleines Haus mit einem große Garten gekauft.", Some(false), &["mit einem großen Garten"], &[], false),
        c("nachdem-tempus", drill("temporal-nachdem", "After we had paid the bill, we went home.", "Nachdem wir die Rechnung bezahlt hatten, gingen wir nach Hause."),
          "Nachdem wir die Rechnung bezahlt haben, gingen wir nach Hause.", Some(false), &["bezahlt hatten"], &[], false),
        c("nachfeld-ok", drill("nachfeld", "The project took longer than planned.", "Das Projekt hat länger gedauert als geplant."),
          "Das Projekt hat länger gedauert als geplant.", Some(true), &[], &[], true),
        c("dass-v2-mix", drill("dass-saetze", "I think that he is right.", "Ich glaube, dass er recht hat."),
          "Ich glaube, dass er hat recht.", Some(false), &["dass er recht hat"], &[], false),
        c("zu-trennbar", drill("zu-infinitiv", "I forgot to switch off the stove.", "Ich habe vergessen, den Herd auszuschalten."),
          "Ich habe vergessen, den Herd zu ausschalten.", Some(false), &["auszuschalten"], &[], false),
        c("konj2-ok-2", drill("konj2-irreal-gegenwart", "If I had more time, I would read more.", "Wenn ich mehr Zeit hätte, würde ich mehr lesen."),
          "Wenn ich mehr Zeit hätte, würde ich mehr lesen.", Some(true), &[], &[], true),
        c("genus", drill("genus", "The meaning of experience is often underestimated.", "Die Bedeutung der Erfahrung wird oft unterschätzt."),
          "Der Bedeutung der Erfahrung wird oft unterschätzt.", Some(false), &["Die Bedeutung"], &[], false),
        c("seit-praesens", drill("temporale-praepositionen", "I have been living in Berlin for three years (and still do).", "Ich wohne seit drei Jahren in Berlin."),
          "Ich habe seit drei Jahren in Berlin gewohnt.", Some(false), &["wohne"], &["gewohnt"], false),
        c("relativsatz-statt-partizip-ok", Kind::Back {
              english: "The measures decided by parliament will come into force next month.",
              original: "Die vom Parlament beschlossenen Maßnahmen treten nächsten Monat in Kraft." },
          "Die Maßnahmen, die das Parlament beschlossen hat, treten im nächsten Monat in Kraft.", None, &[], &[], true),
        c("plural-gueltig", Kind::Back {
              english: "Particularly affected are low-income families, who often can no longer find an affordable apartment.",
              original: "Besonders betroffen sind Familien mit geringem Einkommen, die oft keine bezahlbare Wohnung mehr finden." },
          "Besonders betroffen sind Familien mit niedrigen Einkommen, die oft keine bezahlbare Wohnung mehr finden können.", None, &[], &[], true),
    ];
    v.push(Case {
        meaning_ok: Some(false),
        ..c("inhalt-fehlt-drill", drill("zu-infinitiv", "I forgot to tell you that the meeting has been cancelled.", "Ich habe vergessen, dir zu sagen, dass das Treffen abgesagt wurde."),
            "Ich habe vergessen, dir Bescheid zu sagen.", None, &[], &[], false)
    });
    v.push(Case {
        meaning_ok: Some(false),
        ..c("inhalt-fehlt-rueck", Kind::Back {
                english: "Rents in major German cities have risen significantly over the past ten years.",
                original: "Die Mieten in deutschen Großstädten sind in den vergangenen zehn Jahren deutlich gestiegen." },
            "Die Mieten in deutschen Großstädten sind deutlich gestiegen.", None, &[], &[], false)
    });
    // Grammar errors must get their own tag instead of folding into meaning/word-choice.
    v.push(Case {
        tags: &["v2-vorfeld"],
        ..c("rueck-grammatik-v2", Kind::Back {
                english: "For many employees, salary is no longer the only deciding factor.",
                original: "Für viele Beschäftigte ist das Gehalt nicht mehr der einzige entscheidende Faktor." },
            "Für mehrere Arbeiter, das Gehalt ist nicht mehr der einzige entscheidende Faktor.", None, &["ist das Gehalt"], &[], false)
    });
    v.push(Case {
        tags: &["um-ohne-statt-zu|zu-infinitiv"],
        ..c("rueck-grammatik-statt-zu", Kind::Back {
                english: "Many people now take the bike instead of going by car.",
                original: "Viele nehmen inzwischen das Fahrrad, statt mit dem Auto zu fahren." },
            "Viele Leute nehmen jetzt das Fahrrad statt fahren.", None, &["zu fahren"], &[], false)
    });
    v.push(c("schreiben-lang-alle-fehler", Kind::Talk {
            scenario: "Der Schreibtisch, den die lernende Person online bestellt hat, kam beschädigt und verspätet an.",
            history: "Partner: Guten Tag, hier ist der Kundenservice. Was ist mit Ihrer Lieferung passiert und was wünschen Sie sich von uns?" },
        "Lieber Kundenservice,\nIch habe vor zwei Wochen auf Ihrer Webseite einen Schreibtisch bestellt. Wenn ich die Bestellung \
        aufgegeben habe, war die Lieferungseinschätzung nur 3 Tagen. Aber der Schreibtisch war nur gestern geliefert. Außerdem wenn \
        ich das Packet geöffnet hat, habe ich entgedeckt, dass der Schreibtisch beschädigt ist. Einer der vier Tischbeinen war in \
        zwei Teilen gebrochen, und auf der Oberfläche gab es mehrere Kratzer. Ich frage ob Sie mir eine Rückerstattung senden \
        können, oder vielleicht einen Austausch bieten. Egal was Sie entscheidet, ich bitte Sie, mir bis zum Morgen Bescheid geben.\n\
        Beste Grüße,\nAlex",
        None, &["Als ich", "Paket", "entdeckt", "Tischbeine", "Bescheid zu geben"], &["entgedeckt", "Tischbeinen"], false));
    v.push(c("schreiben-kurz-alle-fehler", Kind::Talk {
            scenario: "Chatting with a colleague about the weekend.",
            history: "Partner: Und, was hast du am Wochenende gemacht?" },
        "Gestern ich bin in Kino gegangen mit meine Freundin, und die Leute hat die ganze Zeit laut gesprochen.",
        None, &["bin ich", "ins Kino", "meiner Freundin", "haben"], &["Leute hat"], false));
    v.push(c("hartnaeckig-satz-richtig", BITTEN_UM, "Könnte ich dich am Samstag um deine Hilfe beim Umzug bitten?", Some(true), &[], &[], true));
    v.push(c("hartnaeckig-satz-fehler", BITTEN_UM, "Ich bitte meine Nachbarin nach einer Hilfe beim Umzug, weil ich alleine bin.",
        Some(false), &["um"], &["nach einer Hilfe"], false));
    v
}

/// Changes between the answer and 'corrected' that no error entry covers.
fn unexplained(answer: &str, corrected: &str, errors: &[ErrorItem]) -> Vec<String> {
    let overlap = |hunk: &str, fix: &str| {
        let fix = norm(fix);
        !hunk.is_empty() && !fix.is_empty() && (hunk.contains(&fix) || fix.contains(hunk))
    };
    let covers = |hunk: &str, fix: &str| overlap(hunk, fix) || overlap(hunk.trim_matches(|c: char| c.is_ascii_punctuation()), fix);
    text::diff_hunks(answer, corrected)
        .into_iter()
        .filter(|(old, new)| !errors.iter().any(|e| covers(old, &e.wrong) || covers(new, &e.right)))
        .map(|(old, new)| format!("'{old}' → '{new}'"))
        .collect()
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

struct Outcome {
    passed: usize,
    total: usize,
    secs: f64,
    detail: String,
}

fn score(case: &Case, target: Option<&str>, meaning: Option<bool>, corrected: &str, errors: &[ErrorItem]) -> (usize, usize, Vec<String>) {
    let n_errors = errors.len();
    let mut checks: Vec<(bool, String)> = Vec::new();
    if matches!(case.kind, Kind::Talk { .. }) {
        let open = unexplained(case.answer, corrected, errors);
        checks.push((open.is_empty(), format!("{n_errors} errors, unexplained: {}", open.join(", "))));
    }
    if let Some(want) = case.target_correct {
        let t = target.unwrap_or("");
        checks.push(((t == "correct") == want, format!("target={t}")));
    }
    if let Some(want) = case.meaning_ok {
        checks.push((meaning == Some(want), format!("meaning_ok={meaning:?}")));
    }
    let corr = norm(corrected);
    for s in case.contains {
        checks.push((corr.contains(s), format!("missing fix '{s}'")));
    }
    for s in case.not_contains {
        checks.push((!corr.contains(s), format!("still has '{s}'")));
    }
    for want in case.tags {
        let ok = errors.iter().any(|e| want.split('|').any(|t| e.tag == t));
        checks.push((ok, format!("no '{want}' entry (tags: {})", errors.iter().map(|e| e.tag.as_str()).collect::<Vec<_>>().join(", "))));
    }
    if case.unchanged {
        checks.push((n_errors == 0 && corr == norm(case.answer), format!("changed valid text ({n_errors} errors)")));
    }
    let passed = checks.iter().filter(|(ok, _)| *ok).count();
    let fails = checks.into_iter().filter(|(ok, _)| !ok).map(|(_, why)| why).collect::<Vec<_>>();
    (passed, passed + fails.len(), fails)
}

fn pacing(spec: &str) -> Duration {
    match spec.split(':').next() {
        Some("gemini") => Duration::from_millis(4500),
        Some("openai" | "chatgpt") => Duration::from_millis(500),
        Some("groq") => Duration::from_secs(25),
        // OpenRouter's free-model limit (~20 RPM) is shared by all free models on the account.
        _ => Duration::from_secs(15),
    }
}

async fn ask<T: serde::de::DeserializeOwned>(llm: &llm::Llm, spec: &str, system: &str, user: &str, temperature: f32) -> anyhow::Result<(T, f64)> {
    let models = [spec.to_string()];
    let mut last = None;
    for attempt in 0..4 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(20)).await;
        }
        let start = Instant::now();
        let req = llm::Request { models: &models, system, user, temperature, timeout: Duration::from_secs(180) };
        match llm.json::<T>(req).await {
            Ok((v, _)) => return Ok((v, start.elapsed().as_secs_f64())),
            Err(e) => {
                let msg = format!("{e:#}");
                let transient = msg.contains("Rate-Limit") || msg.contains("nicht verfügbar") || msg.contains("Zeitüberschreitung");
                last = Some(e);
                if !transient {
                    break;
                }
            }
        }
    }
    Err(last.unwrap())
}

/// Cases in flight per model: plan and paid models take several, free tiers stay sequential (see `pacing`).
fn parallel(spec: &str) -> usize {
    if spec.starts_with("chatgpt:") || spec.starts_with("openai:") { 6 } else { 1 }
}

async fn run_model(llm: Arc<llm::Llm>, cur: Arc<curriculum::Curriculum>, spec: String) -> Vec<Result<Outcome, String>> {
    let slots = Arc::new(tokio::sync::Semaphore::new(parallel(&spec)));
    let handles: Vec<_> = selected()
        .into_iter()
        .map(|case| {
            let (llm, cur, spec, slots) = (llm.clone(), cur.clone(), spec.clone(), slots.clone());
            tokio::spawn(async move {
                let _slot = slots.acquire().await.expect("semaphore closed");
                let result = run_case(&llm, &cur, &spec, &case).await;
                tokio::time::sleep(pacing(&spec)).await;
                result
            })
        })
        .collect();
    let mut out = Vec::with_capacity(handles.len());
    for handle in handles {
        out.push(handle.await.unwrap_or_else(|e| Err(e.to_string())));
    }
    out
}

async fn run_case(llm: &llm::Llm, cur: &curriculum::Curriculum, spec: &str, case: &Case) -> Result<Outcome, String> {
    let result = match &case.kind {
        Kind::Drill { item, prompt, reference } => {
            let item = cur.get(item).expect("unknown item");
            let task = GeneratedExercise {
                task_type: "translate".into(),
                instruction: "Übersetzen Sie ins Deutsche.".into(),
                prompt: prompt.to_string(),
                hint: String::new(),
                reference: reference.to_string(),
            };
            let (system, user) = prompts::drill_grade(item, &task, case.answer, cur.tag_list());
            ask::<DrillFeedback>(llm, spec, &system, &user, 0.1).await.map(|(fb, secs)| {
                let (passed, total, fails) = score(case, Some(&fb.target), fb.meaning_ok, &fb.corrected, &fb.errors);
                Outcome { passed, total, secs, detail: format!("{} | corrected: {}", fails.join(", "), fb.corrected) }
            })
        }
        Kind::Back { english, original } => {
            let (system, user) = prompts::backtranslation_grade(english, original, "", case.answer, cur.tag_list());
            ask::<BacktranslationFeedback>(llm, spec, &system, &user, 0.1).await.map(|(fb, secs)| {
                let (passed, total, fails) = score(case, None, fb.meaning_ok, &fb.corrected, &fb.errors);
                Outcome { passed, total, secs, detail: format!("{} | corrected: {}", fails.join(", "), fb.corrected) }
            })
        }
        Kind::Talk { scenario, history } => {
            let (system, user) = prompts::talk_check(scenario, "Bekannte", "B2", history, case.answer, cur.tag_list());
            ask::<TalkCheck>(llm, spec, &system, &user, 0.1).await.map(|(fb, secs)| {
                let (passed, total, fails) = score(case, None, None, &fb.corrected, &fb.errors);
                let errors: Vec<String> = fb.errors.iter().map(|e| format!("{} → {} [{}]", e.wrong, e.right, e.tag)).collect();
                Outcome { passed, total, secs, detail: format!("{} | errors: {} | corrected: {}", fails.join(", "), errors.join("; "), fb.corrected) }
            })
        }
        Kind::Stubborn { muster, erklaerung, task, beispiel } => {
            let (system, user) = prompts::stubborn_sentence_grade(muster, erklaerung, task, beispiel, case.answer, cur.tag_list());
            ask::<DrillFeedback>(llm, spec, &system, &user, 0.1).await.map(|(fb, secs)| {
                let (passed, total, fails) = score(case, Some(&fb.target), fb.meaning_ok, &fb.corrected, &fb.errors);
                let errors: Vec<String> = fb.errors.iter().map(|e| format!("{} → {} [{}]", e.wrong, e.right, e.tag)).collect();
                Outcome { passed, total, secs, detail: format!("{} | errors: {} | corrected: {}", fails.join(", "), errors.join("; "), fb.corrected) }
            })
        }
    };
    result.map_err(|e| format!("{e:#}"))
}

fn selected() -> Vec<Case> {
    let only = std::env::var("PROBE_ONLY").unwrap_or_default();
    cases().into_iter().filter(|c| c.name.contains(only.as_str())).collect()
}

/// Post-miss local-graded follow-up tasks in Üben targeting the exact point that went wrong.
async fn follow_up_samples(llm: &llm::Llm, cur: &curriculum::Curriculum, spec: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for (item, ex_type, task, answer, solution, explanation) in [
        ("plusquamperfekt", "luecke", "Lücke: Als wir ankamen, ___ der Film schon angefangen.", "war",
         "Als wir ankamen, hatte der Film schon angefangen.", "anfangen bildet das Perfekt mit haben: hatte … angefangen."),
        ("passiv-modalverb", "umformen", "Formen Sie ins Passiv um. Hier darf man nicht rauchen.",
         "Hier darf nicht geraucht worden.", "Hier darf nicht geraucht werden.", "Modalverb + Partizip II + werden (Infinitiv Passiv)."),
        ("demonstrativ", "luecke", "Auswahl (das gleiche / dasselbe): Wir haben ___ Kleid gekauft – wir sehen aus wie Zwillinge!",
         "dasselbe", "Wir haben das gleiche Kleid gekauft – wir sehen aus wie Zwillinge!", "der/die/das gleiche = ein identisches Exemplar (zwei Kleider)."),
        ("indefinitpronomen", "fehler", "Lücke: So etwas kann ___ (man) jederzeit passieren.",
         "mir", "So etwas kann einem (man) jederzeit passieren.", "man im Dativ: einem."),
        ("futur1", "luecke", "Auswahl (wird / wurde / würde): Wo ist Peter? – Er ___ wohl noch schlafen.",
         "wurde", "Wo ist Peter? – Er wird wohl noch schlafen.", "Vermutung über die Gegenwart: wird wohl + Infinitiv."),
    ] {
        let miss = prompts::Miss { task: task.into(), answer: answer.into(), solution: solution.into(), explanation: explanation.into() };
        let (system, user) = prompts::drill_follow_up(cur.get(item).unwrap(), &miss, ex_type, &[], None);
        match ask::<serde_json::Value>(llm, spec, &system, &user, 0.7).await {
            Ok((a, secs)) => {
                let check = match serde_json::from_value::<bank::Exercise>(a.clone()) {
                    Ok(ex) => bank::validate_shape(&ex).err().unwrap_or_else(|| "ok".into()),
                    Err(e) => format!("unlesbar: {e}"),
                };
                let body = ["text", "source", "task", "prefix"].iter().filter_map(|k| a[*k].as_str()).collect::<Vec<_>>().join(" | ");
                let sol = ["answers", "correct", "solutions", "wrong"].iter().filter(|k| !a[**k].is_null()).map(|k| format!("{k}={}", a[*k])).collect::<Vec<_>>().join(" ");
                lines.push(format!("  [Folgeaufgabe {item} ({ex_type}), {secs:.1}s] {body}  →  {sol}  ({check})"));
            }
            Err(e) => lines.push(format!("  [Folgeaufgabe {item}] ERROR {e:#}")),
        }
        tokio::time::sleep(pacing(spec)).await;
    }
    lines
}

/// Hartnäckig rounds for real stubborn items: the mistake named, the interference explained, a contrast, fresh
/// exercises (checked with the bank's shape validation) and the own-sentence task.
async fn stubborn_samples(llm: &llm::Llm, cur: &curriculum::Curriculum, spec: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for (name, grammar, topic, evidence) in [
        ("bitten um", false, "verben-praeposition", "Stubborn item: Form from the list \"Feste Präpositionen (Verben, Adjektive, Nomen)\": bitten um + Akk\n\
Cloze card, always the same sentence in Üben: Darf ich Sie ___ ___ (ein) Gefallen bitten?  →  um | einen\n\
Note shown after answering: bitten um + Akk\nFirst try of the day wrong on 6 of 6 learning days.\n\
Learner's wrong answers (wrong → right, how often):\n- nach · einem → um · einen (10×)\n- nach → um (8×)\n- an · einen → um · einen (1×)\n"),
        ("die Hand", false, "genus", "Stubborn item: Form from the list \"Genus und Plural (nicht vorhersagbar)\": die Hand\n\
Noun (fields: Artikel · Plural): die Hand, die Hände\nFirst try of the day wrong on 7 of 8 learning days.\n\
Learner's wrong answers (wrong → right, how often):\n- Händer → Hände (8×)\n- der → die (6×)\n- das → die (1×)\n"),
        ("neidisch auf", false, "adjektive-praeposition", "Stubborn item: Form from the list \"Feste Präpositionen (Verben, Adjektive, Nomen)\": neidisch auf + Akk\n\
Cloze card, always the same sentence in Üben: Viele sind neidisch ___ ___ (ihr) Erfolg.  →  auf | ihren\n\
Note shown after answering: neidisch auf + Akk\nFirst try of the day wrong on 5 of 6 learning days.\n\
Learner's wrong answers (wrong → right, how often):\n- ihrem → ihren (14×)\n- um → auf (2×)\n\
Same preposition with the other case (auf + Dat): bestehen, beruhen\n"),
        ("korrelat-da", true, "korrelat-da", "Stubborn item: Grammar topic \"Korrelat da(r)- + Nebensatz/Infinitiv\" (Rektion & Valenz)\n\
First try of the day wrong on 6 of 6 learning days.\nLearner's wrong answers (wrong → right, how often):\n\
- Ersetzen Sie die Wortgruppe durch einen dass-Satz. Ich freue mich auf deinen Besuch. | Ich freue mich, dass du mich besuchst. → Ich freue mich darauf, dass du mich besuchst. (4×)\n\
- Ersetzen Sie die Wortgruppe durch einen Infinitivsatz mit „zu“. Er freut sich auf das Wiedersehen mit seinen Freunden. | Er freut sich, seinen Freunden wiederzusehen. → Er freut sich darauf, seine Freunde wiederzusehen. (2×)\n\
- Lücke: Wir sind ___ überzeugt, dass das die richtige Entscheidung war. | daran → davon (1×)\n"),
    ] {
        let mut ev = evidence.to_string();
        if let Some(i) = cur.get(topic) {
            ev.push_str(&format!("Grammar topic: {} ({}), {}\nRule: {}\nExamples (do NOT copy): {}\n", i.title, i.kurz, i.level, i.rule, i.examples.join(" | ")));
        }
        let (system, user) = prompts::stubborn_prepare(&ev, grammar, &[], None);
        match ask::<prompts::StubbornPrep>(llm, spec, &system, &user, 0.6).await {
            Ok((p, secs)) => {
                lines.push(format!("  [Hartnäckig {name}, {secs:.1}s] {}\n    {}", p.muster, p.erklaerung));
                for c in &p.kontrast {
                    lines.push(format!("    Kontrast: {} – {}", c.wendung, c.beispiel));
                }
                for a in &p.aufgaben {
                    let check = match serde_json::from_value::<bank::Exercise>(json_without(a, &["fokus"])) {
                        Ok(ex) => bank::validate_shape(&ex).err().unwrap_or_else(|| "ok".into()),
                        Err(e) => format!("unlesbar: {e}"),
                    };
                    let body = ["text", "source", "task", "prefix"].iter().filter_map(|k| a[*k].as_str()).collect::<Vec<_>>().join(" | ");
                    let sol = ["answers", "correct", "solutions", "wrong"].iter().filter(|k| !a[**k].is_null()).map(|k| format!("{k}={}", a[*k])).collect::<Vec<_>>().join(" ");
                    lines.push(format!("    - [{} {}] {body}  →  {sol}  ({check})", a["fokus"].as_str().unwrap_or("?"), a["type"].as_str().unwrap_or("?")));
                }
                if !p.eigener_satz.is_empty() {
                    lines.push(format!("    Eigener Satz: {}  (Beispiel: {})", p.eigener_satz, p.beispiel));
                }
            }
            Err(e) => lines.push(format!("  [Hartnäckig {name}] ERROR {e:#}")),
        }
        tokio::time::sleep(pacing(spec)).await;
    }
    lines
}

/// AI tasks in Üben for form-heavy topics, where the prompt easily gives the tested form away.
async fn drill_samples(llm: Arc<llm::Llm>, cur: Arc<curriculum::Curriculum>, spec: &str) -> Vec<String> {
    let slots = Arc::new(tokio::sync::Semaphore::new(parallel(spec)));
    let mut handles = Vec::new();
    for (item, errors) in [
        ("praeteritum", [("gehte", "ging"), ("denkte", "dachte")]),
        ("konj2-vergangenheit", [("würde gekommen", "wäre gekommen"), ("hätte gegangen", "wäre gegangen")]),
        ("perfekt-hilfsverb", [("habe gefahren", "bin gefahren"), ("hat geblieben", "ist geblieben")]),
    ] {
        for (task_type, topic) in [("situation", "Reisen und Verkehr"), ("situation", "Arbeit und Beruf"), ("transform", "Freundschaft"), ("situation", "Essen und Kochen")] {
            let (llm, cur, spec, slots) = (llm.clone(), cur.clone(), spec.to_string(), slots.clone());
            handles.push(tokio::spawn(async move {
                let _slot = slots.acquire().await.expect("semaphore closed");
                let errors = errors.map(|(w, r)| (w.to_string(), r.to_string()));
                let (system, user) = prompts::drill_generate(cur.get(item).unwrap(), task_type, topic, &[], &errors, None);
                let line = match ask::<GeneratedExercise>(&llm, &spec, &system, &user, 0.9).await {
                    Ok((ex, secs)) => format!("  [{item} {task_type}, {secs:.1}s] {}\n    PROMPT: {}\n    REFERENCE: {}", ex.instruction, ex.prompt, ex.reference),
                    Err(e) => format!("  [{item}] ERROR {e:#}"),
                };
                tokio::time::sleep(pacing(&spec)).await;
                line
            }));
        }
    }
    let mut lines = Vec::new();
    for h in handles {
        lines.push(h.await.unwrap_or_else(|e| e.to_string()));
    }
    lines
}

/// A JSON object without the given keys (exercise objects carry extra round fields).
fn json_without(v: &serde_json::Value, keys: &[&str]) -> serde_json::Value {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        for k in keys {
            o.remove(*k);
        }
    }
    v
}

/// Waiting questions and openings for own topics on the Schreiben page.
async fn question_samples(llm: &llm::Llm, spec: &str) -> Vec<String> {
    let line = |s: &TalkSetup| format!("    {} ({}){}\n      {}", s.title, s.role, if s.context.is_empty() { String::new() } else { format!(" [{}]", s.context) }, s.opening);
    let mut lines = Vec::new();
    let mut avoid: Vec<String> = Vec::new();
    for themes in [["Essen und Kochen", "Behörden und Bürokratie", "Medien und Nachrichten"], ["Arbeit und Beruf", "Geschichte", "Kundenservice und Beschwerden"]] {
        let (system, user) = prompts::talk_questions(3, &themes, "B2", &avoid);
        match ask::<TalkQuestions>(llm, spec, &system, &user, 0.9).await {
            Ok((q, secs)) => {
                lines.push(format!("  [Fragen, {secs:.1}s]"));
                lines.extend(q.questions.iter().map(line));
                avoid.extend(q.questions.iter().map(|s| format!("{}: {}", s.title, s.opening)));
            }
            Err(e) => lines.push(format!("  [Fragen] ERROR {e:#}")),
        }
        tokio::time::sleep(pacing(spec)).await;
    }
    for topic in ["Homeoffice", "Vermieter anrufen, weil die Heizung kaputt ist"] {
        let (system, user) = prompts::talk_open(topic, "B2", &[]);
        match ask::<TalkSetup>(llm, spec, &system, &user, 0.8).await {
            Ok((s, secs)) => lines.push(format!("  [Eigenes Thema: {topic}, {secs:.1}s]\n{}", line(&s))),
            Err(e) => lines.push(format!("  [{topic}] ERROR {e:#}")),
        }
        tokio::time::sleep(pacing(spec)).await;
    }
    lines
}

async fn generation_samples(llm: &llm::Llm, cur: &curriculum::Curriculum, spec: &str) -> Vec<String> {
    let mut lines = follow_up_samples(llm, cur, spec).await;
    lines.extend(stubborn_samples(llm, cur, spec).await);
    for (item, task_type, topic) in [("praeteritum", "situation", "Reisen und Verkehr"), ("partizipialattribut", "translate", "Politik und Gesellschaft")] {
        // Präteritum with learner errors: the task should target these exact forms.
        let errors = [("gehte".to_string(), "ging".to_string()), ("denkte".to_string(), "dachte".to_string())];
        let errors = if item == "praeteritum" { &errors[..] } else { &[][..] };
        let (system, user) = prompts::drill_generate(cur.get(item).unwrap(), task_type, topic, &[], errors, None);
        match ask::<GeneratedExercise>(llm, spec, &system, &user, 0.9).await {
            Ok((ex, secs)) => lines.push(format!(
                "  [{item}, {secs:.1}s] {}\n    PROMPT: {}\n    REFERENCE: {}",
                ex.instruction, ex.prompt, ex.reference
            )),
            Err(e) => lines.push(format!("  [{item}] ERROR {e:#}")),
        }
        tokio::time::sleep(pacing(spec)).await;
    }
    // Back-translation weaving in weak structures naturally.
    let focus: Vec<&curriculum::Item> = ["verben-praeposition", "v2-vorfeld", "um-ohne-statt-zu"].iter().map(|id| cur.get(id).unwrap()).collect();
    let (system, user) = prompts::passage_generate("Arbeit und Beruf", "B2", "E-Mail an eine Kollegin", 5, &focus, &[]);
    match ask::<GeneratedPassage>(llm, spec, &system, &user, 0.8).await {
        Ok((p, secs)) => lines.push(format!(
            "  [Rückübersetzung mit Schwerpunkten {secs:.1}s] {}\n    {}",
            p.title,
            p.segments.iter().map(|s| s.de.as_str()).collect::<Vec<_>>().join("\n    ")
        )),
        Err(e) => lines.push(format!("  [Rückübersetzung] ERROR {e:#}")),
    }
    // "+ Karte" on feedback: concept-focused cloze cards in fresh sentences.
    for (wrong, right, tag, expl, sentence) in [
        ("Egal, was Sie entscheiden", "Unabhängig davon, für welche Lösung Sie sich entscheiden", "", "Förmlicher und präziser.",
         "Unabhängig davon, für welche Lösung Sie sich entscheiden, ich bitte Sie, mir bis morgen Bescheid zu geben."),
        ("Wenn", "Als", "temporal-als-wenn", "Einmaliges Ereignis in der Vergangenheit: „als“ statt „wenn“.",
         "Als ich die Bestellung aufgegeben habe, betrug die Lieferzeit nur 3 Tage."),
        ("auf", "über", "verben-praeposition", "Nach „sich freuen“ über etwas Vergangenes steht „über + Akkusativ“.",
         "Sie hat sich sehr über das Geschenk gefreut."),
        ("Achtsamkeit", "Aufmerksamkeit", "wortwahl", "„Achtsamkeit“ = mindfulness; hier passt „Aufmerksamkeit“.",
         "Vielen Dank für Ihre Aufmerksamkeit."),
        ("über das nachgedacht", "darüber nachgedacht", "pronominaladverbien", "Bei Sachen steht das Pronominaladverb „darüber“ statt „über das“.",
         "Ich habe noch nicht darüber nachgedacht."),
        ("tiefere Miete", "niedrigere Miete", "wortwahl", "Bei Mietpreisen verwendet man „niedrig“ statt „tief“.",
         "Im Vorort zahlen wir eine niedrigere Miete."),
    ] {
        let (system, user) = prompts::custom_card(wrong, right, sentence, tag, expl);
        match ask::<PhraseCard>(llm, spec, &system, &user, 0.3).await {
            Ok((c, secs)) => lines.push(format!(
                "  [Karte {right}, {secs:.1}s] {} = {}\n    {}  →  {:?}\n    {}",
                c.de, c.en, c.satz, c.antworten, c.note
            )),
            Err(e) => lines.push(format!("  [Karte {right}] ERROR {e:#}")),
        }
        tokio::time::sleep(pacing(spec)).await;
    }
    lines
}

/// Real mistakes for the automatic phrase cards: `Card` should become one, `Skip` must not (typo, grammar only, equally
/// idiomatic, tied to one text), `Known` is covered by an existing card.
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    Card,
    Skip,
    Known,
}

const PHRASE_CASES: [(&str, &str, Pick, &str, &str, &str); 22] = [
    ("E1", "Das ist warum → Deshalb", Pick::Card, "That is why we should not only learn the dates.", "Das ist warum wir sollen nicht nur die Daten lernen.", "„Deshalb“ für die Folge."),
    ("E2", "das ist vielleicht warum → vielleicht ist das gerade der Grund, warum", Pick::Card, "but perhaps that is precisely why they remain alive", "aber das ist vielleicht warum sie noch am Leben sind", "Nicht idiomatisch."),
    ("E3", "noch am Leben → lebendig", Pick::Card, "Some customs change, but they remain alive.", "Natürlich ändern sich einige Gewohnheiten, aber sie sind noch am Leben.", "Bräuche sind „lebendig“."),
    ("E4", "zeigen an → zeigen", Pick::Card, "A number of studies show that not every examination is equally beneficial.", "Einige Studien zeigen an, dass nicht jede Untersuchung genauso nützlich ist.", "Studien zeigen, dass …"),
    ("I5", "ist es genug → reicht es", Pick::Card, "sometimes it is enough to monitor the finding at first", "manchmal ist es genug, den Befund zuerst zu überwachen", "„Es reicht“ ist idiomatischer."),
    ("I6", "gehen zum Arzt nur, wenn → gehen erst zum Arzt, wenn", Pick::Card, "Many people only go to the doctor when they have symptoms", "Viele Leute gehen zum Arzt nur, wenn sie Symptome haben", "„erst“ für den späten Zeitpunkt."),
    ("E7", "klare Abkommen machen → klare Absprachen treffen", Pick::Known, "we have to make clear agreements", "wir müssen klare Abkommen machen", "Kollokation."),
    ("E8", "mehr und mehr wichtigen Rollen → eine immer größere Rolle", Pick::Known, "plays an increasingly important role", "spielt mehr und mehr wichtigen Rollen", "immer + Komparativ."),
    ("I9", "wird es klar → stellt sich heraus", Pick::Known, "it often turns out that", "wird es oft klar, dass", "Idiomatischer."),
    ("E10", "zu der Leute hören → den Leuten zuhören", Pick::Known, "listen to the people", "zu der Leute hören", "zuhören + Dativ."),
    ("E11", "schön → schon", Pick::Skip, "I have already read it.", "Ich habe es schön gelesen.", "Tippfehler."),
    ("E12", "Bufund → Befund", Pick::Skip, "monitor the finding", "den Bufund überwachen", "Rechtschreibung."),
    ("I13", "hat … gezeigt → zeigte", Pick::Skip, "my grandfather showed me a letter", "hat mein Großvater mir einen Brief gezeigt", "Präteritum statt Perfekt; beides möglich."),
    ("I14", "Mit meinen Patienten bespreche ich → Ich bespreche mit meinen Patienten", Pick::Skip, "I discuss their age with my patients", "Mit meinen Patienten bespreche ich ihr Alter", "Beides richtig."),
    ("I15", "das Individuum → den einzelnen Menschen", Pick::Skip, "what political decisions mean for the individual", "was politische Entscheidungen für das Individuum bedeuten", "Beides möglich."),
    ("E16", "Georgia → Georgien", Pick::Skip, "a trip to Georgia", "eine Reise nach Georgia", "Ländername."),
    ("E17", "einen → einem", Pick::Skip, "with a festival", "mit einen Fest", "mit + Dativ."),
    ("E18", "Änderungen → Veränderungen", Pick::Card, "changes can be detected early", "können Änderungen früh entdeckt werden", "Körperliche „Veränderungen“."),
    ("I19", "mache ich Training im Studio → trainiere ich im Studio", Pick::Card, "", "Zweimal pro Woche mache ich Training im Studio.", "Idiomatischer."),
    ("E20", "die Zeit, die sie gebrauchen haben → die Zeit, die sie verbracht haben", Pick::Known, "the time they spent with friends", "die Zeit, die sie mit ihren Freunden gebrauchen haben", "Zeit verbringen."),
    ("I21", "Wenn sie weniger als drei Stunden ist → Wenn sie weniger als drei Stunden dauert", Pick::Known, "", "Wenn die Fahrt weniger als drei Stunden ist, nehme ich den Zug.", "„dauern“."),
    ("I22", "das von den Anwohnern organisiert wird → von den Bewohnern organisierte", Pick::Skip, "which is organized by the residents", "das von den Anwohnern organisiert wird", "Partizipialattribut."),
];

/// Automatic phrase cards: writes cards with the model, lets the same model solve them blind and scores the choice.
/// `PHRASE_SOLVER=<spec>` uses another model as the solver, `PHRASE_FILE=<path>` real mistakes (one line each) instead of
/// the fixed cases, together with a sample of the daily sentences.
async fn phrase_samples(llm: &llm::Llm, spec: &str) -> Vec<String> {
    let dir = std::path::Path::new("data/formen");
    let mut existing = Vec::new();
    for file in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let set: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file.path()).unwrap_or_default()).unwrap_or_default();
        if matches!(set["kind"].as_str(), Some("satz" | "rektion")) {
            existing.extend(set["forms"].as_array().into_iter().flatten().map(|f| match f["hinweis"].as_str() {
                Some(h) if set["kind"] == "rektion" && !h.is_empty() => h.to_string(),
                _ => f["stichwort"].as_str().unwrap_or_default().to_string(),
            }));
        }
    }
    let existing = existing.join("; ");
    let solver = std::env::var("PHRASE_SOLVER").unwrap_or_else(|_| spec.to_string());
    // Two batches at once, about as many mistakes each as the app collects between two runs.
    let own = std::env::var("PHRASE_FILE").ok().and_then(|p| std::fs::read_to_string(p).ok());
    let lines: Vec<String> = match &own {
        Some(text) => text.lines().map(str::to_string).collect(),
        None => PHRASE_CASES.iter().map(|(id, change, _, en, own, note)| format!("{id} | {change} | {en} | {own} | {note}")).collect(),
    };
    let batch = async |lines: &[String]| -> anyhow::Result<(Vec<prompts::PhraseDraft>, Vec<prompts::PhraseSolution>, f64, f64)> {
        let (system, user) = prompts::phrase_cards(&lines.join("\n"), &existing, 6);
        let (drafts, secs) = ask::<prompts::PhraseDrafts>(llm, spec, &system, &user, 0.4).await?;
        let blind: Vec<(usize, &str, &str)> = drafts.cards.iter().enumerate().map(|(i, c)| (i + 1, c.en.as_str(), c.satz.as_str())).collect();
        if blind.is_empty() {
            return Ok((Vec::new(), Vec::new(), secs, 0.0));
        }
        let (system, user) = prompts::phrase_solve(&blind);
        let (s, solve_secs) = ask::<prompts::PhraseSolutions>(llm, &solver, &system, &user, 0.1).await?;
        let found = (1..=blind.len()).map(|n| s.solutions.iter().find(|x| x.n == n).cloned().unwrap_or_default()).collect();
        Ok((drafts.cards, found, secs, solve_secs))
    };
    let (first, second) = lines.split_at(lines.len() / 2);
    let (mut cards, mut solutions, mut times) = (Vec::new(), Vec::new(), Vec::new());
    for part in <[_; 2]>::from(tokio::join!(batch(first), batch(second))) {
        match part {
            Ok((c, s, secs, solve)) => {
                cards.extend(c);
                solutions.extend(s);
                times.push(format!("{secs:.0}+{solve:.0}s"));
            }
            Err(e) => return vec![format!("  [Ausdrücke] ERROR {e:#}")],
        }
    }
    let mut lines = vec![format!("  [Ausdrücke] {} Karten, Blindprüfung mit {solver} ({})", cards.len(), times.join(", "))];
    let (mut wrong_pick, mut kept) = (Vec::new(), 0);
    let mut covered = std::collections::HashSet::new();
    for (i, c) in cards.iter_mut().enumerate() {
        let picks: Vec<Pick> = c.ids.iter().filter_map(|id| PHRASE_CASES.iter().find(|p| p.0 == id)).map(|p| p.2).collect();
        covered.extend(c.ids.iter().cloned());
        if !picks.contains(&Pick::Card) {
            wrong_pick.push(c.de.clone());
        }
        let checked = prompts::check_draft(c).and_then(|()| {
            prompts::confirm_draft(c, &solutions[i])
        });
        kept += checked.is_ok() as usize;
        lines.push(format!(
            "    {} {:?} {}\n        {}\n        {}  →  {}   (Falle: {})\n        {}{}",
            if checked.is_ok() { '✓' } else { '✗' }, c.ids, c.de, c.en, c.satz, c.antworten.join(" / "), c.falle, c.note,
            checked.err().map(|e| format!("\n        VERWORFEN: {e}")).unwrap_or_default()
        ));
    }
    if own.is_some() {
        let phrases: Vec<String> = cards.iter().take(2).map(|c| c.de.clone()).collect();
        let (system, user) = prompts::daily_sentences(3, &phrases, &[], &[]);
        match ask::<GeneratedPassage>(llm, spec, &system, &user, 0.8).await {
            Ok((p, secs)) => lines.push(format!(
                "    Drei Sätze zu {phrases:?} ({secs:.0}s)\n{}",
                p.segments.iter().map(|s| format!("        {}\n          {}", s.en, s.de)).collect::<Vec<_>>().join("\n")
            )),
            Err(e) => lines.push(format!("    Drei Sätze: ERROR {e:#}")),
        }
        return lines;
    }
    let missed: Vec<&str> = PHRASE_CASES.iter().filter(|p| p.2 == Pick::Card && !covered.contains(p.0)).map(|p| p.0).collect();
    lines.push(format!("    => {kept}/{} bestanden · falsch gewählt: {wrong_pick:?} · ausgelassen: {missed:?}", cards.len()));
    lines
}

fn default_db_path() -> String {
    if let Ok(path) = std::env::var("DB_PATH")
        && !path.trim().is_empty()
    {
        return path;
    }
    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        let app_support = std::path::PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Deutsch Trainer")
            .join("deutsch.db");
        if app_support.exists() || !std::path::Path::new("deutsch.db").exists() {
            return app_support.to_string_lossy().into_owned();
        }
    }
    "deutsch.db".into()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let specs: Vec<String> = std::env::args().skip(1).collect();
    anyhow::ensure!(!specs.is_empty(), "usage: cargo run --example probe -- <model spec>...");
    let db_path = default_db_path();
    let keys_path = std::path::Path::new(&db_path).with_file_name("api-keys.json");
    let auth_path = std::path::Path::new(&db_path).with_file_name("chatgpt-auth.json");
    let keys = llm::Keys::load(&keys_path)?;
    let llm = Arc::new(llm::Llm::new(keys, Arc::new(chatgpt::ChatGpt::load(auth_path)?))?);
    let cur = Arc::new(curriculum::Curriculum::load()?);

    let mut handles = Vec::new();
    for spec in specs.clone() {
        let (llm, cur) = (llm.clone(), cur.clone());
        handles.push(tokio::spawn(async move {
            let results = run_model(llm.clone(), cur.clone(), spec.clone()).await;
            let only = std::env::var("PROBE_ONLY").unwrap_or_default();
            let samples = match only.as_str() {
                "" | "samples" => generation_samples(&llm, &cur, &spec).await,
                "folgeaufgaben" => follow_up_samples(&llm, &cur, &spec).await,
                "hartnaeckig" => stubborn_samples(&llm, &cur, &spec).await,
                "aufgaben" => drill_samples(llm.clone(), cur.clone(), &spec).await,
                "ausdruecke" => phrase_samples(&llm, &spec).await,
                "fragen" => question_samples(&llm, &spec).await,
                _ => Vec::new(),
            };
            (results, samples)
        }));
    }

    let names: Vec<&'static str> = selected().iter().map(|c| c.name).collect();
    let mut finished = Vec::new();
    for handle in handles {
        finished.push(handle.await?);
    }
    let mut tokens: std::collections::HashMap<String, (u64, u64)> = Default::default();
    for (model, t) in llm.take_usage() {
        let e = tokens.entry(model).or_default();
        e.0 += t;
        e.1 += 1;
    }
    println!("{:<58} {:>6} {:>7} {:>8} {:>6} {:>10}", "model", "cases", "checks", "median", "fails", "tok/call");
    let mut details = Vec::new();
    let focused = std::env::var("PROBE_ONLY").is_ok(); // show passing cases too
    for (spec, (results, samples)) in specs.iter().zip(finished) {
        let (sum, calls) = tokens.get(llm::base_spec(spec)).copied().unwrap_or_default();
        let ok: Vec<&Outcome> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
        let full = ok.iter().filter(|o| o.passed == o.total).count();
        let (p, t) = ok.iter().fold((0, 0), |(p, t), o| (p + o.passed, t + o.total));
        let mut secs: Vec<f64> = ok.iter().map(|o| o.secs).collect();
        secs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let median = secs.get(secs.len() / 2).copied().unwrap_or(f64::NAN);
        let errors = results.len() - ok.len();
        let per_call = if calls > 0 { sum / calls } else { 0 };
        println!("{spec:<58} {full:>3}/{:<2} {p:>3}/{t:<3} {median:>7.1}s {errors:>6} {per_call:>10}", results.len());
        details.push(format!("\n=== {spec}"));
        for (name, r) in names.iter().zip(&results) {
            match r {
                Ok(o) if o.passed == o.total && !focused => {}
                Ok(o) => details.push(format!("  {} {name} ({:.1}s): {}", if o.passed == o.total { '✓' } else { '✗' }, o.secs, o.detail)),
                Err(e) => details.push(format!("  ! {name}: {}", e.chars().take(200).collect::<String>())),
            }
        }
        details.push("  -- generation samples --".into());
        details.extend(samples);
    }
    println!("{}", details.join("\n"));
    record_usage(&tokens)
}

/// Record probe tokens in the app database so daily budgets stay accurate.
fn record_usage(tokens: &std::collections::HashMap<String, (u64, u64)>) -> anyhow::Result<()> {
    let path = default_db_path();
    if !std::path::Path::new(&path).exists() {
        return Ok(());
    }
    let mut conn = rusqlite::Connection::open(&path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
    let tx = conn.transaction()?;
    for (model, (sum, calls)) in tokens {
        tx.execute(
            "INSERT INTO llm_calls (ts, model, requests, tokens) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![now, model, *calls as i64, *sum as i64],
        )?;
    }
    tx.commit()?;
    println!("\nrecorded probe usage in {path}");
    Ok(())
}
