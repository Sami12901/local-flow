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
- **Floating Flow Bar (Desktop) & Flow Bubble (Android)**: Theme-aware (`dark`/`light`) always-on-top capsule with 60fps reactive audio waveform, drag-anywhere persisted position, quick Style & Mic switchers, silent-mic warning, language-detected nudge, `X` cancel, `✓` submit, edge docking, snooze (1-hour desktop / 10-min auto-waking Android bubble), and Windows screen-capture exclusion.
- **Bangla Engine v2 (`বাংলা` + Banglish)**: Unicode NFC + Nukta precomposition (`ড়`/`ঢ়`/`য়`), smart `ZWJ`/`ZWNJ`, `দাঁড়ি` spacing, mixed `EN + বাংলা` preservation, Whisper hallucination-loop dedup, anti-aliased windowed sinc resampler, pure-Rust `AdaptiveVad`, 25s overlapping long-audio chunking, and Apache-2.0 fine-tuned Bengali GGML models (`Q5`, `Q6_K`, `Q8_0`).
- **Global Voice Dictation & Shortcuts v2**: Dedicated `Settings → Shortcuts` with up to **4 bindings/action**, OS-aware key labels, conflict/reserved-combo checks, CapsLock & `Mouse4/5` support, stuck-key watchdog, Push-to-Talk (`Ctrl+Win`), Hands-Free (`Ctrl+Win+Space`), Command Mode (`Ctrl+Alt+Win`), dynamic `TransformSlot` hotkeys, and safe `Ctrl+Win` hook swallowing.
- **History Audio Playback & Privacy**: Date-grouped history with inline `<audio>` playback, separate 14-day `audio_retention_days` purge, `Flag` toggle, real `retry_history_audio`, abortable `CancelActive` dictation, plus `is_sensitive_field` + `app_blocklist` privacy guards.
- **Transforms Studio, Style v2 & Rich Snippets**: `EN + বাংলা` Style v2 live bubble previews, Transforms Studio (`Opt in`, keycap badges, `Auto Apply`, 5 Base Polish + custom rules, up to 5 writing samples, side-by-side LCS Diff), Dictionary (`All / Personal / Suggestions` opt-in queue + RFC-4180 CSV import/export), and multiline **Rich-text Snippets** with longest-match non-chaining expansion.
- **Live Translate Dictation (বাংলা ⇄ English) & বাংলা শুদ্ধি**: Dictate in Bengali and paste fluent English (or vice versa) 100% offline with zero paste delay, toggleable hotkey, dual history cards, plus the `বাংলা শুদ্ধি` (Bangla Proofreader) AI Transform & Auto-Cleanup preserving Banglish terms.
- **Live Notetaker v2, Contacts/`@mentions` & Ask Skills**: Live streaming transcripts (~12s chunks), inline speaker rename, structured `Decisions Made` / `Discussion & Ideas` / `Next Steps` summaries, `TODAY` + `Past notes` / `Pinned` / `Folders` + `OVERVIEW` preview pane, Contacts/`@mentions` picker, reusable Markdown Ask Skills, multi-turn *Ask Anything* with cited RAG sources, plus **Video/Audio** (MP4/MKV/WebM/MP3/WAV) & **Otter / Granola / SRT / VTT** transcript imports.
- **Markdown Scratchpad & Insights (`Your Flow`)**: Safe Markdown `Write / Split / Preview` Scratchpad with 2s debounced autosave, `Delete Note`, and AI Transform `Undo`/Diff; Insights bento grid with `28d / 90d` range, 12-week teal dot heatmap, forest-green WPM gauge vs editable baseline, `বাংলা`/`EN`/`Mixed` breakdown, `Voice Profile` milestones, and private aggregate-only SVG Share Card.
- **Personal Knowledge Base (Offline Hybrid RAG) & Local MCP Server**: Global search across Dictations, Scratchpad notes & Meetings powered by SQLite FTS5 BM25 + `Multilingual E5 Small` semantic vectors; plus opt-in localhost **`127.0.0.1` HTTP JSON-RPC 2.0 MCP Server** (constant-time Bearer auth, strictly scoped to meetings, folders, action items & Ask Skills — zero access to dictations, notes, or API keys).
- **100% Free Local AI + Gemini / Claude / Multi-AI Hub**: In-app HuggingFace Model Manager (with SHA-256 verification), Linux & Windows warm `whisper-server` & `llama-server` daemons (with clean exit shutdown & 10-min idle unload), `Ollama` auto-detect, plus first-class BYOK presets (**Google Gemini**, **Anthropic Claude**, OpenAI, Groq, OpenRouter, Deepgram).
- **Post-Dictation Action Chips & Calendar (`.ics` + Reminders)**: One-tap refinement chips under the Flow Bar (`[Make shorter]`, `[Make formal]`, `[বাংলা⇄EN Translate]`, `[Extract todos]`) with `"✓ Undo"`, bilingual deadline extraction (`কাল সকাল ৯টা`, `Friday 3pm`), RFC 5545 `VTODO` + `VALARM` `.ics` export, and duplicate-safe 60s reminders.
- **Android Native Bubble & Voice Keyboard IME**: Native CMake `whisper.cpp`, persistent auto-waking Floating Bubble (edge + Y saved, rotation clamp, shake-to-wake debounce, `START_STICKY`), `AudioFocus`/BT SCO, silent-mic detector, `ACTION_SEND` audio/video share-to-Notetaker, and Voice Keyboard IME with `EN / বাংলা` + Style pills, light/dark mode, and **password-field auto-paste safety**.
- **Zero-Account Privacy**: Pure local SQLite (`WAL`, `busy_timeout = 5000`) storage with secret-safe ZIP export/import backups (`schema_version: 5`).

## Architecture
- `crates/local-flow-core` — Domain models, preferences, shortcut state machine (up to 4 bindings/action)
- `crates/local-flow-db` — SQLite WAL storage, migrations (`0001`–`0005`), FTS5 + vector KB, contacts/skills/chats & ZIP backup
- `crates/local-flow-audio` — `cpal` mic + loopback, `WindowedSincResampler`, `AdaptiveVad`, `symphonia` + `ffmpeg` decode, 16-band waveform, WAV encoding, chimes
- `crates/local-flow-asr` — Model catalog (SHA-256 verified), HuggingFace downloader, 25s overlapping chunked Whisper, warm `whisper-server` (Linux/Windows) & BYOK ASR
- `crates/local-flow-llm` — Bangla Engine v2 (`bangla.rs`), warm `llama-server` GGUF & embeddings runner, `Live Translate (বাংলা ⇄ EN)`, `বাংলা শুদ্ধি`, Transforms rules/samples, Action Chips, `.ics` exporter, `Ollama` scanner & structured summarizer
- `crates/local-flow-platform` — Win32 hooks/UIA/SendInput, Linux X11 + Wayland (`wl-copy` stdin fix), Android JNI bridge
- `ui/` — 100% Rust **Leptos** WASM frontend compiled with **Trunk**
- `src-tauri/` — **Tauri v2** multi-window desktop/Android host + localhost HTTP JSON-RPC 2.0 MCP server (`src/mcp.rs`)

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
| Whisper Base (q5_1) | ~60 MB | fast multilingual default |
| Whisper Small (q5_1) | ~190 MB | strong multilingual EN + বাংলা |
| Bangla Whisper Small (Q5) | **175 MB** | `tastudioby0mf99/tas-bangla-whisper` fine-tuned বাংলা ASR |
| Whisper Medium (q5_0) | ~514 MB | balanced EN + বাংলা bilingual dictation & videos |
| Bangla Whisper Medium (Tugstugi Q5) | **539 MB** | `tastudioby0mf99/tas-bangla-whisper` fine-tuned বাংলা Medium |
| **Bangla Whisper Medium (Q6_K)** ⭐ | **610 MB** | **Recommended** — Apache-2.0 (`SayedShaun/bengali-whisper-medium-ggml`), best accuracy-per-byte for বাংলা & Banglish |
| Bangla Whisper Medium (Q8_0) | **786 MB** | Apache-2.0 (`SayedShaun/bengali-whisper-medium-ggml`), maximum offline বাংলা precision |
| Whisper Large v3 Turbo (q5_0) | ~574 MB | near-cloud EN + বাংলা/Banglish quality |
| Silero VAD v5 | ~2 MB | silence trimming |
| Multilingual E5 Small (Q8) | ~126 MB | Knowledge Base বাংলা + EN semantic search |
| Qwen3 1.7B / Gemma 3 4B (Q4_K_M) | 1.05–2.37 GB | strong বাংলা + English AI & translation |
| Qwen 2.5 0.5B / 1.5B / 3B (Q4_K_M) | 469 MB–2.0 GB | fast local summaries & transforms |
| Llama 3.2 1B / 3B (Q4_K_M) | 770 MB–1.9 GB | Meta Llama local GGUF |

Downloads stream SHA-256 verification, resume after interruption (`*.part`), can be cancelled, check `ETag`/`If-Range` across mirrors, and fall back safely when HuggingFace is unreachable.

## Contributing (Zero Barriers!)
**Anyone can contribute** — students, indie Rust/Android developers, designers, Bengali/English speakers, testers, and contributors helping via **Premium AI models** (prompt tuning, frontier BYOK adapters, ASR accuracy benchmarks, or AI-assisted PRs).

- Read **[CONTRIBUTING.md](CONTRIBUTING.md)** for our 5-minute setup, crate map, and PR checklist.
- Pick up or open an issue anytime — no prior approval needed!

## License
Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
