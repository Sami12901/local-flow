# Changelog

All notable changes to **Local Flow** are documented in this file.

## [0.4.2] — 2026-12-27 — Wispr-Speed Performance Overhaul & Zero-Focus Flow Bar

### Performance & Architecture
- **Eliminated 65ms Full-State IPC & Win32 Resize Storm**: Decoupled reactive meter telemetry onto a dedicated `local-flow://audio-levels` signal (`AudioLevelsCtx`) instead of broadcasting full `SharedAppState` JSON 15×/sec; throttled meeting timer updates to 1 Hz; memoized `apply_shell_prefs_to_dom` DOM attribute updates and deduplicated Win32 `resize_overlay` (`SetWindowPos`) calls.
- **3–5× Faster Default ASR & `use_gpu` Fix**: Stopped `Balanced` mode from silently forcing `AccurateBangla` (`beam_size = 5, best_of = 5`), keeping `Balanced` at fast greedy decoding (`beam_size = 1, best_of = 1` with fallback thresholds while preserving explicit `Accurate Bangla` in Settings); wired `use_gpu` (`--no-gpu` / `-ng`); tightened `whisper-server` startup polling (`60ms` -> `150ms`).
- **Incremental Speech-Pause Clause Chunking**: Added `RecordingSession::read_samples_range` & `tail_rms` so long (`4s+`) desktop dictations pre-transcribe completed clauses on `650ms` speech pauses before hotkey release.
- **Smart Startup Prewarm & Non-Blocking Instant Paste**: Prewarm only Whisper ASR at startup (eliminating startup CPU/RAM contention with `llama-server`), kept `llama-server` lazy with 5-minute (`300s`) idle unload, added deterministic `process_dictation_fast` (`<2ms`) so cleaned text pastes immediately while `Medium` LLM cleanup, `বাংলা শুদ্ধি`, and Live Translate complete asynchronously in background, and offloaded KB index rebuilds onto `spawn_blocking` with a single-flight backfill guard.

### Fixed
- **Non-Activating Win32 Overlay (`WS_EX_NOACTIVATE`) & Paste Reliability**: Configured overlay `WebviewWindow` with `.focusable(false)` + Win32 `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` so clicking Flow Bar buttons or Action Chips never steals keyboard focus from your active app; reduced Push-to-Talk accidental-tap threshold from `380ms` to `180ms` (so short 1-word replies aren't dropped); increased `CLIPBOARD_RESTORE_DELAY_MS` to `900ms` for slower Electron apps.
- **Android JNI Whisper Caching & Latency**: Cached `libwhisper_lf.so` in `OnceLock` instead of reloading per dictation, added `lf_whisper_prewarm`, enabled single-pass `greedy.best_of = 1` + `no_context = true` + `suppress_blank = true` in `lf_whisper.cpp`, and throttled recording JNI status updates to ~130ms.

## [0.4.1] — 2026-12-26 — Live Notetaker v2, Local MCP Server, Android Polish & Docs Release Packaging (Updates 4–5)

### Added
- **Update 4 — Live Notetaker v2, Contacts/`@mentions`, Markdown Ask Skills & Local MCP Server**:
  - **Live Streaming Meeting Transcript**: Background capture worker transcribes new non-silent audio chunks every ~12s during live recording, streaming timestamped segments into Notetaker via `local-flow://meeting-live-transcript` (with generation guard and optional meeting WAV archival cleaned up on delete).
  - **Inline Speaker Rename**: Click any speaker chip (`Captured Audio`, `Speaker 1`, etc.) to rename across the transcript and participant metadata (`update_meeting_speakers`) with automatic Knowledge Base re-indexing.
  - **Wispr-Aligned Notetaker Layout**: `TODAY` summary strip, dismissible `Import your meeting notes` banner, `Past notes` / `Pinned` / `Folders` tabs (with Create, Rename & Delete), date-grouped rows, right-hand `OVERVIEW` preview pane, and clearly separated **`Decisions Made`**, **`Discussion & Ideas`**, and **`Next Steps / Action Items`** sections.
  - **Contacts & `@mentions`**: Full local contacts CRUD (`list_contacts`, `upsert_contact`, `delete_contact`), `@` mention picker, meeting mention associations, and hover contact cards.
  - **Reusable Markdown Ask Skills**: Built-in and custom Markdown skill chips (`list_ask_skills`, `upsert_ask_skill`, `delete_ask_skill`, `run_ask_skill_on_meeting`) to analyze any meeting in one click.
  - **Multi-Turn Ask Anything & Transcript Imports**: Persisted chat threads (`notetaker_chats` / `notetaker_chat_messages`), natural-language folder command confirmations, clickable citations across `meeting`, `note` (Scratchpad), and `history`, plus **Otter**, **Granola**, **SRT**, and **VTT** transcript import (`import_transcript_file`).
  - **Opt-In Local `127.0.0.1` HTTP JSON-RPC 2.0 MCP Server** (`src-tauri/src/mcp.rs`): Zero-extra-dependency localhost-only MCP server with constant-time `Authorization: Bearer` validation, `2 MiB` body limit, and strict privacy boundary exposing **only** meetings, folders, action items, and Ask Skills (`search_meetings`, `list_meetings`, `get_meeting`, `list_folders`, `create_folder`, `move_meeting_to_folder`, `list_action_items`, `run_ask_skill`) — never dictations, history, dictionary, Scratchpad notes, or API keys.
  - **GitHub Release Update Checker**: Safe non-restarting `check_for_updates_cmd` comparing current version against GitHub Releases latest tag.
- **Update 5 — Android Bubble & Voice Keyboard IME Polish, AudioFocus/BT SCO & Share-to-Notetaker**:
  - **Overlay Bubble Reliability**: Automatic 10-minute snooze wake runnable, persisted bubble edge + Y fraction across status changes, screen-rotation bounds clamping, `android_shake_to_wake` preference with 400ms debounce, `START_STICKY` lifecycle, verified mic start before switching to recording state, and accessibility `contentDescription` labels.
  - **Voice Keyboard IME Upgrade**: Password/PIN field safety guard blocking auto-commit into password inputs, `Speak` button always starts fresh dictation, persisted `EN / বাংলা` toggle & `Formal / Casual` style pill, compact utility row (`Space`, `.`/`।`, `,`, `Enter`, `⌫`, `⌨`), system light/dark mode support, and accessibility labels.
  - **AudioFocus, Bluetooth SCO & Notifications**: `AudioManager` focus management + safe BT SCO fallback, `AudioRecord.read` error reporting, 1.5s silent-mic detector, `NotificationChannel` (`postNotification`) gated on `POST_NOTIFICATIONS`, real permission result reporting from `setOverlayBubbleActive`, and `Intent.ACTION_SEND` audio/video share-to-Notetaker cache forwarding.

### Fixed
- **Scratchpad Critical Data-Loss & Toolbar Fixes**: Hoisted `title_v` / `body_v` signals out of reactive closures so background refreshes never discard unsaved typing; fixed `wrap_selection_snippet` to wrap real `<textarea>` selection ranges inside `body_v`; added `Delete Note` with inline confirm, 2s debounced autosave status, safe escaped Markdown `Write / Split / Preview` modes, and `Undo` / inline diff on AI Transforms.
- **Notetaker Bug Fixes**: Reset `ask_answer`, citations, `.ics` notice, and copy status on meeting switch; replaced hardcoded Windows import path hint with cross-platform path; allowed editing past due dates with an `Overdue` badge; fixed stale `<For>` keying; removed duplicate Enter-key ask handler.
- **Website & Docs Cleanup (`v0.4.1`)**: Removed verbatim duplicated `.wf-ribbon-section` and `<section id="showcase">` block in `docs/index.html` (zero duplicate HTML `id` attributes); removed outdated Android `"Accessibility paste"` claim; aligned Bengali model sizes (`175 MB`, `539 MB`, `610 MB`, `786 MB`); updated stale `v0.2.4+` reinstall warning; fixed `1.5s` intro timer comment in `docs/app.js`; updated claims for Dictionary Suggestions, Rich-text Snippets, Markdown Scratchpad, and 12-week Insights.

---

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
