# Contributing to Local Flow

Welcome! **Local Flow** is 100% free, privacy-first, and open source under **MIT OR Apache-2.0**.  
**Everyone is welcome to contribute — zero barriers, no gatekeeping, and no prior approval needed before opening an issue or Pull Request.**

Whether you are a Rust engineer, Android/mobile tester, UI/UX designer, bilingual Bengali/English speaker, technical writer, or a developer using **Premium AI models** to improve the app — your help directly empowers users everywhere.

---

## Ways You Can Contribute

### 1. Help Using Premium AI Models & AI Engineering
If you have access to frontier/premium AI tools (such as **Claude**, **Gemini**, **GPT**, **Groq**, **Codex**, or local high-accuracy models like **Whisper Large v3** & **Qwen 2.5 / Llama 3**), you can help significantly:
- **Prompt & Summary Quality**: Tune summarization prompts (`crates/local-flow-llm/src/lib.rs`) for sharper executive overviews, video chapters, and Bengali/English extraction.
- **Bengali (`bn`) + English Accuracy**: Benchmark quantization presets (`whisper-small`, `whisper-large-v3-turbo`), add Bengali/Banglish dictionary entries, spoken punctuation commands, and filler cleanup rules (`crates/local-flow-asr/src/lib.rs`).
- **New BYOK Cloud Adapters**: Add or improve optional BYOK endpoints cleanly while preserving **zero telemetry** and automatic key redaction in backups.
- **AI-Assisted Code PRs**: Using AI coding assistants to fix bugs, write tests, or improve UI polish is completely welcome — just verify your diff compiles, passes `cargo test`, and keeps existing comments intact.

### 2. Code Contributions (Rust, Tauri v2, Leptos, Android)
Quick crate map:
- `crates/local-flow-core` — Domain structs, `UserPrefs`, `ShortcutStateMachine`
- `crates/local-flow-asr` — Model manager, Whisper CLI / `whisper-rs` / Android JNI, BYOK ASR
- `crates/local-flow-llm` — Cleanup, Backtrack, Flow Styles, Command Mode, Map-Reduce & extractive Notetaker summaries
- `crates/local-flow-audio` — `cpal` mic/system loopback, `symphonia` + `ffmpeg` media decoding, chimes
- `crates/local-flow-db` — SQLite WAL persistence, insights, meetings, todos, redacted ZIP backups
- `crates/local-flow-platform` — Windows Win32 hooks, Linux X11/Wayland, Android bridge
- `ui/` — 100% Rust Leptos WASM frontend (`trunk build --release`)
- `src-tauri/` — Tauri v2 backend commands & window/tray orchestration
- `docs/` — GitHub Pages landing page, live releases, reviews & support client

### 3. Testing, Bug Reports, UX & Documentation
- Test **Windows**, **Linux (X11/Wayland)**, or **Android APK** builds and open a lightweight issue if anything feels off.
- Improve website explanations, onboarding guides, or accessibility.

---

## 5-Minute Local Setup

```bash
# 1. Fork and clone
git clone https://github.com/<your-username>/local-flow.git
cd local-flow

# 2. Check formatting & run workspace crate tests
cargo fmt --all --check
cargo test -p local-flow-core -p local-flow-audio -p local-flow-db -p local-flow-llm -p local-flow-asr -p local-flow-platform

# 3. Build the Leptos WASM UI
cd ui && trunk build --release && cd ..

# 4. Run full desktop app (requires Rust + Trunk + platform WebView2/GTK deps)
cargo tauri dev
```

---

## Pull Request Checklist & Privacy Rules

1. **Zero Secrets Ever**: Never commit real API keys, tokens, `.env`, `.dev.vars`, `*.keystore`, or `*.jks` files.
2. **Preserve User Privacy**: Any telemetry, unredacted user data, or hidden network calls will be rejected. BYOK keys stay strictly in local user storage.
3. **Verify Before Opening PR**: Run `cargo fmt --all --check`, `cargo test` on touched crates, and `trunk build --release` if `ui/` changed.
4. **Open Your PR Anytime**: Draft PRs, small typo fixes, UI tweaks, and single-function improvements are always appreciated!
