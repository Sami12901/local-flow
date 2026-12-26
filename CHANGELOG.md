# Changelog

All notable changes to **Local Flow** are documented in this file.

## [0.4.0] — 2026-12-26 — Bangla Engine v2 & Wispr-Inspired Architecture (Updates 1–3)

### Added
- **Update 1 — Local বাংলা (Bangla + Banglish) Voice Engine & Audio Pipeline Overhaul**:
  - Added `local-flow-llm/src/bangla.rs`: Unicode NFC + Nukta precomposition (`ড়`/`ঢ়`/`য়`), smart `ZWJ`/`ZWNJ` preservation, `দাঁড়ি` (`।`) spacing, mixed `EN + বাংলা` digits/Banglish preservation, iterative Whisper loop/hallucination deduplication (preserving natural 2-word reduplications like `ধীরে ধীরে`), script-ratio language detection, and Unicode/Bengali-aware word-boundary matching.
  - Added anti-aliased Hann-windowed sinc resampler (`WindowedSincResampler` with drift-free integer indexing), pure-Rust `AdaptiveVad` (returns empty on silence to eliminate 12× AGC hiss amplification), smooth `soft_limit_sample`, RIFF chunk-aware `decode_wav_16k_to_f32`, virtual device detection, ranked mic fallback (`resolve_preferred_device`), and live silent-mic detection.
  - Added verified Apache-2.0 Bengali GGML models **`Bangla Whisper Medium (Q6_K · 610 MB)`** & **`Q8_0 · 786 MB`** (`SayedShaun/bengali-whisper-medium-ggml`), corrected `tastudioby0mf99/tas-bangla-whisper` sizes (`175 MB` / `539 MB`), streaming SHA-256 verification, `ETag`/`If-Range` mirror safety, `DecodingProfile` (`Fast` / `Balanced` / `AccurateBangla`), 25s overlapping long-audio chunking with word-overlap dedup, Linux + Windows warm `whisper-server` serialization & clean exit shutdown, and token-budgeted dictionary prompts.
- **Update 2 — Reliability, Audio Playback, Dictionary/Snippets v2, Shortcuts v2 & Security**:
  - SQLite schema migration `0005_v040_wispr_bangla.sql` + `PRAGMA busy_timeout = 5000` + UTC millis RFC-3339 + ZIP backup `schema_version: 5` (backward-compatible with v3/v4, fixing multi-chunk KB import data loss) + KB BM25/title scoring & orphan cleanup.
  - History date grouping (`TODAY'S DICTATIONS`, `YESTERDAY`, dates), inline `<audio>` playback (`get_history_audio`), 14-day separate `audio_retention_days` purge, `Flag` toggle, real `retry_history_audio`, abortable `CancelActive` dictation, `is_sensitive_field` + `app_blocklist` privacy guard, Action Chips safe replacement/undo & persistent `Extract todos`.
  - Dictionary & Snippets v2: `All / Personal / Suggestions` tabs (opt-in auto-add queue), full Edit modal, Star toggle, Bulk Delete, RFC-4180 CSV import (with real errors) + export, `✨` auto-learned badges, multiline rich-text Snippets toolbar + sanitized `replacement_html`, literal `$` replacement, and longest-match non-chaining engine.
  - Shortcuts v2: dedicated `Settings → Shortcuts` tab with up to **4 bindings/action**, OS-aware key labels, conflict/reserved-combo validation, CapsLock & mouse support, dynamic `TransformSlot` bindings, stuck-key watchdog, and safe `Ctrl+Win` hook swallowing (preserving Windows virtual desktop shortcuts), terminal-safe `read_selected_text`, Wayland `wl-copy` stdin security fix, and hardened Android JNI queues/refs.
  - First-class **Google Gemini & Anthropic Claude** BYOK preset cards in `Settings → AI Engines & Models` (plus OpenAI, Groq, OpenRouter, Ollama, Local GGUF), secret-safe restore matching `(provider, endpoint)`, and `Settings → MCP` connector config UI (ready for `v0.4.1`'s live `127.0.0.1` HTTP JSON-RPC server).
- **Update 3 — Hub Shell Overhaul, Style v2, Transforms Studio, Insights ("Your Flow") & Flow Bar v2**:
  - Clean-room matte dark (`#111111` / `#181818`) & warm ivory light shell, collapsible Local Setup Checklist card, `Ctrl+E` sidebar toggle, mobile overflow drawer, bilingual `EN`/`বাংলা` UI labels, zoom scaling (`90%–125%`), `:focus-visible` outlines, and ARIA accessibility.
  - **Style v2** with `EN` + `বাংলা` live bubble previews & `Auto cleanup` tab; **Transforms Studio** with `Opt in`, keycap badges, `Auto Apply`, Base Polish 5 rules + custom rules, up to 5 writing samples, and side-by-side LCS Diff view.
  - **Insights (`Your Flow`)** bento grid with `28d / 90d` toggle, 12-week teal dot heatmap, forest-green semi-circular WPM gauge vs editable typing baseline, `বাংলা`/`EN`/`Mixed` breakdown, `Voice Profile` milestone progress, and private aggregate-only downloadable SVG Share Card.
  - **Flow Bar v2**: theme-aware (`dark`/`light`), draggable on all pill states with persisted position, quick Style & Mic switchers, silent-mic warning, language-detected nudge, Meeting Live deep-link to Notetaker, and wrapped Action Chips bar.
- **Bangla NLP & Summarization Fixes**: fixed `সকাল`/`বিকাল` falsely matching `কাল` (tomorrow), `রাত ১২টা`/`১টা` hour conversion, Bengali weekdays, Bengali backtrack cues (`ভুল বললাম`, `বাদ দাও`, etc.), `।!` prevention, `VeryCasual` preserving `I`/acronyms/protected terms, pooled HTTP client, dynamic `4096`-token summary cap, clean exit shutdown + 10-min idle unload for warm `llama-server`, and structured `Decisions Made` / `Discussion & Ideas` / `Next Steps` summaries.

---

## [0.3.0] — 2026-12-17 — P0 Feature Package (Phases 1–5)

### Added
- **Live Translate Dictation (`বাংলা ⇄ English`)** (`Feature 1`): Offline bilingual translation powered by local GGUF (`Qwen3 1.7B` / `Gemma 3 4B`), Ollama, or BYOK LLMs with `TranslationDirection` (`Auto`, `BnToEn`, `EnToBn`), `ShortcutAction::ToggleTranslation`, default non-blocking post-paste translation (updating `Alt+Shift+Z` paste-last + `history.translated_text`), optional `translate_before_paste` mode, one-time missing-LLM notification hint, Flow Bar `🌐 Translating…` / `Translated ✓` indicators, and Settings/History UI.
- **বাংলা শুদ্ধি (Bangla Proofreader)** (`Feature 2`): Added `"bn_proofread"` (`বাংলা শুদ্ধি`) built-in Transform card for Scratchpad/Notetaker/Commands plus `proofread_bn_auto` toggle fixing Bengali spelling, কার, যুক্তাক্ষর, and punctuation while preserving English/Banglish technical terms untranslated.
- **Personal Knowledge Base & Hybrid RAG** (`Feature 3`):
  - Added `ModelKind::Embedding` (`Multilingual E5 Small · 126 MB`, bilingual বাংলা + English GGUF via warm `llama-server --embeddings`).
  - Added SQLite `0003_knowledge_base.sql` migration (`kb_chunks` + `kb_fts` FTS5 `unicode61` virtual table + triggers), char-safe chunker, background indexer + embedding backfill, and pure-Rust hybrid BM25 + cosine retrieval.
  - Added Global Search bar in Hub header, `[This Note / Meeting]` vs `[Everything (KB)]` scope switcher in *Ask Anything* with clickable source citations, **Settings → Knowledge Base** management page, and ZIP backup integration.
- **Post-Dictation Action Chips** (`Feature 4`): Added temporary 8-second refinement bar under the Desktop Flow Bar (`[Make shorter]`, `[Make formal]`, `[বাংলা⇄EN Translate]`, `[Extract todos]`) with spinner states, `"✓ Undo"` restore/re-paste, toggleable chip preferences, and monotonic `ChipGenerationTracker` preventing interleaved/stale updates.
- **Action Items → Calendar `.ics` & Desktop Reminders** (`Feature 5`):
  - Added SQLite `0004_todo_reminders.sql` migration (`due_at`, `remind_at`, `fired_at`).
  - Added bilingual English & বাংলা deadline parser (`tomorrow 10am`, `Friday 3pm`, `কাল সকাল ৯টা`, `পরশু`, `আগামীকাল`) in Notetaker action-item extraction and manual task entry.
  - Added per-todo due-date `<input datetime-local>`, `"🔔"` reminder toggle, Hub Home **Upcoming Action Items (Next 7 Days)** strip, RFC 5545 `VTODO` + `VALARM` **Export `.ics`**, and duplicate-safe 60s desktop OS notification loop (with Android AlarmManager Phase 4b marker).
- **SQLite Schema Migrations**: Added idempotent migrations `0002_history_translation.sql`, `0003_knowledge_base.sql`, and `0004_todo_reminders.sql`.

---

## [0.2.9] — 2026-12-16
- Fixed live voice equalizer animations across Flow Bar & Mobile Orb (perceptual RMS compression, in-place bar updates, live EQ exempt from reduced-motion lock).
- Added `Bangla Whisper Small (Q5)`, `Bangla Whisper Medium (Tugstugi Q5)`, `Whisper Medium Multilingual`, `Qwen3 1.7B Instruct`, and `Gemma 3 4B Instruct` with working AI model activation.
- Added persistent warm `whisper-server` & `llama-server` daemons, greedy fast decoding (`-bs 1 -bo 1`), silence trimming, and Notetaker Audio/Summary language selectors.

## [0.2.8] — 2026-12-15
- Added interactive 1.5s bilingual motion-graphics intro, website showcase improvements, and open-source `CONTRIBUTING.md` guidelines.
