use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use local_flow_core::{
    DictionaryEntry, FolderItem, HeatmapDay, HistoryItem, LocalDataPolicy, LocalFlowError,
    MeetingItem, NoteImageMeta, NoteItem, NoteVersion, NotetakerChatMessage, NotificationItem,
    Result, TodoItem, TranscriptSegment, UsageStats, UserPrefs,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Mutex;
use uuid::Uuid;

const MIGRATION_0001: &str = include_str!("../migrations/0001_initial.sql");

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
        let applied: Option<i64> = conn
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        if applied.is_none() {
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
                params![Utc::now().to_rfc3339()],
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
                num_words_corrected, num_dictionary_replacements, is_archived, feedback
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                ?14, ?15, ?16, ?17, ?18,
                ?19, ?20, ?21, ?22
            )",
            params![
                item.transcript_entity_id,
                item.asr_text,
                item.formatted_text,
                item.edited_text,
                item.tone_matched_text,
                item.timestamp.to_rfc3339(),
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
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn list_history(&self, limit: usize, offset: usize) -> Result<Vec<HistoryItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT transcript_entity_id, asr_text, formatted_text, edited_text, tone_matched_text,
                        timestamp, duration, speech_duration, num_words, app, url, platform,
                        e2e_latency, language, detected_language, transcript_command, has_reverted_ai,
                        num_words_corrected, num_dictionary_replacements, is_archived,
                        audio_opus IS NOT NULL AS has_audio, feedback
                 FROM history
                 WHERE is_archived = 0
                 ORDER BY timestamp DESC
                 LIMIT ?1 OFFSET ?2",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let rows = stmt
            .query_map(params![limit as i64, offset as i64], |row| {
                let ts_str: String = row.get(5)?;
                let ts = DateTime::parse_from_rfc3339(&ts_str)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now());
                Ok(HistoryItem {
                    transcript_entity_id: row.get(0)?,
                    asr_text: row.get(1)?,
                    formatted_text: row.get(2)?,
                    edited_text: row.get(3)?,
                    tone_matched_text: row.get(4)?,
                    timestamp: ts,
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
                })
            })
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

    pub fn toggle_revert_ai(&self, id: &str, reverted: bool) -> Result<Option<HistoryItem>> {
        {
            let conn = self
                .conn
                .lock()
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            conn.execute(
                "UPDATE history SET has_reverted_ai = ?2 WHERE transcript_entity_id = ?1",
                params![id, reverted as i32],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        }
        let items = self.list_history(200, 0)?;
        Ok(items.into_iter().find(|h| h.transcript_entity_id == id))
    }

    pub fn delete_history_item(&self, id: &str) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "DELETE FROM history WHERE transcript_entity_id = ?1",
            params![id],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn enforce_retention_policy(&self, policy: LocalDataPolicy) -> Result<usize> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let deleted = match policy {
            LocalDataPolicy::StoreNormally => 0,
            LocalDataPolicy::Keep24Hours => {
                let cutoff = (Utc::now() - Duration::hours(24)).to_rfc3339();
                conn.execute("DELETE FROM history WHERE timestamp < ?1", params![cutoff])
                    .map_err(|e| LocalFlowError::Storage(e.to_string()))?
            }
            LocalDataPolicy::NeverStore => conn
                .execute("DELETE FROM history", [])
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?,
        };
        Ok(deleted)
    }

    // -------------------------------------------------------------------------
    // Dictionary & Snippets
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

        let now = Utc::now();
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
                manual_entry, source, frequency_used, last_used, created_at, modified_at, is_deleted
            ) VALUES (?1, ?2, ?3, ?4, ?5, 0, 1, ?6, 0, NULL, ?7, ?7, 0)
            ON CONFLICT(id) DO UPDATE SET
                phrase = excluded.phrase,
                replacement = excluded.replacement,
                replacement_html = excluded.replacement_html,
                modified_at = excluded.modified_at,
                is_deleted = 0",
            params![
                id,
                phrase,
                replacement,
                replacement_html,
                is_snippet as i32,
                source,
                now.to_rfc3339()
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        Ok(DictionaryEntry {
            id,
            phrase: phrase.to_string(),
            replacement: replacement.map(str::to_string),
            replacement_html: replacement_html.map(str::to_string),
            is_snippet,
            is_starred: false,
            manual_entry: true,
            source: source.to_string(),
            frequency_used: 0,
            last_used: None,
            created_at: now,
            modified_at: now,
            is_deleted: false,
        })
    }

    pub fn list_dictionary(&self, is_snippet: Option<bool>) -> Result<Vec<DictionaryEntry>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let sql = match is_snippet {
            Some(_) => {
                "SELECT id, phrase, replacement, replacement_html, is_snippet, is_starred,
                        manual_entry, source, frequency_used, last_used, created_at, modified_at, is_deleted
                 FROM dictionary WHERE is_deleted = 0 AND is_snippet = ?1
                 ORDER BY is_starred DESC, frequency_used DESC, modified_at DESC"
            }
            None => {
                "SELECT id, phrase, replacement, replacement_html, is_snippet, is_starred,
                        manual_entry, source, frequency_used, last_used, created_at, modified_at, is_deleted
                 FROM dictionary WHERE is_deleted = 0
                 ORDER BY is_starred DESC, frequency_used DESC, modified_at DESC"
            }
        };

        let mut stmt = conn
            .prepare(sql)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<DictionaryEntry> {
            let parse_dt = |s: String| {
                DateTime::parse_from_rfc3339(&s)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now())
            };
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
                last_used: last_used.map(parse_dt),
                created_at: parse_dt(row.get(10)?),
                modified_at: parse_dt(row.get(11)?),
                is_deleted: row.get::<_, i32>(12)? != 0,
            })
        };

        let mut entries = Vec::new();
        if let Some(flag) = is_snippet {
            let rows = stmt
                .query_map(params![flag as i32], map_row)
                .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
            for r in rows {
                entries.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
            }
        } else {
            let rows = stmt
                .query_map([], map_row)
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
            params![id, Utc::now().to_rfc3339()],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn record_dictionary_usage(&self, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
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

    /// Import 1- or 2-column CSV (`phrase` or `misspelling,correct`) up to 1000 rows.
    pub fn import_dictionary_csv(&self, csv_text: &str) -> Result<usize> {
        let mut imported = 0usize;
        for (idx, line) in csv_text.lines().enumerate() {
            if idx >= 1000 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if idx == 0
                && (trimmed.eq_ignore_ascii_case("phrase,replacement")
                    || trimmed.eq_ignore_ascii_case("phrase"))
            {
                continue;
            }
            let mut parts = trimmed.splitn(2, ',');
            let phrase = parts.next().unwrap_or("").trim().trim_matches('"');
            let replacement = parts
                .next()
                .map(|s| s.trim().trim_matches('"'))
                .filter(|s| !s.is_empty());
            if !phrase.is_empty() && phrase.chars().count() <= 60 {
                let _ =
                    self.upsert_dictionary_entry(phrase, replacement, None, false, "csv_import")?;
                imported += 1;
            }
        }
        Ok(imported)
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
                note.created_at.to_rfc3339(),
                note.modified_at.to_rfc3339(),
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
                    Utc::now().to_rfc3339(),
                ],
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        }
        Ok(())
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
                let parse_dt = |s: String| {
                    DateTime::parse_from_rfc3339(&s)
                        .map(|dt| dt.with_timezone(&Utc))
                        .unwrap_or_else(|_| Utc::now())
                };
                Ok(NoteItem {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    content_preview: row.get(2)?,
                    content: row.get(3)?,
                    pinned: row.get::<_, i32>(4)? != 0,
                    finalized: row.get::<_, i32>(5)? != 0,
                    created_at: parse_dt(row.get(6)?),
                    modified_at: parse_dt(row.get(7)?),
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
                let ts_str: String = row.get(6)?;
                let ts = DateTime::parse_from_rfc3339(&ts_str)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now());
                Ok(NoteVersion {
                    id: row.get(0)?,
                    note_id: row.get(1)?,
                    content: row.get(2)?,
                    source: row.get(3)?,
                    transform_id: row.get(4)?,
                    transform_prompt: row.get(5)?,
                    created_at: ts,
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
                now.to_rfc3339(),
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
    // Meetings, Folders, Todos, Chat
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
                transcript_json, participant_names_json, calendar_event_id, folder_id, is_deleted
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                modified_at = excluded.modified_at,
                ended_at = excluded.ended_at,
                recorded_ms = excluded.recorded_ms,
                notes = excluded.notes,
                summary = excluded.summary,
                transcript_json = excluded.transcript_json,
                participant_names_json = excluded.participant_names_json,
                folder_id = excluded.folder_id,
                is_deleted = excluded.is_deleted",
            params![
                meeting.id,
                meeting.title,
                meeting.created_at.to_rfc3339(),
                meeting.modified_at.to_rfc3339(),
                meeting.ended_at.map(|t| t.to_rfc3339()),
                meeting.recorded_ms,
                meeting.notes,
                meeting.summary,
                transcript_json,
                participants_json,
                meeting.calendar_event_id,
                meeting.folder_id,
                meeting.is_deleted as i32,
            ],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn list_meetings(&self) -> Result<Vec<MeetingItem>> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, title, created_at, modified_at, ended_at, recorded_ms, notes, summary,
                        transcript_json, participant_names_json, calendar_event_id, folder_id, is_deleted
                 FROM meetings WHERE is_deleted = 0 ORDER BY created_at DESC",
            )
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                let parse_dt = |s: String| {
                    DateTime::parse_from_rfc3339(&s)
                        .map(|dt| dt.with_timezone(&Utc))
                        .unwrap_or_else(|_| Utc::now())
                };
                let ended: Option<String> = row.get(4)?;
                let t_json: String = row.get(8)?;
                let p_json: String = row.get(9)?;
                let transcript: Vec<TranscriptSegment> =
                    serde_json::from_str(&t_json).unwrap_or_default();
                let participant_names: Vec<String> =
                    serde_json::from_str(&p_json).unwrap_or_default();
                Ok(MeetingItem {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    created_at: parse_dt(row.get(2)?),
                    modified_at: parse_dt(row.get(3)?),
                    ended_at: ended.map(parse_dt),
                    recorded_ms: row.get(5)?,
                    notes: row.get(6)?,
                    summary: row.get(7)?,
                    transcript,
                    participant_names,
                    calendar_event_id: row.get(10)?,
                    folder_id: row.get(11)?,
                    is_deleted: row.get::<_, i32>(12)? != 0,
                })
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let mut meetings = Vec::new();
        for r in rows {
            meetings.push(r.map_err(|e| LocalFlowError::Storage(e.to_string()))?);
        }
        Ok(meetings)
    }

    pub fn soft_delete_meeting(&self, id: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "UPDATE meetings SET is_deleted = 1, modified_at = ?2 WHERE id = ?1",
            params![id, now],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn assign_meeting_folder(&self, id: &str, folder_id: Option<&str>) -> Result<()> {
        let now = Utc::now().to_rfc3339();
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
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO folders (id, name, description, created_at, modified_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, description = excluded.description, modified_at = excluded.modified_at",
            params![id, name, description, now.to_rfc3339()],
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
                let parse_dt = |s: String| {
                    DateTime::parse_from_rfc3339(&s)
                        .map(|dt| dt.with_timezone(&Utc))
                        .unwrap_or_else(|_| Utc::now())
                };
                Ok(FolderItem {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    created_at: parse_dt(row.get(3)?),
                    modified_at: parse_dt(row.get(4)?),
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
            "INSERT INTO todos (id, meeting_id, title, status, sort_order, created_at, modified_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
               title = excluded.title,
               status = excluded.status,
               sort_order = excluded.sort_order,
               modified_at = excluded.modified_at",
            params![
                todo.id,
                todo.meeting_id,
                todo.title,
                todo.status,
                todo.sort_order,
                todo.created_at.to_rfc3339(),
                todo.modified_at.to_rfc3339(),
            ],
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
            "SELECT id, meeting_id, title, status, sort_order, created_at, modified_at
             FROM todos WHERE meeting_id = ?1 ORDER BY sort_order ASC, created_at DESC"
        } else {
            "SELECT id, meeting_id, title, status, sort_order, created_at, modified_at
             FROM todos ORDER BY sort_order ASC, created_at DESC"
        };
        let mut stmt = conn
            .prepare(sql)
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<TodoItem> {
            let parse_dt = |s: String| {
                DateTime::parse_from_rfc3339(&s)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now())
            };
            Ok(TodoItem {
                id: row.get(0)?,
                meeting_id: row.get(1)?,
                title: row.get(2)?,
                status: row.get(3)?,
                sort_order: row.get(4)?,
                created_at: parse_dt(row.get(5)?),
                modified_at: parse_dt(row.get(6)?),
            })
        };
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

    pub fn toggle_todo_status(&self, id: &str, done: bool) -> Result<()> {
        let status = if done { "done" } else { "open" };
        let now = Utc::now().to_rfc3339();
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

    pub fn append_notetaker_chat(
        &self,
        chat_id: &str,
        meeting_id: Option<&str>,
        title: &str,
        role: &str,
        content: &str,
    ) -> Result<NotetakerChatMessage> {
        let now = Utc::now();
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO notetaker_chats (id, meeting_id, title, created_at, modified_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(id) DO UPDATE SET modified_at = excluded.modified_at",
            params![chat_id, meeting_id, title, now.to_rfc3339()],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        let msg_id = Uuid::new_v4().to_string();
        conn.execute(
            "INSERT INTO notetaker_chat_messages (id, chat_id, role, content, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![msg_id, chat_id, role, content, now.to_rfc3339()],
        )
        .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        Ok(NotetakerChatMessage {
            id: msg_id,
            chat_id: chat_id.to_string(),
            role: role.to_string(),
            content: content.to_string(),
            created_at: now,
        })
    }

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
                let ts_str: String = row.get(5)?;
                let ts = DateTime::parse_from_rfc3339(&ts_str)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now());
                Ok(NotificationItem {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    title: row.get(2)?,
                    body: row.get(3)?,
                    is_read: row.get::<_, i32>(4)? != 0,
                    created_at: ts,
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
                Utc::now().to_rfc3339()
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
    // Usage Insights & Heatmaps
    // -------------------------------------------------------------------------

    pub fn compute_usage_stats(&self, now: DateTime<Utc>) -> Result<UsageStats> {
        let conn = self
            .conn
            .lock()
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT timestamp, num_words, duration, speech_duration, app,
                        num_words_corrected, num_dictionary_replacements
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
                ))
            })
            .map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        for row in rows {
            let (ts_str, words, dur, speech, app, corr, dict_rep) =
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
            if let Some(app_name) = app.filter(|a| !a.is_empty()) {
                *app_counts.entry(app_name).or_insert(0) += words;
            }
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

        // Build 28-day (4-week Sun..Sat) grid ending on current week's Saturday.
        let end_sat = week_start + Duration::days(6);
        let start_sun = end_sat - Duration::days(27);
        let mut heatmap_days = Vec::with_capacity(28);
        let mut d = start_sun;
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
        })
    }

    // -------------------------------------------------------------------------
    // Full ZIP Export / Import Backup
    // -------------------------------------------------------------------------

    pub fn export_backup_zip(&self, dest_zip: impl AsRef<Path>, prefs: &UserPrefs) -> Result<()> {
        let history = self.list_history(10_000, 0)?;
        let dictionary = self.list_dictionary(None)?;
        let notes = self.list_notes()?;
        let meetings = self.list_meetings()?;
        let folders = self.list_folders()?;
        let todos = self.list_todos(None)?;

        #[derive(serde::Serialize)]
        struct BackupManifest<'a> {
            schema_version: u32,
            exported_at: DateTime<Utc>,
            prefs: &'a UserPrefs,
            history: Vec<HistoryItem>,
            dictionary: Vec<DictionaryEntry>,
            notes: Vec<NoteItem>,
            meetings: Vec<MeetingItem>,
            folders: Vec<FolderItem>,
            todos: Vec<TodoItem>,
        }

        let sanitized_prefs = prefs.redacted_for_backup();
        let manifest = BackupManifest {
            schema_version: 2,
            exported_at: Utc::now(),
            prefs: &sanitized_prefs,
            history,
            dictionary,
            notes,
            meetings,
            folders,
            todos,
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
            history: Vec<HistoryItem>,
            dictionary: Vec<DictionaryEntry>,
            notes: Vec<NoteItem>,
            meetings: Vec<MeetingItem>,
            folders: Vec<FolderItem>,
            todos: Vec<TodoItem>,
        }

        let manifest: BackupManifest =
            serde_json::from_slice(&buf).map_err(|e| LocalFlowError::Storage(e.to_string()))?;

        for f in &manifest.folders {
            let _ = self.upsert_folder(&f.id, &f.name, &f.description)?;
        }
        for d in &manifest.dictionary {
            let _ = self.upsert_dictionary_entry(
                &d.phrase,
                d.replacement.as_deref(),
                d.replacement_html.as_deref(),
                d.is_snippet,
                &d.source,
            )?;
        }
        for n in &manifest.notes {
            let _ = self.upsert_note(n, None);
        }
        for m in &manifest.meetings {
            let _ = self.upsert_meeting(m);
        }
        for t in &manifest.todos {
            let _ = self.upsert_todo(t);
        }
        for h in &manifest.history {
            let _ = self.insert_history(h, None);
        }

        Ok(manifest.prefs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }

    #[test]
    fn dictionary_csv_and_stats_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        let imported = db
            .import_dictionary_csv(
                "phrase,replacement\nwispr,Wispr\nlocalflow,Local Flow\nPostgreSQL",
            )
            .unwrap();
        assert_eq!(imported, 3);

        let entries = db.list_dictionary(Some(false)).unwrap();
        assert_eq!(entries.len(), 3);

        let now = Utc::now();
        db.insert_history(
            &HistoryItem {
                transcript_entity_id: Uuid::new_v4().to_string(),
                asr_text: "hello world test".into(),
                formatted_text: "Hello world test.".into(),
                edited_text: None,
                tone_matched_text: None,
                timestamp: now,
                duration_secs: 3.0,
                speech_duration_secs: 3.0,
                num_words: 3,
                app: Some("Code".into()),
                url: None,
                platform: "windows".into(),
                e2e_latency_ms: 140.0,
                language: Some("en".into()),
                detected_language: Some("en".into()),
                transcript_command: None,
                has_reverted_ai: false,
                num_words_corrected: 1,
                num_dictionary_replacements: 1,
                is_archived: false,
                has_audio_blob: false,
                feedback: None,
            },
            None,
        )
        .unwrap();

        let stats = db.compute_usage_stats(now).unwrap();
        assert_eq!(stats.total_words, 3);
        assert_eq!(stats.words_today, 3);
        assert_eq!(stats.total_fixes_made, 2);
        assert_eq!(stats.day_streak, 1);
        assert_eq!(stats.heatmap_days.len(), 28);
    }

    #[test]
    fn meeting_folder_delete_and_todo_toggle_work() {
        let db = Database::open_in_memory().unwrap();
        let now = Utc::now();
        let folder = db.upsert_folder("f1", "Product", "").unwrap();
        let m = MeetingItem {
            id: "m1".into(),
            title: "Architecture Review".into(),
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
        };
        db.upsert_meeting(&m).unwrap();
        db.assign_meeting_folder("m1", Some(&folder.id)).unwrap();
        let listed = db.list_meetings().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].folder_id.as_deref(), Some("f1"));

        let t = TodoItem {
            id: "t1".into(),
            meeting_id: Some("m1".into()),
            title: "Ship v0.2.7".into(),
            status: "open".into(),
            sort_order: 0,
            created_at: now,
            modified_at: now,
        };
        db.upsert_todo(&t).unwrap();
        db.toggle_todo_status("t1", true).unwrap();
        assert_eq!(db.list_todos(Some("m1")).unwrap()[0].status, "done");
        db.delete_todo("t1").unwrap();
        assert!(db.list_todos(Some("m1")).unwrap().is_empty());

        db.soft_delete_meeting("m1").unwrap();
        assert!(db.list_meetings().unwrap().is_empty());
    }
}
