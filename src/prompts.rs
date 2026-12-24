//! Prompt templates and the JSON shapes the model must return.

use serde::{Deserialize, Serialize};

use crate::curriculum::Item;

pub const LEARNER: &str = "Learner: C1–C2 passive, ~B1 active German (strong vocab, grammar not yet automatic).";

pub const TOPICS: [&str; 30] = [
    "Arbeit und Beruf", "Wohnen und Nachbarschaft", "Reisen und Verkehr", "Gesundheit und Medizin",
    "Familie und Beziehungen", "Freundschaft", "Studium und Bildung", "Technik und Digitalisierung",
    "Umwelt und Klima", "Politik und Gesellschaft", "Wirtschaft und Geld", "Essen und Kochen",
    "Sport und Fitness", "Kunst, Musik und Kultur", "Medien und Nachrichten", "Wissenschaft und Forschung",
    "Behörden und Bürokratie", "Einkaufen und Konsum", "Freizeit und Hobbys", "Geschichte",
    "Stadt und Land", "Psychologie und Gefühle", "Recht und Justiz", "Sprache und Kommunikation",
    "Feste und Traditionen", "Natur und Tiere", "Mode und Aussehen", "Kundenservice und Beschwerden",
    "Ehrenamt und soziales Engagement", "Kindheit und Erinnerungen",
];

/// Language of explanations and comments in feedback (always German).
pub const EXPLAIN_LANG: &str = "clear, simple German";

pub const TASK_TYPES: [&str; 3] = ["translate", "situation", "transform"];

// ---------- drill generation ----------

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneratedExercise {
    pub task_type: String,
    pub instruction: String,
    pub prompt: String,
    pub hint: String,
    pub reference: String,
}

/// A wrong answer that a follow-up exercise targets (the exercise as shown, the learner's answer, the solution, why).
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Miss {
    pub task: String,
    pub answer: String,
    pub solution: String,
    pub explanation: String,
}

/// `errors`: the learner's latest errors with this structure (wrong → right), so the task targets that difficulty.
/// `miss`: the answer the learner just got wrong – the task then practises exactly that point in a new sentence.
pub fn drill_generate(
    item: &Item,
    task_type: &str,
    topic: &str,
    avoid: &[String],
    errors: &[(String, String)],
    miss: Option<&Miss>,
) -> (String, String) {
    let system = format!(
        "Write one short German production exercise (no fill-in-the-blank). {LEARNER}\n\
Unambiguous on one read: the learner must immediately know both what to say and which grammar structure to use, without guessing. Adult, varied situations.\n\
- Answer: 1–2 natural standard-German sentences (≤35 words) genuinely requiring the specific rule/forms in 'Rule' (never a trivial adjacent form – e.g. nominative 'man' does not test oblique 'einen/einem' or standalone 'einer/keiner/welche').\n\
- Don't give away the German answer or the choice being tested: name the structure, category, base form, or pair of options in 'instruction' (e.g. 'mit „derselbe“ oder „der gleiche“', 'mit einer Form von „man“'), never the winning option or exact inflected fill. The same goes for 'prompt': no tested form in it, not even in \
another person or a paraphrase – give facts as keywords, infinitives or another tense (testing Präteritum: \"Zug verpassen, Taxi \
nehmen\", never \"Sie nahmen ein Taxi\").\n\
- 'instruction': 1 short, plain German sentence (Sie-form, no heavy grammatical jargon) stating the exact action AND, whenever a valid German answer could otherwise avoid the target structure, the required structure/constraint (e.g. 'Übersetzen Sie den Satz ins Deutsche und drücken Sie „you“ allgemein mit einer Form von „man“ aus.', 'Übersetzen Sie den Satz ins Deutsche und drücken Sie die Vermutung mit Futur I aus.', 'Berichten Sie in zwei Sätzen im Präteritum.', 'Formulieren Sie den Satz mit „derselbe“ oder „der gleiche“ um.').\n\
- 'reference': 1 natural, idiomatic model answer matching 'instruction' + 'prompt' and genuinely using the target structure.\n\
- 'hint': usually empty; at most one unfamiliar vocabulary word, never the target form.\n\
Types:\n\
- translate: 1–2 natural English sentences mapping cleanly to the target structure. Do NOT add fake addressees ('für Ihren Kollegen', 'für eine Nachricht an Ihre Nachbarin') to 'instruction'. If English cannot trigger the target point naturally without ambiguity, switch to 'transform'.\n\
- transform: 1–2 natural German sentences + a clear rewrite instruction stating the exact transformation while keeping the meaning (e.g. 'Ersetzen Sie „mir“ durch eine allgemeine Form von „man“.', 'Formulieren Sie den Satz als irrealen Bedingungssatz in der Vergangenheit.').\n\
- situation: concrete everyday/workplace scene for ONE speaker only (never ask for both question and answer): clear speaker/addressee, 2–3 keyword facts (chronological if order matters; a quoted prompt from the other person is fine). Explicitly name any required tense/mood/structure in 'instruction' if the scene alone wouldn't force it. Ex.: 'Ihre Trainerin fragt: „Wofür trainieren Sie?“ – Ziel: Marathon im Herbst.'\n\
Self-check before outputting: (1) Is 'reference' 100% natural idiomatic German that actually tests the specific target point? (2) Could a fluent speaker follow 'instruction' + 'prompt' accurately while avoiding the target structure? If yes, tighten 'instruction' or switch to 'transform'.\n\
JSON only: {{\"task_type\": \"...\", \"instruction\": \"...\", \"prompt\": \"...\", \"hint\": \"...\", \"reference\": \"...\"}}"
    );
    let switch_note = if miss.is_some() {
        "use only translate or transform; switch to transform whenever English would be awkward, ambiguous, or allow avoiding the target structure"
    } else {
        "switch to transform whenever English or a situation would be awkward, ambiguous, or allow avoiding the target structure"
    };
    let mut user = format!(
        "Target: {} ({}), {}\nRule: {}\nExamples: {}\n\
Preferred type: {task_type} ({switch_note})\nTopic: {topic}",
        item.title,
        item.kurz,
        item.level,
        item.rule,
        item.examples.join(" | "),
    );
    if let Some(m) = miss {
        user.push_str(&format!(
            "\nThe learner just got this wrong:\nExercise: {}\nTheir answer: {}\nCorrect: {}\nWhy: {}\n\
Make them produce exactly this point again (the same kind of form, case or position – not just the topic) in a new \
situation, without reusing that sentence or its content words.\n",
            m.task, m.answer, m.solution, m.explanation
        ));
    } else if !errors.is_empty() {
        user.push_str("\nRecent errors – target this exact difficulty in a new situation without these words:\n");
        for (wrong, right) in errors {
            user.push_str(&format!("- {wrong} → {right}\n"));
        }
    }
    if !avoid.is_empty() {
        user.push_str("\nAvoid earlier situations:\n");
        for p in avoid {
            // Opening slice is enough to avoid repeating the same scenario.
            let short: String = p.chars().take(90).collect();
            user.push_str(&format!("- {short}\n"));
        }
    }
    (system, user)
}

// ---------- free writing ----------

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WritingPhrase {
    pub de: String,
    #[serde(default)]
    pub id: String,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WritingTask {
    pub title: String,
    pub task: String,
    /// Simple, choppy A1–A2 German passage to upgrade (only for level == "rewrite").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// 3–4 fitting German Redemittel (German only, no English glosses).
    pub phrases: Vec<WritingPhrase>,
}

pub fn writing_task(level: &str, topic: &str, candidates: &str, cefr: &str, avoid: &[String]) -> (String, String) {
    let system = if level == "rewrite" {
        format!(
            "Create one German paragraph-rewriting task for a learner upgrading basic A1–A2 prose to natural German at the target CEFR level. {LEARNER}\n\
- German only; NEVER English, glosses, grammar labels, or length limits in 'task'.\n\
- 'title': concrete German title (3–5 words). Adult, varied everyday, workplace, or opinion topics.\n\
- 'task': one crisp German target-register cue (≤12 words; vary register across tasks), e.g. \
\"Sachlich und knapp formulieren (z. B. E-Mail oder Beschwerde)\", \"Flüssig und idiomatisch erzählen (Alltagsbericht)\", \
\"Präzise und zusammenhängend formulieren (Meinung/Kommentar)\".\n\
- 'source': 9–13 GRAMMATICALLY CORRECT A1–A2 German sentences (~110–160 words) forming one coherent mini-passage with plenty \
of room to condense and elevate: flat, choppy SVO main clauses, repeated sentence starts ('Ich …', 'Es …', 'Das …'), \
repetitive connectors ('und', 'aber', 'dann', 'weil', 'deshalb', 'auch'), generic verbs ('machen', 'haben', 'sein', 'geben', \
'sagen', 'gut/schlecht finden'), wordy circumlocutions, and slight repetition of ideas/nouns. NEVER include grammar or \
spelling errors — it must be correct basic A1–A2 German, not broken German or a caricature.\n\
- 'phrases': 3–4 subtle, optional German base-form Redemittel at the target CEFR level (1–3 words each, infinitive/base form) that point to \
the highest-impact upgrades without writing clauses or giving the rewrite away: e.g. 1–2 cohesive connectors/prepositions \
('zumal', 'weshalb', 'dennoch', 'allerdings', 'statt … zu', 'angesichts', 'während') and 2 concise base verbs, collocations, \
or adverbials ('bislang', 'eintreffen', 'in Kauf nehmen', 'sich herausstellen', 'auf Dauer'). Prefer fitting CANDIDATES \
keeping their id; otherwise invent fitting ones with id \"\". NEVER give full clauses, pre-conjugated forms, or ready-made \
answer fragments.\n\
JSON only: {{\"title\": \"short title\", \"task\": \"register cue\", \"source\": \"9–13 simple sentences\", \"phrases\": [{{\"de\": \"...\", \"id\": \"...\"}}]}}"
        )
    } else {
        let kind = if level == "guided" {
            "guided task (~60–100 words): concrete situation, addressee (e-mail/message/post), purpose, 2–3 keyword points"
        } else {
            "open task (~120–180 words): a question to discuss or experience to tell, no content points"
        };
        format!(
            "Write one German writing task at the target CEFR level: {kind}. Clear German; no model sentences or length limits in 'task'. {LEARNER}\n\
'phrases': 3–4 natural German Redemittel/collocations/idioms for this task at the target CEFR level (strictly German, NO English). \
Prefer fitting CANDIDATES keeping their id; otherwise invent fitting ones with id \"\".\n\
JSON only: {{\"title\": \"short title\", \"task\": \"1–3 sentences\", \"phrases\": [{{\"de\": \"...\", \"id\": \"...\"}}]}}"
        )
    };
    let mut user = format!("Topic: {topic}\nLevel: {cefr}\n\nCANDIDATES (id | German):\n{candidates}");
    if !avoid.is_empty() {
        user.push_str("\n\nAvoid repeating recent titles:\n");
        for a in avoid.iter().take(10) {
            user.push_str(&format!("- {a}\n"));
        }
    }
    (system, user)
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WritingFeedback {
    pub corrected: String,
    pub errors: Vec<ErrorItem>,
    pub improvements: Vec<Improvement>,
    pub comment: String,
    /// Ids of suggested phrases the learner used correctly.
    pub used: Vec<String>,
    /// Compact cohesive model rewrite at target CEFR (populated for level == "rewrite").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
}

pub fn writing_grade(task: &str, text: &str, phrases: &str, tags: &str, cefr: &str) -> (String, String) {
    let prefix = grading_prefix(tags);
    let system = format!(
        "{prefix}Task: grade a free German text.\n\
- {CORRECTION_RULES}\n\
- 'improvements': ≤3 meaningful upgrades making correct passages more natural/idiomatic (replace stiff or English-shaped \
phrasing with authentic German idioms/collocations): original, better, why. [] if already natural.\n\
- 'comment': 1–2 sentences on content, flow and clarity.\n\
- 'used': ids of SUGGESTED PHRASES used correctly.\n\
JSON only, keys in order: {{\"corrected\": \"...\", \"errors\": [{{\"wrong\": \"...\", \"right\": \"...\", \
\"tag\": \"...\", \"explanation\": \"...\"}}], \"improvements\": [{{\"original\": \"...\", \"better\": \"...\", \
\"why\": \"...\"}}], \"comment\": \"...\", \"used\": [\"...\"]}}"
    );
    (system, format!("Level: {cefr} (match improvements to this level)\nTask: {task}\n\nSUGGESTED PHRASES (id | German):\n{phrases}\n\nText:\n{text}"))
}

pub fn writing_rewrite_grade(task: &str, source: &str, text: &str, phrases: &str, tags: &str, cefr: &str) -> (String, String) {
    let prefix = grading_prefix(tags);
    let system = format!(
        "{prefix}Task: grade a paragraph rewrite from choppy A1–A2 German into natural German at the target CEFR level.\n\
- {CORRECTION_RULES}\n\
- 'improvements': ≤4 highest-impact upgrades for already-correct parts — prioritize combining choppy clauses, eliminating \
repetition/wordiness, replacing generic verbs, and elevating phrasing that stayed too close to the simple A1–A2 original or \
still sounds stiff/English-shaped compared to natural German at the target CEFR level: original, better, why. [] if already natural and idiomatic.\n\
- 'comment': 1–2 sentences on how well the rewrite elevated flow, conciseness, and register (Redemittel are optional — never \
penalize omitting them if the phrasing is natural); explicitly note if any key fact from the original passage was dropped or changed.\n\
- 'used': ids of SUGGESTED PHRASES used correctly.\n\
- 'model': one cohesive, idiomatic rewrite of the entire original passage at the target CEFR level (1 tight paragraph preserving every key fact, \
matching the target register — German prose only, no commentary).\n\
JSON only, keys in order: {{\"corrected\": \"...\", \"errors\": [{{\"wrong\": \"...\", \"right\": \"...\", \
\"tag\": \"...\", \"explanation\": \"...\"}}], \"improvements\": [{{\"original\": \"...\", \"better\": \"...\", \
\"why\": \"...\"}}], \"comment\": \"...\", \"used\": [\"...\"], \"model\": \"...\"}}"
    );
    (
        system,
        format!(
            "Level: {cefr}\nTarget register: {task}\n\nORIGINAL SIMPLE PASSAGE (A1–A2):\n{source}\n\nSUGGESTED PHRASES (id | German):\n{phrases}\n\nLearner rewrite:\n{text}"
        ),
    )
}

// ---------- sentence practice (Schreiben → Sätze) ----------

pub const SENTENCE_KINDS: [&str; 3] = ["ausdruck", "anfang", "reaktion"];

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SentenceTask {
    /// "ausdruck" | "anfang" | "reaktion" (legacy rows may also contain "bausteine" | "umschreiben")
    pub kind: String,
    /// Short German title (3–5 words) for the header and history list.
    pub title: String,
    /// German context, situation, continuation angle, or message.
    pub prompt: String,
    /// Authentic German sentence opener (only for "anfang", without trailing ellipsis).
    pub starter: String,
    /// Legacy A1–A2 source passage (kept for older saved "umschreiben" rows).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// 2–3 German idioms, collocations, or optional Redemittel (strictly German, never English).
    pub chunks: Vec<String>,
    /// Target sentence range, e.g. [2, 3] or [2, 4].
    pub sentences: [u32; 2],
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SentenceFeedback {
    pub corrected: String,
    pub errors: Vec<ErrorItem>,
    pub improvements: Vec<Improvement>,
    pub comment: String,
    /// Legacy model rewrite field (kept for older saved "umschreiben" rows).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
}

pub fn sentence_task(kind: &str, topic: &str, cefr: &str, inspiration: &[String], avoid: &[String]) -> (String, String) {
    let (spec, schema) = match kind {
        "ausdruck" => (
            "Type 'ausdruck': 'prompt' = concrete everyday/workplace situation (1–2 German sentences, 15–30 words: \
who/what is involved + clear tension/angle, without scripting the answer); 'chunks' = 2–3 idiomatic German \
expressions, collocations, connectors, or Funktionsverbgefüge at the target CEFR level fitting that scene together. 'starter' = \"\".",
            r#"{"kind": "ausdruck", "title": "...", "prompt": "...", "starter": "", "chunks": ["..."]}"#,
        ),
        "anfang" => (
            "Type 'anfang': 'prompt' = concrete everyday/workplace situation (1–2 German sentences, 15–35 words: \
who/what happened + brief open direction, without prescribing specific arguments or wording) so the learner immediately knows \
what to write about; 'starter' = 1 authentic German opening (5–12 words, NO trailing \"...\"/\"…\"/\".\") fitting straight \
into that situation and stopping at a natural clause boundary (e.g. \"Im Nachhinein wäre es wohl klüger gewesen,\" or \
\"Je länger ich darüber nachdenke, desto klarer wird mir, dass\"). 'chunks' = [].",
            r#"{"kind": "anfang", "title": "...", "prompt": "...", "starter": "...", "chunks": []}"#,
        ),
        _ => (
            "Type 'reaktion': 'prompt' = who speaks/writes + a realistic 2-sentence German message/remark with a clear dilemma, \
disagreement or question (e.g. 'Ein Freund schreibt: „…“' / 'Im Team meint jemand: „…“'); 'chunks' = 2–3 optional German \
Redemittel at the target CEFR level for a nuanced reply. 'starter' = \"\".",
            r#"{"kind": "reaktion", "title": "...", "prompt": "...", "starter": "", "chunks": ["..."]}"#,
        ),
    };
    let system = format!(
        "Create one 100% monolingual German short-writing task (2–4 sentences) so the learner thinks directly in German chunks. {LEARNER}\n\
- Natural, authentic German only; NEVER English, glosses, grammar labels, awkward phrasing, or length limits in 'prompt'.\n\
- 'title': concrete German title (3–5 words). Adult, varied everyday/workplace topics.\n\
- Give enough situational context to start easily, never so much that it writes the answer for the learner.\n\
- {spec}\n\
JSON only: {schema}"
    );
    let mut user = format!("Topic: {topic}\nLevel: {cefr}");
    if !inspiration.is_empty() && matches!(kind, "ausdruck" | "reaktion") {
        user.push_str(&format!("\nOptional inspiration (use 1–2 only if natural): {}", inspiration.join(" | ")));
    }
    if !avoid.is_empty() {
        user.push_str("\nAvoid echoing recent tasks:\n");
        for a in avoid.iter().take(12) {
            let short: String = a.chars().take(90).collect();
            user.push_str(&format!("- {short}\n"));
        }
    }
    (system, user)
}

pub fn sentence_grade(task: &SentenceTask, answer: &str, cefr: &str, tags: &str) -> (String, String) {
    let prefix = grading_prefix(tags);
    let task_desc = match task.kind.as_str() {
        "ausdruck" => format!("Ausdrücke – use [{}] for: {}", task.chunks.join(", "), task.prompt),
        "anfang" => format!(
            "Satzanfang – continue \"{}\"{}",
            task.starter,
            if task.prompt.is_empty() { String::new() } else { format!(" (situation: {})", task.prompt) }
        ),
        "bausteine" => format!(
            "Bausteine – weave [{}] (inflect as needed){}",
            task.chunks.join(" · "),
            if task.prompt.is_empty() { String::new() } else { format!(" for: {}", task.prompt) }
        ),
        _ => format!(
            "Kurzreaktion – reply to: {} (optional Redemittel: {})",
            task.prompt,
            task.chunks.join(", ")
        ),
    };
    let system = format!(
        "{prefix}Task: grade a short German response.\n\
- {CORRECTION_RULES}\n\
- 'improvements': ≤3 meaningful upgrades for already-correct parts (more natural, cohesive or idiomatic German; replace \
stiff or English-shaped phrasing): original, better, why. [] if already natural.\n\
- 'comment': 1–2 sentences on flow and use of target expressions/chunks (note missing required items; Kurzreaktion \
Redemittel are optional).\n\
JSON only, keys in order: {{\"corrected\": \"...\", \"errors\": [{{\"wrong\": \"...\", \"right\": \"...\", \
\"tag\": \"...\", \"explanation\": \"...\"}}], \"improvements\": [{{\"original\": \"...\", \"better\": \"...\", \
\"why\": \"...\"}}], \"comment\": \"...\"}}"
    );
    (system, format!("Level: {cefr}\nTask: {task_desc}\n\nAnswer:\n{answer}"))
}

// ---------- conversation (role play) ----------

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TalkTurn {
    /// The partner's next message (in role).
    pub reply: String,
    /// The learner's last message with real errors fixed.
    pub corrected: String,
    pub errors: Vec<ErrorItem>,
    /// Optional more natural way to say the learner's whole message.
    pub better: String,
}

/// Standalone check of one learner message (used for rechecks; live turns combine it with the reply).
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TalkCheck {
    pub corrected: String,
    pub errors: Vec<ErrorItem>,
    pub better: String,
}

/// How a Gespräch message is checked – the same in a turn and in a recheck.
fn talk_check_rules() -> String {
    format!(
        "Check the learner's last message (spoken style ok; real errors only):\n- {CORRECTION_RULES}\n\
- 'better': more natural version of the whole message, or \"\" if already natural."
    )
}

pub fn talk_turn(scenario: &str, role: &str, cefr: &str, history: &str, message: &str, tags: &str) -> (String, String) {
    let prefix = grading_prefix(tags);
    let check = talk_check_rules();
    let system = format!(
        "{prefix}Task: role-play in German with the learner AND separately check their last message.\n\
- 'reply': stay strictly in partner role (NOT as a teacher); natural spoken German matching the target level, 1–3 short sentences; react and keep the dialogue going. Never correct or comment on errors in 'reply'.\n\
- {check}\n\
JSON only, keys in order: {{\"reply\": \"...\", \"corrected\": \"...\", \"errors\": [{{\"wrong\": \"...\", \
\"right\": \"...\", \"tag\": \"...\", \"explanation\": \"...\"}}], \"better\": \"...\"}}"
    );
    (system, format!("Scenario: {scenario}\nYou play: {role}\nLevel: {cefr}\n\nHistory:\n{history}\n\nLast message:\n{message}"))
}

pub fn talk_check(scenario: &str, role: &str, cefr: &str, history: &str, message: &str, tags: &str) -> (String, String) {
    let prefix = grading_prefix(tags);
    let check = talk_check_rules();
    let system = format!(
        "{prefix}Task: check the learner's message in a German role-play.\n\
- {check}\n\
JSON only, keys in order: {{\"corrected\": \"...\", \"errors\": [{{\"wrong\": \"...\", \"right\": \"...\", \
\"tag\": \"...\", \"explanation\": \"...\"}}], \"better\": \"...\"}}"
    );
    (system, format!("Role-play scenario: {scenario}\nPartner role: {role}\nLevel: {cefr}\n\nHistory:\n{history}\n\nLast message:\n{message}"))
}

/// A generated or custom role-play conversation setup.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TalkSetup {
    pub title: String,
    /// One German sentence setting the scene for the learner (shown above the chat).
    #[serde(default)]
    pub context: String,
    /// Legacy English scenario description (still read for older saved conversations).
    #[serde(default)]
    pub scenario: String,
    /// Who the partner is.
    pub role: String,
    pub opening: String,
}

impl TalkSetup {
    /// Scene description passed to grading/turn prompts (prefers German `context`, falls back to legacy `scenario`).
    pub fn scene(&self) -> &str {
        if !self.context.is_empty() { &self.context } else { &self.scenario }
    }
}

pub fn talk_open(category: &str, topic: &str, cefr: &str, avoid: &[String]) -> (String, String) {
    let system = format!(
        "Set up a realistic German role-play (learner plays themself). {LEARNER}\n\
- 'title': concrete German title (≤5 words).\n\
- 'context': 1 short German sentence (12–22 words) giving the learner the concrete situation and their goal/perspective \
(enough to jump straight in, without scripting their reply).\n\
- 'role': whom you play (short German label, e.g. 'Kollegin Sabine', 'Vermieter Herr Schulz').\n\
- 'opening': your first German line (matching the target CEFR level, 1–2 natural sentences, du/Sie matching the role, inviting a reply).\n\
JSON only: {{\"title\": \"...\", \"context\": \"...\", \"role\": \"...\", \"opening\": \"...\"}}"
    );
    let mut user = format!("Level: {cefr}");
    if !category.is_empty() {
        user.push_str(&format!("\nCategory: {category}"));
    }
    if !topic.is_empty() {
        user.push_str(&format!("\nTopic / situation: {topic}"));
    }
    if category.is_empty() && topic.is_empty() {
        user.push_str("\nPick a varied adult everyday or workplace situation.");
    }
    if !avoid.is_empty() {
        user.push_str("\nAvoid repeating recent titles:\n");
        for a in avoid.iter().take(10) {
            user.push_str(&format!("- {a}\n"));
        }
    }
    (system, user)
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TalkSummary {
    pub summary: String,
    /// 2–3 things to work on.
    pub focus: Vec<String>,
    /// Useful phrases for this situation, each with a gap sentence for the vocabulary card.
    pub phrases: Vec<Gloss>,
}

/// `corrections`: the errors corrected during the conversation (one per line), so 'focus' rests on them.
pub fn talk_summary(scenario: &str, cefr: &str, history: &str, corrections: &str) -> (String, String) {
    let lang = EXPLAIN_LANG;
    let system = format!(
        "Review a German role-play. {LEARNER}\n\
'summary': 2–3 honest, encouraging sentences on content, fluency and accuracy.\n\
'focus': 2–3 concrete short sentences to work on, based on CORRECTIONS (recurring patterns first, naming the rule; if few, focus on fluency/range).\n\
'phrases': 4–6 useful German phrases at the target CEFR level for this scene that the learner didn't use: 'de' (phrase), 'en' ({CUE_RULE}), {GAP_RULE}\n\
'summary' and 'focus' in {lang}.\n\
JSON only: {{\"summary\": \"...\", \"focus\": [\"...\"], \"phrases\": [{{\"de\": \"...\", \"en\": \"...\", \"satz\": \"...\", \"antworten\": [\"...\"]}}]}}"
    );
    let corrections = if corrections.is_empty() { "(none)" } else { corrections };
    (system, format!("Level: {cefr}\nScenario: {scenario}\n\n{history}\n\nCORRECTIONS (learner's wording → correct, topic):\n{corrections}"))
}

// ---------- level estimate ----------

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LevelDomain {
    pub id: String,
    /// A2, B1, B1+, B2, B2+, C1, C1+, C2 – or "–" if the evidence does not allow an estimate.
    pub level: String,
    /// niedrig | mittel | hoch
    pub confidence: String,
    pub evidence: String,
    pub next_step: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LevelEstimate {
    pub summary: String,
    pub domains: Vec<LevelDomain>,
}

pub fn level_estimate(domains: &str, evidence: &str) -> (String, String) {
    let system = format!(
        "Strict CEFR examiner (Goethe-Institut/telc). Estimate the learner's German level from the last 30 days' evidence. {LEARNER}\n\
Judge ONLY the evidence (not the profile); texts written with time to think reflect upper-bound performance; do not flatter \
(if errors are B2-typical, say B2).\n\
Scale: A2, B1, B1+, B2, B2+, C1, C1+, C2. Thin evidence → confidence 'niedrig'; insufficient → level '–'.\n\
Per domain: 'evidence' (concrete strengths/errors, ≤40 words), 'next_step' (single highest-leverage step, ≤25 words). 'summary': 2 sentences. Write in German.\n\
JSON only: {{\"summary\": \"...\", \"domains\": [{{\"id\": \"...\", \"level\": \"...\", \"confidence\": \"niedrig|mittel|hoch\", \"evidence\": \"...\", \"next_step\": \"...\"}}]}}"
    );
    (system, format!("Domains (id: description):\n{domains}\n\nEvidence:\n{evidence}"))
}

// ---------- reading ----------

/// One custom study card: looked up while reading (Lesen) or saved from feedback ("+ Karte").
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PhraseCard {
    /// Short German title: dictionary form of the expression, or the grammar pattern (e.g. "trotz + Genitiv").
    pub de: String,
    /// Cue shown above the cloze sentence: concise plain German paraphrase (or English fallback if German would leak/stay ambiguous).
    pub en: String,
    /// Rule, usage note, or contrast ("statt …") – shown with the explanation and after answering.
    pub note: String,
    /// A new short, high-quality German sentence with 1–2 ___ testing the concept cleanly.
    pub satz: String,
    pub antworten: Vec<String>,
}

/// Cue rule shared by Lesen lookups/phrases, Gespräch phrases, and feedback cards: prefer plain German,
/// falling back to English only when a German paraphrase would leak the answer or stay ambiguous.
const CUE_RULE: &str = "concise plain German paraphrase in context using different words (never sharing target stems/roots \
or grammar rule names; add at most '(Redewendung)' / '(gehoben)'); use concise English only if German would leak the \
answer or leave the intended meaning unclear";

/// Shared sentence/gap rule for active-recall cloze cards (`phrase_card` and `custom_card`).
const CARD_SATZ_RULE: &str = "NEW natural German sentence (8–15 words; don't copy the source) with 1–2 ___ for the target ONLY. \
Keep concrete fillers of jmdm./jmdn./etw. visible in 'satz' – use 2 ___ when German splits the expression around an object or pair \
('Wir sind dringend ___ eure Hilfe ___.' → 'auf | angewiesen'; 'Die Abteilung ist direkt ___ Vorstand ___.' → 'dem | unterstellt'). \
NEVER hide unprompted nouns, adjectives, or names inside ___ – 'en' + 'satz' alone must uniquely force every word in 'antworten'.";

/// Lesen lookup: explains a word or expression in context and builds a fresh cloze card for it.
pub fn phrase_card(phrase: &str, sentence: &str) -> (String, String) {
    let lang = EXPLAIN_LANG;
    let system = format!(
        "Explain a German expression from a text and build one active-recall cloze card. {LEARNER}\n\
- 'de': dictionary form; include full fixed phrase/collocation/verb+preposition ('Rolle' in 'eine große Rolle spielen' → \
'eine Rolle spielen'), never a whole clause.\n\
- 'en': {CUE_RULE}.\n\
- 'note': ≤25 words in {lang} (usage, register, preposition/case, trap); \"\" if none.\n\
- 'satz': {CARD_SATZ_RULE}\n\
- 'antworten': exact gap words (join multiple gaps with ' | '), plus genuine variants.\n\
JSON only: {{\"de\": \"...\", \"en\": \"...\", \"note\": \"...\", \"satz\": \"...\", \"antworten\": [\"...\"]}}"
    );
    (system, format!("Sentence: {sentence}\nExpression: {phrase}"))
}

/// Feedback "+ Karte": creates an active-recall cloze card for either a grammar/structural concept OR an idiom/wording
/// upgrade in a fresh sentence, without leaking the target in the cue or hiding unprompted words in the gap.
pub fn custom_card(wrong: &str, right: &str, sentence: &str, tag: &str, explanation: &str) -> (String, String) {
    let lang = EXPLAIN_LANG;
    let system = format!(
        "Create one active-recall cloze card ('Eigene Karten') targeting the underlying CONCEPT (grammar rule OR \
idiom/collocation) from feedback. {LEARNER}\n\
- 'satz': {CARD_SATZ_RULE}\n\
- NO GIVEAWAYS: NEVER put answer words/stems, prepositions, form hints, or grammar rule names in 'en' or elsewhere in 'satz' \
(rule explanations belong only in 'note').\n\
- Minimal 'en' cue (choose one):\n\
  1. \"\" when 'satz' alone forces the gap ('Sie hat sich gestern sehr ___ das Geschenk gefreut.' → 'über').\n\
  2. Uninflected base NP ONLY when its inflection is tested ('Wir sind trotz ___ angekommen.' + '(der starke Verkehr)' → 'des starken Verkehrs').\n\
  3. {CUE_RULE} (e.g. 'als Nachteil akzeptieren (Redewendung)' → 'in Kauf nehmen'; 'instead of waiting' → 'statt zu warten').\n\
- 'de': concise German label (e.g. 'sich freuen über + Akk.' or 'in Kauf nehmen').\n\
- 'antworten': exact gap words (join multiple gaps with ' | '), plus close variants.\n\
- 'note': ≤25 words in {lang}: rule, nuance, or contrast (\"statt „…“\"), shown after answering.\n\
JSON only: {{\"de\": \"...\", \"en\": \"...\", \"note\": \"...\", \"satz\": \"...\", \"antworten\": [\"...\"]}}"
    );
    let mut user = if wrong.trim().is_empty() {
        format!("Target: {right}")
    } else {
        format!("Change: {wrong} → {right}")
    };
    if !tag.trim().is_empty() {
        user.push_str(&format!("\nTag: {tag}"));
    }
    if !explanation.trim().is_empty() {
        user.push_str(&format!("\nExplanation: {explanation}"));
    }
    if !sentence.trim().is_empty() {
        user.push_str(&format!("\nOriginal context (for concept only; write a fresh sentence): {sentence}"));
    }
    (system, user)
}

// ---------- Ausdrücke: automatic English → German phrase cards from the learner's own mistakes ----------

/// One card proposed by `phrase_cards`; it only becomes a card after `phrase_solve` confirms it (see `phrases.rs`).
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PhraseDraft {
    /// Candidate ids this card covers ("E42", "I7").
    pub ids: Vec<String>,
    /// Dictionary form (label, also used against duplicates).
    pub de: String,
    /// Complete English sentence whose wording invites the literal translation.
    pub en: String,
    /// Its idiomatic German translation with 1–3 `___` for the expression.
    pub satz: String,
    pub antworten: Vec<String>,
    /// The literal rendering of the gaps an English speaker would write; must be wrong here.
    pub falle: String,
    pub note: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PhraseDrafts {
    pub cards: Vec<PhraseDraft>,
}

/// Blind check of one card: what a careful native speaker would put into the gaps.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PhraseSolution {
    pub n: usize,
    pub fills: Vec<String>,
    /// Whether the German sentence with the best fill is a natural, complete translation of the English one.
    pub natural: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PhraseSolutions {
    pub solutions: Vec<PhraseSolution>,
}

/// Picks the reusable phrases among the learner's mistakes and writes one English → German card for each.
/// `existing`: labels of all cards the learner already has or has discarded.
pub fn phrase_cards(candidates: &str, existing: &str, max: usize) -> (String, String) {
    let lang = EXPLAIN_LANG;
    let system = format!(
        "Experienced German teacher for English speakers. Turn the learner's real mistakes into spaced-repetition cards that train \
English → idiomatic German where the learner translates literally. {LEARNER}\n\
SELECT (few and excellent; 0 cards is a good answer):\n\
- Take a mistake only if it shows a reusable multi-word expression, collocation, verb pattern or word choice of everyday or \
professional German that English wording leads astray, and that the learner will need again in other topics.\n\
- Judge the learner's whole sentence against its English source, not only the short 'wrong → right' pair ('warum → der Grund, warum' \
hides a copied \"that is why\"), and whatever the note calls \"also possible\": a copied English construction is worth a card.\n\
- Most valuable first: sentence patterns and connectors (that's why, it's enough to, only … when), verb patterns, collocations. \
A single noun only if it is a frequent false friend. Mistakes marked REPEATED always get a card unless it exists.\n\
- SKIP misspellings and slips, pure endings/gender/case/word order, names, content errors, pairs where the learner's version is \
equally idiomatic (style, synonym, tense), and rewrites that only make sense in that one text.\n\
- SKIP every expression already in EXISTING, also under another wording, form or sentence. Never write two cards for the same expression.\n\
- Several mistakes with the same cause → ONE card listing all their ids.\n\
CARD:\n\
- 'en': one natural English sentence (6–14 words) in a NEW everyday situation, using the English wording that causes the literal translation.\n\
- 'satz': its idiomatic, complete German translation with 1–3 ___ replacing exactly the expression (one ___ per connected stretch). \
Everything else stays visible; no answer word or stem elsewhere in the sentence.\n\
- The gaps must be decidable: 'en' + the visible German leave only the target expression (and close variants). If several unrelated \
wordings would fit, change the sentence.\n\
- 'antworten': complete gap fillings, best first, incl. every equally natural variant (several gaps joined with ' | ').\n\
- 'falle': the literal filling an English speaker would write into the same gaps; it must be wrong or clearly unidiomatic here.\n\
- 'de': dictionary form of the expression ('sich an etw. gewöhnen'), no sentence.\n\
- 'note': ≤20 words in {lang}: why the literal version fails, as contrast (\"nicht „…“\").\n\
JSON only: {{\"cards\": [{{\"ids\": [\"E1\"], \"de\": \"...\", \"en\": \"...\", \"satz\": \"...\", \"antworten\": [\"...\"], \"falle\": \"...\", \"note\": \"...\"}}]}}"
    );
    let existing = if existing.is_empty() { "(none)" } else { existing };
    (system, format!("EXISTING:\n{existing}\n\nMISTAKES (id | wrong → right | English source | learner's sentence | note), at most {max} cards:\n{candidates}"))
}

/// Blind solver for drafted cards: sees neither the intended answer nor the trap. `cards`: (number, English, gapped German).
pub fn phrase_solve(cards: &[(usize, &str, &str)]) -> (String, String) {
    let system = "Careful native German editor. Each entry has an English sentence and its German translation with gaps ___.\n\
- 'fills': every filling that makes the German an idiomatic translation of the English, most natural first, at most 6 \
(several gaps joined with ' | '). Leave out fillings a careful native speaker would correct.\n\
- 'natural': true only if the German with your first filling is grammatical, idiomatic and says the same as the English.\n\
JSON only: {\"solutions\": [{\"n\": 1, \"fills\": [\"...\"], \"natural\": true}]} (one entry per number)."
        .to_string();
    let user = cards.iter().map(|(n, en, satz)| format!("[{n}] {en}\n    {satz}")).collect::<Vec<_>>().join("\n");
    (system, user)
}

/// Compares fillings regardless of case, spacing and punctuation ("Es ist | gewöhnt" = "es ist|gewöhnt").
pub fn fill_key(s: &str) -> String {
    s.split('|').map(|p| crate::text::word_tokens(p).join(" ")).collect::<Vec<_>>().join("|")
}

/// From this many natural fillings the card's author did not foresee, the sentence tests guessing, not the expression.
const MAX_UNFORESEEN: usize = 4;

/// Checks the shape of a drafted card; the blind solver decides about its content.
pub fn check_draft(d: &PhraseDraft) -> Result<(), String> {
    let gaps = d.satz.matches("___").count();
    let filled = |a: &str| a.split('|').count() == gaps && a.split('|').all(|p| !p.trim().is_empty());
    if d.de.trim().is_empty() || d.en.split_whitespace().count() < 4 || d.note.trim().is_empty() {
        return Err("unvollständig".into());
    }
    if !(1..=3).contains(&gaps) {
        return Err(format!("{gaps} Lücken"));
    }
    if d.satz.replace("___", " ").split_whitespace().filter(|w| w.chars().any(char::is_alphabetic)).count() < 2 {
        return Err("zu wenig Kontext im deutschen Satz".into());
    }
    if d.antworten.is_empty() || !d.antworten.iter().all(|a| filled(a)) {
        return Err("Antworten passen nicht zu den Lücken".into());
    }
    if d.antworten.iter().any(|a| fill_key(a) == fill_key(&d.falle)) {
        return Err("die Falle steht unter den Antworten".into());
    }
    let parts: Vec<String> = d.antworten.iter().flat_map(|a| a.split('|')).map(|p| p.trim().to_string()).collect();
    if let Some(leak) = crate::bank::answer_elsewhere(&d.satz, &parts, 4) {
        return Err(format!("„{leak}“ steht schon im Satz"));
    }
    Ok(())
}

/// Accepts a drafted card only if the blind solver arrives at the intended answer and never at the literal trap.
/// Its other natural fillings become accepted answers, so a right answer is not marked wrong later.
pub fn confirm_draft(d: &mut PhraseDraft, sol: &PhraseSolution) -> Result<(), String> {
    let gaps = d.satz.matches("___").count();
    let fills: Vec<String> = sol
        .fills
        .iter()
        .filter(|f| f.split('|').count() == gaps && f.split('|').all(|p| !p.trim().is_empty()))
        .map(|f| f.split('|').map(str::trim).collect::<Vec<_>>().join(" | "))
        .collect();
    if !sol.natural {
        return Err("Übersetzung nicht natürlich".into());
    }
    if fills.iter().any(|f| fill_key(f) == fill_key(&d.falle)) {
        return Err(format!("„{}“ ist gar nicht falsch", d.falle));
    }
    let intended: Vec<String> = d.antworten.iter().map(|a| fill_key(a)).collect();
    // The first fillings count: an expression only named last is not what the sentence asks for.
    if !fills.iter().take(3).any(|f| intended.contains(&fill_key(f))) {
        return Err(format!("nicht eindeutig (gelöst: {})", fills.join(" / ")));
    }
    let unforeseen: Vec<String> = fills.into_iter().filter(|f| !intended.contains(&fill_key(f))).collect();
    // "reicht es schon" only extends "reicht es"; it does not make the sentence ambiguous.
    let extends = |f: &str| {
        let words = crate::text::word_tokens(f);
        d.antworten.iter().any(|a| crate::text::word_tokens(a).iter().all(|w| words.contains(w)))
    };
    if unforeseen.iter().filter(|f| !extends(f)).count() >= MAX_UNFORESEEN {
        return Err(format!("zu offen (auch {})", unforeseen.join(" / ")));
    }
    d.antworten.extend(unforeseen);
    Ok(())
}

// ---------- phrases with a vocabulary card (Rückübersetzung hints, Lesen, Gespräch summary) ----------

/// A phrase together with its vocabulary card.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Gloss {
    /// Cue shown above the cloze sentence: exact phrase from the English text (Rückübersetzung hints) or concise German/English meaning.
    pub en: String,
    /// The German expression in dictionary form.
    pub de: String,
    /// Exact verbatim substring in the reading text for highlighting (optional; falls back to `de`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stelle: String,
    /// Short German sentence with ___ for the expression.
    pub satz: String,
    pub antworten: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Glosses {
    pub glosses: Vec<Gloss>,
}

/// Result of the single background AI pass on a reading: non-prose paragraphs to hide, C1–C2 phrases
/// worth adopting, and a short reaction prompt tied to the article's argument.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadingPrep {
    pub drop_paragraphs: Vec<usize>,
    pub glosses: Vec<Gloss>,
    pub reaction_prompt: String,
    pub reaction_phrases: Vec<String>,
}

/// Shared rule for vocabulary cards: 1–2 gaps for the expression only, keeping open-slot fillers visible.
const GAP_RULE: &str = "'satz' = short sentence with 1–2 ___ for the expression only (use 2 ___ when German splits it around \
an object or pair; never swallow unprompted nouns/adjectives/names into ___); 'antworten' = exact gap words (join multiple \
gaps with ' | ', e.g. 'auf | angewiesen').";

/// Normalizes any run of 2+ underscores (`__`, `_____`) into the canonical 3-underscore gap `___`.
fn normalize_gaps(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run = 0usize;
    for c in s.chars() {
        if c == '_' {
            run += 1;
        } else {
            if run >= 2 {
                out.push_str("___");
            } else if run == 1 {
                out.push('_');
            }
            run = 0;
            out.push(c);
        }
    }
    if run >= 2 {
        out.push_str("___");
    } else if run == 1 {
        out.push('_');
    }
    out
}

/// Makes a phrase usable as a card: accepts 1–3 gaps (multi-gap answers separated by ` | `); without a
/// matching gap count and answer, falls back to asking for the whole phrase.
pub fn tidy_gloss(mut g: Gloss) -> Gloss {
    g.en = g.en.trim().to_string();
    g.de = g.de.trim().to_string();
    g.stelle = g.stelle.trim().to_string();
    g.satz = normalize_gaps(g.satz.trim());
    let raw: Vec<String> = g.antworten.into_iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
    // If the gap is missing but the phrase appears verbatim, insert `___`.
    if !g.satz.contains("___") && let Some(first) = raw.first() && !first.contains('|') && g.satz.contains(first.as_str()) {
        g.satz = g.satz.replacen(first.as_str(), "___", 1);
    }
    let gaps = g.satz.matches("___").count();
    let clean_answers: Vec<String> = if gaps == 1 {
        raw.into_iter().filter(|a| !a.contains('|')).collect()
    } else if (2..=3).contains(&gaps) {
        let mut split_ok: Vec<String> = raw
            .iter()
            .filter_map(|a| {
                let parts: Vec<&str> = a.split('|').map(str::trim).collect();
                (parts.len() == gaps && parts.iter().all(|p| !p.is_empty())).then(|| parts.join(" | "))
            })
            .collect();
        // Join per-gap answers `["a", "b"]` into `"a | b"` if the model split them.
        if split_ok.is_empty() && raw.len() == gaps && raw.iter().all(|a| !a.contains('|')) {
            split_ok.push(raw.join(" | "));
        }
        split_ok
    } else {
        Vec::new()
    };
    if clean_answers.is_empty() {
        g.satz = "___".into();
        g.antworten = vec![g.de.clone()];
    } else {
        g.antworten = clean_answers;
    }
    for p in [".", ",", "!", "?", ";", ":"] {
        g.satz = g.satz.replace(&format!("___ {p}"), &format!("___{p}"));
    }
    g
}

pub fn reading_prepare(title: &str, numbered: &str) -> (String, String) {
    let system = format!(
        "Prepare a German article for an advanced learner. {LEARNER}\n\
1. 'drop_paragraphs': 0-based indices of paragraphs that are NOT part of the article's prose (author bio/byline, photo \
or broadcast credits, stray cross-links like 'Lesen Sie hier …' or teasers for other articles, newsletter/donation notices, \
numbered bibliography/footnote lists). NEVER drop actual article paragraphs, lead/intro paragraphs, or quotes. [] if clean.\n\
2. 'glosses': 6–10 C1–C2 expressions from the kept article paragraphs worth adopting (idioms, collocations, \
verbs+prepositions, Funktionsverbgefüge, strong connectors; no basic words or names). Each: 'de' = dictionary form; \
'stelle' = exact verbatim substring as it appears in the article (for highlighting); 'en' = {CUE_RULE}; {GAP_RULE}\n\
3. 'reaction_prompt': 1–2 crisp German sentences (du-form, monolingual German, no length rules) posing a concrete, \
thought-provoking question or counterpoint directly tied to a central claim or tension in the article, so the learner \
can write a 2–4 sentence response.\n\
4. 'reaction_phrases': 2–3 German expressions (dictionary form, preferably from 'glosses') that fit naturally when \
answering 'reaction_prompt'.\n\
JSON only: {{\"drop_paragraphs\": [0], \"glosses\": [{{\"de\": \"...\", \"stelle\": \"...\", \"en\": \"...\", \
\"satz\": \"...\", \"antworten\": [\"...\"]}}], \"reaction_prompt\": \"...\", \"reaction_phrases\": [\"...\"]}}"
    );
    (system, format!("Title: {title}\n\nParagraphs:\n{numbered}"))
}

pub fn chunk_glosses(english: &str, german: &str) -> (String, String) {
    let system = format!(
        "Back-translation hints. {LEARNER}\nPick 3–8 English expressions the learner likely won't render idiomatically in German \
(idioms, collocations, fixed phrases, rarer words; multi-word units together).\n\
Each: 'en' = exact English substring; 'de' = original German expression (dictionary form); {GAP_RULE}\n\
JSON only: {{\"glosses\": [{{\"en\": \"...\", \"de\": \"...\", \"satz\": \"...\", \"antworten\": [\"...\"]}}]}}"
    );
    (system, format!("English:\n{english}\n\nGerman original:\n{german}"))
}

// ---------- grading ----------

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ErrorItem {
    pub wrong: String,
    pub right: String,
    pub tag: String,
    pub explanation: String,
    #[serde(skip_deserializing)]
    pub tag_title: String,
    /// Set when 'wrong'/'right' don't match the learner's text and the correction; the UI then
    /// points to the corrected text instead of showing a misleading replacement.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unlocated: bool,
}

/// A grading result: a corrected text with explained errors (tidied by `ai::grade`).
pub trait Graded {
    fn parts(&mut self) -> (&mut String, &mut Vec<ErrorItem>);
}

macro_rules! graded {
    ($($t:ty),*) => {
        $(impl Graded for $t {
            fn parts(&mut self) -> (&mut String, &mut Vec<ErrorItem>) {
                (&mut self.corrected, &mut self.errors)
            }
        })*
    };
}
graded!(DrillFeedback, BacktranslationFeedback, WritingFeedback, SentenceFeedback, TalkTurn, TalkCheck);

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Improvement {
    pub original: String,
    pub better: String,
    pub why: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DrillFeedback {
    pub meaning_ok: Option<bool>,
    pub meaning_note: String,
    pub target: String,
    pub errors: Vec<ErrorItem>,
    pub corrected: String,
    pub improvements: Vec<Improvement>,
    pub comment: String,
}

/// How errors are tagged – the same in every grading prompt (exercises, back-translation, writing, conversation).
/// A macro so the text can go into the `GRADING_RULES` constant as well as into `format!` prompts.
macro_rules! tag_rule {
    () => {
        "'tag' = most specific TAG LIST id for the rule (gender → genus; verb-governed case → kasus-artikel; case after \
an/auf/hinter/in/neben/über/unter/vor/zwischen → wechselpraepositionen; adj. endings → adjektivdeklination; verb position → \
v2-vorfeld/satzklammer/verbletzt; fixed prep. → verben-praeposition/adjektive-praeposition/nomen-praeposition; tense after \
nachdem → temporal-nachdem). Multiple problems in one span → tag the grammar rule, not wortwahl. Never fold a grammar error \
into 'bedeutung'/'wortwahl' – give it its own entry with its grammar tag (e.g. in 'weil er hat keine Zeit gehabt' missing \
'leider': missing word = bedeutung, verb order = verbletzt). Use 'bedeutung' only for omitted, added, or factually altered \
content; use 'wortwahl' for a wrong German word, false friend, or unnatural collocation conveying the intended meaning."
    };
}

/// What counts as an error (every grading prompt that lists all errors).
macro_rules! error_kinds {
    () => {
        "Real errors only: grammar, morphology, word order, wrong word/preposition, meaning, spelling, capitalization, \
obligatory commas. Valid alternatives and style preferences are NOT errors."
    };
}
/// How one error entry is written.
macro_rules! error_entry {
    () => {
        concat!("'wrong' = shortest exact substring of learner's text with the error; 'right' = replacement appearing verbatim in \
'corrected'; no overlaps. For punctuation/commas, include the two surrounding words (e.g. wrong \"zu wenn\", right \"zu, wenn\") – \
never just the last word. ", tag_rule!(), " 'explanation' names the rule (≤25 words).")
    };
}
/// Shared static prefix placed at the start of every grading system prompt so LLM prompt caching
/// reuses the learner profile, error taxonomy, tagging rules, and full TAG LIST across all grading calls.
fn grading_prefix(tags: &str) -> String {
    format!(
        "Meticulous native German teacher grading learner German. {LEARNER}\n\
Never invent errors; never miss real ones.\n\
What counts as an error: {}\n\
Error entry format: {}\n\
Write all explanations, notes, 'why', and 'comment' in {EXPLAIN_LANG}.\n\n\
TAG LIST:\n{tags}\n\n",
        error_kinds!(),
        error_entry!(),
    )
}

/// The correction order for free texts (Schreiben, Gespräch): corrected text first (finds more errors in a long text
/// than listing them first), then one explained entry per change. Short exercise answers (`GRADING_RULES`) list
/// errors first and apply exactly those (better on the probe's exercise cases). Either way no change is unexplained.
const CORRECTION_RULES: &str = "\
'corrected': learner's text with every real error fixed and nothing else changed (no style edits; unchanged if error-free).\n\
- 'errors': one entry per change between learner's text and 'corrected' – every change explained, none omitted, never merge two errors.";

const GRADING_RULES: &str = "\
1. 'meaning_ok': FIRST compare meaning against the task (English text, situation, or source sentence). false if anything is \
missing, added or altered; 'meaning_note' = 1 sentence stating what (\"\" if true). Each missing/altered piece is also a \
\"bedeutung\" error.\n\
2. 'errors': 1 entry per atomic error (never merge two).\n\
3. 'corrected': learner's text with ONLY the fixes from 'errors' applied (no style edits; unchanged if 'errors' is empty).";

pub fn drill_grade(item: &Item, ex: &GeneratedExercise, answer: &str, tags: &str) -> (String, String) {
    let prefix = grading_prefix(tags);
    let system = format!(
        "{prefix}Task: grade a short German exercise.\n{GRADING_RULES}\n\
4. 'improvements': ≤2 optional idiomatic upgrades for already-correct phrases (no error repeats; [] if none).\n\
5. 'target': judge only the target structure: \"correct\", \"partial\" (used with an error inside it), \"incorrect\" \
(attempted wrongly), \"avoided\" (unused).\n\
6. 'comment': 1–2 sentences on use of the target structure.\n\
JSON only, keys in order:\n\
{{\"meaning_ok\": true, \"meaning_note\": \"\", \"target\": \"...\", \"errors\": [{{\"wrong\": \"...\", \"right\": \"...\", \
\"tag\": \"...\", \"explanation\": \"...\"}}], \"corrected\": \"...\", \"improvements\": [{{\"original\": \"...\", \"better\": \"...\", \
\"why\": \"...\"}}], \"comment\": \"...\"}}"
    );
    let user = format!(
        "Target: {} ({})\nRule: {}\n\nInstruction: {}\nPrompt: {}\nModel answer (one valid option): {}\n\nLearner's answer:\n{}",
        item.title, item.kurz, item.rule, ex.instruction, ex.prompt, ex.reference, answer
    );
    (system, user)
}

// ---------- targeted error practice ----------

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CuratedPick {
    pub id: String,
    pub focus: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReinforcedTarget {
    pub id: String,
    pub target: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ErrorCuration {
    pub picks: Vec<CuratedPick>,
    pub reinforce: Vec<ReinforcedTarget>,
}

/// Curates high-value free-production errors and idiomatic upgrades into one-and-done targets,
/// reinforcing matching open targets and skipping pre-clear/dismissed duplicates.
pub fn error_curate(candidates: &str, open: &str, recent_cleared: &str, recent_dismissed: &str) -> (String, String) {
    let system = format!(
        "Experienced German teacher selecting the genuinely useful errors and idiomatic upgrades for targeted Üben-style practice. {LEARNER}\n\
Judge each entry in CANDIDATES purely on usefulness (no quota — pick every item that merits a short German drill, or 0 if none do).\n\
Selection rules:\n\
- Prioritize transferable grammar traps (case, prepositions, word order, verb valency, passive, tense), high-frequency collocations/false friends (wortwahl), and concrete reusable idiomatic patterns or avoided structures (idiomatisch: collocations, connectors, Partizipialattribut, Passiv, Konjunktiv, Nominalstil).\n\
- SKIP: typos or typo-adjacent slips (e.g. misspelled stems like 'verschidenen'), punctuation-only issues, simple stylistic synonyms or one-off context-specific whole-sentence rewrites in 'idiomatisch' that don't generalize into a clear collocation/structure/word-order pattern, and near-duplicates within your picks.\n\
- OVERLAP WITH ALREADY OPEN: ALREADY OPEN lists existing targets as `T<id> | [tag] focus`. If a useful candidate tests the same underlying rule, collocation, or pattern as an entry in ALREADY OPEN, do NOT add it to 'picks' — instead add {{\"id\": \"<candidate id>\", \"target\": \"T<id>\"}} to 'reinforce' so the existing target rises in priority.\n\
- RECENTLY CLEARED: lists targets the learner already practiced and passed as `cleared YYYY-MM-DD HH:MM | [tag] focus`. Each candidate has its own `YYYY-MM-DD HH:MM` timestamp. SKIP a candidate if it matches a RECENTLY CLEARED pattern AND the candidate's timestamp is earlier than or equal to the cleared timestamp (already practiced more recently). If the candidate occurred AFTER the cleared timestamp, DO pick it (the mistake recurred).\n\
- RECENTLY DISMISSED: skip candidates matching a pattern the learner explicitly dismissed.\n\
- 'id': exact candidate id from CANDIDATES (e.g. \"E42\" or \"I7\"). Never put the same candidate id in both 'picks' and 'reinforce'.\n\
- 'focus': concise German label (≤12 words) naming the exact rule, collocation or upgrade to practice \
(e.g. \"Verb auf Position 2 nach vorangestelltem Nebensatz\", \"„etwas ernst nehmen“ statt „ernsthaft“\", \"Zeitdauer mit „betragen“ statt „sein“\").\n\
JSON only: {{\"picks\": [{{\"id\": \"...\", \"focus\": \"...\"}}], \"reinforce\": [{{\"id\": \"...\", \"target\": \"T...\"}}]}}"
    );
    let open_block = if open.is_empty() { "(none)" } else { open };
    let cleared_block = if recent_cleared.is_empty() { "(none)" } else { recent_cleared };
    let dismissed_block = if recent_dismissed.is_empty() { "(none)" } else { recent_dismissed };
    let user = format!(
        "ALREADY OPEN:\n{open_block}\n\nRECENTLY CLEARED:\n{cleared_block}\n\nRECENTLY DISMISSED:\n{dismissed_block}\n\n\
         CANDIDATES (id | time | category | tag | wrong → right | note):\n{candidates}"
    );
    (system, user)
}

/// Target slip context shared by targeted error-practice generation and grading.
pub struct ErrorFocus<'a> {
    pub kind: &'a str,
    pub category: &'a str,
    pub focus: &'a str,
    pub wrong: &'a str,
    pub right: &'a str,
    pub explanation: &'a str,
}

/// One target passed into `error_practice_generate_batch`.
pub struct BatchErrorSpec<'a> {
    pub id: i64,
    pub target: ErrorFocus<'a>,
    pub item: Option<&'a Item>,
    pub ex_type: &'a str,
    pub avoid: &'a [String],
}

fn error_practice_type_spec(ex_type: &str, is_improvement: bool) -> &'static str {
    match ex_type {
        "luecke" => concat!(
            "Type: \"luecke\"\n",
            "Fields: {\"type\": \"luecke\", \"instruction\": \"...\", \"text\": \"...\", \"answers\": [[\"...\"]], \"explanation\": \"...\"}\n",
            "- 'text': ONE crisp, natural everyday German sentence (8–16 words) with 1–2 blanks `___`.\n",
            "- Optional short German base-form or concise lexical cue in parentheses right after `___` ONLY when needed to make the gap unambiguous \
(1–3 words, max 5 words; e.g. `___ (teuer)`, `___ (der örtliche Sportverein)`, `___ (Sie)`, `___ (sich belaufen auf)` — NEVER a full clause or verbose definition). \
NEVER leak the inflected answer or target stem in the cue or anywhere else in the sentence.\n",
            "- 'answers': one array of ALL natural accepted fills per blank (in order), first entry = preferred solution.\n",
            "- 'instruction': concise German instruction stating the required tense/mood/auxiliary whenever the sentence alone could allow another tense or auxiliary \
(e.g. 'Ergänze das passende Hilfsverb im Perfekt.', 'Ergänze die Lücke im Plusquamperfekt.', 'Ergänze die Lücke.')."
        ),
        "fehler" if is_improvement => concat!(
            "Type: \"fehler\" (Stil / Idiomatik verbessern)\n",
            "Fields: {\"type\": \"fehler\", \"instruction\": \"...\", \"text\": \"...\", \"wrong\": \"...\", \"correct\": [\"...\"], \"explanation\": \"...\"}\n",
            "- 'text': ONE crisp, natural everyday German sentence (8–15 words) containing ONE stiff/literal phrasing parallel to the learner's original slip (fresh context, NOT copying the learner's sentence).\n",
            "- 'wrong': exact substring of 'text' occurring ONCE (must be non-null; if a noun replacement changes gender/case, include its article/adjective in 'wrong' so substituting 'correct' yields a grammatical sentence).\n",
            "- 'correct': ALL natural idiomatic replacements for 'wrong' (first entry = best solution).\n",
            "- 'instruction': concise German instruction naming the task (e.g. 'Markiere die unnatürliche Formulierung und ersetze sie idiomatischer.')."
        ),
        "fehler" => concat!(
            "Type: \"fehler\"\n",
            "Fields: {\"type\": \"fehler\", \"instruction\": \"...\", \"text\": \"...\", \"wrong\": \"...\", \"correct\": [\"...\"], \"explanation\": \"...\"}\n",
            "- 'text': ONE crisp, natural everyday German sentence (8–15 words) containing EXACTLY ONE error mirroring the target trap (fresh context, NOT copying the learner's sentence).\n",
            "- 'wrong': exact substring of 'text' occurring ONCE (must be non-null; if fixing a noun changes gender/case, include article/adjective in 'wrong' so substituting 'correct' yields a grammatical sentence).\n",
            "- 'correct': ALL natural valid replacements for 'wrong' (first entry = best solution).\n",
            "- 'instruction': 'Markiere den Fehler (mehrere Wörter: Umschalt-Klick oder Ziehen) und korrigiere ihn.'"
        ),
        "satzbau" => concat!(
            "Type: \"satzbau\"\n",
            "Fields: {\"type\": \"satzbau\", \"instruction\": \"...\", \"prefix\": \"...\", \"tiles\": [\"...\"], \"suffix\": \"...\", \"solutions\": [\"...\"], \"explanation\": \"...\"}\n",
            "- Fixed German frame ('prefix' and 'suffix', e.g. prefix = 'Obwohl es regnete,' or 'Ich hoffe, dass ich', suffix = '.') plus 4–7 single-word or tight-phrase 'tiles' that specifically test the target word order.\n",
            "- Every solution in 'solutions' MUST contain the exact same words as 'tiles' (no added/dropped words). List ALL valid natural orders.\n",
            "- Write non-noun tiles in lowercase when capitalization would reveal the first word (unless prefix is empty and capitalization is needed).\n",
            "- 'instruction': 'Bringe die Wörter in die richtige Reihenfolge.'"
        ),
        _ => concat!(
            "Type: \"umformen\"\n",
            "Fields: {\"type\": \"umformen\", \"instruction\": \"...\", \"task\": \"...\", \"source\": \"...\", \"solutions\": [\"...\"], \"explanation\": \"...\"}\n",
            "- 'source': ONE bare, short natural German sentence (7–12 words, NO wrapper like 'In einer Doku steht:').\n",
            "- 'task' / 'instruction': concise 1-sentence German rewrite instruction requiring the target structure (e.g. 'Stelle den Nebensatz an den Anfang.').\n",
            "- 'solutions': ALL natural valid rewritten sentences (first entry = best solution)."
        ),
    }
}

fn format_error_target(target: &ErrorFocus<'_>, item: Option<&Item>, avoid: &[String]) -> String {
    let mut out = format!(
        "Kind: {}\nCategory: {}\nTarget focus: {}\nOriginal slip: {} → {}\nNote: {}",
        if target.kind == "improvement" { "idiomatic upgrade" } else { "error" },
        target.category,
        target.focus,
        if target.wrong.is_empty() { "(fehlt)" } else { target.wrong },
        target.right,
        target.explanation,
    );
    if let Some(i) = item {
        out.push_str(&format!("\nGrammar topic: {} ({}), {}\nRule: {}\nExamples (do NOT copy): {}", i.title, i.kurz, i.level, i.rule, i.examples.join(" | ")));
    }
    if !avoid.is_empty() {
        out.push_str("\nAvoid earlier exercises (write a completely different sentence):");
        for p in avoid {
            let short: String = p.chars().take(110).collect();
            out.push_str(&format!("\n- {short}"));
        }
    }
    out
}

const ERROR_PRACTICE_SHARED_RULES: &str = "\
- Strictly German (NO English anywhere). Choose a natural everyday context that genuinely fits the expression — never force an unrelated topic or meta-wrapper.\n\
- Unambiguous on one read; test ONLY the target point.\n\
- Never copy the learner's original sentence or grammar examples verbatim — invent a fresh sentence.\n\
- Self-check before outputting: (1) Verify the final solved German sentence is 100% grammatical with every required subject, verb, article, and case (for 'fehler', mentally splice EVERY entry of 'correct' in place of 'wrong' and check surrounding case/gender agreement; for 'satzbau', check 'prefix + solution + suffix' has no dropped subject or word). (2) Verify no other tense, auxiliary, or natural word fits the prompt without being listed in answers.";

/// Generates a fast, 100% German local-graded Üben follow-up exercise (`luecke`, `fehler`,
/// `satzbau`, or `umformen`) targeting the exact mistake the learner just made.
pub fn drill_follow_up(item: &Item, miss: &Miss, ex_type: &str, avoid: &[String], retry_note: Option<&str>) -> (String, String) {
    let type_spec = error_practice_type_spec(ex_type, false);
    let system = format!(
        "Experienced German teacher writing ONE fast, 100% German Üben-style follow-up exercise after a miss. {LEARNER}\n\
The learner just missed ONE specific grammar point in Üben. Write a fresh everyday exercise that targets the EXACT same \
rule/trap in a completely new sentence so the learner's previous wrong pattern would fail here and only fixing it solves the task.\n\
Rules:\n{ERROR_PRACTICE_SHARED_RULES}\n\
- 'explanation': 1–2 concise sentences in {EXPLAIN_LANG} stating the concrete rule.\n\n\
{type_spec}\n\nJSON only."
    );
    let mut user = format!(
        "Grammar topic: {} ({}), {}\nRule: {}\nExamples (do NOT copy): {}\n\n\
Missed exercise: {}\nLearner's wrong answer: {}\nExpected solution: {}\nWhy: {}",
        item.title,
        item.kurz,
        item.level,
        item.rule,
        item.examples.join(" | "),
        miss.task,
        miss.answer,
        miss.solution,
        miss.explanation,
    );
    if !avoid.is_empty() {
        user.push_str("\n\nAvoid earlier follow-up sentences (write a completely different context):");
        for p in avoid {
            let short: String = p.chars().take(110).collect();
            user.push_str(&format!("\n- {short}"));
        }
    }
    if let Some(err) = retry_note {
        user.push_str(&format!("\n\nPrevious attempt failed validation ({err}) – fix this strictly."));
    }
    (system, user)
}

/// Generates a 100% German Üben-style exercise (`luecke`, `fehler`, `satzbau`, or `umformen`) targeting one error or idiomatic upgrade.
pub fn error_practice_generate(
    target: &ErrorFocus<'_>,
    item: Option<&Item>,
    ex_type: &str,
    avoid: &[String],
    retry_note: Option<&str>,
) -> (String, String) {
    let type_spec = error_practice_type_spec(ex_type, target.kind == "improvement");
    let system = format!(
        "Experienced German teacher writing ONE 100% German Üben-style exercise targeting a specific learner slip. {LEARNER}\n\
Rules:\n{ERROR_PRACTICE_SHARED_RULES}\n\
- 'explanation': 1–2 concise sentences in {EXPLAIN_LANG} stating the concrete rule or why the phrasing is idiomatic.\n\n\
{type_spec}\n\nJSON only."
    );
    let mut user = format_error_target(target, item, avoid);
    if let Some(err) = retry_note {
        user.push_str(&format!("\nPrevious attempt failed validation ({err}) – fix this strictly."));
    }
    (system, user)
}

/// Generates up to 4 independent 100% German Üben-style exercises in a single LLM call for background prefetching.
pub fn error_practice_generate_batch(specs: &[BatchErrorSpec<'_>]) -> (String, String) {
    let mut seen_keys: Vec<(&str, bool)> = Vec::new();
    let mut type_blocks: Vec<&'static str> = Vec::new();
    for s in specs {
        let key = (s.ex_type, s.ex_type == "fehler" && s.target.kind == "improvement");
        if !seen_keys.contains(&key) {
            seen_keys.push(key);
            type_blocks.push(error_practice_type_spec(s.ex_type, s.target.kind == "improvement"));
        }
    }
    let system = format!(
        "Experienced German teacher writing {} independent 100% German Üben-style exercises (one per target in TARGETS). {LEARNER}\n\
Rules:\n{ERROR_PRACTICE_SHARED_RULES}\n\
- Use distinct everyday contexts across the exercises in this batch.\n\
- 'explanation': 1–2 concise sentences in {EXPLAIN_LANG} stating the concrete rule or why the phrasing is idiomatic.\n\n\
Exercise type specs:\n{}\n\n\
JSON only: {{\"exercises\": [{{\"id\": <integer target id>, \"type\": \"...\", ...all required fields for that type...}}]}}",
        specs.len(),
        type_blocks.join("\n\n"),
    );
    let mut blocks = Vec::with_capacity(specs.len());
    for s in specs {
        let body = format_error_target(&s.target, s.item, s.avoid);
        blocks.push(format!("TARGET id={} | Requested type: {}\n{body}", s.id, s.ex_type));
    }
    (system, format!("TARGETS:\n\n{}", blocks.join("\n\n---\n\n")))
}

/// Grades a typed answer to a targeted Üben-style error-practice exercise when it doesn't match the fixed solutions list.
pub fn error_practice_grade(
    target: &ErrorFocus<'_>,
    instruction: &str,
    prompt: &str,
    reference: &str,
    answer: &str,
    tags: &str,
) -> (String, String) {
    let prefix = grading_prefix(tags);
    let target_rule = if target.kind == "improvement" {
        "4. 'target': judge specifically whether the learner achieved the idiomatic upgrade: \"correct\" (uses the target idiomatic phrasing or an equally natural native alternative solving the original stiffness), \"partial\" (attempted with a flaw inside it), \"incorrect\" (fell back to the stiff/literal phrasing or unnatural German), \"avoided\" (dodged the point)."
    } else {
        "4. 'target': judge specifically whether the learner handled the target point: \"correct\" (target rule/collocation handled accurately; valid natural alternatives that avoid the error are fully correct), \"partial\" (used with an error inside it), \"incorrect\" (repeated the error or got the target point wrong), \"avoided\" (dodged the point)."
    };
    let system = format!(
        "{prefix}Task: grade a short targeted practice exercise.\n{GRADING_RULES}\n\
{target_rule}\n\
5. 'comment': 1–2 sentences on whether the target point succeeded.\n\
JSON only, keys in order:\n\
{{\"meaning_ok\": true, \"meaning_note\": \"\", \"target\": \"...\", \"errors\": [{{\"wrong\": \"...\", \"right\": \"...\", \
\"tag\": \"...\", \"explanation\": \"...\"}}], \"corrected\": \"...\", \"comment\": \"...\"}}"
    );
    let user = format!(
        "Target focus: {}\nOriginal: {} → {}\nNote: {}\n\n\
Instruction: {instruction}\nExercise: {prompt}\nModel solution (one valid option): {reference}\n\nLearner's complete German sentence:\n{answer}",
        target.focus,
        if target.wrong.is_empty() { "(fehlt)" } else { target.wrong },
        target.right,
        target.explanation,
    );
    (system, user)
}

// ---------- stubborn items (Hartnäckig) ----------

/// An item the learner confuses with the stubborn one.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Contrast {
    pub wendung: String,
    pub beispiel: String,
}

/// One practice round for an item the learner keeps missing; `aufgaben` are raw exercise objects
/// (validated and converted in `stubborn.rs`).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct StubbornPrep {
    pub muster: String,
    pub erklaerung: String,
    pub kontrast: Vec<Contrast>,
    pub aufgaben: Vec<serde_json::Value>,
    pub eigener_satz: String,
    pub beispiel: String,
}

/// Prepares a compact local-only practice round for an item missed on the first try of the day again and again:
/// a name for the persistent mistake, a concise explanation of the interference behind it, confusable items, and
/// 3 fresh local-graded exercises (target and contrast interleaved). `evidence` describes the item and the learner's
/// real wrong answers; `grammar_topic` allows sentence-level exercise types.
pub fn stubborn_prepare(evidence: &str, grammar_topic: bool, avoid: &[String], retry_note: Option<&str>) -> (String, String) {
    let mut types = vec![error_practice_type_spec("luecke", false), error_practice_type_spec("fehler", false)];
    if grammar_topic {
        types.push(error_practice_type_spec("umformen", false));
        types.push(error_practice_type_spec("satzbau", false));
    }
    let allowed = if grammar_topic {
        "\"luecke\" (default), \"fehler\" (one sentence containing exactly the learner's typical mistake, in a new context), \
\"umformen\" (when the point only shows in a whole-sentence rewrite, e.g. adding a correlate or changing a clause), \
\"satzbau\" (word-order points)"
    } else {
        "\"luecke\" (default; for fixed prepositions two gaps – preposition and the inflected article/pronoun – with the base form in \
parentheses, e.g. `Sie bittet ihren Nachbarn ___ ___ (die) Hilfe.` → [[\"um\"], [\"die\"]]; for nouns test article and/or plural in \
context with a short cue, e.g. `Nach dem Essen wasche ich mir ___ ___ (Hand, Plural).` → [[\"die\"], [\"Hände\"]]; for verbs state the \
tense in 'instruction'), \"fehler\" (one sentence containing exactly the learner's typical mistake, in a new context)"
    };
    let system = format!(
        "Experienced German teacher helping a learner break a persistent mistake. {LEARNER}\n\
The learner keeps missing ONE item: wrong on the first try of the day on several days, right a few minutes later after seeing the \
solution, wrong again the next day. Repeating the same card has not helped. Prepare one compact, fast practice round: \
name the exact mistake, explain why it happens, contrast it with what it gets confused with, then practise it in 3 crisp sentences.\n\
1. 'muster': the learner's persistent mistake as a short concrete German label (≤10 words) taken from the evidence, e.g. \
\"„bitten nach“ statt „bitten um“\", \"Plural „Händer“ statt „Hände“\", \"„darauf“ fehlt vor dem dass-Satz\".\n\
2. 'erklaerung': 2 concise sentences in {EXPLAIN_LANG}, starting from the learner's actual answer (quote it): the rule, what \
it is confused with (similar verb/rule, false analogy, English pattern), and one concrete memory hook. If the learner's answer \
is itself correct German with a different meaning (e.g. without \"darauf\", \"Ich freue mich, dass …\" means \"sich freuen über\" \
instead of \"sich freuen auf\"), say exactly that. No filler or generic study advice.\n\
3. 'kontrast': 0–2 items the learner most likely confuses it with, each with one short natural example sentence \
(e.g. {{\"wendung\": \"fragen nach + Dat\", \"beispiel\": \"Er fragt nach dem Weg.\"}}). [] if there is no real confusable item – \
never invent one. When the learner's preposition is right and only the case is wrong, the first item must be an expression with \
the SAME preposition and the other case, taken from the evidence (e.g. \"bestehen auf + Dat\" for \"neidisch auf + Akk\"), and \
'erklaerung' contrasts exactly these two.\n\
4. 'aufgaben': exactly 3 exercises, each with \"fokus\": \"ziel\" (tests the stubborn item) or \"kontrast\" (tests the first \
'kontrast' item). Order: ziel, kontrast, ziel – or three times ziel when 'kontrast' is empty. Each in a different everyday \
context, never the card sentence or an example from the evidence. In every \"ziel\" exercise the learner's typical wrong answer must \
be wrong, so only getting the stubborn point right solves it. When target and contrast could both fit grammatically (e.g. \
\"sich freuen auf/über\"), the context must rule out the other reading (a time cue like \"gestern\" or \"nächste Woche\"). \
Allowed types: {allowed}.\n\
Rules for the exercises:\n{ERROR_PRACTICE_SHARED_RULES}\n\
- 'explanation' of each exercise: 1–2 concise sentences in {EXPLAIN_LANG} stating the concrete rule.\n\n\
Exercise type specs:\n{}\n\n\
JSON only: {{\"muster\": \"...\", \"erklaerung\": \"...\", \"kontrast\": [{{\"wendung\": \"...\", \"beispiel\": \"...\"}}], \
\"aufgaben\": [{{\"fokus\": \"ziel\", \"type\": \"...\", ...all required fields for that type...}}]}}",
        types.join("\n\n"),
    );
    let mut user = evidence.to_string();
    if !avoid.is_empty() {
        user.push_str("\n\nEarlier rounds used these sentences – write completely different ones:");
        for p in avoid {
            let short: String = p.chars().take(110).collect();
            user.push_str(&format!("\n- {short}"));
        }
    }
    if let Some(err) = retry_note {
        user.push_str(&format!("\n\nPrevious attempt failed validation ({err}) – fix this strictly."));
    }
    (system, user)
}

/// Grades the own sentence that closes a Hartnäckig round (same shape as `DrillFeedback`).
pub fn stubborn_sentence_grade(muster: &str, erklaerung: &str, task: &str, beispiel: &str, answer: &str, tags: &str) -> (String, String) {
    let prefix = grading_prefix(tags);
    let system = format!(
        "{prefix}Task: grade one sentence the learner wrote freely to practise a point they keep getting wrong.\n\
1. 'meaning_ok': false only if the sentence ignores the task or makes no sense; 'meaning_note' = 1 sentence stating why \
(\"\" if true).\n\
2. 'errors': 1 entry per atomic error (never merge two).\n\
3. 'corrected': learner's sentence with ONLY the fixes from 'errors' applied (no style edits; unchanged if 'errors' is empty).\n\
4. 'target': judge only the practised point: \"correct\", \"partial\" (used with an error inside it), \"incorrect\" (the \
persistent mistake again or another wrong form), \"avoided\" (not used).\n\
5. 'comment': 1–2 sentences on the practised point.\n\
JSON only, keys in order:\n\
{{\"meaning_ok\": true, \"meaning_note\": \"\", \"target\": \"...\", \"errors\": [{{\"wrong\": \"...\", \"right\": \"...\", \
\"tag\": \"...\", \"explanation\": \"...\"}}], \"corrected\": \"...\", \"comment\": \"...\"}}"
    );
    let user = format!(
        "Practised point: {muster}\nRule: {erklaerung}\nTask: {task}\nModel answer (one valid option): {beispiel}\n\n\
Learner's sentence:\n{answer}"
    );
    (system, user)
}

// ---------- back-translation ----------

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Comparison {
    pub learner: String,
    pub original: String,
    pub note: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BacktranslationFeedback {
    pub meaning_ok: Option<bool>,
    pub meaning_note: String,
    pub errors: Vec<ErrorItem>,
    pub corrected: String,
    pub comparison: Vec<Comparison>,
    pub comment: String,
}

pub fn backtranslation_grade(
    english: &str,
    original: &str,
    context: &str,
    answer: &str,
    tags: &str,
) -> (String, String) {
    let prefix = grading_prefix(tags);
    let system = format!(
        "{prefix}Task: grade a back-translation. The original German is ONE valid version; valid alternatives are fully correct. Judge meaning against the English text.\n\
{GRADING_RULES}\n\
4. 'comparison': ≤4 notable differences vs. the original worth learning (idiomatic phrasing, avoided structures like \
Partizipialattribut/Passiv/Konjunktiv/Nominalstil, better collocation/word order/connector): 'learner' (\"\" if absent), \
'original', 'note' (≤25 words). Skip trivial synonyms and errors already listed.\n\
5. 'comment': 1 sentence overall feedback.\n\
JSON only, keys in order:\n\
{{\"meaning_ok\": true, \"meaning_note\": \"\", \"errors\": [{{\"wrong\": \"...\", \"right\": \"...\", \"tag\": \"...\", \
\"explanation\": \"...\"}}], \"corrected\": \"...\", \"comparison\": [{{\"learner\": \"...\", \"original\": \"...\", \"note\": \"...\"}}], \
\"comment\": \"...\"}}"
    );
    let context = if context.is_empty() { "(start)" } else { context };
    let user = format!(
        "Preceding context: {context}\n\nEnglish: {english}\nOriginal German: {original}\n\nLearner's German:\n{answer}"
    );
    (system, user)
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Translations {
    pub translations: Vec<NumberedTranslation>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct NumberedTranslation {
    pub n: usize,
    pub en: String,
}

pub fn translate_segments(segments: &[(usize, &str)]) -> (String, String) {
    let system = "Translate German segments into natural English for back-translation: same information, idea order, and \
sentence boundaries; keep proper names unchanged; no notes. \
JSON only: {\"translations\": [{\"n\": 1, \"en\": \"...\"}]} (one entry per segment)."
        .to_string();
    let user = segments.iter().map(|(n, de)| format!("[{n}] {de}")).collect::<Vec<_>>().join("\n");
    (system, user)
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct GeneratedPassage {
    pub title: String,
    pub segments: Vec<Segment>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Segment {
    pub de: String,
    pub en: String,
}

/// The daily sentences after Üben: independent single sentences that need the learner's own difficult phrases.
pub fn daily_sentences(n: usize, phrases: &[String], focus: &[&Item], avoid: &[String]) -> (String, String) {
    let system = format!(
        "Write independent English → German translation sentences for a short daily exercise. {LEARNER}\n\
- Each is ONE sentence (8–16 German words) that people really say or write at work, at home, with friends or about the news. \
Different situations; no names needed, no context required.\n\
- 'en': what a native English speaker would naturally say. Where English and German word things differently, keep the English \
wording – that difference is the exercise.\n\
- 'de': the most idiomatic German for it, same information.\n\
- PHRASES: each one must be the natural solution in one of the sentences, in a new situation. GRAMMAR: use where it fits naturally.\n\
JSON only: {{\"segments\": [{{\"de\": \"...\", \"en\": \"...\"}}]}}"
    );
    let mut user = format!("Number of sentences: {n}");
    if !phrases.is_empty() {
        user.push_str(&format!("\nPHRASES: {}", phrases.join("; ")));
    }
    if !focus.is_empty() {
        user.push_str(&format!("\nGRAMMAR: {}", focus.iter().map(|i| i.title.as_str()).collect::<Vec<_>>().join("; ")));
    }
    if !avoid.is_empty() {
        user.push_str(&format!("\nDon't repeat situations from: {}", avoid.join(" | ")));
    }
    (system, user)
}

/// `focus`: grammar topics the learner often gets wrong – the text uses them where they fit, so translating it back
/// makes the learner produce them.
pub fn passage_generate(topic: &str, level: &str, text_type: &str, sentences: u32, focus: &[&Item], avoid: &[String]) -> (String, String) {
    let system = format!(
        "Write an authentic contemporary German text for back-translation matching the text type and CEFR level naturally \
(no artificial showcase sentences). {LEARNER}\n\
Split into one-sentence segments (salutations/headings/closings as own segments) with a natural, close English translation each.\n\
JSON only: {{\"title\": \"German title\", \"segments\": [{{\"de\": \"...\", \"en\": \"...\"}}]}}"
    );
    let mut user = format!("Topic: {topic}\nText type: {text_type}\nLevel: {level}\nLength: ~{sentences} sentences");
    if !focus.is_empty() {
        let list: Vec<String> = focus.iter().map(|i| format!("{} ({})", i.title, i.kurz)).collect();
        user.push_str(&format!("\nWork each weak topic in naturally at least once: {}", list.join("; ")));
    }
    if !avoid.is_empty() {
        user.push_str(&format!("\nAvoid repeating recent titles/themes: {}", avoid.join("; ")));
    }
    (system, user)
}

#[cfg(test)]
mod phrase_card_tests {
    use super::*;

    fn draft() -> PhraseDraft {
        PhraseDraft {
            ids: vec!["E1".into()],
            de: "deshalb".into(),
            en: "That's why I always keep a spare key.".into(),
            satz: "___ habe ich immer einen Ersatzschlüssel.".into(),
            antworten: vec!["Deshalb".into(), "Deswegen".into()],
            falle: "Das ist warum".into(),
            note: "Folge: „deshalb“, nicht „das ist warum“.".into(),
        }
    }

    fn solved(fills: &[&str]) -> PhraseSolution {
        PhraseSolution { n: 1, fills: fills.iter().map(|f| f.to_string()).collect(), natural: true }
    }

    #[test]
    fn shape_check_catches_unusable_cards() {
        assert_eq!(check_draft(&draft()), Ok(()));
        let bad = |f: fn(&mut PhraseDraft)| {
            let mut d = draft();
            f(&mut d);
            check_draft(&d).is_err()
        };
        assert!(bad(|d| d.satz = "Ich habe einen Schlüssel.".into()), "no gap");
        assert!(bad(|d| d.satz = "___".into()), "no German context");
        assert!(bad(|d| d.antworten = vec!["auf | den".into()]), "answer has more slots than gaps");
        assert!(bad(|d| d.falle = "deswegen".into()), "trap is an accepted answer");
        assert!(bad(|d| d.satz = "___ habe ich deswegen einen Schlüssel.".into()), "answer visible in the sentence");
    }

    #[test]
    fn blind_check_confirms_only_clear_cards() {
        let mut d = draft();
        assert_eq!(confirm_draft(&mut d, &solved(&["Darum", "deshalb", "Genau deshalb"])), Ok(()));
        // Other right answers are accepted later, too.
        assert_eq!(d.antworten, ["Deshalb", "Deswegen", "Darum", "Genau deshalb"]);

        let rejects = |fills: &[&str]| confirm_draft(&mut draft(), &solved(fills)).is_err();
        assert!(rejects(&["Deshalb", "das ist warum"]), "the literal version is fine after all");
        assert!(rejects(&["Meistens", "Zu Hause", "Oft"]), "the solver never thought of the expression");
        assert!(rejects(&["Deshalb", "Meistens", "Zu Hause", "Oft", "Seitdem"]), "too open");
        assert!(rejects(&[]));
        assert!(confirm_draft(&mut draft(), &PhraseSolution { natural: false, ..solved(&["Deshalb"]) }).is_err());
        // Extensions of the expression don't count as other solutions.
        assert!(!rejects(&["Deshalb", "Genau deshalb", "Auch deshalb", "Schon deshalb", "Gerade deswegen"]));
    }
}

#[cfg(test)]
mod gloss_tests {
    use super::*;

    #[test]
    fn tidy_gloss_repairs_or_falls_back() {
        let g = |satz: &str, ans: &str| tidy_gloss(Gloss { en: "x".into(), de: "eine Rolle spielen".into(), satz: satz.into(), antworten: vec![ans.into()], ..Default::default() });
        assert_eq!(g("Das ___ immer mehr.", "spielt eine Rolle").satz, "Das ___ immer mehr.");
        assert_eq!(g("Das _____ immer mehr.", "spielt eine Rolle").satz, "Das ___ immer mehr.");
        assert_eq!(g("Das __ immer mehr.", "spielt eine Rolle").satz, "Das ___ immer mehr.");
        assert_eq!(g("Das spielt eine Rolle.", "spielt eine Rolle").satz, "Das ___.");
        assert_eq!(g("Das soll morgen ___ .", "spielen").satz, "Das soll morgen ___.");
        let empty = g("Kein Treffer.", "spielt eine Rolle");
        assert_eq!((empty.satz.as_str(), empty.antworten[0].as_str()), ("___", "eine Rolle spielen"));

        // Multi-gap cards: both "a | b" and per-gap ["a", "b"] normalize cleanly.
        let two = tidy_gloss(Gloss {
            en: "to depend on".into(),
            de: "auf etwas angewiesen sein".into(),
            satz: "Wir sind ___ eure Hilfe ___ .".into(),
            antworten: vec!["auf | angewiesen".into()],
            ..Default::default()
        });
        assert_eq!((two.satz.as_str(), two.antworten.as_slice()), ("Wir sind ___ eure Hilfe ___.", &["auf | angewiesen".to_string()][..]));

        let joined = tidy_gloss(Gloss {
            en: "to depend on".into(),
            de: "auf etwas angewiesen sein".into(),
            satz: "Wir sind ___ eure Hilfe ___.".into(),
            antworten: vec!["auf".into(), "angewiesen".into()],
            ..Default::default()
        });
        assert_eq!(joined.antworten, vec!["auf | angewiesen"]);
    }
}

#[cfg(test)]
mod tag_rule_tests {
    use super::*;

    /// Every grading prompt must share the exact same prefix (for prompt caching) and tagging/correction rules.
    #[test]
    fn grading_and_drill_prompts() {
        let prefix = grading_prefix("TAGS");
        const TAG_RULE: &str = tag_rule!();
        assert!(prefix.contains(TAG_RULE) && prefix.contains(error_kinds!()) && prefix.contains(error_entry!()));

        let (talk, _) = talk_turn("s", "r", "B1", "h", "m", "TAGS");
        let (check, _) = talk_check("s", "r", "B2", "h", "m", "TAGS");
        let (write, _) = writing_grade("t", "x", "p", "TAGS", "B1");
        let (write_rw, _) = writing_rewrite_grade("Sachlich", "Ich habe ein Buch gekauft. Es ist gut.", "x", "p", "TAGS", "C1");
        let (sent, _) = sentence_grade(&SentenceTask { kind: "ausdruck".into(), prompt: "p".into(), chunks: vec!["in Kauf nehmen".into()], ..Default::default() }, "x", "B2", "TAGS");
        let focus = ErrorFocus { kind: "error", category: "Wortstellung", focus: "Fokus", wrong: "w", right: "r", explanation: "e" };
        let (ep, _) = error_practice_grade(&focus, "instr", "prompt", "ref", "x", "TAGS");
        let (bt, _) = backtranslation_grade("en", "de", "ctx", "x", "TAGS");
        let item = Item {
            id: "indefinitpronomen".into(), level: "B2".into(), category: "Nominalgruppe".into(),
            title: "Indefinitpronomen: einer, keiner, welche, man/einen".into(),
            kurz: "Hast du einen? – Ich kaufe welche".into(),
            rule: "man hat die Formen einen (Akkusativ) und einem (Dativ).".into(),
            examples: vec!["Das Wetter kann einem wirklich die Laune verderben.".into()],
            order: 0,
        };
        let (drill, _) = drill_grade(&item, &GeneratedExercise::default(), "x", "TAGS");

        for prompt in [&talk, &check, &write, &write_rw, &sent, &ep, &bt, &drill] {
            assert!(prompt.starts_with(&prefix), "missing shared prefix in: {}", &prompt[..prompt.len().min(120)]);
        }
        assert!(write_rw.contains("\"model\""));
        for prompt in [&talk, &check, &write, &write_rw, &sent] {
            assert!(prompt.contains(CORRECTION_RULES));
        }
        for prompt in [&drill, &ep, &bt] {
            assert!(prompt.contains(GRADING_RULES));
        }

        // Dynamic CEFR stays in user message, keeping system prompts identical across levels for caching.
        let level_pairs = [
            (writing_task("guided", "Arbeit", "", "B2", &[]), writing_task("guided", "Arbeit", "", "C1", &[])),
            (writing_task("rewrite", "Arbeit", "", "B2", &[]), writing_task("rewrite", "Arbeit", "", "C1", &[])),
            (sentence_task("ausdruck", "Arbeit", "B2", &[], &[]), sentence_task("ausdruck", "Arbeit", "C1", &[], &[])),
            (talk_open("arbeit", "", "B2", &[]), talk_open("arbeit", "", "C1", &[])),
            (talk_summary("Szene", "B2", "Partner: Hallo", ""), talk_summary("Szene", "C1", "Partner: Hallo", "")),
        ];
        for ((sys_b2, usr_b2), (sys_c1, usr_c1)) in level_pairs {
            assert_eq!(sys_b2, sys_c1, "system prompt should be identical across CEFR levels");
            assert!(usr_b2.contains("Level: B2") && usr_c1.contains("Level: C1"));
        }

        // Batch error-practice prompt includes requested specs and target IDs.
        let (bsys, busr) = error_practice_generate_batch(&[
            BatchErrorSpec { id: 10, target: ErrorFocus { kind: "error", category: "Wortstellung", focus: "V2", wrong: "w", right: "r", explanation: "e" }, item: None, ex_type: "satzbau", avoid: &[] },
            BatchErrorSpec { id: 11, target: ErrorFocus { kind: "improvement", category: "Idiomatischer", focus: "Stil", wrong: "a", right: "b", explanation: "c" }, item: None, ex_type: "fehler", avoid: &[] },
        ]);
        assert!(bsys.contains("\"satzbau\"") && bsys.contains("Stil / Idiomatik") && busr.contains("TARGET id=10") && busr.contains("TARGET id=11"));

        let miss = Miss {
            task: "Lücke: So etwas kann ___ (man) jederzeit passieren.".into(),
            answer: "mir".into(),
            solution: "So etwas kann einem (man) jederzeit passieren.".into(),
            explanation: "man im Dativ: einem.".into(),
        };
        let (sys, user_fu) = drill_generate(&item, "translate", "Sport und Fitness", &[], &[], Some(&miss));
        assert!(sys.contains("Do NOT add fake addressees") && sys.contains("Self-check before outputting"));
        assert!(user_fu.contains("use only translate or transform") && user_fu.contains("man im Dativ: einem."));
        let (fsys, fusr) = drill_follow_up(&item, &miss, "luecke", &[], None);
        assert!(fsys.contains("Strictly German") && fsys.contains("\"luecke\"") && fusr.contains("man im Dativ: einem."));
        let (_, user_reg) = drill_generate(&item, "situation", "Sport und Fitness", &[], &[], None);
        assert!(!user_reg.contains("use only translate or transform") && user_reg.contains("switch to transform"));
    }
}
