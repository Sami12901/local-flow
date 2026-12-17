# Changelog

All notable changes to **Local Flow** are documented in this file.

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
