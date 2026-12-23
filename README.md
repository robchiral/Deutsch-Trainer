<p align="center">
  <img src="docs/icon.png" width="128" height="128" alt="Deutsch Trainer app icon">
</p>

<h1 align="center">Deutsch Trainer</h1>

<p align="center">
  A native macOS app for practicing written and spoken German.
</p>

<p align="center">
  macOS 15+ &middot; SwiftUI and Rust &middot; MIT License
</p>

---

Deutsch Trainer is for learners who understand German better than they can
write or speak it. The app has a German interface and combines spaced
repetition with practice using German in context.

## Highlights

- **Grammar and word forms.** Work through built-in B1 to C2 grammar
  exercises and review verb forms, gender, plurals, and fixed expressions
  with FSRS spaced repetition.
- **Writing and conversation.** Write short responses or longer texts and
  role-play everyday situations with AI feedback. Type or dictate answers
  using macOS speech recognition.
- **Reading and back-translation.** Read German articles or paste your own
  text. Look up phrases in context or translate passages back into German and
  compare your wording with the original.
- **Errors and personal cards.** Revisit mistakes in targeted exercises and
  save phrases from feedback or reading as fill-in-the-blank cards.

## Building from source

Use Xcode or the Xcode Command Line Tools with Swift 6, and Rust 1.89 or later.
Python with Pillow is optional for generating the app icon.

```sh
git clone https://github.com/robchiral/Deutsch-Trainer.git
cd Deutsch-Trainer

./scripts/make-app.sh
open "/Applications/Deutsch Trainer.app"
```

The script builds and signs the app and installs it in `/Applications` or
`~/Applications` if the system folder is unwritable. The bundled Rust
backend runs locally while the app is open.

## AI and local data

The built-in grammar exercises, form reviews, and personal cards work without
an AI account. To use AI features, sign in with ChatGPT or add an API key for
OpenAI, Gemini, Groq, or OpenRouter under **Einstellungen › KI**. The app sends
prompts and relevant text to your configured provider when you use these features.

The app stores progress in SQLite under
`~/Library/Application Support/Deutsch Trainer/`. Manage backups under
**Einstellungen › Daten**, including optional copies to iCloud Drive.
Credentials are stored separately from database backups.

## Development

```sh
./scripts/check.sh      # tests, clippy and the SwiftUI build, in parallel
./scripts/make-app.sh   # build, sign and install the app
```

See the [exercise bank guide](data/uebungen/ANLEITUNG.md) to add grammar
exercises or form lists.

## License

Licensed under the [MIT License](LICENSE).
