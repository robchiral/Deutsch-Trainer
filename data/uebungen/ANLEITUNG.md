# Übungsbank – Anleitung zum Erstellen neuer Übungen

Die Übungen in diesem Ordner werden **ohne KI** bewertet. Die Dateien entsprechen den 19 Kategorien
aus `data/grammar.json` (`<kategorie>.json`); innerhalb jeder Datei sind die Übungen nach Thema
gruppiert. Die App lädt beim Start alle `*.json`-Dateien (neu starten genügt, kein Neubauen nötig).
Jede Übung gehört zu genau einem Grammatikthema aus `data/grammar.json` und fließt in dessen
Wiederholungsplan (FSRS) und Fehlerstatistik ein. Bestehende `id`-Werte nicht umbenennen, da
`bank_seen` und `bank_alternatives` in `deutsch.db` darauf verweisen.

Prüfen nach jeder Änderung:

```sh
cargo test bank      # meldet jede ungültige Übung mit Datei, id und Grund
                     # und jedes Thema mit zu wenigen Übungen (mindestens 10)
```

## Übungstypen

Gemeinsame Felder: `id` (eindeutig, z. B. `kas-123`), `item` (Themen-id), `type`, `explanation`
(1–2 Sätze auf Deutsch, die die Regel nennen), optional `instruction` (eigene Arbeitsanweisung).

| Typ | Felder | Bewertung |
|---|---|---|
| `luecke` | `text` mit einer oder mehreren Lücken `___`, optional Grundform in Klammern danach; `answers`: je Lücke eine Liste akzeptierter Antworten | exakt; Groß/Klein oder ae/oe/ue/ss statt Umlaut = „fast richtig“ |
| `auswahl` | `text` mit genau einer `___`; `options` (2–4); `answer` | exakt |
| `satzbau` | `prefix`/`suffix` (fester Satzrahmen), `tiles` (Wortkarten), `solutions` (alle akzeptierten Reihenfolgen) | Reihenfolge der Wörter; Satzzeichen und Groß/Klein egal |
| `fehler` | `text` mit genau einem Fehler; `wrong` (falsches Wort/Wortgruppe, muss genau einmal vorkommen); `correct` (Korrekturen). `"wrong": null` = Satz ist korrekt | Lernende markieren ein oder mehrere Wörter und ersetzen sie; richtig ist jede Markierung, die zum korrigierten Satz führt |
| `umformen` | `task`, `source`, `solutions` (alle akzeptierten Lösungen) | ganzer Satz; Satzzeichen und Großbuchstabe am Anfang egal, vor *trotzdem*, *deshalb*, *dann* … auch Punkt statt Komma |
| `komma` | `text`: der korrekte Satz mit allen Pflichtkommas (Kommas direkt am Wort) | Kommapositionen müssen exakt stimmen – deshalb **nur Sätze mit eindeutigen Pflichtkommas** (keine fakultativen Kommas, z. B. bei bloßem zu-Infinitiv ohne Einleitewort oder zwischen Hauptsätzen mit und) |

Beispiele:

```json
{"id": "kas-001", "item": "kasus-artikel", "type": "luecke",
 "text": "Hast du ___ (mein) Schlüssel gesehen?", "answers": [["meinen"]],
 "explanation": "sehen verlangt den Akkusativ; der Schlüssel ist maskulin → meinen Schlüssel."}
{"id": "sn-039", "item": "je-desto", "type": "satzbau", "prefix": "Je länger ich warte,",
 "tiles": ["desto", "nervöser", "werde", "ich"], "solutions": ["desto nervöser werde ich"], "suffix": ".",
 "explanation": "desto + Komparativ, dann direkt das Verb."}
{"id": "mi-008", "item": "verbalkomplex-nebensatz", "type": "fehler",
 "text": "Ich weiß nicht, ob er es wird schaffen können.", "wrong": null,
 "explanation": "Der Satz ist korrekt: Bei Doppelinfinitiv steht wird vor den Infinitiven."}
```

## Qualitätsregeln

1. **Eindeutig.** Es darf nur die angegebene(n) Lösung(en) geben. Bei `auswahl` keine Distraktoren,
   die in irgendeiner Lesart auch richtig wären (z. B. nicht „nur“ und „erst“ zur Wahl, wenn beides passt).
2. **Alle Varianten angeben.** Bei `umformen`, `satzbau` und `luecke` jede natürliche Alternative in die
   Liste aufnehmen (andere Vorfeldbesetzung, *so dass*/*sodass*, *bis*/*bis zum* …). Was fehlt, wird als
   falsch bewertet – Lernende können es dann mit „Meine Antwort war auch richtig“ übernehmen.
3. **Ein Lernziel pro Übung.** Die Übung prüft die Struktur des Themas, nicht nebenbei Wortschatz.
   Bei `fehler` genau **ein** Fehler im Satz.
4. **Bedeutung zuerst.** Natürliche, erwachsene Sätze aus dem Alltag, der Arbeit oder den Nachrichten –
   keine sinnlosen Formenreihen. Die Struktur soll sich aus dem Inhalt ergeben.
5. **Nicht verraten.** Wortkarten bei `satzbau` klein schreiben, wenn der Großbuchstabe den Satzanfang
   verraten würde (Nomen bleiben groß). Lücken nicht so setzen, dass der Kontext die Form schon nennt –
   die Lösung darf nicht an anderer Stelle im Satz stehen („Auf ihn kann man sich verlassen – ich verlasse
   mich ___ dich“), auch nicht als Bezugswort direkt davor („Hast du einen Stift? – Ich habe ___“ → besser
   ein Kasuswechsel). `cargo test bank` bzw. `forms` prüft das (kurze Wörter wie Artikel ausgenommen).
6. **Mischung pro Thema** (mindestens 10 Übungen je Thema, auch auf C1/C2): 2–3 × `luecke`/`auswahl` für die Form,
   1–2 × `satzbau` bei Wortstellungsthemen, 1–2 × `fehler` (davon gelegentlich ein korrekter Satz,
   damit man nicht überkorrigiert), 1–2 × `umformen` für die Anwendung.
7. **Keine Kopien:** Übungssätze dürfen die Beispielsätze oder den Regeltext des Themas nicht wörtlich wiederholen –
   sonst steht die Lösung in der Regel-Box daneben – und auch einander nicht (auch nicht themenübergreifend);
   `cargo test bank` prüft beides.
8. **Erklärung** nennt die Regel knapp und konkret („begegnen verlangt den Dativ: ihm“), auf Deutsch.

## Neue Übungen mit einem Sprachmodell erzeugen

Diesen Prompt in ein starkes Modell kopieren (z. B. Gemini 4 Hydrogen oder GPT), `<THEMA>` durch einen
Eintrag aus `data/grammar.json` ersetzen und die neuen Übungen in die passende Kategoriedatei einfügen:

```text
Du bist erfahrene*r DaF-Lehrer*in und Muttersprachler*in. Erstelle 8 Übungen für ein deutsches
Lernprogramm zum folgenden Grammatikthema (Lernende lesen auf C1, schreiben auf B1–B2):

<THEMA: id, title, rule, examples als JSON>

Halte dich exakt an dieses Format und an die Qualitätsregeln (siehe unten). Gib nur ein JSON-Array aus.
Typen: luecke (text mit ___, answers: Liste je Lücke), auswahl (text mit genau einer ___, options, answer),
satzbau (prefix, tiles, solutions, suffix), fehler (text, wrong = falsches Wort/Wortgruppe oder null,
correct), umformen (task, source, solutions), komma (text mit eindeutigen Pflichtkommas). Jede Übung hat id ("<präfix>-<nr>"), item ("<id des Themas>"),
type und explanation (1–2 Sätze, Deutsch).
Regeln: eindeutig lösbar; alle natürlichen Alternativlösungen angeben; genau ein Fehler bei „fehler“
(eine der Übungen darf ein korrekter Satz mit "wrong": null sein); natürliche, erwachsene Sätze;
Wortkarten klein schreiben, wenn der Großbuchstabe den Satzanfang verraten würde.
Mischung: 3× luecke/auswahl, 1–2× satzbau (wenn Wortstellung relevant), 2× fehler, 1–2× umformen.
```

Danach:

1. `cargo test bank` ausführen und gemeldete Probleme beheben.
2. **Jede Lösung selbst prüfen** (oder von einem zweiten Modell prüfen lassen): Ist die Lösung korrekt?
   Gibt es weitere richtige Antworten, die in `answers`/`solutions` fehlen? Sind die Distraktoren
   wirklich falsch? Modelle irren sich bei Feinheiten (z. B. Doppelinfinitiv, Konjunktiv I) – eine falsche
   Musterlösung würde dauerhaft falsch bewerten.
3. App neu starten.

## Von Lernenden übernommene Alternativen

Wenn jemand „Meine Antwort war auch richtig“ wählt, wird die Antwort gespeichert. So lassen sie sich
anzeigen und in die Bank übernehmen:

```sh
sqlite3 deutsch.db "SELECT exercise_id, response FROM bank_alternatives ORDER BY id DESC;"
```

## Formen (`data/formen/*.json`)

Formen sind einzelne grammatische Fakten mit eigenem Wiederholungsplan: Verbformen, Genus und Plural,
feste Präpositionen, Kasus nach Präpositionen, häufige Verwechslungen usw. Sie werden ohne KI bewertet,
automatisch eingestuft (Richtigkeit und Antwortzeit) und in „Üben“ alle paar Übungen eingestreut.

**Was gehört in Formen, was in die Übungsbank?**

- Formen: willkürliche Fakten zu einzelnen Wörtern, die man auswendig wissen muss – nahm/genommen,
  *das* Ergebnis, warten *auf*, helfen + Dativ, trotz + Genitiv, eine Entscheidung *treffen*.
- Übungsbank: Regeln und Entscheidungen, die man im Satz anwendet – wo/wohin bei Wechselpräpositionen,
  als/wenn/wann, das/dass, weil/denn, Dativ beim Reflexivpronomen wegen eines zweiten Objekts,
  Wortstellung, Konjunktiv usw. Solche Entscheidungen nicht als Formen anlegen.
- Bei wortbezogenen Themen (Präteritum, Verben/Adjektive/Nomen mit Präposition, Genus, n-Deklination,
  Dativverben, Funktionsverbgefüge) prüfen die Übungen den Regelteil: Endungen, darauf/worauf,
  Frage nach Person oder Sache, Formen erkennen und beugen. Eine Übung, die nur „welche Präposition
  mit welchem Kasus?“ oder „welche Stammform?“ abfragt, gehört in die Formen – der Kasus einer festen
  Präposition (denken an + Akk, teilnehmen an + Dat) ist genauso willkürlich wie die Präposition selbst.
- Beides greift ineinander: Eine richtig getippte Antwort in einer Übung (Lücke, Fehler, Umformen)
  zählt auch als Wiederholung der Form, die darin vorkommt. Formen- und
  Übungssätze dürfen sich nicht wiederholen (`cargo test forms` prüft das).

Eine Datei ist eine Liste:

```json
{"set": "verben", "title": "Starke und unregelmäßige Verben", "kind": "verb", "item": "praeteritum", "forms": [ … ]}
```

- `set`: eindeutiger Name der Liste, `item`: Grammatikthema aus `data/grammar.json`, optional `gruppe` für die Gruppierung im Lehrplan.
- `kind` bestimmt die Felder jeder Form:
  - `verb`: `{"id": "nehmen", "inf": "nehmen", "praet": "nahm", "part": "genommen", "aux": "hat"}` (`aux`: `hat`, `ist` oder `hat/ist`; auch `praet`/`part` dürfen zwei richtige Formen mit `/` haben: `sandte/sendete`).
    Hat ein Verb je nach Bedeutung andere Formen (bewegen – bewog/bewegte), steht die Bedeutung im `inf`: `bewegen (= veranlassen)`
  - `nomen`: `{"id": "ergebnis", "art": "das", "wort": "Ergebnis", "plural": "Ergebnisse"}` (`plural` = `"-"`, wenn es keinen gibt).
    Wörter mit mehreren Genera brauchen `"hinweis"` mit der Bedeutung (z. B. der See: „Binnengewässer“).
    Nur Nomen aufnehmen, deren Genus oder Plural nicht aus einer Regel folgt (-ung, -heit, -chen, Personen …).
  - `satz`: `{"id": "eine-frage", "stichwort": "eine Frage stellen", "satz": "Darf ich Ihnen eine Frage ___?", "antworten": ["stellen"], "hinweis": "eine Frage stellen"}`
    – eine Lücke; ein Klammer-Hinweis direkt hinter der Lücke (`___ (der)`) wird in der Lösung weggelassen.
  - `rektion` (feste Präpositionen): zwei Lücken, Präposition + Kasus, die zweite mit der Grundform in Klammern;
    jede Antwort füllt beide Lücken, getrennt durch `|`:
    `{"id": "warten", "stichwort": "warten", "satz": "Wir warten ___ ___ (ein) Anruf.", "antworten": ["auf | einen"], "hinweis": "warten auf + Akk"}`.
    Bewertet wird jede Lücke einzeln („Präposition“, „Kasus“); sind zwei Präpositionen richtig, beide angeben
    (`["von | deinem", "über | deinen"]`). Der Hinweis nennt den Kasus (Akk/Dat/Gen/Nom). Der Satz darf den Kasus
    nicht verraten: kein Adjektiv zwischen Lücke und Nomen (*ein bequemes*), kein Dativ-Plural-n am Nomen
    (*den Kindern*), keine Pronomen, die in beiden Kasus gleich sind (*uns*, *euch*); am deutlichsten sind
    Maskulina und Pronomen (*den/dem*, *mich/mir*). Dasselbe Format geht auch in `satz`-Listen für eine
    Präposition mit Kasus (z. B. *in Bezug auf*). `cargo test forms` prüft das Format.
- Optional `"englisch"`: Hinweis oder Bedeutung, die vor dem Antworten gezeigt wird (auf Deutsch oder Englisch, z. B. für Wendungen `"to point out that"`).
- Optional `"item"` je Form, wenn sie zu einem anderen Thema gehört als die Liste (z. B. Genitivpräpositionen in der Präpositionsliste).
- Lücken nicht so bauen, dass im natürlichen Deutsch eine Verschmelzung stünde (`an dem` → `am`): lieber `an unserem`, `an jedem`.
- `cargo test forms` prüft alle Listen.
