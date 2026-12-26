use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

/// Live dictation lifecycle state mirrored across Hub, Flow Bar, and Mobile Bubble.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DictationPhase {
    #[default]
    Idle,
    RecordingPushToTalk,
    RecordingHandsFree,
    RecordingCommand,
    Processing,
    Error(String),
}

/// Live meeting recording lifecycle state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MeetingPhase {
    #[default]
    Idle,
    Recording {
        meeting_id: String,
        started_at: DateTime<Utc>,
        elapsed_secs: u64,
    },
    Summarizing {
        meeting_id: String,
    },
}

/// Active OS window context discovered via UIA / AT-SPI2 / Android Accessibility.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ActiveWindowContext {
    pub app_name: String,
    pub process_or_bundle_id: String,
    pub window_title: String,
    pub url: Option<String>,
    pub category: crate::AppCategory,
    pub surrounding_text: Option<String>,
    pub selected_text: Option<String>,
    pub is_sensitive_field: bool,
    pub ide_visible_symbols: Vec<String>,
    pub ide_workspace_files: Vec<String>,
}

fn default_true() -> bool {
    true
}

/// Single entry in the `history` table (Dictation & Command Mode activity).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryItem {
    pub transcript_entity_id: String,
    pub asr_text: String,
    pub formatted_text: String,
    pub edited_text: Option<String>,
    pub tone_matched_text: Option<String>,
    pub timestamp: DateTime<Utc>,
    pub duration_secs: f64,
    pub speech_duration_secs: f64,
    pub num_words: i32,
    pub app: Option<String>,
    pub url: Option<String>,
    pub platform: String,
    pub e2e_latency_ms: f64,
    pub language: Option<String>,
    pub detected_language: Option<String>,
    pub transcript_command: Option<String>,
    pub has_reverted_ai: bool,
    pub num_words_corrected: i32,
    pub num_dictionary_replacements: i32,
    pub is_archived: bool,
    pub has_audio_blob: bool,
    pub feedback: Option<String>,
    #[serde(default)]
    pub translated_text: Option<String>,
    #[serde(default)]
    pub is_flagged: bool,
    #[serde(default)]
    pub audio_mime: Option<String>,
    #[serde(default)]
    pub audio_expires_at: Option<String>,
}

/// Entry in `dictionary` table (supports both Vocabulary entries and Snippets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictionaryEntry {
    pub id: String,
    pub phrase: String,
    pub replacement: Option<String>,
    pub replacement_html: Option<String>,
    pub is_snippet: bool,
    pub is_starred: bool,
    pub manual_entry: bool,
    pub source: String,
    pub frequency_used: i32,
    pub last_used: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub modified_at: DateTime<Utc>,
    pub is_deleted: bool,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default = "default_true")]
    pub whole_word: bool,
    #[serde(default)]
    pub category: Option<String>,
}

/// Suggested vocabulary correction learned from user edits or repeated ASR fixes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictionarySuggestion {
    pub id: String,
    pub phrase: String,
    pub suggested_replacement: String,
    pub occurrences: i32,
    pub status: String,
    #[serde(default)]
    pub source_history_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Scratchpad note stored in `notes` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteItem {
    pub id: String,
    pub title: String,
    pub content_preview: String,
    pub content: String,
    pub pinned: bool,
    pub finalized: bool,
    pub created_at: DateTime<Utc>,
    pub modified_at: DateTime<Utc>,
    pub is_deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteVersion {
    pub id: String,
    pub note_id: String,
    pub content: String,
    pub source: String,
    pub transform_id: Option<String>,
    pub transform_prompt: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteImageMeta {
    pub id: String,
    pub note_id: String,
    pub width: i32,
    pub height: i32,
    pub size_bytes: i64,
    pub content_type: String,
    pub created_at: DateTime<Utc>,
}

/// Speaker-diarized transcript segment inside a meeting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub entry_id: String,
    pub speaker_id: String,
    pub speaker_name: String,
    pub speaker_color: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Meeting record in `meetings` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeetingItem {
    pub id: String,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub modified_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub recorded_ms: i64,
    pub notes: String,
    pub summary: String,
    pub transcript: Vec<TranscriptSegment>,
    pub participant_names: Vec<String>,
    pub calendar_event_id: Option<String>,
    pub folder_id: Option<String>,
    pub is_deleted: bool,
    #[serde(default)]
    pub decisions_md: Option<String>,
    #[serde(default)]
    pub discussed_md: Option<String>,
    #[serde(default)]
    pub summary_language: Option<String>,
    #[serde(default)]
    pub import_source: Option<String>,
    #[serde(default)]
    pub has_audio_blob: bool,
}

/// Contact / person tracked across meetings and action item assignments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactItem {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub company: Option<String>,
    #[serde(default)]
    pub notes: String,
    pub created_at: DateTime<Utc>,
    pub modified_at: DateTime<Utc>,
}

/// Link recording when a contact is mentioned or participates in a meeting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingMention {
    pub id: String,
    pub meeting_id: String,
    pub contact_id: String,
    #[serde(default)]
    pub context_snippet: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Reusable Ask Anything prompt skill template (built-in or user-defined).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskSkill {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub prompt_template: String,
    #[serde(default)]
    pub output_language: Option<String>,
    #[serde(default)]
    pub is_builtin: bool,
    #[serde(default)]
    pub sort_order: i32,
    pub created_at: DateTime<Utc>,
    pub modified_at: DateTime<Utc>,
}

/// Validation error returned when verifying a global shortcut string.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "code", content = "message", rename_all = "snake_case")]
pub enum ShortcutValidationError {
    #[error("shortcut cannot be empty")]
    Empty,
    #[error("shortcut allows at most {0} keys")]
    TooManyKeys(usize),
    #[error("standalone key '{0}' is not allowed as a global shortcut")]
    StandaloneKeyNotAllowed(String),
    #[error("shortcut '{0}' is reserved by the operating system")]
    OsReserved(String),
    #[error("shortcut contains duplicate keys")]
    DuplicateKey,
    #[error("invalid key token '{0}'")]
    InvalidKey(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub meeting_count: i32,
    pub created_at: DateTime<Utc>,
    pub modified_at: DateTime<Utc>,
}

/// Summary metadata for a persisted Ask Anything / Notetaker chat thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotetakerChatThread {
    pub id: String,
    #[serde(default)]
    pub meeting_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub message_count: i32,
    pub created_at: DateTime<Utc>,
    pub modified_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotetakerChatMessage {
    pub id: String,
    pub chat_id: String,
    pub role: String,
    pub content: String,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub citations: Vec<KbSearchResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    pub id: String,
    pub meeting_id: Option<String>,
    pub title: String,
    pub status: String,
    pub sort_order: i32,
    pub created_at: DateTime<Utc>,
    pub modified_at: DateTime<Utc>,
    #[serde(default)]
    pub due_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub remind_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub fired_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub assignee_contact_id: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationItem {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub is_read: bool,
    pub created_at: DateTime<Utc>,
}

/// Date range window selector for Insights aggregations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum InsightsRange {
    #[default]
    Days28,
    Days90,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppCategoryStat {
    pub category: crate::AppCategory,
    pub words: i64,
    pub dictations: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageStat {
    pub language: String,
    pub words: i64,
    pub dictations: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicStat {
    pub topic: String,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonStat {
    #[serde(default)]
    pub contact_id: Option<String>,
    pub name: String,
    pub mentions: i64,
}

/// Aggregated statistics for Home & Insights pages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct UsageStats {
    pub total_words: i64,
    pub words_today: i64,
    pub words_this_week: i64,
    pub average_wpm: i32,
    pub total_duration_secs: f64,
    pub total_fixes_made: i64,
    pub day_streak: i32,
    pub week_streak: i32,
    pub top_apps: Vec<(String, i64)>,
    pub heatmap_days: Vec<HeatmapDay>,
    #[serde(default)]
    pub longest_streak: u32,
    #[serde(default)]
    pub meeting_minutes_total: f64,
    #[serde(default)]
    pub typing_baseline_wpm: u32,
    #[serde(default)]
    pub apps_by_category: Vec<AppCategoryStat>,
    #[serde(default)]
    pub language_breakdown: Vec<LanguageStat>,
    #[serde(default)]
    pub top_topics: Vec<TopicStat>,
    #[serde(default)]
    pub top_people: Vec<PersonStat>,
    #[serde(default)]
    pub voice_profile_milestone: u64,
    #[serde(default)]
    pub voice_profile_next_milestone: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeatmapDay {
    pub date: String,
    pub words: i64,
    /// Level 0 (0), 1 (1..249), 2 (250..499), 3 (500..749), 4 (750+).
    pub level: u8,
}

/// Downloadable offline model descriptor shown in Onboarding & Settings -> Models.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCatalogEntry {
    pub id: String,
    pub name: String,
    pub kind: ModelKind,
    pub size_mb: u64,
    pub description: String,
    pub download_url: String,
    pub sha256: Option<String>,
    pub filename: String,
    pub installed: bool,
    /// Bytes already on disk for an interrupted download (0 when none).
    #[serde(default)]
    pub partial_bytes: u64,
    pub recommended: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    AsrWhisper,
    VadSilero,
    LlmGguf,
    Embedding,
}

/// Chunk stored in the Personal Knowledge Base (`kb_chunks` + `kb_fts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KbChunk {
    pub id: String,
    pub source_type: String,
    pub source_id: String,
    #[serde(default)]
    pub source_title: String,
    pub chunk_index: i32,
    pub chunk_text: String,
    pub created_at: String,
    #[serde(default)]
    pub is_deleted: bool,
    #[serde(default)]
    pub embedding_model: Option<String>,
    #[serde(default)]
    pub embedding_dim: Option<i32>,
}

/// Ranked result returned by Personal Knowledge Base hybrid (FTS5 + Cosine) retrieval.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KbSearchResult {
    pub chunk_id: String,
    pub source_type: String,
    pub source_id: String,
    pub source_title: String,
    pub snippet: String,
    pub created_at: String,
    pub score: f32,
}

/// Summary statistics shown in Settings -> Knowledge Base.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct KbStats {
    pub total_chunks: usize,
    pub embedded_chunks: usize,
    pub index_bytes: u64,
    pub embedding_model_ready: bool,
}

/// Response returned by Ask Anything (`This meeting` or `Everything` RAG scope).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AskNotetakerResponse {
    pub answer: String,
    #[serde(default)]
    pub citations: Vec<KbSearchResult>,
}

/// Live download status for the currently active offline model transfer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ModelDownloadProgress {
    pub model_id: String,
    pub status: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: u32,
    pub error: Option<String>,
}

/// Live Android permission state queried from `LocalFlowBridge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AndroidPermissionStatus {
    pub is_android: bool,
    pub mic: bool,
    pub notifications: bool,
    pub overlay: bool,
}

/// Post-dictation refinement bar state displayed temporarily under the Flow Bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LastDictation {
    pub history_id: String,
    pub original: String,
    pub current: String,
    #[serde(default)]
    pub previous: Option<String>,
    #[serde(default)]
    pub active_chip: Option<String>,
    #[serde(default)]
    pub can_undo: bool,
    pub chips_hidden_until: i64,
}

/// Lock-free monotonic generation counter ensuring stale in-flight action chip requests are discarded.
#[derive(Debug, Default)]
pub struct ChipGenerationTracker {
    gen: AtomicU64,
}

impl ChipGenerationTracker {
    pub fn new() -> Self {
        Self {
            gen: AtomicU64::new(0),
        }
    }

    /// Issue a new ticket, invalidating all earlier in-flight chip tasks.
    pub fn next_ticket(&self) -> u64 {
        self.gen.fetch_add(1, Ordering::SeqCst).saturating_add(1)
    }

    /// Cancel any in-flight chip task (e.g. on Undo, Dismiss, or new dictation).
    pub fn invalidate(&self) {
        self.gen.fetch_add(1, Ordering::SeqCst);
    }

    pub fn is_current(&self, ticket: u64) -> bool {
        self.gen.load(Ordering::SeqCst) == ticket
    }
}

/// Shared multi-window reactive state broadcast from Tauri host to all WebViews.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SharedAppState {
    pub dictation_phase: DictationPhase,
    pub meeting_phase: MeetingPhase,
    pub audio_levels: Vec<f32>,
    pub active_context: ActiveWindowContext,
    pub last_transcript_id: Option<String>,
    pub last_transcript_text: Option<String>,
    pub unread_notifications: usize,
    pub prefs: crate::UserPrefs,
    pub stats: UsageStats,
    #[serde(default)]
    pub active_download: Option<ModelDownloadProgress>,
    #[serde(default)]
    pub active_model_ready: bool,
    #[serde(default)]
    pub is_translating: bool,
    #[serde(default)]
    pub flow_bar_notice: Option<String>,
    #[serde(default)]
    pub last_dictation: Option<LastDictation>,
}

#[cfg(test)]
mod tests {
    use super::ChipGenerationTracker;

    #[test]
    fn generation_tracker_discards_superseded_and_undone_tickets() {
        let tracker = ChipGenerationTracker::new();
        let t1 = tracker.next_ticket();
        assert!(tracker.is_current(t1));

        // Rapid double-click: second click issues t2, invalidating t1 immediately
        let t2 = tracker.next_ticket();
        assert!(!tracker.is_current(t1));
        assert!(tracker.is_current(t2));

        // Clicking Undo / Dismiss invalidates t2 as well
        tracker.invalidate();
        assert!(!tracker.is_current(t2));
    }
}
