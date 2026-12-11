<p align="center">
  <img src="ui/assets/svg/local-flow-logo.svg" alt="Local Flow Logo" width="96" height="96" />
</p>

<h1 align="center">Local Flow</h1>

**Local Flow** is a 100% open-source, free, local-first voice-to-text dictation and meeting notetaker suite built in **Rust** for **Windows**, **Linux (X11 & Wayland)**, and **Android**.

## Key Features
- **Floating Flow Bar (Desktop) & Flow Bubble (Android)**: Translucent always-on-top capsule with 60fps reactive audio waveform, `X` cancel, `✓` submit, edge docking (`Bottom / Left / Right`), 1-hour snooze, and Windows screen-capture exclusion.
- **Global Voice Dictation Anywhere**: Push-to-Talk (`Ctrl+Win`), double-tap Hands-Free lock (`Ctrl+Win+Space`), triple-tap Meeting Notetaker (`Alt+Win+M`), `Alt+Shift+Z` paste last, `Ctrl+Alt+Win` Command Mode.
- **100% Free Local AI + Optional BYOK**: Built-in HuggingFace Model Manager (`Whisper Tiny / Base / Small / Large-v3-Turbo`, `Silero VAD`, `Qwen 2.5 GGUF`), `Ollama`, plus optional Bring-Your-Own-Key (`Groq`, `OpenAI`, `Gemini`, `Anthropic`, `Deepgram`).
- **Smart Formatting & Context Awareness**: Spoken punctuation, Backtrack self-corrections (*"scratch that"* / *"never mind"*), Auto Cleanup (`None / Light / Medium`), 4 Writing Styles (`Formal.`, `Casual`, `very casual`, `Excited!`), Dictionary + CSV import, Voice Snippets, IDE Vibe Coding (`@file` tagging), Tabbed Scratchpad, and 28-day Usage Insights Heatmap.
- **Bot-Free Meeting Notetaker**: Local audio capture, speaker-tagged transcripts, AI *Decisions Made* & *Next Steps* summaries, Folders, Action Items, and *Ask Anything* Q&A.
- **Zero-Account Privacy**: Pure local SQLite (`WAL`) storage with manual ZIP export/import backups.

## Architecture
- `crates/local-flow-core` — Domain models, preferences, shortcut state machine
- `crates/local-flow-db` — SQLite WAL storage, migrations, insights & ZIP backup
- `crates/local-flow-audio` — `cpal` mic capture, 16-band waveform, WAV encoding, clean-room chimes
- `crates/local-flow-asr` — Model catalog, HuggingFace downloader, local Whisper & BYOK ASR
- `crates/local-flow-llm` — Backtrack, Dictionary/Snippet expansion, Flow Styles, Command Mode, Transforms
- `crates/local-flow-platform` — Win32 hooks/UIA/SendInput, Linux X11 + Wayland, Android JNI bridge
- `ui/` — 100% Rust **Leptos** WASM frontend compiled with **Trunk**
- `src-tauri/` — **Tauri v2** multi-window desktop & Android host

## Build & Run
```bash
# Run core workspace tests
cargo test -p local-flow-core -p local-flow-db -p local-flow-audio -p local-flow-asr -p local-flow-llm -p local-flow-platform

# Build WASM UI
cd ui && trunk build --release && cd ..

# Run Desktop App
cargo tauri dev

# Build Android APK
cargo tauri android init
cargo tauri android build --apk --target aarch64
```

## License
Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
