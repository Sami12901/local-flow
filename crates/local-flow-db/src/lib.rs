use chrono::{DateTime, Datelike, Duration, NaiveDate, SecondsFormat, Utc};
use local_flow_core::{
    AppCategory, AppCategoryStat, AskSkill, ContactItem, DictionaryEntry, DictionarySuggestion,
    FolderItem, HeatmapDay, HistoryItem, InsightsRange, KbChunk, KbSearchResult, KbStats,
    LanguageStat, LocalDataPolicy, LocalFlowError, MeetingItem, MeetingMention, NoteImageMeta,
    NoteItem, NoteVersion, NotetakerChatMessage, NotetakerChatThread, NotificationItem, PersonStat,
    Result, TodoItem, TopicStat, TranscriptSegment, UsageStats, UserPrefs,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Mutex;
use uuid::Uuid;

const MIGRATION_0001: &str = include_str!("../migrations/0001_initial.sql");
const MIGRATION_0002: &str = include_str!("../migrations/0002_history_translation.sql");
const MIGRATION_0003: &str = include_str!("../migrations/0003_knowledge_base.sql");
const MIGRATION_0004: &str = include_str!("../migrations/0004_todo_reminders.sql");
const MIGRATION_0005: &str = include_str!("../migrations/0005_v040_wispr_bangla.sql");

const HISTORY_SELECT_COLS: &str =
    "transcript_entity_id, asr_text, formatted_text, edited_text, tone_matched_text,
    timestamp, duration, speech_duration, num_words, app, url, platform,
    e2e_latency, language, detected_language, transcript_command, has_reverted_ai,
    num_words_corrected, num_dictionary_replacements, is_archived,
    audio_opus IS NOT NULL AS has_audio, feedback, translated_text,
    is_flagged, audio_mime, audio_expires_at";

const DICT_SELECT_COLS: &str = "id, phrase, replacement, replacement_html, is_snippet, is_starred,
    manual_entry, source, frequency_used, last_used, created_at, modified_at, is_deleted,
    case_sensitive, whole_word, category";

const MEETING_SELECT_COLS: &str =
    "id, title, created_at, modified_at, ended_at, recorded_ms, notes, summary,
    transcript_json, participant_names_json, calendar_event_id, folder_id, is_deleted,
    decisions_md, discussed_md, summary_language, import_source, audio_path";

const VOICE_MILESTONES: [u64; 8] = [
    2_000, 12_000, 37_000, 87_000, 162_000, 262_000, 412_000, 662_000,
];

fn fmt_rfc3339(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn parse_dt_or_now(s: String) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(&s)
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

fn parse_opt_dt(opt: Option<String>) -> Option<DateTime<Utc>> {
    opt.and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
        .map(|dt| dt.with_timezone(&Utc))
}

fn configure_connection(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = ON;")
        .map_err(|e| LocalFlowError::Storage(e.to_string()))
}

fn ensure_column(conn: &Connection, table: &str, column: &str, col_def: &str) -> Result<()> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
    let cols = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
    for c in cols.flatten() {
        if c == column {
            return Ok(());
        }
    }
    conn.execute_batch(&format!(
        "ALTER TABLE {table} ADD COLUMN {column} {col_def};"
    ))
    .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
    Ok(())
}

fn map_history_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryItem> {
    Ok(HistoryItem {
        transcript_entity_id: row.get(0)?,
        asr_text: row.get(1)?,
        formatted_text: row.get(2)?,
        edited_text: row.get(3)?,
        tone_matched_text: row.get(4)?,
        timestamp: parse_dt_or_now(row.get(5)?),
        duration_secs: row.get(6)?,
        speech_duration_secs: row.get(7)?,
        num_words: row.get(8)?,
        app: row.get(9)?,
        url: row.get(10)?,
        platform: row.get(11)?,
        e2e_latency_ms: row.get(12)?,
        language: row.get(13)?,
        detected_language: row.get(14)?,
        transcript_command: row.get(15)?,
        has_reverted_ai: row.get::<_, i32>(16)? != 0,
        num_words_corrected: row.get(17)?,
        num_dictionary_replacements: row.get(18)?,
        is_archived: row.get::<_, i32>(19)? != 0,
        has_audio_blob: row.get::<_, i32>(20)? != 0,
        feedback: row.get(21)?,
        translated_text: row.get(22)?,
        is_flagged: row.get::<_, i32>(23)? != 0,
        audio_mime: row.get(24)?,
        audio_expires_at: row.get(25)?,
    })
}

fn map_dictionary_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DictionaryEntry> {
    let last_used: Option<String> = row.get(9)?;
    Ok(DictionaryEntry {
        id: row.get(0)?,
        phrase: row.get(1)?,
        replacement: row.get(2)?,
        replacement_html: row.get(3)?,
        is_snippet: row.get::<_, i32>(4)? != 0,
        is_starred: row.get::<_, i32>(5)? != 0,
        manual_entry: row.get::<_, i32>(6)? != 0,
        source: row.get(7)?,
        frequency_used: row.get(8)?,
        last_used: parse_opt_dt(last_used),
        created_at: parse_dt_or_now(row.get(10)?),
        modified_at: parse_dt_or_now(row.get(11)?),
        is_deleted: row.get::<_, i32>(12)? != 0,
        case_sensitive: row.get::<_, i32>(13)? != 0,
        whole_word: row.get::<_, i32>(14)? != 0,
        category: row.get(15)?,
    })
}

fn map_meeting_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MeetingItem> {
    let ended: Option<String> = row.get(4)?;
    let t_json: String = row.get(8)?;
    let p_json: String = row.get(9)?;
    let audio_path: Option<String> = row.get(17)?;
    let transcript: Vec<TranscriptSegment> = serde_json::from_str(&t_json).unwrap_or_default();
    let participant_names: Vec<String> = serde_json::from_str(&p_json).unwrap_or_default();
    Ok(MeetingItem {
        id: row.get(0)?,
        title: row.get(1)?,
        created_at: parse_dt_or_now(row.get(2)?),
        modified_at: parse_dt_or_now(row.get(3)?),
        ended_at: parse_opt_dt(ended),
        recorded_ms: row.get(5)?,
        notes: row.get(6)?,
        summary: row.get(7)?,
        transcript,
        participant_names,
        calendar_event_id: row.get(10)?,
        folder_id: row.get(11)?,
        is_deleted: row.get::<_, i32>(12)? != 0,
        decisions_md: row.get(13)?,
        discussed_md: row.get(14)?,
        summary_language: row.get(15)?,
        import_source: row.get(16)?,
        has_audio_blob: audio_path.is_some_and(|p| !p.trim().is_empty()),
    })
}

fn map_todo_row_offset(row: &rusqlite::Row<'_>) -> rusqlite::Result<TodoItem> {
    Ok(TodoItem {
        id: row.get(0)?,
        meeting_id: row.get(1)?,
        title: row.get(2)?,
        status: row.get(3)?,
        sort_order: row.get(4)?,
        created_at: parse_dt_or_now(row.get(5)?),
        modified_at: parse_dt_or_now(row.get(6)?),
        due_at: parse_opt_dt(row.get(7)?),
        remind_at: parse_opt_dt(row.get(8)?),
        fired_at: parse_opt_dt(row.get(9)?),
        assignee_contact_id: row.get(10)?,
        priority: row.get(11)?,
    })
}

fn get_history_item_conn(conn: &Connection, id: &str) -> Result<Option<HistoryItem>> {
    conn.query_row(
        &format!("SELECT {HISTORY_SELECT_COLS} FROM history WHERE transcript_entity_id = ?1"),
        params![id],
        map_history_row,
    )
    .optional()
    .map_err(|e| LocalFlowError::Storage(e.to_string()))
}

fn get_dictionary_entry_conn(conn: &Connection, id: &str) -> Result<Option<DictionaryEntry>> {
    conn.query_row(
        &format!("SELECT {DICT_SELECT_COLS} FROM dictionary WHERE id = ?1"),
        params![id],
        map_dictionary_row,
    )
    .optional()
    .map_err(|e| LocalFlowError::Storage(e.to_string()))
}

/// Thread-safe SQLite database handle with WAL enabled.
pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    /// Open (or create) the SQLite database at `path` and run migrations.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        if let Some(parent) = path.as_ref().parent() {
            std::fs::create_dir_all(parent).map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        }
        let conn = Connection::open(path).map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        configure_connection(&conn)?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    /// Create an in-memory database (useful for tests).
    pub fn open_in_memory() -> Result<Self> {
        let conn =
            Connection::open_in_memory().map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        configure_connection(&conn)?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute_batch(MIGRATION_0001)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let now_str = fmt_rfc3339(Utc::now());

        let has_version = |v: i64| -> Result<bool> {
            let applied: Option<i64> = conn
                .query_row(
                    "SELECT version FROM schema_migrations WHERE version = ?1",
                    params![v],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            Ok(applied.is_some())
        };

        if !has_version(1)? {
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
                params![now_str],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        }

        if !has_version(2)? {
            let mut has_col = false;
            {
                let mut pragma = conn
                    .prepare("PRAGMA table_info(history)")
                    .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
                let cols = pragma
                    .query_map([], |row| row.get::<_, String>(1))
                    .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
                for c in cols.flatten() {
                    if c == "translated_text" {
                        has_col = true;
                        break;
                    }
                }
            }
            if !has_col {
                conn.execute_batch(MIGRATION_0002)
                    .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            }
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (2, ?1)",
                params![now_str],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        }

        if !has_version(3)? {
            conn.execute_batch(MIGRATION_0003)
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (3, ?1)",
                params![now_str],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        }

        if !has_version(4)? {
            let mut existing_cols = HashSet::new();
            {
                let mut pragma = conn
                    .prepare("PRAGMA table_info(todos)")
                    .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
                let cols = pragma
                    .query_map([], |row| row.get::<_, String>(1))
                    .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
                for c in cols.flatten() {
                    existing_cols.insert(c);
                }
            }
            if !existing_cols.contains("due_at")
                && !existing_cols.contains("remind_at")
                && !existing_cols.contains("fired_at")
            {
                conn.execute_batch(MIGRATION_0004)
                    .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            } else {
                for (col, def) in [
                    ("due_at", "TEXT"),
                    ("remind_at", "TEXT"),
                    ("fired_at", "TEXT"),
                ] {
                    ensure_column(&conn, "todos", col, def)?;
                }
            }
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (4, ?1)",
                params![now_str],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        }

        if !has_version(5)? {
            // Apply column additions idempotently before creating indexes and rebuilding kb_fts.
            for (table, col, def) in [
                ("history", "is_flagged", "INTEGER NOT NULL DEFAULT 0"),
                ("history", "audio_mime", "TEXT"),
                ("history", "audio_expires_at", "TEXT"),
                ("dictionary", "case_sensitive", "INTEGER NOT NULL DEFAULT 0"),
                ("dictionary", "whole_word", "INTEGER NOT NULL DEFAULT 1"),
                ("dictionary", "category", "TEXT"),
                ("meetings", "decisions_md", "TEXT"),
                ("meetings", "discussed_md", "TEXT"),
                ("meetings", "summary_language", "TEXT"),
                ("meetings", "import_source", "TEXT"),
                ("meetings", "audio_path", "TEXT"),
                ("notetaker_chat_messages", "scope", "TEXT"),
                (
                    "notetaker_chat_messages",
                    "citations_json",
                    "TEXT NOT NULL DEFAULT '[]'",
                ),
                ("kb_chunks", "source_title", "TEXT NOT NULL DEFAULT ''"),
                ("kb_chunks", "embedding_model", "TEXT"),
                ("kb_chunks", "embedding_dim", "INTEGER"),
                ("todos", "assignee_contact_id", "TEXT"),
                ("todos", "priority", "TEXT"),
            ] {
                ensure_column(&conn, table, col, def)?;
            }

            conn.execute_batch(MIGRATION_0005)
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (5, ?1)",
                params![now_str],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        }

        Ok(())
    }

    // -------------------------------------------------------------------------
    // History
    // -------------------------------------------------------------------------

    pub fn insert_history(&self, item: &HistoryItem, audio_opus: Option<&[u8]>) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO history (
                transcript_entity_id, asr_text, formatted_text, edited_text, tone_matched_text,
                timestamp, audio_opus, duration, speech_duration, num_words, app, url, platform,
                e2e_latency, language, detected_language, transcript_command, has_reverted_ai,
                num_words_corrected, num_dictionary_replacements, is_archived, feedback,
                translated_text, is_flagged, audio_mime, audio_expires_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                ?14, ?15, ?16, ?17, ?18,
                ?19, ?20, ?21, ?22,
                ?23, ?24, ?25, ?26
            )",
            params![
                item.transcript_entity_id,
                item.asr_text,
                item.formatted_text,
                item.edited_text,
                item.tone_matched_text,
                fmt_rfc3339(item.timestamp),
                audio_opus,
                item.duration_secs,
                item.speech_duration_secs,
                item.num_words,
                item.app,
                item.url,
                item.platform,
                item.e2e_latency_ms,
                item.language,
                item.detected_language,
                item.transcript_command,
                item.has_reverted_ai as i32,
                item.num_words_corrected,
                item.num_dictionary_replacements,
                item.is_archived as i32,
                item.feedback,
                item.translated_text,
                item.is_flagged as i32,
                item.audio_mime,
                item.audio_expires_at,
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn get_history_item(&self, id: &str) -> Result<Option<HistoryItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        get_history_item_conn(&conn, id)
    }

    pub fn list_history(&self, limit: usize, offset: usize) -> Result<Vec<HistoryItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {HISTORY_SELECT_COLS}
                 FROM history
                 WHERE is_archived = 0
                 ORDER BY timestamp DESC
                 LIMIT ?1 OFFSET ?2"
            ))
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let rows = stmt
            .query_map(params![limit as i64, offset as i64], map_history_row)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let mut items = Vec::new();
        for row in rows {
            items.push(row.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(items)
    }

    pub fn get_history_audio(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.query_row(
            "SELECT audio_opus FROM history WHERE transcript_entity_id = ?1",
            params![id],
            |row| row.get::<_, Option<Vec<u8>>>(0),
        )
        .optional()
        .map(|opt| opt.flatten())
        .map_err(|e| LocalFlowError::Storage(e.to_string()))
    }

    /// Update `has_reverted_ai` and return the updated row via direct PK lookup (no row cap).
    pub fn toggle_revert_ai(&self, id: &str, reverted: bool) -> Result<Option<HistoryItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE history SET has_reverted_ai = ?2 WHERE transcript_entity_id = ?1",
            params![id, reverted as i32],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        get_history_item_conn(&conn, id)
    }

    /// Flag or unflag a dictation history row for follow-up/review.
    pub fn toggle_flag_history(&self, id: &str, flagged: bool) -> Result<Option<HistoryItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE history SET is_flagged = ?2 WHERE transcript_entity_id = ?1",
            params![id, flagged as i32],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        get_history_item_conn(&conn, id)
    }

    /// Save a user edit on a dictation history entry without overwriting `asr_text` or `formatted_text`.
    pub fn update_history_text(&self, id: &str, edited_text: &str) -> Result<Option<HistoryItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE history SET edited_text = ?2 WHERE transcript_entity_id = ?1",
            params![id, edited_text],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        get_history_item_conn(&conn, id)
    }

    pub fn update_history_translation(&self, id: &str, translated_text: &str) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE history SET translated_text = ?2 WHERE transcript_entity_id = ?1",
            params![id, translated_text],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    /// Clear expired audio blobs based on `audio_expires_at` and (when > 0) `audio_retention_days`.
    pub fn purge_expired_audio(&self, audio_retention_days: u32) -> Result<usize> {
        let now_str = fmt_rfc3339(Utc::now());
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let purged = if audio_retention_days > 0 {
            let cutoff = fmt_rfc3339(Utc::now() - Duration::days(audio_retention_days as i64));
            conn.execute(
                "UPDATE history
                 SET audio_opus = NULL, audio_mime = NULL, audio_expires_at = NULL
                 WHERE audio_opus IS NOT NULL
                   AND ((audio_expires_at IS NOT NULL AND audio_expires_at <= ?1)
                        OR timestamp < ?2)",
                params![now_str, cutoff],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?
        } else {
            conn.execute(
                "UPDATE history
                 SET audio_opus = NULL, audio_mime = NULL, audio_expires_at = NULL
                 WHERE audio_opus IS NOT NULL
                   AND audio_expires_at IS NOT NULL
                   AND audio_expires_at <= ?1",
                params![now_str],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?
        };
        Ok(purged)
    }

    pub fn delete_history_item(&self, id: &str) -> Result<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM kb_chunks WHERE source_type = 'history' AND source_id = ?1",
            params![id],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM history WHERE transcript_entity_id = ?1",
            params![id],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.commit()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn enforce_retention_policy(&self, policy: LocalDataPolicy) -> Result<usize> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let deleted = match policy {
            LocalDataPolicy::StoreNormally => 0,
            LocalDataPolicy::Keep24Hours => {
                let cutoff = fmt_rfc3339(Utc::now() - Duration::hours(24));
                tx.execute(
                    "DELETE FROM kb_chunks
                     WHERE source_type = 'history'
                       AND source_id IN (SELECT transcript_entity_id FROM history WHERE timestamp < ?1)",
                    params![cutoff],
                )
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
                tx.execute("DELETE FROM history WHERE timestamp < ?1", params![cutoff])
                    .map_err(|e| LocalFlowError::Storage(e.to_string()))?
            }
            LocalDataPolicy::NeverStore => {
                tx.execute("DELETE FROM kb_chunks WHERE source_type = 'history'", [])
                    .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
                tx.execute("DELETE FROM history", [])
                    .map_err(|e| LocalFlowError::Storage(e.to_string()))?
            }
        };
        tx.commit()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(deleted)
    }

    // -------------------------------------------------------------------------
    // Dictionary, Snippets & Suggestions
    // -------------------------------------------------------------------------

    pub fn upsert_dictionary_entry(
        &self,
        phrase: &str,
        replacement: Option<&str>,
        replacement_html: Option<&str>,
        is_snippet: bool,
        source: &str,
    ) -> Result<DictionaryEntry> {
        let phrase = phrase.trim();
        if phrase.is_empty() || phrase.chars().count() > 60 {
            return Err(LocalFlowError::Validation(
                "Phrase must be 1..=60 characters".to_string(),
            ));
        }
        if is_snippet {
            if let Some(rep) = replacement {
                if rep.chars().count() > 4000 {
                    return Err(LocalFlowError::Validation(
                        "Snippet expansion cannot exceed 4000 characters".to_string(),
                    ));
                }
            }
        }

        let safe_html = replacement_html.map(sanitize_snippet_html);
        let now_str = fmt_rfc3339(Utc::now());
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let existing_id: Option<String> = conn
            .query_row(
                "SELECT id FROM dictionary WHERE lower(phrase) = lower(?1) AND is_snippet = ?2 AND is_deleted = 0",
                params![phrase, is_snippet as i32],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let id = existing_id.unwrap_or_else(|| Uuid::new_v4().to_string());
        conn.execute(
            "INSERT INTO dictionary (
                id, phrase, replacement, replacement_html, is_snippet, is_starred,
                manual_entry, source, frequency_used, last_used, created_at, modified_at,
                is_deleted, case_sensitive, whole_word, category
            ) VALUES (?1, ?2, ?3, ?4, ?5, 0, 1, ?6, 0, NULL, ?7, ?7, 0, 0, 1, NULL)
            ON CONFLICT(id) DO UPDATE SET
                phrase = excluded.phrase,
                replacement = excluded.replacement,
                replacement_html = excluded.replacement_html,
                source = excluded.source,
                modified_at = excluded.modified_at,
                is_deleted = 0",
            params![
                id,
                phrase,
                replacement,
                safe_html,
                is_snippet as i32,
                source,
                now_str,
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        get_dictionary_entry_conn(&conn, &id)?.ok_or_else(|| {
            LocalFlowError::Storage("Failed to reload dictionary entry after upsert".to_string())
        })
    }

    /// Upsert a dictionary entry preserving full metadata (used by backup restore and rich editors).
    pub fn upsert_dictionary_entry_full(&self, entry: &DictionaryEntry) -> Result<DictionaryEntry> {
        let phrase = entry.phrase.trim();
        if phrase.is_empty() || phrase.chars().count() > 60 {
            return Err(LocalFlowError::Validation(
                "Phrase must be 1..=60 characters".to_string(),
            ));
        }
        if entry.is_snippet {
            if let Some(ref rep) = entry.replacement {
                if rep.chars().count() > 4000 {
                    return Err(LocalFlowError::Validation(
                        "Snippet expansion cannot exceed 4000 characters".to_string(),
                    ));
                }
            }
        }
        let safe_html = entry.replacement_html.as_deref().map(sanitize_snippet_html);
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let existing_id: Option<String> = if !entry.is_deleted {
            conn.query_row(
                "SELECT id FROM dictionary WHERE lower(phrase) = lower(?1) AND is_snippet = ?2 AND is_deleted = 0",
                params![phrase, entry.is_snippet as i32],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?
        } else {
            None
        };

        let target_id = existing_id.unwrap_or_else(|| {
            if entry.id.trim().is_empty() {
                Uuid::new_v4().to_string()
            } else {
                entry.id.clone()
            }
        });

        conn.execute(
            "INSERT INTO dictionary (
                id, phrase, replacement, replacement_html, is_snippet, is_starred,
                manual_entry, source, frequency_used, last_used, created_at, modified_at,
                is_deleted, case_sensitive, whole_word, category
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
            ON CONFLICT(id) DO UPDATE SET
                phrase = excluded.phrase,
                replacement = excluded.replacement,
                replacement_html = excluded.replacement_html,
                is_starred = excluded.is_starred,
                manual_entry = excluded.manual_entry,
                source = excluded.source,
                frequency_used = excluded.frequency_used,
                last_used = excluded.last_used,
                modified_at = excluded.modified_at,
                is_deleted = excluded.is_deleted,
                case_sensitive = excluded.case_sensitive,
                whole_word = excluded.whole_word,
                category = excluded.category",
            params![
                target_id,
                phrase,
                entry.replacement,
                safe_html,
                entry.is_snippet as i32,
                entry.is_starred as i32,
                entry.manual_entry as i32,
                entry.source,
                entry.frequency_used,
                entry.last_used.map(fmt_rfc3339),
                fmt_rfc3339(entry.created_at),
                fmt_rfc3339(entry.modified_at),
                entry.is_deleted as i32,
                entry.case_sensitive as i32,
                entry.whole_word as i32,
                entry.category,
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        get_dictionary_entry_conn(&conn, &target_id)?.ok_or_else(|| {
            LocalFlowError::Storage("Failed to reload dictionary entry after upsert".to_string())
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_dictionary_entry(
        &self,
        id: &str,
        phrase: &str,
        replacement: Option<&str>,
        replacement_html: Option<&str>,
        case_sensitive: bool,
        whole_word: bool,
        category: Option<&str>,
    ) -> Result<Option<DictionaryEntry>> {
        let phrase = phrase.trim();
        if phrase.is_empty() || phrase.chars().count() > 60 {
            return Err(LocalFlowError::Validation(
                "Phrase must be 1..=60 characters".to_string(),
            ));
        }
        let safe_html = replacement_html.map(sanitize_snippet_html);
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let Some(existing) = get_dictionary_entry_conn(&conn, id)? else {
            return Ok(None);
        };
        if existing.is_snippet {
            if let Some(rep) = replacement {
                if rep.chars().count() > 4000 {
                    return Err(LocalFlowError::Validation(
                        "Snippet expansion cannot exceed 4000 characters".to_string(),
                    ));
                }
            }
        }
        let conflict: Option<String> = conn
            .query_row(
                "SELECT id FROM dictionary
                 WHERE lower(phrase) = lower(?1) AND is_snippet = ?2 AND is_deleted = 0 AND id != ?3",
                params![phrase, existing.is_snippet as i32, id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        if conflict.is_some() {
            return Err(LocalFlowError::Validation(format!(
                "Another active entry already uses phrase '{phrase}'"
            )));
        }

        conn.execute(
            "UPDATE dictionary SET
                phrase = ?2,
                replacement = ?3,
                replacement_html = ?4,
                case_sensitive = ?5,
                whole_word = ?6,
                category = ?7,
                modified_at = ?8
             WHERE id = ?1",
            params![
                id,
                phrase,
                replacement,
                safe_html,
                case_sensitive as i32,
                whole_word as i32,
                category,
                fmt_rfc3339(Utc::now()),
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        get_dictionary_entry_conn(&conn, id)
    }

    pub fn toggle_star_dictionary(
        &self,
        id: &str,
        starred: bool,
    ) -> Result<Option<DictionaryEntry>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE dictionary SET is_starred = ?2, modified_at = ?3 WHERE id = ?1 AND is_deleted = 0",
            params![id, starred as i32, fmt_rfc3339(Utc::now())],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        get_dictionary_entry_conn(&conn, id)
    }

    pub fn bulk_delete_dictionary(&self, ids: &[String]) -> Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        let now_str = fmt_rfc3339(Utc::now());
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut deleted = 0usize;
        for id in ids {
            deleted += tx
                .execute(
                    "UPDATE dictionary SET is_deleted = 1, modified_at = ?2 WHERE id = ?1 AND is_deleted = 0",
                    params![id, now_str],
                )
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        }
        tx.commit()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(deleted)
    }

    pub fn list_dictionary(&self, is_snippet: Option<bool>) -> Result<Vec<DictionaryEntry>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let sql = match is_snippet {
            Some(_) => format!(
                "SELECT {DICT_SELECT_COLS} FROM dictionary
                 WHERE is_deleted = 0 AND is_snippet = ?1
                 ORDER BY is_starred DESC, frequency_used DESC, modified_at DESC"
            ),
            None => format!(
                "SELECT {DICT_SELECT_COLS} FROM dictionary
                 WHERE is_deleted = 0
                 ORDER BY is_starred DESC, frequency_used DESC, modified_at DESC"
            ),
        };

        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let mut entries = Vec::new();
        if let Some(flag) = is_snippet {
            let rows = stmt
                .query_map(params![flag as i32], map_dictionary_row)
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for r in rows {
                entries.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
            }
        } else {
            let rows = stmt
                .query_map([], map_dictionary_row)
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for r in rows {
                entries.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
            }
        }
        Ok(entries)
    }

    pub fn delete_dictionary_entry(&self, id: &str) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE dictionary SET is_deleted = 1, modified_at = ?2 WHERE id = ?1",
            params![id, fmt_rfc3339(Utc::now())],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn record_dictionary_usage(&self, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let now = fmt_rfc3339(Utc::now());
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        for id in ids {
            conn.execute(
                "UPDATE dictionary SET frequency_used = frequency_used + 1, last_used = ?2 WHERE id = ?1",
                params![id, now],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        }
        Ok(())
    }

    /// Import RFC-4180 CSV (`phrase`, `phrase,replacement`, or `phrase,replacement,category[,case_sensitive,whole_word]`)
    /// with BOM stripping, quoted comma/quote support, blank/header skipping before the 1,000-row cap.
    pub fn import_dictionary_csv(&self, csv_text: &str) -> Result<usize> {
        let records = parse_rfc4180_csv(csv_text);
        let mut imported = 0usize;
        let mut header_checked = false;

        for fields in records {
            if imported >= 1000 {
                break;
            }
            if fields.iter().all(|f| f.trim().is_empty()) {
                continue;
            }
            let phrase = fields.first().map(|s| s.trim()).unwrap_or("");
            let rep_raw = fields.get(1).map(|s| s.trim()).unwrap_or("");
            let cat_raw = fields.get(2).map(|s| s.trim()).unwrap_or("");
            let cs_raw = fields.get(3).map(|s| s.trim()).unwrap_or("");
            let ww_raw = fields.get(4).map(|s| s.trim()).unwrap_or("");

            if !header_checked {
                header_checked = true;
                if phrase.eq_ignore_ascii_case("phrase")
                    && (fields.len() == 1 || rep_raw.eq_ignore_ascii_case("replacement"))
                {
                    continue;
                }
            }

            if phrase.is_empty() || phrase.chars().count() > 60 {
                continue;
            }
            let replacement = if rep_raw.is_empty() {
                None
            } else {
                Some(rep_raw)
            };
            let category = if cat_raw.is_empty() {
                None
            } else {
                Some(cat_raw)
            };
            let entry =
                self.upsert_dictionary_entry(phrase, replacement, None, false, "csv_import")?;
            if category.is_some() || !cs_raw.is_empty() || !ww_raw.is_empty() {
                let case_sensitive =
                    matches!(cs_raw.to_ascii_lowercase().as_str(), "true" | "1" | "yes");
                let whole_word = if ww_raw.is_empty() {
                    true
                } else {
                    !matches!(ww_raw.to_ascii_lowercase().as_str(), "false" | "0" | "no")
                };
                let _ = self.update_dictionary_entry(
                    &entry.id,
                    &entry.phrase,
                    entry.replacement.as_deref(),
                    entry.replacement_html.as_deref(),
                    case_sensitive,
                    whole_word,
                    category,
                )?;
            }
            imported += 1;
        }
        Ok(imported)
    }

    /// Export dictionary or snippets as RFC-4180 CSV.
    pub fn export_dictionary_csv(&self, is_snippet: Option<bool>) -> Result<String> {
        let entries = self.list_dictionary(is_snippet)?;
        let mut out = String::from("phrase,replacement,category,case_sensitive,whole_word\n");
        for e in entries {
            let row = [
                escape_csv_field(&e.phrase),
                escape_csv_field(e.replacement.as_deref().unwrap_or("")),
                escape_csv_field(e.category.as_deref().unwrap_or("")),
                if e.case_sensitive { "true" } else { "false" }.to_string(),
                if e.whole_word { "true" } else { "false" }.to_string(),
            ];
            out.push_str(&row.join(","));
            out.push('\n');
        }
        Ok(out)
    }

    pub fn upsert_dictionary_suggestion(
        &self,
        phrase: &str,
        suggested_replacement: &str,
        source_history_id: Option<&str>,
    ) -> Result<DictionarySuggestion> {
        let phrase = phrase.trim();
        let suggested = suggested_replacement.trim();
        if phrase.is_empty() || suggested.is_empty() {
            return Err(LocalFlowError::Validation(
                "Suggestion phrase and replacement cannot be empty".to_string(),
            ));
        }
        let now = Utc::now();
        let now_str = fmt_rfc3339(now);
        let new_id = Uuid::new_v4().to_string();
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO dictionary_suggestions (
                id, phrase, suggested_replacement, occurrences, status, source_history_id, created_at, updated_at
            ) VALUES (?1, ?2, ?3, 1, 'pending', ?4, ?5, ?5)
            ON CONFLICT(lower(phrase), lower(suggested_replacement)) DO UPDATE SET
                occurrences = dictionary_suggestions.occurrences + 1,
                source_history_id = COALESCE(excluded.source_history_id, dictionary_suggestions.source_history_id),
                updated_at = excluded.updated_at",
            params![new_id, phrase, suggested, source_history_id, now_str],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        conn.query_row(
            "SELECT id, phrase, suggested_replacement, occurrences, status, source_history_id, created_at, updated_at
             FROM dictionary_suggestions
             WHERE lower(phrase) = lower(?1) AND lower(suggested_replacement) = lower(?2)",
            params![phrase, suggested],
            |row| {
                Ok(DictionarySuggestion {
                    id: row.get(0)?,
                    phrase: row.get(1)?,
                    suggested_replacement: row.get(2)?,
                    occurrences: row.get(3)?,
                    status: row.get(4)?,
                    source_history_id: row.get(5)?,
                    created_at: parse_dt_or_now(row.get(6)?),
                    updated_at: parse_dt_or_now(row.get(7)?),
                })
            },
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))
    }

    pub fn list_dictionary_suggestions(
        &self,
        status: Option<&str>,
    ) -> Result<Vec<DictionarySuggestion>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let sql = match status {
            Some(_) => {
                "SELECT id, phrase, suggested_replacement, occurrences, status, source_history_id, created_at, updated_at
                 FROM dictionary_suggestions WHERE status = ?1
                 ORDER BY occurrences DESC, updated_at DESC"
            }
            None => {
                "SELECT id, phrase, suggested_replacement, occurrences, status, source_history_id, created_at, updated_at
                 FROM dictionary_suggestions
                 ORDER BY occurrences DESC, updated_at DESC"
            }
        };
        let mut stmt = conn
            .prepare(sql)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<DictionarySuggestion> {
            Ok(DictionarySuggestion {
                id: row.get(0)?,
                phrase: row.get(1)?,
                suggested_replacement: row.get(2)?,
                occurrences: row.get(3)?,
                status: row.get(4)?,
                source_history_id: row.get(5)?,
                created_at: parse_dt_or_now(row.get(6)?),
                updated_at: parse_dt_or_now(row.get(7)?),
            })
        };
        let mut out = Vec::new();
        if let Some(st) = status {
            let rows = stmt
                .query_map(params![st], map_row)
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for r in rows {
                out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
            }
        } else {
            let rows = stmt
                .query_map([], map_row)
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for r in rows {
                out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
            }
        }
        Ok(out)
    }

    pub fn accept_dictionary_suggestion(&self, id: &str) -> Result<Option<DictionaryEntry>> {
        let pair: Option<(String, String)> = {
            let conn = self
                .conn
                .lock()
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            let found: Option<(String, String)> = conn
                .query_row(
                    "SELECT phrase, suggested_replacement FROM dictionary_suggestions WHERE id = ?1",
                    params![id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            if found.is_some() {
                conn.execute(
                    "UPDATE dictionary_suggestions SET status = 'accepted', updated_at = ?2 WHERE id = ?1",
                    params![id, fmt_rfc3339(Utc::now())],
                )
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            }
            found
        };
        let Some((phrase, replacement)) = pair else {
            return Ok(None);
        };
        let entry =
            self.upsert_dictionary_entry(&phrase, Some(&replacement), None, false, "suggestion")?;
        Ok(Some(entry))
    }

    pub fn dismiss_dictionary_suggestion(&self, id: &str) -> Result<bool> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let changed = conn
            .execute(
                "UPDATE dictionary_suggestions SET status = 'dismissed', updated_at = ?2 WHERE id = ?1",
                params![id, fmt_rfc3339(Utc::now())],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(changed > 0)
    }

    /// Up to 200 most relevant/recent vocabulary terms for Whisper initial_prompt conditioning.
    pub fn top_dictionary_prompt_terms(&self) -> Result<Vec<String>> {
        let entries = self.list_dictionary(Some(false))?;
        Ok(entries
            .into_iter()
            .take(200)
            .map(|e| e.replacement.unwrap_or(e.phrase))
            .collect())
    }

    // -------------------------------------------------------------------------
    // Scratchpad Notes & Versions
    // -------------------------------------------------------------------------

    pub fn upsert_note(&self, note: &NoteItem, save_version_source: Option<&str>) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO notes (id, title, content_preview, content, pinned, finalized, created_at, modified_at, is_deleted)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
               title = excluded.title,
               content_preview = excluded.content_preview,
               content = excluded.content,
               pinned = excluded.pinned,
               finalized = excluded.finalized,
               modified_at = excluded.modified_at,
               is_deleted = excluded.is_deleted",
            params![
                note.id,
                note.title,
                note.content_preview,
                note.content,
                note.pinned as i32,
                note.finalized as i32,
                fmt_rfc3339(note.created_at),
                fmt_rfc3339(note.modified_at),
                note.is_deleted as i32,
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        if let Some(source) = save_version_source {
            conn.execute(
                "INSERT INTO note_versions (id, note_id, content, source, transform_id, transform_prompt, created_at)
                 VALUES (?1, ?2, ?3, ?4, NULL, NULL, ?5)",
                params![
                    Uuid::new_v4().to_string(),
                    note.id,
                    note.content,
                    source,
                    fmt_rfc3339(Utc::now()),
                ],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        }
        Ok(())
    }

    pub fn delete_note(&self, id: &str) -> Result<bool> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM kb_chunks WHERE source_type = 'note' AND source_id = ?1",
            params![id],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let changed = tx
            .execute(
                "UPDATE notes SET is_deleted = 1, modified_at = ?2 WHERE id = ?1 AND is_deleted = 0",
                params![id, fmt_rfc3339(Utc::now())],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.commit()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(changed > 0)
    }

    pub fn list_notes(&self) -> Result<Vec<NoteItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, title, content_preview, content, pinned, finalized, created_at, modified_at, is_deleted
                 FROM notes WHERE is_deleted = 0
                 ORDER BY pinned DESC, modified_at DESC",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(NoteItem {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    content_preview: row.get(2)?,
                    content: row.get(3)?,
                    pinned: row.get::<_, i32>(4)? != 0,
                    finalized: row.get::<_, i32>(5)? != 0,
                    created_at: parse_dt_or_now(row.get(6)?),
                    modified_at: parse_dt_or_now(row.get(7)?),
                    is_deleted: row.get::<_, i32>(8)? != 0,
                })
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let mut notes = Vec::new();
        for r in rows {
            notes.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(notes)
    }

    pub fn list_note_versions(&self, note_id: &str) -> Result<Vec<NoteVersion>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, note_id, content, source, transform_id, transform_prompt, created_at
                 FROM note_versions WHERE note_id = ?1 ORDER BY created_at DESC",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![note_id], |row| {
                Ok(NoteVersion {
                    id: row.get(0)?,
                    note_id: row.get(1)?,
                    content: row.get(2)?,
                    source: row.get(3)?,
                    transform_id: row.get(4)?,
                    transform_prompt: row.get(5)?,
                    created_at: parse_dt_or_now(row.get(6)?),
                })
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn save_note_image(
        &self,
        note_id: &str,
        data: &[u8],
        width: i32,
        height: i32,
        content_type: &str,
    ) -> Result<NoteImageMeta> {
        if data.len() > 5 * 1024 * 1024 {
            return Err(LocalFlowError::Validation(
                "Note image exceeds 5 MiB limit".to_string(),
            ));
        }
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM note_images WHERE note_id = ?1",
                params![note_id],
                |row| row.get(0),
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        if count >= 10 {
            return Err(LocalFlowError::Validation(
                "A Scratchpad note supports at most 10 images".to_string(),
            ));
        }
        let id = Uuid::new_v4().to_string();
        let now = Utc::now();
        conn.execute(
            "INSERT INTO note_images (id, note_id, data, width, height, size_bytes, content_type, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                note_id,
                data,
                width,
                height,
                data.len() as i64,
                content_type,
                fmt_rfc3339(now),
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        Ok(NoteImageMeta {
            id,
            note_id: note_id.to_string(),
            width,
            height,
            size_bytes: data.len() as i64,
            content_type: content_type.to_string(),
            created_at: now,
        })
    }

    // -------------------------------------------------------------------------
    // Meetings, Folders, Todos
    // -------------------------------------------------------------------------

    pub fn upsert_meeting(&self, meeting: &MeetingItem) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let transcript_json = serde_json::to_string(&meeting.transcript)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let participants_json = serde_json::to_string(&meeting.participant_names)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO meetings (
                id, title, created_at, modified_at, ended_at, recorded_ms, notes, summary,
                transcript_json, participant_names_json, calendar_event_id, folder_id, is_deleted,
                decisions_md, discussed_md, summary_language, import_source
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
            ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                modified_at = excluded.modified_at,
                ended_at = excluded.ended_at,
                recorded_ms = excluded.recorded_ms,
                notes = excluded.notes,
                summary = excluded.summary,
                transcript_json = excluded.transcript_json,
                participant_names_json = excluded.participant_names_json,
                calendar_event_id = COALESCE(excluded.calendar_event_id, meetings.calendar_event_id),
                folder_id = excluded.folder_id,
                is_deleted = excluded.is_deleted,
                decisions_md = COALESCE(excluded.decisions_md, meetings.decisions_md),
                discussed_md = COALESCE(excluded.discussed_md, meetings.discussed_md),
                summary_language = COALESCE(excluded.summary_language, meetings.summary_language),
                import_source = COALESCE(excluded.import_source, meetings.import_source)",
            params![
                meeting.id,
                meeting.title,
                fmt_rfc3339(meeting.created_at),
                fmt_rfc3339(meeting.modified_at),
                meeting.ended_at.map(fmt_rfc3339),
                meeting.recorded_ms,
                meeting.notes,
                meeting.summary,
                transcript_json,
                participants_json,
                meeting.calendar_event_id,
                meeting.folder_id,
                meeting.is_deleted as i32,
                meeting.decisions_md,
                meeting.discussed_md,
                meeting.summary_language,
                meeting.import_source,
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn set_meeting_audio_path(&self, id: &str, audio_path: Option<&str>) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE meetings SET audio_path = ?2, modified_at = ?3 WHERE id = ?1",
            params![id, audio_path, fmt_rfc3339(Utc::now())],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn get_meeting_audio_path(&self, id: &str) -> Result<Option<String>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.query_row(
            "SELECT audio_path FROM meetings WHERE id = ?1",
            params![id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .map(|opt| opt.flatten())
        .map_err(|e| LocalFlowError::Storage(e.to_string()))
    }

    pub fn get_meeting(&self, id: &str) -> Result<Option<MeetingItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.query_row(
            &format!("SELECT {MEETING_SELECT_COLS} FROM meetings WHERE id = ?1"),
            params![id],
            map_meeting_row,
        )
        .optional()
        .map_err(|e| LocalFlowError::Storage(e.to_string()))
    }

    pub fn list_meetings(&self) -> Result<Vec<MeetingItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {MEETING_SELECT_COLS} FROM meetings WHERE is_deleted = 0 ORDER BY created_at DESC"
            ))
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], map_meeting_row)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let mut meetings = Vec::new();
        for r in rows {
            meetings.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(meetings)
    }

    pub fn soft_delete_meeting(&self, id: &str) -> Result<()> {
        let now = fmt_rfc3339(Utc::now());
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM kb_chunks WHERE source_type = 'meeting' AND source_id = ?1",
            params![id],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.execute(
            "UPDATE meetings SET is_deleted = 1, modified_at = ?2 WHERE id = ?1",
            params![id, now],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.commit()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    /// Permanently delete a meeting and clean its `kb_chunks` (and cascading versions/mentions).
    pub fn delete_meeting(&self, id: &str) -> Result<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM kb_chunks WHERE source_type = 'meeting' AND source_id = ?1",
            params![id],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.execute("DELETE FROM meetings WHERE id = ?1", params![id])
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.commit()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn assign_meeting_folder(&self, id: &str, folder_id: Option<&str>) -> Result<()> {
        let now = fmt_rfc3339(Utc::now());
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE meetings SET folder_id = ?2, modified_at = ?3 WHERE id = ?1",
            params![id, folder_id, now],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn upsert_folder(&self, id: &str, name: &str, description: &str) -> Result<FolderItem> {
        let now = Utc::now();
        let now_str = fmt_rfc3339(now);
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO folders (id, name, description, created_at, modified_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, description = excluded.description, modified_at = excluded.modified_at",
            params![id, name, description, now_str],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(FolderItem {
            id: id.to_string(),
            name: name.to_string(),
            description: description.to_string(),
            meeting_count: 0,
            created_at: now,
            modified_at: now,
        })
    }

    pub fn rename_folder(
        &self,
        id: &str,
        name: &str,
        description: Option<&str>,
    ) -> Result<Option<FolderItem>> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(LocalFlowError::Validation(
                "Folder name cannot be empty".to_string(),
            ));
        }
        let now_str = fmt_rfc3339(Utc::now());
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let changed = match description {
            Some(desc) => conn
                .execute(
                    "UPDATE folders SET name = ?2, description = ?3, modified_at = ?4 WHERE id = ?1",
                    params![id, trimmed, desc, now_str],
                )
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?,
            None => conn
                .execute(
                    "UPDATE folders SET name = ?2, modified_at = ?3 WHERE id = ?1",
                    params![id, trimmed, now_str],
                )
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?,
        };
        if changed == 0 {
            return Ok(None);
        }
        conn.query_row(
            "SELECT f.id, f.name, f.description, f.created_at, f.modified_at,
                    (SELECT COUNT(*) FROM meetings m WHERE m.folder_id = f.id AND m.is_deleted = 0)
             FROM folders f WHERE f.id = ?1",
            params![id],
            |row| {
                Ok(FolderItem {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    created_at: parse_dt_or_now(row.get(3)?),
                    modified_at: parse_dt_or_now(row.get(4)?),
                    meeting_count: row.get(5)?,
                })
            },
        )
        .optional()
        .map_err(|e| LocalFlowError::Storage(e.to_string()))
    }

    pub fn delete_folder(&self, id: &str) -> Result<bool> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.execute(
            "UPDATE meetings SET folder_id = NULL WHERE folder_id = ?1",
            params![id],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let changed = tx
            .execute("DELETE FROM folders WHERE id = ?1", params![id])
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.commit()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(changed > 0)
    }

    pub fn list_folders(&self) -> Result<Vec<FolderItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT f.id, f.name, f.description, f.created_at, f.modified_at,
                        (SELECT COUNT(*) FROM meetings m WHERE m.folder_id = f.id AND m.is_deleted = 0)
                 FROM folders f ORDER BY f.name ASC",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(FolderItem {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    created_at: parse_dt_or_now(row.get(3)?),
                    modified_at: parse_dt_or_now(row.get(4)?),
                    meeting_count: row.get(5)?,
                })
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn upsert_todo(&self, todo: &TodoItem) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO todos (
                id, meeting_id, title, status, sort_order, created_at, modified_at,
                due_at, remind_at, fired_at, assignee_contact_id, priority
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(id) DO UPDATE SET
               title = excluded.title,
               status = excluded.status,
               sort_order = excluded.sort_order,
               modified_at = excluded.modified_at,
               due_at = COALESCE(excluded.due_at, todos.due_at),
               remind_at = COALESCE(excluded.remind_at, todos.remind_at),
               fired_at = COALESCE(excluded.fired_at, todos.fired_at),
               assignee_contact_id = COALESCE(excluded.assignee_contact_id, todos.assignee_contact_id),
               priority = COALESCE(excluded.priority, todos.priority)",
            params![
                todo.id,
                todo.meeting_id,
                todo.title,
                todo.status,
                todo.sort_order,
                fmt_rfc3339(todo.created_at),
                fmt_rfc3339(todo.modified_at),
                todo.due_at.map(fmt_rfc3339),
                todo.remind_at.map(fmt_rfc3339),
                todo.fired_at.map(fmt_rfc3339),
                todo.assignee_contact_id,
                todo.priority,
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    /// Explicitly clear `due_at`, `remind_at`, and `fired_at` on a task.
    pub fn clear_todo_schedule(&self, id: &str) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE todos SET due_at = NULL, remind_at = NULL, fired_at = NULL, modified_at = ?2 WHERE id = ?1",
            params![id, fmt_rfc3339(Utc::now())],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn list_todos(&self, meeting_id: Option<&str>) -> Result<Vec<TodoItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        let sql = if meeting_id.is_some() {
            "SELECT id, meeting_id, title, status, sort_order, created_at, modified_at,
                    due_at, remind_at, fired_at, assignee_contact_id, priority
             FROM todos WHERE meeting_id = ?1 ORDER BY sort_order ASC, created_at DESC"
        } else {
            "SELECT id, meeting_id, title, status, sort_order, created_at, modified_at,
                    due_at, remind_at, fired_at, assignee_contact_id, priority
             FROM todos ORDER BY sort_order ASC, created_at DESC"
        };
        let mut stmt = conn
            .prepare(sql)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        if let Some(mid) = meeting_id {
            let rows = stmt
                .query_map(params![mid], map_todo_row_offset)
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for r in rows {
                out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
            }
        } else {
            let rows = stmt
                .query_map([], map_todo_row_offset)
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for r in rows {
                out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
            }
        }
        Ok(out)
    }

    pub fn toggle_todo_status(&self, id: &str, done: bool) -> Result<()> {
        let status = if done { "done" } else { "open" };
        let now = fmt_rfc3339(Utc::now());
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE todos SET status = ?2, modified_at = ?3 WHERE id = ?1",
            params![id, status, now],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn delete_todo(&self, id: &str) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute("DELETE FROM todos WHERE id = ?1", params![id])
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    /// Update `due_at` and/or `remind_at` on a task; resets `fired_at` so a new reminder time fires once cleanly.
    pub fn update_todo_schedule(
        &self,
        id: &str,
        due_at: Option<DateTime<Utc>>,
        remind_at: Option<DateTime<Utc>>,
    ) -> Result<()> {
        let now = fmt_rfc3339(Utc::now());
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE todos SET due_at = ?2, remind_at = ?3, fired_at = NULL, modified_at = ?4 WHERE id = ?1",
            params![
                id,
                due_at.map(fmt_rfc3339),
                remind_at.map(fmt_rfc3339),
                now,
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    /// List open action items due within the next `days_ahead` days (excludes deleted meetings).
    pub fn list_upcoming_todos(
        &self,
        now: DateTime<Utc>,
        days_ahead: i64,
    ) -> Result<Vec<(TodoItem, String)>> {
        let horizon = fmt_rfc3339(now + Duration::days(days_ahead));
        let floor = fmt_rfc3339(now - Duration::hours(24));
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT t.id, t.meeting_id, t.title, t.status, t.sort_order, t.created_at, t.modified_at,
                        t.due_at, t.remind_at, t.fired_at, t.assignee_contact_id, t.priority,
                        COALESCE(m.title, 'Meeting Note')
                 FROM todos t
                 LEFT JOIN meetings m ON m.id = t.meeting_id
                 WHERE t.status != 'done'
                   AND (t.meeting_id IS NULL OR (m.id IS NOT NULL AND m.is_deleted = 0))
                   AND t.due_at IS NOT NULL
                   AND t.due_at >= ?1
                   AND t.due_at <= ?2
                 ORDER BY t.due_at ASC
                 LIMIT 25",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![floor, horizon], |row| {
                let todo = map_todo_row_offset(row)?;
                let mtitle: String = row.get(12)?;
                Ok((todo, mtitle))
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    /// Atomically claim and mark reminders whose `remind_at <= now` and `fired_at IS NULL`
    /// (excludes deleted meetings so duplicate or ghost notifications never fire).
    pub fn claim_due_reminders(&self, now: DateTime<Utc>) -> Result<Vec<(TodoItem, String)>> {
        let now_rfc = fmt_rfc3339(now);
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        {
            let mut stmt = tx
                .prepare(
                    "SELECT t.id, t.meeting_id, t.title, t.status, t.sort_order, t.created_at, t.modified_at,
                            t.due_at, t.remind_at, t.fired_at, t.assignee_contact_id, t.priority,
                            COALESCE(m.title, 'Meeting Note')
                     FROM todos t
                     LEFT JOIN meetings m ON m.id = t.meeting_id
                     WHERE t.status != 'done'
                       AND (t.meeting_id IS NULL OR (m.id IS NOT NULL AND m.is_deleted = 0))
                       AND t.remind_at IS NOT NULL
                       AND t.remind_at <= ?1
                       AND t.fired_at IS NULL",
                )
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map(params![now_rfc], |row| {
                    let todo = map_todo_row_offset(row)?;
                    let mtitle: String = row.get(12)?;
                    Ok((todo, mtitle))
                })
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for r in rows {
                out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
            }
        }
        for (todo, _) in &out {
            tx.execute(
                "UPDATE todos SET fired_at = ?2 WHERE id = ?1",
                params![todo.id, now_rfc],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        }
        tx.commit()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(out)
    }

    // -------------------------------------------------------------------------
    // Contacts, Meeting Mentions, Ask Skills & Notetaker Chats
    // -------------------------------------------------------------------------

    pub fn upsert_contact(&self, contact: &ContactItem) -> Result<ContactItem> {
        let name = contact.name.trim();
        if name.is_empty() {
            return Err(LocalFlowError::Validation(
                "Contact name cannot be empty".to_string(),
            ));
        }
        let id = if contact.id.trim().is_empty() {
            Uuid::new_v4().to_string()
        } else {
            contact.id.clone()
        };
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO contacts (id, name, email, role, company, notes, created_at, modified_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               email = excluded.email,
               role = excluded.role,
               company = excluded.company,
               notes = excluded.notes,
               modified_at = excluded.modified_at",
            params![
                id,
                name,
                contact.email,
                contact.role,
                contact.company,
                contact.notes,
                fmt_rfc3339(contact.created_at),
                fmt_rfc3339(contact.modified_at),
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(ContactItem {
            id,
            name: name.to_string(),
            email: contact.email.clone(),
            role: contact.role.clone(),
            company: contact.company.clone(),
            notes: contact.notes.clone(),
            created_at: contact.created_at,
            modified_at: contact.modified_at,
        })
    }

    pub fn get_contact(&self, id: &str) -> Result<Option<ContactItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.query_row(
            "SELECT id, name, email, role, company, notes, created_at, modified_at
             FROM contacts WHERE id = ?1",
            params![id],
            |row| {
                Ok(ContactItem {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    email: row.get(2)?,
                    role: row.get(3)?,
                    company: row.get(4)?,
                    notes: row.get(5)?,
                    created_at: parse_dt_or_now(row.get(6)?),
                    modified_at: parse_dt_or_now(row.get(7)?),
                })
            },
        )
        .optional()
        .map_err(|e| LocalFlowError::Storage(e.to_string()))
    }

    pub fn list_contacts(&self) -> Result<Vec<ContactItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, email, role, company, notes, created_at, modified_at
                 FROM contacts ORDER BY lower(name) ASC",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ContactItem {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    email: row.get(2)?,
                    role: row.get(3)?,
                    company: row.get(4)?,
                    notes: row.get(5)?,
                    created_at: parse_dt_or_now(row.get(6)?),
                    modified_at: parse_dt_or_now(row.get(7)?),
                })
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn delete_contact(&self, id: &str) -> Result<bool> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let changed = conn
            .execute("DELETE FROM contacts WHERE id = ?1", params![id])
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(changed > 0)
    }

    pub fn add_meeting_mention(&self, mention: &MeetingMention) -> Result<MeetingMention> {
        let id = if mention.id.trim().is_empty() {
            Uuid::new_v4().to_string()
        } else {
            mention.id.clone()
        };
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO meeting_mentions (id, meeting_id, contact_id, context_snippet, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
               context_snippet = excluded.context_snippet",
            params![
                id,
                mention.meeting_id,
                mention.contact_id,
                mention.context_snippet,
                fmt_rfc3339(mention.created_at),
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(MeetingMention {
            id,
            meeting_id: mention.meeting_id.clone(),
            contact_id: mention.contact_id.clone(),
            context_snippet: mention.context_snippet.clone(),
            created_at: mention.created_at,
        })
    }

    pub fn list_meeting_mentions(&self, meeting_id: &str) -> Result<Vec<MeetingMention>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, meeting_id, contact_id, context_snippet, created_at
                 FROM meeting_mentions WHERE meeting_id = ?1 ORDER BY created_at DESC",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![meeting_id], |row| {
                Ok(MeetingMention {
                    id: row.get(0)?,
                    meeting_id: row.get(1)?,
                    contact_id: row.get(2)?,
                    context_snippet: row.get(3)?,
                    created_at: parse_dt_or_now(row.get(4)?),
                })
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn list_contact_mentions(&self, contact_id: &str) -> Result<Vec<MeetingMention>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, meeting_id, contact_id, context_snippet, created_at
                 FROM meeting_mentions WHERE contact_id = ?1 ORDER BY created_at DESC",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![contact_id], |row| {
                Ok(MeetingMention {
                    id: row.get(0)?,
                    meeting_id: row.get(1)?,
                    contact_id: row.get(2)?,
                    context_snippet: row.get(3)?,
                    created_at: parse_dt_or_now(row.get(4)?),
                })
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn delete_meeting_mention(&self, id: &str) -> Result<bool> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let changed = conn
            .execute("DELETE FROM meeting_mentions WHERE id = ?1", params![id])
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(changed > 0)
    }

    pub fn list_ask_skills(&self) -> Result<Vec<AskSkill>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, description, prompt_template, output_language, is_builtin,
                        sort_order, created_at, modified_at
                 FROM ask_skills ORDER BY sort_order ASC, lower(name) ASC",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(AskSkill {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    prompt_template: row.get(3)?,
                    output_language: row.get(4)?,
                    is_builtin: row.get::<_, i32>(5)? != 0,
                    sort_order: row.get(6)?,
                    created_at: parse_dt_or_now(row.get(7)?),
                    modified_at: parse_dt_or_now(row.get(8)?),
                })
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn upsert_ask_skill(&self, skill: &AskSkill) -> Result<AskSkill> {
        let name = skill.name.trim();
        let prompt = skill.prompt_template.trim();
        if name.is_empty() || prompt.is_empty() {
            return Err(LocalFlowError::Validation(
                "Ask skill name and prompt_template cannot be empty".to_string(),
            ));
        }
        let id = if skill.id.trim().is_empty() {
            Uuid::new_v4().to_string()
        } else {
            skill.id.clone()
        };
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO ask_skills (
                id, name, description, prompt_template, output_language, is_builtin,
                sort_order, created_at, modified_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               description = excluded.description,
               prompt_template = excluded.prompt_template,
               output_language = excluded.output_language,
               sort_order = excluded.sort_order,
               modified_at = excluded.modified_at",
            params![
                id,
                name,
                skill.description,
                prompt,
                skill.output_language,
                skill.is_builtin as i32,
                skill.sort_order,
                fmt_rfc3339(skill.created_at),
                fmt_rfc3339(skill.modified_at),
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(AskSkill {
            id,
            name: name.to_string(),
            description: skill.description.clone(),
            prompt_template: prompt.to_string(),
            output_language: skill.output_language.clone(),
            is_builtin: skill.is_builtin,
            sort_order: skill.sort_order,
            created_at: skill.created_at,
            modified_at: skill.modified_at,
        })
    }

    pub fn delete_ask_skill(&self, id: &str) -> Result<bool> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let changed = conn
            .execute(
                "DELETE FROM ask_skills WHERE id = ?1 AND is_builtin = 0",
                params![id],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(changed > 0)
    }

    pub fn append_notetaker_chat(
        &self,
        chat_id: &str,
        meeting_id: Option<&str>,
        title: &str,
        role: &str,
        content: &str,
    ) -> Result<NotetakerChatMessage> {
        self.append_notetaker_chat_with_citations(
            chat_id,
            meeting_id,
            title,
            role,
            content,
            None,
            &[],
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append_notetaker_chat_with_citations(
        &self,
        chat_id: &str,
        meeting_id: Option<&str>,
        title: &str,
        role: &str,
        content: &str,
        scope: Option<&str>,
        citations: &[KbSearchResult],
    ) -> Result<NotetakerChatMessage> {
        let now = Utc::now();
        let now_str = fmt_rfc3339(now);
        let citations_json =
            serde_json::to_string(citations).map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO notetaker_chats (id, meeting_id, title, created_at, modified_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(id) DO UPDATE SET modified_at = excluded.modified_at",
            params![chat_id, meeting_id, title, now_str],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let msg_id = Uuid::new_v4().to_string();
        conn.execute(
            "INSERT INTO notetaker_chat_messages (id, chat_id, role, content, created_at, scope, citations_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![msg_id, chat_id, role, content, now_str, scope, citations_json],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        Ok(NotetakerChatMessage {
            id: msg_id,
            chat_id: chat_id.to_string(),
            role: role.to_string(),
            content: content.to_string(),
            created_at: now,
            scope: scope.map(str::to_string),
            citations: citations.to_vec(),
        })
    }

    pub fn list_notetaker_chats(
        &self,
        meeting_id: Option<&str>,
    ) -> Result<Vec<NotetakerChatThread>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let sql = match meeting_id {
            Some(_) => {
                "SELECT c.id, c.meeting_id, c.title, c.created_at, c.modified_at,
                        (SELECT COUNT(*) FROM notetaker_chat_messages m WHERE m.chat_id = c.id)
                 FROM notetaker_chats c
                 WHERE c.meeting_id = ?1
                 ORDER BY c.modified_at DESC"
            }
            None => {
                "SELECT c.id, c.meeting_id, c.title, c.created_at, c.modified_at,
                        (SELECT COUNT(*) FROM notetaker_chat_messages m WHERE m.chat_id = c.id)
                 FROM notetaker_chats c
                 ORDER BY c.modified_at DESC"
            }
        };
        let mut stmt = conn
            .prepare(sql)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<NotetakerChatThread> {
            Ok(NotetakerChatThread {
                id: row.get(0)?,
                meeting_id: row.get(1)?,
                title: row.get(2)?,
                created_at: parse_dt_or_now(row.get(3)?),
                modified_at: parse_dt_or_now(row.get(4)?),
                message_count: row.get(5)?,
            })
        };
        let mut out = Vec::new();
        if let Some(mid) = meeting_id {
            let rows = stmt
                .query_map(params![mid], map_row)
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for r in rows {
                out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
            }
        } else {
            let rows = stmt
                .query_map([], map_row)
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for r in rows {
                out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
            }
        }
        Ok(out)
    }

    pub fn list_notetaker_chat_messages(&self, chat_id: &str) -> Result<Vec<NotetakerChatMessage>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, chat_id, role, content, created_at, scope, citations_json
                 FROM notetaker_chat_messages WHERE chat_id = ?1 ORDER BY created_at ASC, rowid ASC",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![chat_id], |row| {
                let c_json: String = row.get::<_, Option<String>>(6)?.unwrap_or_default();
                let citations: Vec<KbSearchResult> =
                    serde_json::from_str(&c_json).unwrap_or_default();
                Ok(NotetakerChatMessage {
                    id: row.get(0)?,
                    chat_id: row.get(1)?,
                    role: row.get(2)?,
                    content: row.get(3)?,
                    created_at: parse_dt_or_now(row.get(4)?),
                    scope: row.get(5)?,
                    citations,
                })
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn clear_notetaker_chat(&self, chat_id: &str) -> Result<usize> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let deleted = conn
            .execute(
                "DELETE FROM notetaker_chat_messages WHERE chat_id = ?1",
                params![chat_id],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(deleted)
    }

    // -------------------------------------------------------------------------
    // Personal Knowledge Base (`kb_chunks` + `kb_fts` Hybrid Search v2)
    // -------------------------------------------------------------------------

    /// Replace all KB chunks for one source entity cleanly inside a single transaction.
    pub fn replace_kb_chunks_for_source(
        &self,
        source_type: &str,
        source_id: &str,
        source_title: &str,
        chunks: &[(i32, String, Option<Vec<f32>>)],
        created_at: &str,
    ) -> Result<()> {
        let with_meta: Vec<(i32, String, Option<Vec<f32>>, Option<String>, Option<i32>)> = chunks
            .iter()
            .map(|(idx, txt, emb)| {
                let dim = emb.as_ref().map(|v| v.len() as i32);
                (*idx, txt.clone(), emb.clone(), None, dim)
            })
            .collect();
        self.replace_kb_chunks_for_source_with_meta(
            source_type,
            source_id,
            source_title,
            &with_meta,
            created_at,
        )
    }

    /// Replace all KB chunks for one source entity including embedding model metadata.
    pub fn replace_kb_chunks_for_source_with_meta(
        &self,
        source_type: &str,
        source_id: &str,
        source_title: &str,
        chunks: &[(i32, String, Option<Vec<f32>>, Option<String>, Option<i32>)],
        created_at: &str,
    ) -> Result<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM kb_chunks WHERE source_type = ?1 AND source_id = ?2",
            params![source_type, source_id],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        for (idx, txt, emb_opt, emb_model, emb_dim) in chunks {
            if txt.trim().is_empty() {
                continue;
            }
            let blob = emb_opt.as_deref().map(encode_embedding_blob);
            let dim = emb_dim.or_else(|| emb_opt.as_ref().map(|v| v.len() as i32));
            tx.execute(
                "INSERT INTO kb_chunks (
                    id, source_type, source_id, source_title, chunk_index, chunk_text,
                    embedding, embedding_model, embedding_dim, created_at, is_deleted
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0)",
                params![
                    Uuid::new_v4().to_string(),
                    source_type,
                    source_id,
                    source_title,
                    idx,
                    txt,
                    blob,
                    emb_model,
                    dim,
                    created_at,
                ],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        }
        tx.commit()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn soft_delete_kb_source(&self, source_type: &str, source_id: &str) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "DELETE FROM kb_chunks WHERE source_type = ?1 AND source_id = ?2",
            params![source_type, source_id],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    /// Re-index all history dictations, scratchpad notes, and meeting summaries/transcripts in one fast transaction.
    pub fn rebuild_kb_text_from_sources(&self) -> Result<usize> {
        let history = self.list_history(10_000, 0)?;
        let notes = self.list_notes()?;
        let meetings = self.list_meetings()?;

        let mut conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let tx = conn
            .transaction()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        // Preserve any previously computed embeddings where text stayed identical
        let mut cached_embs: HashMap<
            (String, String, String),
            (Vec<u8>, Option<String>, Option<i32>),
        > = HashMap::new();
        {
            let mut stmt = tx
                .prepare(
                    "SELECT source_type, source_id, chunk_text, embedding, embedding_model, embedding_dim
                     FROM kb_chunks WHERE embedding IS NOT NULL AND is_deleted = 0",
                )
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Vec<u8>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<i32>>(5)?,
                    ))
                })
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for r in rows.flatten() {
                cached_embs.insert((r.0, r.1, r.2), (r.3, r.4, r.5));
            }
        }

        tx.execute("DELETE FROM kb_chunks", [])
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let mut count = 0usize;
        for h in history {
            let mut body = h
                .edited_text
                .clone()
                .unwrap_or_else(|| h.formatted_text.clone());
            if let Some(ref tr) = h.translated_text {
                if !tr.trim().is_empty() {
                    body.push('\n');
                    body.push_str(tr);
                }
            }
            if body.trim().is_empty() {
                continue;
            }
            let title = h.app.clone().unwrap_or_else(|| "Dictation".to_string());
            let cached = cached_embs.get(&(
                "history".into(),
                h.transcript_entity_id.clone(),
                body.clone(),
            ));
            tx.execute(
                "INSERT INTO kb_chunks (
                    id, source_type, source_id, source_title, chunk_index, chunk_text,
                    embedding, embedding_model, embedding_dim, created_at, is_deleted
                 ) VALUES (?1, 'history', ?2, ?3, 0, ?4, ?5, ?6, ?7, ?8, 0)",
                params![
                    Uuid::new_v4().to_string(),
                    h.transcript_entity_id,
                    title,
                    body,
                    cached.map(|c| &c.0),
                    cached.and_then(|c| c.1.as_deref()),
                    cached.and_then(|c| c.2),
                    fmt_rfc3339(h.timestamp),
                ],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            count += 1;
        }

        for n in notes {
            let full = format!("{}\n\n{}", n.title, n.content);
            for (idx, chunk) in chunk_text_for_kb(&full, 1600, 180).into_iter().enumerate() {
                let cached = cached_embs.get(&("note".into(), n.id.clone(), chunk.clone()));
                tx.execute(
                    "INSERT INTO kb_chunks (
                        id, source_type, source_id, source_title, chunk_index, chunk_text,
                        embedding, embedding_model, embedding_dim, created_at, is_deleted
                     ) VALUES (?1, 'note', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0)",
                    params![
                        Uuid::new_v4().to_string(),
                        n.id,
                        n.title,
                        idx as i32,
                        chunk,
                        cached.map(|c| &c.0),
                        cached.and_then(|c| c.1.as_deref()),
                        cached.and_then(|c| c.2),
                        fmt_rfc3339(n.modified_at),
                    ],
                )
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
                count += 1;
            }
        }

        for m in meetings {
            let mut full = format!("Meeting: {}\n", m.title);
            if !m.summary.trim().is_empty() {
                full.push_str(&m.summary);
                full.push('\n');
            }
            if !m.notes.trim().is_empty() {
                full.push_str(&m.notes);
                full.push('\n');
            }
            for s in &m.transcript {
                let mins = s.start_ms / 60_000;
                let secs = (s.start_ms % 60_000) / 1000;
                full.push_str(&format!(
                    "[{mins:02}:{secs:02}] {}: {}\n",
                    s.speaker_name, s.text
                ));
            }
            for (idx, chunk) in chunk_text_for_kb(&full, 1600, 180).into_iter().enumerate() {
                let cached = cached_embs.get(&("meeting".into(), m.id.clone(), chunk.clone()));
                tx.execute(
                    "INSERT INTO kb_chunks (
                        id, source_type, source_id, source_title, chunk_index, chunk_text,
                        embedding, embedding_model, embedding_dim, created_at, is_deleted
                     ) VALUES (?1, 'meeting', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0)",
                    params![
                        Uuid::new_v4().to_string(),
                        m.id,
                        m.title,
                        idx as i32,
                        chunk,
                        cached.map(|c| &c.0),
                        cached.and_then(|c| c.1.as_deref()),
                        cached.and_then(|c| c.2),
                        fmt_rfc3339(m.modified_at),
                    ],
                )
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
                count += 1;
            }
        }

        tx.commit()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(count)
    }

    pub fn list_kb_null_embedding_chunks(&self, limit: usize) -> Result<Vec<(String, String)>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare("SELECT id, chunk_text FROM kb_chunks WHERE is_deleted = 0 AND embedding IS NULL LIMIT ?1")
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn set_kb_chunk_embedding(&self, id: &str, vec: &[f32]) -> Result<()> {
        let blob = encode_embedding_blob(vec);
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE kb_chunks SET embedding = ?2, embedding_dim = ?3 WHERE id = ?1",
            params![id, blob, vec.len() as i32],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn set_kb_chunk_embedding_with_meta(
        &self,
        id: &str,
        vec: &[f32],
        model: &str,
    ) -> Result<()> {
        let blob = encode_embedding_blob(vec);
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE kb_chunks SET embedding = ?2, embedding_model = ?3, embedding_dim = ?4 WHERE id = ?1",
            params![id, blob, model, vec.len() as i32],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    /// Hybrid FTS5 BM25 (source_title + chunk_text) + title boost + escaped LIKE fallback + Cosine Vector rerank.
    pub fn search_kb_hybrid(
        &self,
        query: &str,
        query_embedding: Option<&[f32]>,
        limit: usize,
    ) -> Result<Vec<KbSearchResult>> {
        let trimmed = query.trim();
        if trimmed.is_empty() && query_embedding.is_none() {
            return Ok(Vec::new());
        }
        let query_lower = trimmed.to_lowercase();
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        #[derive(Clone)]
        struct Candidate {
            chunk_id: String,
            source_type: String,
            source_id: String,
            source_title: String,
            chunk_text: String,
            created_at: String,
            lexical_score: f32,
            cosine: Option<f32>,
        }

        let mut map: HashMap<String, Candidate> = HashMap::new();
        let fts_q = sanitize_fts5_query(trimmed);

        if !fts_q.is_empty() {
            if let Ok(mut stmt) = conn.prepare(
                "SELECT c.id, c.source_type, c.source_id, c.source_title, c.chunk_text, c.created_at,
                        bm25(kb_fts, 2.0, 1.0) AS rank
                 FROM kb_fts
                 JOIN kb_chunks c ON c.rowid = kb_fts.rowid
                 WHERE c.is_deleted = 0 AND kb_fts MATCH ?1
                 ORDER BY rank ASC
                 LIMIT 30",
            ) {
                if let Ok(rows) = stmt.query_map(params![fts_q], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, f64>(6).unwrap_or(0.0),
                    ))
                }) {
                    for r in rows.flatten() {
                        // SQLite FTS5 bm25() returns negative scores; more negative means more relevant.
                        let raw_bm25 = (-r.6).max(0.0) as f32;
                        let normalized = raw_bm25 / (1.0 + raw_bm25);
                        let title_boost = if !query_lower.is_empty()
                            && r.3.to_lowercase().contains(&query_lower)
                        {
                            0.25
                        } else {
                            0.0
                        };
                        map.insert(
                            r.0.clone(),
                            Candidate {
                                chunk_id: r.0,
                                source_type: r.1,
                                source_id: r.2,
                                source_title: r.3,
                                chunk_text: r.4,
                                created_at: r.5,
                                lexical_score: (normalized + title_boost).min(1.0),
                                cosine: None,
                            },
                        );
                    }
                }
            }
        }

        // Escaped substring fallback when FTS5 finds 0 prefix/token matches
        if map.is_empty() && !trimmed.is_empty() {
            let escaped = escape_like_pattern(trimmed);
            let like_pat = format!("%{escaped}%");
            if let Ok(mut stmt) = conn.prepare(
                "SELECT id, source_type, source_id, source_title, chunk_text, created_at
                 FROM kb_chunks
                 WHERE is_deleted = 0
                   AND (chunk_text LIKE ?1 ESCAPE '\\' OR source_title LIKE ?1 ESCAPE '\\')
                 ORDER BY created_at DESC
                 LIMIT 20",
            ) {
                if let Ok(rows) = stmt.query_map(params![like_pat], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                    ))
                }) {
                    for (idx, r) in rows.flatten().enumerate() {
                        let title_boost = if r.3.to_lowercase().contains(&query_lower) {
                            0.20
                        } else {
                            0.0
                        };
                        let base = 0.65 / (1.0 + idx as f32 * 0.1);
                        map.insert(
                            r.0.clone(),
                            Candidate {
                                chunk_id: r.0,
                                source_type: r.1,
                                source_id: r.2,
                                source_title: r.3,
                                chunk_text: r.4,
                                created_at: r.5,
                                lexical_score: (base + title_boost).min(1.0),
                                cosine: None,
                            },
                        );
                    }
                }
            }
        }

        // Cosine vector top-20 pass when query embedding is available
        if let Some(qvec) = query_embedding {
            if !qvec.is_empty() {
                if let Ok(mut stmt) = conn.prepare(
                    "SELECT id, source_type, source_id, source_title, chunk_text, created_at, embedding
                     FROM kb_chunks
                     WHERE is_deleted = 0 AND embedding IS NOT NULL",
                ) {
                    if let Ok(rows) = stmt.query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, String>(5)?,
                            row.get::<_, Vec<u8>>(6)?,
                        ))
                    }) {
                        let mut vec_hits: Vec<(f32, Candidate)> = Vec::new();
                        for r in rows.flatten() {
                            let emb = decode_embedding_blob(&r.6);
                            let cos = cosine_similarity(qvec, &emb);
                            vec_hits.push((
                                cos,
                                Candidate {
                                    chunk_id: r.0,
                                    source_type: r.1,
                                    source_id: r.2,
                                    source_title: r.3,
                                    chunk_text: r.4,
                                    created_at: r.5,
                                    lexical_score: 0.0,
                                    cosine: Some(cos),
                                },
                            ));
                        }
                        vec_hits.sort_by(|a, b| {
                            b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal)
                        });
                        for (cos, cand) in vec_hits.into_iter().take(20) {
                            if let Some(existing) = map.get_mut(&cand.chunk_id) {
                                existing.cosine = Some(cos);
                            } else if cos > 0.18 || map.len() < limit {
                                map.insert(cand.chunk_id.clone(), cand);
                            }
                        }
                    }
                }
            }
        }

        let mut ranked: Vec<KbSearchResult> = map
            .into_values()
            .map(|c| {
                let score = match c.cosine {
                    Some(cos) => cos * 0.7 + c.lexical_score * 0.3,
                    None => c.lexical_score,
                };
                let snippet = build_centered_snippet(&c.chunk_text, trimmed, 220);
                KbSearchResult {
                    chunk_id: c.chunk_id,
                    source_type: c.source_type,
                    source_id: c.source_id,
                    source_title: c.source_title,
                    snippet,
                    created_at: c.created_at,
                    score,
                }
            })
            .collect();

        ranked.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        ranked.truncate(limit);
        Ok(ranked)
    }

    pub fn kb_stats(&self, embedding_model_ready: bool) -> Result<KbStats> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let total: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM kb_chunks WHERE is_deleted = 0",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        let embedded: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM kb_chunks WHERE is_deleted = 0 AND embedding IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        let text_bytes: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(LENGTH(CAST(chunk_text AS BLOB))), 0) + COALESCE(SUM(LENGTH(embedding)), 0) FROM kb_chunks WHERE is_deleted = 0",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        Ok(KbStats {
            total_chunks: total.max(0) as usize,
            embedded_chunks: embedded.max(0) as usize,
            index_bytes: text_bytes.max(0) as u64,
            embedding_model_ready,
        })
    }

    fn list_kb_chunks_for_backup(&self) -> Result<Vec<KbChunk>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, source_type, source_id, source_title, chunk_index, chunk_text,
                        created_at, is_deleted, embedding_model, embedding_dim
                 FROM kb_chunks WHERE is_deleted = 0
                 ORDER BY source_type ASC, source_id ASC, chunk_index ASC",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(KbChunk {
                    id: row.get(0)?,
                    source_type: row.get(1)?,
                    source_id: row.get(2)?,
                    source_title: row.get(3)?,
                    chunk_index: row.get(4)?,
                    chunk_text: row.get(5)?,
                    created_at: row.get(6)?,
                    is_deleted: row.get::<_, i32>(7)? != 0,
                    embedding_model: row.get(8)?,
                    embedding_dim: row.get(9)?,
                })
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    // -------------------------------------------------------------------------
    // Notifications
    // -------------------------------------------------------------------------

    pub fn list_notifications(&self) -> Result<Vec<NotificationItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, title, body, is_read, created_at FROM remote_notifications ORDER BY created_at DESC LIMIT 50",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(NotificationItem {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    title: row.get(2)?,
                    body: row.get(3)?,
                    is_read: row.get::<_, i32>(4)? != 0,
                    created_at: parse_dt_or_now(row.get(5)?),
                })
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut items = Vec::new();
        for r in rows {
            items.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(items)
    }

    pub fn push_notification(&self, kind: &str, title: &str, body: &str) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO remote_notifications (id, kind, title, body, is_read, created_at)
             VALUES (?1, ?2, ?3, ?4, 0, ?5)",
            params![
                Uuid::new_v4().to_string(),
                kind,
                title,
                body,
                fmt_rfc3339(Utc::now()),
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn mark_all_notifications_read(&self) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute("UPDATE remote_notifications SET is_read = 1", [])
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Usage Insights & Heatmaps v2
    // -------------------------------------------------------------------------

    pub fn compute_usage_stats(&self, now: DateTime<Utc>) -> Result<UsageStats> {
        self.compute_usage_stats_with_range(now, InsightsRange::Days28, 45)
    }

    pub fn compute_usage_stats_with_range(
        &self,
        now: DateTime<Utc>,
        range: InsightsRange,
        typing_baseline_wpm: u32,
    ) -> Result<UsageStats> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT timestamp, num_words, duration, speech_duration, app,
                        num_words_corrected, num_dictionary_replacements,
                        detected_language, language
                 FROM history WHERE is_archived = 0",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let mut total_words = 0i64;
        let mut words_today = 0i64;
        let mut words_this_week = 0i64;
        let mut total_duration = 0.0f64;
        let mut total_speech = 0.0f64;
        let mut total_fixes = 0i64;
        let mut app_counts: HashMap<String, i64> = HashMap::new();
        let mut category_counts: HashMap<AppCategory, (i64, i64)> = HashMap::new();
        let mut lang_counts: HashMap<String, (i64, i64)> = HashMap::new();
        let mut daily_words: BTreeMap<NaiveDate, i64> = BTreeMap::new();
        let mut active_dates: HashSet<NaiveDate> = HashSet::new();

        let today = now.date_naive();
        let week_start = today - Duration::days(today.weekday().num_days_from_sunday() as i64);

        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, f64>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                ))
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        for row in rows {
            let (ts_str, words, dur, speech, app, corr, dict_rep, det_lang, lang) =
                row.map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            let dt = DateTime::parse_from_rfc3339(&ts_str)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or(now);
            let date = dt.date_naive();
            total_words += words;
            total_duration += dur;
            total_speech += if speech > 0.0 { speech } else { dur };
            total_fixes += corr + dict_rep;
            if date == today {
                words_today += words;
            }
            if date >= week_start {
                words_this_week += words;
            }
            let cat = if let Some(ref app_name) = app.as_deref().filter(|a| !a.is_empty()) {
                *app_counts.entry((*app_name).to_string()).or_insert(0) += words;
                classify_app_category(app_name)
            } else {
                AppCategory::Other
            };
            let cat_entry = category_counts.entry(cat).or_insert((0, 0));
            cat_entry.0 += words;
            cat_entry.1 += 1;

            let resolved_lang = det_lang
                .filter(|s| !s.trim().is_empty())
                .or_else(|| lang.filter(|s| !s.trim().is_empty()))
                .unwrap_or_else(|| "unknown".to_string())
                .to_lowercase();
            let lang_entry = lang_counts.entry(resolved_lang).or_insert((0, 0));
            lang_entry.0 += words;
            lang_entry.1 += 1;

            *daily_words.entry(date).or_insert(0) += words;
            if words > 0 {
                active_dates.insert(date);
            }
        }

        let average_wpm = if total_speech > 1.0 {
            ((total_words as f64) / (total_speech / 60.0)).round() as i32
        } else {
            0
        };

        // Day streak counting backward from today (or yesterday if today not yet dictated).
        let mut day_streak = 0i32;
        let mut cursor = if active_dates.contains(&today) {
            today
        } else {
            today - Duration::days(1)
        };
        while active_dates.contains(&cursor) {
            day_streak += 1;
            cursor -= Duration::days(1);
        }

        // Longest consecutive active day streak across all history.
        let mut sorted_dates: Vec<NaiveDate> = active_dates.iter().copied().collect();
        sorted_dates.sort();
        let mut longest_streak = 0u32;
        let mut current_run = 0u32;
        let mut prev_date: Option<NaiveDate> = None;
        for dt in sorted_dates {
            if prev_date.is_some_and(|p| p + Duration::days(1) == dt) {
                current_run += 1;
            } else {
                current_run = 1;
            }
            if current_run > longest_streak {
                longest_streak = current_run;
            }
            prev_date = Some(dt);
        }

        // Week streak counting active weeks (Sun..Sat).
        let active_weeks: HashSet<NaiveDate> = active_dates
            .iter()
            .map(|d| *d - Duration::days(d.weekday().num_days_from_sunday() as i64))
            .collect();
        let mut week_streak = 0i32;
        let mut w_cursor = if active_weeks.contains(&week_start) {
            week_start
        } else {
            week_start - Duration::days(7)
        };
        while active_weeks.contains(&w_cursor) {
            week_streak += 1;
            w_cursor -= Duration::days(7);
        }

        let mut top_apps: Vec<(String, i64)> = app_counts.into_iter().collect();
        top_apps.sort_by(|a, b| b.1.cmp(&a.1));
        top_apps.truncate(8);

        let mut apps_by_category: Vec<AppCategoryStat> = category_counts
            .into_iter()
            .map(|(category, (words, dictations))| AppCategoryStat {
                category,
                words,
                dictations,
            })
            .collect();
        apps_by_category.sort_by(|a, b| b.words.cmp(&a.words));

        let mut language_breakdown: Vec<LanguageStat> = lang_counts
            .into_iter()
            .map(|(language, (words, dictations))| LanguageStat {
                language,
                words,
                dictations,
            })
            .collect();
        language_breakdown.sort_by(|a, b| b.words.cmp(&a.words));

        // Meeting minutes & top topics from active meetings
        let meeting_ms: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(recorded_ms), 0) FROM meetings WHERE is_deleted = 0",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        let meeting_minutes_total = (meeting_ms.max(0) as f64) / 60_000.0;

        let mut topic_counts: HashMap<String, i64> = HashMap::new();
        let mut fallback_people: HashMap<String, i64> = HashMap::new();
        {
            let mut mstmt = conn
                .prepare("SELECT title, participant_names_json FROM meetings WHERE is_deleted = 0")
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            let mrows = mstmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for r in mrows.flatten() {
                for tok in r.0.split(|c: char| {
                    !c.is_alphanumeric() && !('\u{0980}'..='\u{09FF}').contains(&c)
                }) {
                    let lower = tok.to_lowercase();
                    if lower.chars().count() >= 4
                        && !matches!(
                            lower.as_str(),
                            "with"
                                | "from"
                                | "this"
                                | "that"
                                | "meeting"
                                | "note"
                                | "notes"
                                | "sync"
                                | "call"
                                | "review"
                                | "weekly"
                                | "daily"
                        )
                    {
                        *topic_counts.entry(lower).or_insert(0) += 1;
                    }
                }
                if let Ok(names) = serde_json::from_str::<Vec<String>>(&r.1) {
                    for n in names {
                        let trimmed = n.trim();
                        if !trimmed.is_empty() {
                            *fallback_people.entry(trimmed.to_string()).or_insert(0) += 1;
                        }
                    }
                }
            }
        }
        let mut top_topics: Vec<TopicStat> = topic_counts
            .into_iter()
            .map(|(topic, count)| TopicStat { topic, count })
            .collect();
        top_topics.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.topic.cmp(&b.topic)));
        top_topics.truncate(8);

        // Top people from meeting_mentions joined with contacts (falling back to participant names)
        let mut top_people = Vec::new();
        {
            let mut pstmt = conn
                .prepare(
                    "SELECT c.id, c.name, COUNT(mm.id) AS cnt
                     FROM meeting_mentions mm
                     JOIN contacts c ON c.id = mm.contact_id
                     JOIN meetings m ON m.id = mm.meeting_id AND m.is_deleted = 0
                     GROUP BY c.id, c.name
                     ORDER BY cnt DESC, lower(c.name) ASC
                     LIMIT 8",
                )
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            let prows = pstmt
                .query_map([], |row| {
                    Ok(PersonStat {
                        contact_id: Some(row.get(0)?),
                        name: row.get(1)?,
                        mentions: row.get(2)?,
                    })
                })
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for r in prows.flatten() {
                top_people.push(r);
            }
        }
        if top_people.is_empty() {
            let mut fb: Vec<PersonStat> = fallback_people
                .into_iter()
                .map(|(name, mentions)| PersonStat {
                    contact_id: None,
                    name,
                    mentions,
                })
                .collect();
            fb.sort_by(|a, b| {
                b.mentions
                    .cmp(&a.mentions)
                    .then_with(|| a.name.cmp(&b.name))
            });
            fb.truncate(8);
            top_people = fb;
        }

        let window_days: i64 = match range {
            InsightsRange::Days28 => 28,
            InsightsRange::Days90 => 90,
        };
        let end_sat = week_start + Duration::days(6);
        let start_day = end_sat - Duration::days(window_days - 1);
        let mut heatmap_days = Vec::with_capacity(window_days as usize);
        let mut d = start_day;
        while d <= end_sat {
            let w = *daily_words.get(&d).unwrap_or(&0);
            let level = match w {
                0 => 0,
                1..=249 => 1,
                250..=499 => 2,
                500..=749 => 3,
                _ => 4,
            };
            heatmap_days.push(HeatmapDay {
                date: d.format("%Y-%m-%d").to_string(),
                words: w,
                level,
            });
            d += Duration::days(1);
        }

        let (voice_profile_milestone, voice_profile_next_milestone) =
            voice_profile_milestones(total_words.max(0) as u64);

        Ok(UsageStats {
            total_words,
            words_today,
            words_this_week,
            average_wpm,
            total_duration_secs: total_duration,
            total_fixes_made: total_fixes,
            day_streak,
            week_streak,
            top_apps,
            heatmap_days,
            longest_streak,
            meeting_minutes_total,
            typing_baseline_wpm: if typing_baseline_wpm == 0 {
                45
            } else {
                typing_baseline_wpm
            },
            apps_by_category,
            language_breakdown,
            top_topics,
            top_people,
            voice_profile_milestone,
            voice_profile_next_milestone,
        })
    }

    // -------------------------------------------------------------------------
    // Full ZIP Export / Import Backup (`schema_version: 5`, v3/v4 compatible)
    // -------------------------------------------------------------------------

    pub fn export_backup_zip(&self, dest_zip: impl AsRef<Path>, prefs: &UserPrefs) -> Result<()> {
        let history = self.list_history(10_000, 0)?;
        let dictionary = self.list_dictionary(None)?;
        let dictionary_suggestions = self.list_dictionary_suggestions(None).unwrap_or_default();
        let notes = self.list_notes()?;
        let meetings = self.list_meetings()?;
        let folders = self.list_folders()?;
        let todos = self.list_todos(None)?;
        let contacts = self.list_contacts().unwrap_or_default();
        let mut meeting_mentions = Vec::new();
        for m in &meetings {
            if let Ok(mut list) = self.list_meeting_mentions(&m.id) {
                meeting_mentions.append(&mut list);
            }
        }
        let ask_skills = self.list_ask_skills().unwrap_or_default();
        let notetaker_chats = self.list_notetaker_chats(None).unwrap_or_default();
        let mut notetaker_chat_messages = Vec::new();
        for ch in &notetaker_chats {
            if let Ok(mut msgs) = self.list_notetaker_chat_messages(&ch.id) {
                notetaker_chat_messages.append(&mut msgs);
            }
        }
        let kb_chunks = self.list_kb_chunks_for_backup().unwrap_or_default();

        #[derive(serde::Serialize)]
        struct BackupManifest<'a> {
            schema_version: u32,
            exported_at: DateTime<Utc>,
            prefs: &'a UserPrefs,
            history: Vec<HistoryItem>,
            dictionary: Vec<DictionaryEntry>,
            dictionary_suggestions: Vec<DictionarySuggestion>,
            notes: Vec<NoteItem>,
            meetings: Vec<MeetingItem>,
            folders: Vec<FolderItem>,
            todos: Vec<TodoItem>,
            contacts: Vec<ContactItem>,
            meeting_mentions: Vec<MeetingMention>,
            ask_skills: Vec<AskSkill>,
            notetaker_chats: Vec<NotetakerChatThread>,
            notetaker_chat_messages: Vec<NotetakerChatMessage>,
            kb_chunks: Vec<KbChunk>,
        }

        let sanitized_prefs = prefs.redacted_for_backup();
        let manifest = BackupManifest {
            schema_version: 5,
            exported_at: Utc::now(),
            prefs: &sanitized_prefs,
            history,
            dictionary,
            dictionary_suggestions,
            notes,
            meetings,
            folders,
            todos,
            contacts,
            meeting_mentions,
            ask_skills,
            notetaker_chats,
            notetaker_chat_messages,
            kb_chunks,
        };
        let json = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let file =
            std::fs::File::create(dest_zip).map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut zip_writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip_writer
            .start_file("local_flow_backup.json", options)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        zip_writer
            .write_all(&json)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        zip_writer
            .finish()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn import_backup_zip(&self, src_zip: impl AsRef<Path>) -> Result<UserPrefs> {
        let file =
            std::fs::File::open(src_zip).map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        const MAX_BACKUP_JSON_BYTES: u64 = 32 * 1024 * 1024;
        let entry = archive
            .by_name("local_flow_backup.json")
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut buf = Vec::new();
        entry
            .take(MAX_BACKUP_JSON_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        if buf.len() as u64 > MAX_BACKUP_JSON_BYTES {
            return Err(LocalFlowError::Storage(
                "Backup archive exceeds maximum allowed 32 MB JSON payload.".into(),
            ));
        }

        #[derive(serde::Deserialize)]
        struct BackupManifest {
            prefs: UserPrefs,
            #[serde(default)]
            history: Vec<HistoryItem>,
            #[serde(default)]
            dictionary: Vec<DictionaryEntry>,
            #[serde(default)]
            dictionary_suggestions: Vec<DictionarySuggestion>,
            #[serde(default)]
            notes: Vec<NoteItem>,
            #[serde(default)]
            meetings: Vec<MeetingItem>,
            #[serde(default)]
            folders: Vec<FolderItem>,
            #[serde(default)]
            todos: Vec<TodoItem>,
            #[serde(default)]
            contacts: Vec<ContactItem>,
            #[serde(default)]
            meeting_mentions: Vec<MeetingMention>,
            #[serde(default)]
            ask_skills: Vec<AskSkill>,
            #[serde(default)]
            notetaker_chats: Vec<NotetakerChatThread>,
            #[serde(default)]
            notetaker_chat_messages: Vec<NotetakerChatMessage>,
            #[serde(default)]
            kb_chunks: Vec<KbChunk>,
        }

        let manifest: BackupManifest =
            serde_json::from_slice(&buf).map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        // Preserve original folder timestamps on restore.
        {
            let conn = self
                .conn
                .lock()
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for f in &manifest.folders {
                let _ = conn.execute(
                    "INSERT INTO folders (id, name, description, created_at, modified_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(id) DO UPDATE SET
                       name = excluded.name,
                       description = excluded.description,
                       modified_at = excluded.modified_at",
                    params![
                        f.id,
                        f.name,
                        f.description,
                        fmt_rfc3339(f.created_at),
                        fmt_rfc3339(f.modified_at),
                    ],
                );
            }
        }
        for c in &manifest.contacts {
            let _ = self.upsert_contact(c);
        }
        for d in &manifest.dictionary {
            let _ = self.upsert_dictionary_entry_full(d);
        }
        for s in &manifest.dictionary_suggestions {
            let conn = self
                .conn
                .lock()
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            let _ = conn.execute(
                "INSERT INTO dictionary_suggestions (
                    id, phrase, suggested_replacement, occurrences, status, source_history_id, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(lower(phrase), lower(suggested_replacement)) DO UPDATE SET
                   occurrences = MAX(dictionary_suggestions.occurrences, excluded.occurrences),
                   status = excluded.status,
                   updated_at = excluded.updated_at",
                params![
                    s.id,
                    s.phrase,
                    s.suggested_replacement,
                    s.occurrences,
                    s.status,
                    s.source_history_id,
                    fmt_rfc3339(s.created_at),
                    fmt_rfc3339(s.updated_at),
                ],
            );
        }
        for n in &manifest.notes {
            let _ = self.upsert_note(n, None);
        }
        for m in &manifest.meetings {
            let _ = self.upsert_meeting(m);
        }
        for mm in &manifest.meeting_mentions {
            let _ = self.add_meeting_mention(mm);
        }
        for t in &manifest.todos {
            let _ = self.upsert_todo(t);
        }
        for h in &manifest.history {
            let _ = self.insert_history(h, None);
        }
        for sk in &manifest.ask_skills {
            let _ = self.upsert_ask_skill(sk);
        }
        {
            let conn = self
                .conn
                .lock()
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for ch in &manifest.notetaker_chats {
                let _ = conn.execute(
                    "INSERT INTO notetaker_chats (id, meeting_id, title, created_at, modified_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(id) DO UPDATE SET
                       title = excluded.title,
                       modified_at = excluded.modified_at",
                    params![
                        ch.id,
                        ch.meeting_id,
                        ch.title,
                        fmt_rfc3339(ch.created_at),
                        fmt_rfc3339(ch.modified_at),
                    ],
                );
            }
            for msg in &manifest.notetaker_chat_messages {
                let c_json = serde_json::to_string(&msg.citations).unwrap_or_else(|_| "[]".into());
                let _ = conn.execute(
                    "INSERT OR IGNORE INTO notetaker_chat_messages (id, chat_id, role, content, created_at, scope, citations_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        msg.id,
                        msg.chat_id,
                        msg.role,
                        msg.content,
                        fmt_rfc3339(msg.created_at),
                        msg.scope,
                        c_json,
                    ],
                );
            }
        }

        // Fix multi-chunk KB import data loss: group chunks by (source_type, source_id) before replacing!
        if manifest.kb_chunks.is_empty() {
            let _ = self.rebuild_kb_text_from_sources();
        } else {
            let mut grouped: BTreeMap<(String, String), Vec<&KbChunk>> = BTreeMap::new();
            for kc in &manifest.kb_chunks {
                if !kc.is_deleted {
                    grouped
                        .entry((kc.source_type.clone(), kc.source_id.clone()))
                        .or_default()
                        .push(kc);
                }
            }
            for ((source_type, source_id), mut chunks) in grouped {
                chunks.sort_by_key(|c| c.chunk_index);
                let title = chunks
                    .iter()
                    .find(|c| !c.source_title.trim().is_empty())
                    .map(|c| c.source_title.as_str())
                    .unwrap_or("");
                let created_at = chunks[0].created_at.as_str();
                let payload: Vec<(i32, String, Option<Vec<f32>>, Option<String>, Option<i32>)> =
                    chunks
                        .into_iter()
                        .map(|c| {
                            (
                                c.chunk_index,
                                c.chunk_text.clone(),
                                None,
                                c.embedding_model.clone(),
                                c.embedding_dim,
                            )
                        })
                        .collect();
                let _ = self.replace_kb_chunks_for_source_with_meta(
                    &source_type,
                    &source_id,
                    title,
                    &payload,
                    created_at,
                );
            }
        }

        Ok(manifest.prefs)
    }
}

/// Sanitize snippet HTML by removing active/dangerous tags, inline `on*` handlers, and unsafe URL schemes.
pub fn sanitize_snippet_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let chars: Vec<char> = html.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        if chars[i] != '<' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        // HTML comments
        if i + 3 < len && chars[i + 1] == '!' && chars[i + 2] == '-' && chars[i + 3] == '-' {
            if let Some(end_pos) = find_subseq(&chars, i + 4, &['-', '-', '>']) {
                i = end_pos + 3;
                continue;
            }
            break;
        }

        let Some(gt_rel) = chars[i + 1..].iter().position(|&c| c == '>') else {
            break;
        };
        let gt = i + 1 + gt_rel;
        let inner: String = chars[i + 1..gt].iter().collect();
        let trimmed = inner.trim();

        if let Some(rest) = trimmed.strip_prefix('/') {
            let tag = rest
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if !is_dangerous_tag(&tag) && !tag.is_empty() {
                out.push_str(&format!("</{tag}>"));
            }
            i = gt + 1;
            continue;
        }

        let self_closing = trimmed.ends_with('/');
        let body = if self_closing {
            trimmed[..trimmed.len() - 1].trim()
        } else {
            trimmed
        };
        let name_end = body.find(|c: char| c.is_whitespace()).unwrap_or(body.len());
        let tag = body[..name_end].to_ascii_lowercase();

        if tag.is_empty() || tag.starts_with('!') || tag.starts_with('?') {
            i = gt + 1;
            continue;
        }

        if is_block_drop_tag(&tag) {
            i = gt + 1;
            if !self_closing {
                let close_pat = format!("</{tag}");
                let mut scan = i;
                while scan < len {
                    if chars[scan] == '<' {
                        let rem: String = chars[scan..].iter().take(close_pat.len() + 1).collect();
                        if rem.to_ascii_lowercase().starts_with(&close_pat) {
                            if let Some(c_gt) = chars[scan..].iter().position(|&c| c == '>') {
                                i = scan + c_gt + 1;
                                break;
                            }
                        }
                    }
                    scan += 1;
                }
                if scan >= len {
                    i = len;
                }
            }
            continue;
        }
        if is_void_drop_tag(&tag) {
            i = gt + 1;
            continue;
        }

        let attr_str = body[name_end..].trim();
        let clean_attrs = sanitize_html_attrs(attr_str);
        out.push('<');
        out.push_str(&tag);
        if !clean_attrs.is_empty() {
            out.push(' ');
            out.push_str(&clean_attrs);
        }
        if self_closing {
            out.push_str(" /");
        }
        out.push('>');
        i = gt + 1;
    }

    out
}

fn find_subseq(haystack: &[char], start: usize, needle: &[char]) -> Option<usize> {
    if needle.is_empty() || start + needle.len() > haystack.len() {
        return None;
    }
    for idx in start..=haystack.len() - needle.len() {
        if &haystack[idx..idx + needle.len()] == needle {
            return Some(idx);
        }
    }
    None
}

fn is_block_drop_tag(tag: &str) -> bool {
    matches!(tag, "script" | "style" | "iframe" | "object" | "noscript")
}

fn is_void_drop_tag(tag: &str) -> bool {
    matches!(tag, "embed" | "link" | "meta" | "base")
}

fn is_dangerous_tag(tag: &str) -> bool {
    is_block_drop_tag(tag) || is_void_drop_tag(tag)
}

fn sanitize_html_attrs(attr_str: &str) -> String {
    let bytes: Vec<char> = attr_str.chars().collect();
    let len = bytes.len();
    let mut i = 0;
    let mut kept = Vec::new();

    while i < len {
        while i < len && bytes[i].is_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        let name_start = i;
        while i < len && !bytes[i].is_whitespace() && bytes[i] != '=' {
            i += 1;
        }
        let name: String = bytes[name_start..i].iter().collect();
        let name_lower = name.to_ascii_lowercase();
        while i < len && bytes[i].is_whitespace() {
            i += 1;
        }
        let val = if i < len && bytes[i] == '=' {
            i += 1;
            while i < len && bytes[i].is_whitespace() {
                i += 1;
            }
            if i < len && (bytes[i] == '"' || bytes[i] == '\'') {
                let q = bytes[i];
                i += 1;
                let vs = i;
                while i < len && bytes[i] != q {
                    i += 1;
                }
                let v: String = bytes[vs..i].iter().collect();
                if i < len {
                    i += 1;
                }
                Some((Some(q), v))
            } else {
                let vs = i;
                while i < len && !bytes[i].is_whitespace() {
                    i += 1;
                }
                let v: String = bytes[vs..i].iter().collect();
                Some((None, v))
            }
        } else {
            None
        };

        if name_lower.is_empty() || name_lower.starts_with("on") || name_lower == "srcdoc" {
            continue;
        }

        if let Some((q, ref v)) = val {
            if matches!(
                name_lower.as_str(),
                "href" | "src" | "action" | "formaction" | "xlink:href"
            ) {
                let compact: String = v
                    .chars()
                    .filter(|c| !c.is_whitespace() && !c.is_control())
                    .collect::<String>()
                    .to_ascii_lowercase();
                if compact.starts_with("javascript:")
                    || compact.starts_with("vbscript:")
                    || compact.starts_with("data:text/html")
                {
                    continue;
                }
            }
            match q {
                Some(quote) => kept.push(format!("{name_lower}={quote}{v}{quote}")),
                None => kept.push(format!("{name_lower}=\"{v}\"")),
            }
        } else {
            kept.push(name_lower);
        }
    }

    kept.join(" ")
}

fn parse_rfc4180_csv(input: &str) -> Vec<Vec<String>> {
    let text = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
        } else {
            match ch {
                '"' if field.is_empty() => in_quotes = true,
                ',' => {
                    row.push(std::mem::take(&mut field));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                '\n' => {
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                _ => field.push(ch),
            }
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

fn escape_csv_field(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

fn escape_like_pattern(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn build_centered_snippet(text: &str, query: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        return text.to_string();
    }
    let text_lower: String = text.to_lowercase();
    let q_trimmed = query.trim().to_lowercase();
    let match_byte = if !q_trimmed.is_empty() {
        text_lower.find(&q_trimmed).or_else(|| {
            q_trimmed
                .split_whitespace()
                .filter(|t| t.chars().count() >= 2)
                .find_map(|tok| text_lower.find(tok))
        })
    } else {
        None
    };

    let Some(byte_idx) = match_byte else {
        let mut s: String = chars.iter().take(max_chars).collect();
        s.push('…');
        return s;
    };
    let char_idx = text_lower[..byte_idx].chars().count();
    let half = max_chars / 2;
    let mut start = char_idx.saturating_sub(half);
    let mut end = (start + max_chars).min(chars.len());
    if end == chars.len() {
        start = chars.len().saturating_sub(max_chars);
    }
    if end < start {
        end = start;
    }

    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.extend(chars[start..end].iter());
    if end < chars.len() {
        out.push('…');
    }
    out
}

fn classify_app_category(app: &str) -> AppCategory {
    let lower = app.to_ascii_lowercase();
    if lower.contains("chatgpt")
        || lower.contains("claude")
        || lower.contains("gemini")
        || lower.contains("perplexity")
        || lower.contains("cursor")
        || lower.contains("copilot")
    {
        AppCategory::Ai
    } else if lower.contains("mail")
        || lower.contains("outlook")
        || lower.contains("thunderbird")
        || lower.contains("gmail")
    {
        AppCategory::Email
    } else if lower.contains("slack")
        || lower.contains("teams")
        || lower.contains("zoom")
        || lower.contains("meet")
        || lower.contains("linear")
        || lower.contains("jira")
    {
        AppCategory::WorkMessaging
    } else if lower.contains("whatsapp")
        || lower.contains("telegram")
        || lower.contains("messenger")
        || lower.contains("signal")
        || lower.contains("discord")
        || lower.contains("imessage")
    {
        AppCategory::PersonalMessaging
    } else if lower.contains("notion")
        || lower.contains("obsidian")
        || lower.contains("docs")
        || lower.contains("word")
        || lower.contains("code")
        || lower.contains("notes")
    {
        AppCategory::Document
    } else {
        AppCategory::Other
    }
}

fn voice_profile_milestones(total_words: u64) -> (u64, u64) {
    let mut current = 0u64;
    for &m in &VOICE_MILESTONES {
        if total_words >= m {
            current = m;
        } else {
            return (current, m);
        }
    }
    (
        *VOICE_MILESTONES.last().unwrap(),
        *VOICE_MILESTONES.last().unwrap(),
    )
}

/// Pure-Rust UTF-8 character-safe text chunker for Personal Knowledge Base indexing.
pub fn chunk_text_for_kb(text: &str, max_chars: usize, overlap: usize) -> Vec<String> {
    let chars: Vec<char> = text.trim().chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let step = max_chars.saturating_sub(overlap).max(1);
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        let end = (start + max_chars).min(chars.len());
        let piece: String = chars[start..end].iter().collect();
        if !piece.trim().is_empty() {
            out.push(piece.trim().to_string());
        }
        if end >= chars.len() {
            break;
        }
        start += step;
    }
    out
}

fn sanitize_fts5_query(query: &str) -> String {
    let tokens: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric() && !('\u{0980}'..='\u{09FF}').contains(&c))
        .map(str::trim)
        .filter(|s| s.chars().count() >= 2)
        .take(12)
        .map(|tok| format!("\"{}\"", tok.replace('"', "")))
        .collect();
    tokens.join(" OR ")
}

fn encode_embedding_blob(vec: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vec.len() * 4);
    for v in vec {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes
}

fn decode_embedding_blob(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom > 1e-8 {
        dot / denom
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_history(id: &str, text: &str, ts: DateTime<Utc>, words: i32) -> HistoryItem {
        HistoryItem {
            transcript_entity_id: id.into(),
            asr_text: text.into(),
            formatted_text: text.into(),
            edited_text: None,
            tone_matched_text: None,
            timestamp: ts,
            duration_secs: 3.0,
            speech_duration_secs: 3.0,
            num_words: words,
            app: Some("Code".into()),
            url: None,
            platform: "linux".into(),
            e2e_latency_ms: 100.0,
            language: Some("en".into()),
            detected_language: Some("en".into()),
            transcript_command: None,
            has_reverted_ai: false,
            num_words_corrected: 0,
            num_dictionary_replacements: 0,
            is_archived: false,
            has_audio_blob: false,
            feedback: None,
            translated_text: None,
            is_flagged: false,
            audio_mime: None,
            audio_expires_at: None,
        }
    }

    fn mk_meeting(id: &str, title: &str, now: DateTime<Utc>) -> MeetingItem {
        MeetingItem {
            id: id.into(),
            title: title.into(),
            created_at: now,
            modified_at: now,
            ended_at: Some(now),
            recorded_ms: 120_000,
            notes: "".into(),
            summary: "## Overview\nDone".into(),
            transcript: Vec::new(),
            participant_names: Vec::new(),
            calendar_event_id: None,
            folder_id: None,
            is_deleted: false,
            decisions_md: None,
            discussed_md: None,
            summary_language: None,
            import_source: None,
            has_audio_blob: false,
        }
    }

    #[test]
    fn export_backup_zip_strips_byok_api_keys() {
        let db = Database::open_in_memory().unwrap();
        let mut prefs = UserPrefs::default();
        prefs.asr_provider = local_flow_core::AsrProviderConfig::ByokOpenAiCompatible {
            provider_name: "OpenAI".into(),
            endpoint: "https://api.openai.com/v1".into(),
            model: "whisper-1".into(),
            api_key: "sk-live-secret-12345".into(),
        };
        prefs.llm_provider = local_flow_core::LlmProviderConfig::ByokGemini {
            model: "gemini-2.5-flash".into(),
            api_key: "AIza-secret-gemini-67890".into(),
        };

        let tmp_dir = std::env::temp_dir();
        let zip_path = tmp_dir.join(format!("lf_sec_test_{}.zip", Uuid::new_v4()));
        db.export_backup_zip(&zip_path, &prefs).unwrap();

        let file = std::fs::File::open(&zip_path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut entry = archive.by_name("local_flow_backup.json").unwrap();
        let mut content = String::new();
        entry.read_to_string(&mut content).unwrap();
        let _ = std::fs::remove_file(&zip_path);

        assert!(!content.contains("sk-live-secret-12345"));
        assert!(!content.contains("AIza-secret-gemini-67890"));
        assert!(content.contains("\"schema_version\": 5"));
    }

    #[test]
    fn dictionary_csv_and_stats_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        let imported = db
            .import_dictionary_csv(
                "\u{FEFF}phrase,replacement\n\nwispr,Wispr\n\"local, flow\",\"Local \"\"Flow\"\"\"\nPostgreSQL",
            )
            .unwrap();
        assert_eq!(imported, 3);

        let entries = db.list_dictionary(Some(false)).unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries.iter().any(
            |e| e.phrase == "local, flow" && e.replacement.as_deref() == Some("Local \"Flow\"")
        ));

        let exported = db.export_dictionary_csv(Some(false)).unwrap();
        let db_csv = Database::open_in_memory().unwrap();
        assert_eq!(db_csv.import_dictionary_csv(&exported).unwrap(), 3);

        let now = Utc::now();
        let mut item = mk_history(&Uuid::new_v4().to_string(), "hello world test", now, 3);
        item.num_words_corrected = 1;
        item.num_dictionary_replacements = 1;
        db.insert_history(&item, None).unwrap();

        let stats = db.compute_usage_stats(now).unwrap();
        assert_eq!(stats.total_words, 3);
        assert_eq!(stats.words_today, 3);
        assert_eq!(stats.total_fixes_made, 2);
        assert_eq!(stats.day_streak, 1);
        assert_eq!(stats.longest_streak, 1);
        assert_eq!(stats.heatmap_days.len(), 28);
        assert_eq!(stats.voice_profile_milestone, 0);
        assert_eq!(stats.voice_profile_next_milestone, 2_000);
    }

    #[test]
    fn meeting_folder_delete_and_todo_toggle_work() {
        let db = Database::open_in_memory().unwrap();
        let now = Utc::now();
        let folder = db.upsert_folder("f1", "Product", "").unwrap();
        let mut m = mk_meeting("m1", "Architecture Review", now);
        m.calendar_event_id = Some("cal-event-42".into());
        m.decisions_md = Some("- Ship v0.4".into());
        m.discussed_md = Some("- Bangla normalization".into());
        m.summary_language = Some("en".into());
        db.upsert_meeting(&m).unwrap();
        db.assign_meeting_folder("m1", Some(&folder.id)).unwrap();

        // Updating meeting with calendar_event_id = None must preserve existing calendar_event_id
        let mut m_update = mk_meeting("m1", "Architecture Review v2", now);
        m_update.folder_id = Some("f1".into());
        db.upsert_meeting(&m_update).unwrap();
        let listed = db.list_meetings().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].calendar_event_id.as_deref(), Some("cal-event-42"));
        assert_eq!(listed[0].decisions_md.as_deref(), Some("- Ship v0.4"));

        let renamed = db
            .rename_folder("f1", "Engineering", Some("Core team"))
            .unwrap()
            .unwrap();
        assert_eq!(renamed.name, "Engineering");
        assert_eq!(renamed.meeting_count, 1);
        assert!(db.delete_folder("f1").unwrap());
        assert!(db.list_meetings().unwrap()[0].folder_id.is_none());

        let t = TodoItem {
            id: "t1".into(),
            meeting_id: Some("m1".into()),
            title: "Ship v0.4.0".into(),
            status: "open".into(),
            sort_order: 0,
            created_at: now,
            modified_at: now,
            due_at: Some(now + Duration::hours(2)),
            remind_at: Some(now + Duration::hours(1)),
            fired_at: None,
            assignee_contact_id: None,
            priority: Some("high".into()),
        };
        db.upsert_todo(&t).unwrap();
        db.clear_todo_schedule("t1").unwrap();
        let cleared = &db.list_todos(Some("m1")).unwrap()[0];
        assert!(cleared.due_at.is_none() && cleared.remind_at.is_none());

        db.toggle_todo_status("t1", true).unwrap();
        assert_eq!(db.list_todos(Some("m1")).unwrap()[0].status, "done");
        db.delete_todo("t1").unwrap();
        assert!(db.list_todos(Some("m1")).unwrap().is_empty());

        db.replace_kb_chunks_for_source(
            "meeting",
            "m1",
            "Arch",
            &[(0, "WAL backup".into(), None)],
            &fmt_rfc3339(now),
        )
        .unwrap();
        db.delete_meeting("m1").unwrap();
        assert!(db.list_meetings().unwrap().is_empty());
        assert!(db.search_kb_hybrid("WAL", None, 5).unwrap().is_empty());
    }

    #[test]
    fn migration_0002_and_history_translation_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        db.migrate().unwrap();

        let id = Uuid::new_v4().to_string();
        let mut item = mk_history(&id, "আজকে মিটিং হবে।", Utc::now(), 3);
        item.language = Some("bn".into());
        item.detected_language = Some("bn".into());
        item.app = Some("Slack".into());
        db.insert_history(&item, None).unwrap();

        db.update_history_translation(&id, "There will be a meeting today.")
            .unwrap();

        let list = db.list_history(10, 0).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(
            list[0].translated_text.as_deref(),
            Some("There will be a meeting today.")
        );

        let zip_path = std::env::temp_dir().join(format!("lf_tr_bak_{}.zip", Uuid::new_v4()));
        db.export_backup_zip(&zip_path, &UserPrefs::default())
            .unwrap();
        let db2 = Database::open_in_memory().unwrap();
        db2.import_backup_zip(&zip_path).unwrap();
        let _ = std::fs::remove_file(&zip_path);
        let restored = db2.list_history(10, 0).unwrap();
        assert_eq!(
            restored[0].translated_text.as_deref(),
            Some("There will be a meeting today.")
        );
    }

    #[test]
    fn history_flag_edit_audio_purge_pk_lookup_and_retention_clean_kb() {
        let db = Database::open_in_memory().unwrap();
        let now = Utc::now();

        // Insert 210 rows so row #0 (oldest) falls outside old 200-row cap!
        let mut oldest_id = String::new();
        for i in 0..210 {
            let id = format!("h-{i:03}");
            if i == 0 {
                oldest_id = id.clone();
            }
            let ts = now - Duration::minutes((210 - i) as i64);
            let mut h = mk_history(&id, &format!("Row {i}"), ts, 2);
            if i == 0 {
                h.audio_mime = Some("audio/ogg".into());
            }
            db.insert_history(&h, if i == 0 { Some(b"opus") } else { None })
                .unwrap();
        }

        let reverted = db.toggle_revert_ai(&oldest_id, true).unwrap().unwrap();
        assert!(reverted.has_reverted_ai);
        let flagged = db.toggle_flag_history(&oldest_id, true).unwrap().unwrap();
        assert!(flagged.is_flagged);
        let edited = db
            .update_history_text(&oldest_id, "UniqueDeletedTargetAlpha")
            .unwrap()
            .unwrap();
        assert_eq!(
            edited.edited_text.as_deref(),
            Some("UniqueDeletedTargetAlpha")
        );

        // Old audio row (> 200 minutes old vs explicit expiry) gets purged cleanly
        let expired_id = "h-expired";
        let mut exp_h = mk_history(
            expired_id,
            "UniqueExpiredAudioBeta",
            now - Duration::days(20),
            2,
        );
        exp_h.audio_mime = Some("audio/ogg".into());
        exp_h.audio_expires_at = Some(fmt_rfc3339(now - Duration::days(1)));
        db.insert_history(&exp_h, Some(b"old-opus")).unwrap();
        assert_eq!(db.purge_expired_audio(14).unwrap(), 1);
        assert!(db.get_history_audio(expired_id).unwrap().is_none());
        assert!(db.get_history_audio(&oldest_id).unwrap().is_some());

        // delete_history_item & enforce_retention_policy clean kb_chunks
        db.rebuild_kb_text_from_sources().unwrap();
        assert!(!db
            .search_kb_hybrid("UniqueDeletedTargetAlpha", None, 5)
            .unwrap()
            .is_empty());
        db.delete_history_item(&oldest_id).unwrap();
        assert!(db
            .search_kb_hybrid("UniqueDeletedTargetAlpha", None, 5)
            .unwrap()
            .is_empty());

        let old_deleted = db
            .enforce_retention_policy(LocalDataPolicy::Keep24Hours)
            .unwrap();
        assert_eq!(old_deleted, 1); // expired_id (20 days old)
        assert!(db
            .search_kb_hybrid("UniqueExpiredAudioBeta", None, 5)
            .unwrap()
            .is_empty());
        let all_deleted = db
            .enforce_retention_policy(LocalDataPolicy::NeverStore)
            .unwrap();
        assert_eq!(all_deleted, 209);
        assert_eq!(db.kb_stats(false).unwrap().total_chunks, 0);
    }

    #[test]
    fn dictionary_metadata_sanitize_suggestions_and_bulk_delete() {
        let db = Database::open_in_memory().unwrap();
        let entry = db
            .upsert_dictionary_entry("sig", Some("Best"), Some("<p onclick=\"evil()\">Best <script>alert(1)</script><a href=\"javascript:x()\">link</a><a href=\"https://ok.com\">ok</a></p>"), true, "manual")
            .unwrap();
        let html = entry.replacement_html.unwrap();
        assert!(!html.to_lowercase().contains("script"));
        assert!(!html.to_lowercase().contains("onclick"));
        assert!(!html.to_lowercase().contains("javascript:"));
        assert!(html.contains("https://ok.com"));

        db.toggle_star_dictionary(&entry.id, true).unwrap();
        db.record_dictionary_usage(&[entry.id.clone()]).unwrap();
        // Upserting again must preserve is_starred, frequency_used, and return real row!
        let reup = db
            .upsert_dictionary_entry("sig", Some("Regards"), None, true, "updated")
            .unwrap();
        assert!(reup.is_starred);
        assert_eq!(reup.frequency_used, 1);
        assert_eq!(reup.source, "updated");

        let upd = db
            .update_dictionary_entry(
                &entry.id,
                "sig",
                Some("Regards"),
                None,
                true,
                false,
                Some("email"),
            )
            .unwrap()
            .unwrap();
        assert!(upd.case_sensitive);
        assert!(!upd.whole_word);
        assert_eq!(upd.category.as_deref(), Some("email"));

        let s1 = db
            .upsert_dictionary_suggestion("kubernetis", "Kubernetes", None)
            .unwrap();
        let s2 = db
            .upsert_dictionary_suggestion("kubernetis", "Kubernetes", None)
            .unwrap();
        assert_eq!(s1.id, s2.id);
        assert_eq!(s2.occurrences, 2);
        let accepted = db.accept_dictionary_suggestion(&s1.id).unwrap().unwrap();
        assert_eq!(accepted.replacement.as_deref(), Some("Kubernetes"));
        assert_eq!(
            db.list_dictionary_suggestions(Some("pending"))
                .unwrap()
                .len(),
            0
        );

        let s_dis = db
            .upsert_dictionary_suggestion("tpy", "type", None)
            .unwrap();
        assert!(db.dismiss_dictionary_suggestion(&s_dis.id).unwrap());
        assert_eq!(
            db.list_dictionary_suggestions(Some("dismissed"))
                .unwrap()
                .len(),
            1
        );

        assert_eq!(
            db.bulk_delete_dictionary(&[entry.id, accepted.id]).unwrap(),
            2
        );
        assert!(db.list_dictionary(None).unwrap().is_empty());
    }

    #[test]
    fn contacts_mentions_skills_chats_and_upcoming_filters_deleted_meetings() {
        let db = Database::open_in_memory().unwrap();
        let now = Utc::now();
        // 5 built-in skills seeded by migration 0005
        let skills = db.list_ask_skills().unwrap();
        assert_eq!(skills.len(), 5);
        assert!(skills.iter().any(|s| s.name == "বাংলা মিটিং সামারি"));
        assert!(!db.delete_ask_skill("executive_brief").unwrap()); // built-in protected

        let custom = db
            .upsert_ask_skill(&AskSkill {
                id: "my_skill".into(),
                name: "QA Checklist".into(),
                description: "Testing".into(),
                prompt_template: "List QA items".into(),
                output_language: None,
                is_builtin: false,
                sort_order: 10,
                created_at: now,
                modified_at: now,
            })
            .unwrap();
        assert!(db.delete_ask_skill(&custom.id).unwrap());

        let c = db
            .upsert_contact(&ContactItem {
                id: "c1".into(),
                name: "Rafi".into(),
                email: Some("rafi@example.com".into()),
                role: Some("Engineer".into()),
                company: Some("Acme".into()),
                notes: "".into(),
                created_at: now,
                modified_at: now,
            })
            .unwrap();
        let m = mk_meeting("m-live", "Sprint Launch Planning", now);
        let m_del = mk_meeting("m-del", "Deleted Meeting", now);
        db.upsert_meeting(&m).unwrap();
        db.upsert_meeting(&m_del).unwrap();
        db.add_meeting_mention(&MeetingMention {
            id: "mm1".into(),
            meeting_id: "m-live".into(),
            contact_id: c.id.clone(),
            context_snippet: Some("Rafi owns launch".into()),
            created_at: now,
        })
        .unwrap();
        assert_eq!(db.list_meeting_mentions("m-live").unwrap().len(), 1);
        assert_eq!(db.list_contact_mentions("c1").unwrap().len(), 1);

        // Todos on deleted meeting must NOT appear in upcoming or claim_due_reminders
        db.upsert_todo(&TodoItem {
            id: "t-del".into(),
            meeting_id: Some("m-del".into()),
            title: "Ghost reminder".into(),
            status: "open".into(),
            sort_order: 0,
            created_at: now,
            modified_at: now,
            due_at: Some(now + Duration::hours(1)),
            remind_at: Some(now - Duration::minutes(1)),
            fired_at: None,
            assignee_contact_id: Some("c1".into()),
            priority: Some("high".into()),
        })
        .unwrap();
        db.soft_delete_meeting("m-del").unwrap();
        assert!(db.list_upcoming_todos(now, 7).unwrap().is_empty());
        assert!(db.claim_due_reminders(now).unwrap().is_empty());

        let cit = KbSearchResult {
            chunk_id: "chk-1".into(),
            source_type: "meeting".into(),
            source_id: "m-live".into(),
            source_title: "Sprint Launch".into(),
            snippet: "launch checklist".into(),
            created_at: fmt_rfc3339(now),
            score: 0.9,
        };
        db.append_notetaker_chat_with_citations(
            "chat-1",
            Some("m-live"),
            "Launch Q&A",
            "assistant",
            "Rafi owns launch.",
            Some("meeting"),
            &[cit],
        )
        .unwrap();
        assert_eq!(db.list_notetaker_chats(Some("m-live")).unwrap().len(), 1);
        let msgs = db.list_notetaker_chat_messages("chat-1").unwrap();
        assert_eq!(msgs[0].scope.as_deref(), Some("meeting"));
        assert_eq!(msgs[0].citations.len(), 1);
        assert_eq!(db.clear_notetaker_chat("chat-1").unwrap(), 1);
        assert!(db
            .list_notetaker_chat_messages("chat-1")
            .unwrap()
            .is_empty());
    }

    #[test]
    fn kb_fts5_title_boost_like_escape_centered_snippet_and_multichunk_backup_preserve() {
        let db = Database::open_in_memory().unwrap();
        let now = Utc::now();
        let now_str = fmt_rfc3339(now);

        // Multi-chunk note where keyword appears deep inside chunk 1
        let pad = "filler text ".repeat(50);
        let chunk0 = format!("{pad} introduction section");
        let chunk1 = format!("{pad} critical TARGET_TOKEN found here {pad}");
        db.replace_kb_chunks_for_source(
            "note",
            "multi-1",
            "Quarterly Architecture",
            &[(0, chunk0, None), (1, chunk1, None)],
            &now_str,
        )
        .unwrap();

        // Title-only match via upgraded FTS5 (source_title + chunk_text)
        let title_hits = db.search_kb_hybrid("Quarterly", None, 5).unwrap();
        assert_eq!(title_hits.len(), 2);

        // Centered snippet around deep match
        let deep_hits = db.search_kb_hybrid("TARGET_TOKEN", None, 5).unwrap();
        assert_eq!(deep_hits.len(), 1);
        assert!(deep_hits[0].snippet.contains("TARGET_TOKEN"));
        assert!(deep_hits[0].snippet.starts_with('…'));

        // LIKE wildcard escape check
        db.replace_kb_chunks_for_source(
            "history",
            "wc-1",
            "Test",
            &[(0, "100abcXdone".into(), None)],
            &now_str,
        )
        .unwrap();
        assert!(db
            .search_kb_hybrid("100%_done", None, 5)
            .unwrap()
            .is_empty());

        // Backup round-trip must preserve ALL chunks of multi-1 (fixes old data loss bug!)
        let zip_path = std::env::temp_dir().join(format!("lf_multi_kb_{}.zip", Uuid::new_v4()));
        db.export_backup_zip(&zip_path, &UserPrefs::default())
            .unwrap();
        let db2 = Database::open_in_memory().unwrap();
        db2.import_backup_zip(&zip_path).unwrap();
        let _ = std::fs::remove_file(&zip_path);
        assert_eq!(db2.kb_stats(false).unwrap().total_chunks, 3);
        assert!(!db2
            .search_kb_hybrid("introduction", None, 5)
            .unwrap()
            .is_empty());
        assert!(!db2
            .search_kb_hybrid("TARGET_TOKEN", None, 5)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn insights_v2_90d_streaks_categories_languages_and_milestones() {
        let db = Database::open_in_memory().unwrap();
        let now = Utc::now();
        // 3-day older streak (days 10, 9, 8 ago) + 1-day current streak (today)
        for (idx, days_ago, app, lang, words) in [
            (0, 10, "Slack", "bn", 1200),
            (1, 9, "Gmail", "en", 900),
            (2, 8, "Cursor", "en", 500),
            (3, 0, "Notion", "bn", 400),
        ] {
            let mut h = mk_history(
                &format!("in-{idx}"),
                "words",
                now - Duration::days(days_ago),
                words,
            );
            h.app = Some(app.into());
            h.detected_language = Some(lang.into());
            db.insert_history(&h, None).unwrap();
        }
        let mut m = mk_meeting("in-m1", "Roadmap Planning", now);
        m.recorded_ms = 300_000; // 5 minutes
        m.participant_names = vec!["Nadia".into()];
        db.upsert_meeting(&m).unwrap();

        let stats = db
            .compute_usage_stats_with_range(now, InsightsRange::Days90, 50)
            .unwrap();
        assert_eq!(stats.heatmap_days.len(), 90);
        assert_eq!(stats.day_streak, 1);
        assert_eq!(stats.longest_streak, 3);
        assert_eq!(stats.typing_baseline_wpm, 50);
        assert!((stats.meeting_minutes_total - 5.0).abs() < 1e-6);
        assert_eq!(stats.voice_profile_milestone, 2_000);
        assert_eq!(stats.voice_profile_next_milestone, 12_000);
        assert_eq!(stats.language_breakdown[0].language, "bn");
        assert!(stats
            .apps_by_category
            .iter()
            .any(|c| c.category == AppCategory::WorkMessaging));
        assert!(stats.top_people.iter().any(|p| p.name == "Nadia"));
        assert!(stats.top_topics.iter().any(|t| t.topic == "roadmap"));
    }

    #[test]
    fn kb_fts5_hybrid_search_and_synthetic_1000_rebuild_work_offline() {
        let db = Database::open_in_memory().unwrap();
        let now = Utc::now();

        for idx in 0..3 {
            let txt = match idx {
                0 => "Rust async server latency optimization with Tokioscheduler.",
                1 => "আজকে বিকেলে ক্লায়েন্টের সাথে ডিজাইন রিভিউ মিটিং আছে।",
                _ => "Ordered coffee beans and almond milk for the studio.",
            };
            let mut h = mk_history(&format!("h-{idx}"), txt, now, 6);
            h.duration_secs = 2.0;
            h.speech_duration_secs = 2.0;
            h.language = None;
            h.detected_language = None;
            db.insert_history(&h, None).unwrap();
        }
        db.upsert_note(
            &NoteItem {
                id: "n-1".into(),
                title: "Deployment Checklist".into(),
                content_preview: "Verify SQLite WAL backup before shipping.".into(),
                content: "Verify SQLite WAL backup before shipping Tauri build.".into(),
                pinned: false,
                finalized: false,
                created_at: now,
                modified_at: now,
                is_deleted: false,
            },
            None,
        )
        .unwrap();

        let total = db.rebuild_kb_text_from_sources().unwrap();
        assert_eq!(total, 4);

        let hits_en = db.search_kb_hybrid("SQLite backup", None, 10).unwrap();
        assert!(!hits_en.is_empty());
        assert_eq!(hits_en[0].source_type, "note");

        let hits_bn = db.search_kb_hybrid("মিটিং", None, 10).unwrap();
        assert!(!hits_bn.is_empty());
        assert_eq!(hits_bn[0].source_id, "h-1");

        let coffee_id = db
            .search_kb_hybrid("almond", None, 5)
            .unwrap()
            .into_iter()
            .next()
            .unwrap()
            .chunk_id;
        db.set_kb_chunk_embedding_with_meta(&coffee_id, &[1.0, 0.0, 0.0, 0.0], "test-embed")
            .unwrap();
        let sem_hits = db
            .search_kb_hybrid("espresso beverage", Some(&[0.98, 0.05, 0.0, 0.0]), 5)
            .unwrap();
        assert!(!sem_hits.is_empty());
        assert_eq!(sem_hits[0].chunk_id, coffee_id);

        for i in 0..1000 {
            let mut h = mk_history(
                &format!("bulk-{i}"),
                &format!("Synthetic dictation item {i} for knowledge base"),
                now,
                6,
            );
            h.app = None;
            h.language = None;
            h.detected_language = None;
            db.insert_history(&h, None).unwrap();
        }
        let bulk_count = db.rebuild_kb_text_from_sources().unwrap();
        assert!(bulk_count >= 1004);
    }

    #[test]
    fn todo_reminders_claim_once_and_never_duplicate_fire() {
        let db = Database::open_in_memory().unwrap();
        let now = Utc::now();
        let past = now - Duration::minutes(5);
        db.upsert_todo(&TodoItem {
            id: "rem-1".into(),
            meeting_id: None,
            title: "Send sprint report".into(),
            status: "open".into(),
            sort_order: 0,
            created_at: now,
            modified_at: now,
            due_at: Some(past),
            remind_at: Some(past),
            fired_at: None,
            assignee_contact_id: None,
            priority: None,
        })
        .unwrap();

        let first = db.claim_due_reminders(now).unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].0.id, "rem-1");

        let second = db.claim_due_reminders(now + Duration::seconds(60)).unwrap();
        assert!(second.is_empty());
    }

    #[test]
    fn upgrades_v4_schema_to_v5_idempotently() {
        let path = std::env::temp_dir().join(format!("lf_v4_upgrade_{}.db", Uuid::new_v4()));
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATION_0001).unwrap();
            conn.execute_batch(MIGRATION_0002).unwrap();
            conn.execute_batch(MIGRATION_0003).unwrap();
            conn.execute_batch(MIGRATION_0004).unwrap();
            for v in 1..=4 {
                conn.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, '2026-01-01T00:00:00.000Z')",
                    params![v],
                )
                .unwrap();
            }
            conn.execute(
                "INSERT INTO kb_chunks (id, source_type, source_id, source_title, chunk_index, chunk_text, created_at, is_deleted)
                 VALUES ('k1', 'note', 'n1', 'Budget Plan', 0, 'Annual forecast numbers', '2026-01-01T00:00:00.000Z', 0)",
                [],
            )
            .unwrap();
        }
        let db = Database::open(&path).unwrap();
        // Second migrate call must remain completely idempotent
        db.migrate().unwrap();
        let hits = db.search_kb_hybrid("Budget", None, 5).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(db.list_ask_skills().unwrap().len(), 5);
        let _ = std::fs::remove_file(&path);
    }
}
