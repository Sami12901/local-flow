<p align="center">
  <img src="ui/assets/svg/local-flow-logo.svg" alt="Local Flow Logo" width="96" height="96" />
</p>

<h1 align="center">Local Flow</h1>

<p align="center">
  <a href="https://sami12901.github.io/local-flow/"><strong>Official Website &amp; Live Downloads</strong></a> &middot;
  <a href="https://github.com/Sami12901/local-flow/releases/latest"><strong>Latest Release</strong></a> &middot;
  <a href="https://sami12901.github.io/local-flow/#updates"><strong>Changelog &amp; Bug Fixes</strong></a> &middot;
  <a href="CONTRIBUTING.md"><strong>Contribute</strong></a>
</p>

> **Official Website**: Visit **[https://sami12901.github.io/local-flow/](https://sami12901.github.io/local-flow/)** to download Windows, Android, and Linux installers (automatically updated from GitHub Releases) and explore all features.

**Local Flow** is a 100% open-source, free, local-first voice-to-text dictation and meeting notetaker suite built in **Rust** for **Windows**, **Linux (X11 & Wayland)**, and **Android**.

## Key Features
- **Floating Flow Bar (Desktop) & Flow Bubble (Android)**: Translucent always-on-top capsule with 60fps reactive audio waveform, `X` cancel, `✓` submit, edge docking (`Bottom / Left / Right`), 1-hour snooze, and Windows screen-capture exclusion.
- **Global Voice Dictation Anywhere**: Push-to-Talk (`Ctrl+Win`), double-tap Hands-Free lock (`Ctrl+Win+Space`), triple-tap Meeting Notetaker (`Alt+Win+M`), `Alt+Shift+Z` paste last, `Ctrl+Alt+Win` Command Mode.
- **100% Free Local AI + Multi-AI PC Hub**: Built-in HuggingFace Model Manager (`Whisper Tiny / Base / Small / Large-v3-Turbo`, `Silero VAD`, `Qwen 2.5 0.5B/1.5B/3B GGUF`, `Llama 3.2 1B/3B GGUF`), `llama-cli` auto-bootstrap, `Ollama` model auto-detect, plus saved Multi-AI switching (`Groq`, `OpenAI`, `Gemini`, `Anthropic`, `OpenRouter`, `Deepgram`).
- **Smart Formatting & Context Awareness**: Spoken punctuation, Backtrack self-corrections (*"scratch that"* / *"never mind"*), Auto Cleanup (`None / Light / Medium`), 4 Writing Styles (`Formal.`, `Casual`, `very casual`, `Excited!`), Dictionary + CSV import, Voice Snippets, IDE Vibe Coding (`@file` tagging), Tabbed Scratchpad, and 28-day Usage Insights Heatmap.
- **Video-to-Note & Bot-Free Meeting Notetaker**: Capture microphone + system/video playback audio live (WASAPI loopback) or import MP4/MKV/WebM/MP3/WAV files into timestamped transcripts, auto-extracted Action Items, Folders, AI Summaries (or offline extractive fallback), and *Ask Anything* Q&A.
- **Zero-Account Privacy**: Pure local SQLite (`WAL`) storage with manual ZIP export/import backups.

## Architecture
- `crates/local-flow-core` — Domain models, preferences, shortcut state machine
- `crates/local-flow-db` — SQLite WAL storage, migrations, insights & ZIP backup
- `crates/local-flow-audio` — `cpal` mic + WASAPI/monitor system loopback, pure-Rust `symphonia` + desktop `ffmpeg` media decoder, 16-band waveform, WAV encoding, clean-room chimes
- `crates/local-flow-asr` — Model catalog, HuggingFace downloader, chunked long-audio Whisper & BYOK ASR
- `crates/local-flow-llm` — `llama-cli` local GGUF runner, `Ollama` model scanner, extractive offline summarizer, Backtrack, Dictionary/Snippet expansion, Flow Styles, Command Mode, Transforms
- `crates/local-flow-platform` — Win32 hooks/UIA/SendInput, Linux X11 + Wayland, Android JNI bridge
- `ui/` — 100% Rust **Leptos** WASM frontend compiled with **Trunk**
- `src-tauri/` — **Tauri v2** multi-window desktop & Android host

## Build & Run

### Requirements
- Rust stable, `wasm32-unknown-unknown` target
- `trunk` and `tauri-cli` v2 (`cargo install trunk tauri-cli --locked`)
- Android: JDK 17, Android SDK (platform 37, build-tools 36), NDK 27, `cargo-ndk`

```bash
# Core workspace tests
cargo test -p local-flow-core -p local-flow-db -p local-flow-asr -p local-flow-llm

# Build the WASM UI
cd ui && trunk build --release && cd ..

# Run the desktop app
cargo tauri dev

# Build a SIGNED Android APK
cargo tauri android init --ci
export LOCAL_FLOW_KEYSTORE=$PWD/release.keystore   # your keystore
export LOCAL_FLOW_KEYSTORE_PASSWORD=...
export LOCAL_FLOW_KEY_ALIAS=...
export LOCAL_FLOW_KEY_PASSWORD=...
cargo tauri android build --apk --target aarch64
# → src-tauri/gen/android/app/build/outputs/apk/universal/release/*.apk
```

`cargo tauri android build --apk` alone emits an **unsigned** release APK that
Android refuses to install. `app/build.gradle.kts` now always attaches a signing
config, so the produced APK is installable. If no keystore is supplied the debug
key is used, which is fine for testing but not for store distribution.

### CI / Releases
`.github/workflows/release.yml` builds, **verifies the APK signature**, and
publishes Windows, Linux and Android artifacts to a GitHub Release on every `v*`
tag. `.github/workflows/ci.yml` runs the tests and an Android build smoke test.

## Offline models

Models are fetched from inside the app (Settings → AI Engines & Models):

| Model | Size | Notes |
|---|---|---|
| Whisper Tiny (q5_1) | ~32 MB | fastest, low-end phones |
| Whisper Base (q5_1) | ~60 MB | recommended default |
| Whisper Small (q5_1) | ~190 MB | best multilingual accuracy |
| Whisper Large v3 Turbo (q5_0) | ~574 MB | near-cloud quality |
| Silero VAD v5 | ~2 MB | silence trimming |
| Qwen 2.5 0.5B Instruct (Q4_K_M) | ~469 MB | ultra-fast local summaries |
| Qwen 2.5 1.5B Instruct (Q4_K_M) | ~986 MB | balanced local LLM & transforms |
| Llama 3.2 1B Instruct (Q4_K_M) | ~770 MB | fast Meta Llama local GGUF |
| Qwen 2.5 3B / Llama 3.2 3B (Q4_K_M) | ~1.9-2.0 GB | pro PC video/meeting summarizers |

Downloads resume after an interruption, can be cancelled, and fall back to a
mirror when HuggingFace is unreachable. Partial files are kept as `*.part` and
the **Resume** button continues from the last byte.

## Contributing (Zero Barriers!)
**Anyone can contribute** — students, indie Rust/Android developers, designers, Bengali/English speakers, testers, and contributors helping via **Premium AI models** (prompt tuning, frontier BYOK adapters, ASR accuracy benchmarks, or AI-assisted PRs).

- Read **[CONTRIBUTING.md](CONTRIBUTING.md)** for our 5-minute setup, crate map, and PR checklist.
- Pick up or open an issue anytime — no prior approval needed!

## License
Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
