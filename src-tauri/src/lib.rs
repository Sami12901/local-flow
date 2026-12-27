mod mcp;

use chrono::{SecondsFormat, TimeZone, Utc};
use local_flow_asr::{
    builtin_model_catalog, delete_model, detect_text_language, download_model_resumable,
    merge_overlapping_transcripts, prewarm_local_asr, transcribe_audio_with_options,
    transcribe_long_audio_chunked_with_options, DecodingProfile, TranscribeOptions,
};
use local_flow_audio::{
    decode_media_bytes_to_mono_16k, decode_media_to_mono_16k, decode_wav_16k_to_f32,
    encode_wav_16k, estimate_speech_duration_secs, list_input_devices, play_chime_async,
    resolve_preferred_device, trim_silence_adaptive_16k, AudioInputDevice, ChimeKind,
    RecordingSession,
};
use local_flow_core::{
    detect_shortcut_conflicts, recommended_cloud_presets, validate_shortcut_binding,
    ActiveWindowContext, AiProfileConfig, AndroidPermissionStatus, AppCategory,
    AskNotetakerResponse, AskSkill, AsrDecodingProfile, AsrProviderConfig, ChipGenerationTracker,
    CleanupLevel, ContactItem, DictationPhase, DictionaryEntry, DictionarySuggestion, FlowStyle,
    FolderItem, HistoryItem, InsightsRange, KbSearchResult, KbStats, LastDictation,
    LlmProviderConfig, LocalDataPolicy, MeetingItem, MeetingMention, MeetingPhase,
    ModelCatalogEntry, ModelDownloadProgress, ModelKind, NoteItem, NoteVersion,
    NotetakerCaptureSource, NotetakerChatMessage, NotetakerChatThread, NotificationItem,
    SharedAppState, ShortcutAction, ShortcutEntry, ShortcutStateMachine, StyleTab, TodoItem,
    TranscriptSegment, TransformRule, UsageStats, UserPrefs,
};
#[cfg(desktop)]
use local_flow_core::{DockEdge, ShortcutEvent, STUCK_MODIFIER_TIMEOUT_MS};
use local_flow_db::{chunk_text_for_kb, Database};
use local_flow_llm::{
    compute_embedding, execute_command_mode, generate_meeting_ics, has_usable_llm,
    is_predominantly_bengali, parse_action_item_with_due_local, parse_structured_summary,
    process_dictation, process_dictation_fast, proofread_bengali_text, refine_dictation_with_llm,
    resolve_embedding_model_path, run_llm_prompt, run_post_dictation_chip,
    run_transform_with_rules, summarize_meeting_with_options, translate_text, CommandOutcome,
    SummaryOutputLang, SummaryStyle,
};
use local_flow_platform::{
    create_platform_bridge, prefers_shift_insert, set_ctrl_win_swallow_enabled, PlatformBridge,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};
use uuid::Uuid;

#[cfg(desktop)]
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    WebviewUrl, WebviewWindowBuilder,
};

const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/Sami12901/local-flow/releases/latest";
const GITHUB_LATEST_RELEASE_PAGE: &str = "https://github.com/Sami12901/local-flow/releases/latest";

/// Optional pending folder command returned by `ask_notetaker` so the UI asks for confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingFolderAction {
    pub kind: String,
    pub folder_name: String,
    #[serde(default)]
    pub folder_id: Option<String>,
    #[serde(default)]
    pub meeting_id: Option<String>,
    #[serde(default)]
    pub meeting_title: Option<String>,
    pub description: String,
}

/// Backward-compatible superset of `AskNotetakerResponse` with thread ID & optional folder confirmation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AskNotetakerReply {
    pub answer: String,
    #[serde(default)]
    pub citations: Vec<KbSearchResult>,
    #[serde(default)]
    pub chat_id: Option<String>,
    #[serde(default)]
    pub pending_action: Option<PendingFolderAction>,
}

/// Result returned by `check_for_updates_cmd` without auto-restarting or installing anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_url: String,
    pub update_available: bool,
    pub notes_snippet: Option<String>,
}

pub struct ActiveMeetingCapture {
    pub meeting_id: String,
    pub session: RecordingSession,
    pub audio_language: Option<String>,
    pub summary_language: Option<String>,
    pub live_ticket: u64,
}

#[derive(Default)]
pub struct LiveDictationChunkState {
    pub gen_ticket: u64,
    pub transcribed_until: usize,
    pub accumulated_text: String,
    pub detected_language: Option<String>,
    pub in_flight: bool,
}

pub struct AppController {
    pub db: Arc<Database>,
    pub platform: Box<dyn PlatformBridge>,
    pub data_dir: PathBuf,
    pub config_path: PathBuf,
    pub models_dir: PathBuf,
    pub shared: Arc<Mutex<SharedAppState>>,
    pub recording: Arc<Mutex<Option<RecordingSession>>>,
    pub meeting_recording: Arc<Mutex<Option<ActiveMeetingCapture>>>,
    pub shortcut_sm: Arc<Mutex<ShortcutStateMachine>>,
    /// Temporarily pauses global hotkey triggers while recording a new shortcut in Settings.
    pub shortcuts_paused: Arc<AtomicBool>,
    /// One cancellation flag per in-flight model download.
    pub downloads: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    /// Guard so missing-LLM hint notifications only fire once per app run.
    pub translation_hint_shown: AtomicBool,
    /// Single-flight guard so concurrent updates don't spawn overlapping KB embedding backfills.
    pub kb_backfill_running: AtomicBool,
    /// Background incremental speech-pause clause transcription state for active dictations.
    pub live_dictation_chunk: Arc<Mutex<LiveDictationChunkState>>,
    pub live_dictation_task: tokio::sync::Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    /// Monotonic generation tracker preventing stale post-dictation chip results from applying.
    pub chip_gen: Arc<ChipGenerationTracker>,
    /// Monotonic generation counter for aborting in-flight ASR/LLM dictation tasks on cancel.
    pub dictation_gen: Arc<AtomicU64>,
    /// Monotonic generation counter stopping stale live meeting transcript chunks after stop.
    pub live_gen: Arc<AtomicU64>,
    /// Watch channel waking abortable dictation tasks immediately when `dictation_gen` increments.
    pub dictation_cancel_tx: tokio::sync::watch::Sender<u64>,
    pub dictation_cancel_rx: tokio::sync::watch::Receiver<u64>,
    /// Stores `(app_name, window_title)` of the last paste target for safe Ctrl+Z chip replacement.
    pub last_paste_target: Mutex<Option<(String, String)>>,
    /// Stores whether the last applied action chip replaced pasted text (false for Extract todos).
    pub last_chip_replaced_paste: AtomicBool,
    /// Stores pre-expansion Flow Bar position so it glides back after chips auto-hide.
    pub overlay_pre_chip_pos: Mutex<Option<(i32, i32)>>,
    /// Opt-in localhost (`127.0.0.1`) HTTP JSON-RPC 2.0 MCP server handle.
    pub mcp_handle: tokio::sync::Mutex<Option<mcp::McpServerHandle>>,
}

fn fmt_db_rfc3339(dt: chrono::DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(((bytes.len() + 2) / 3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn detect_audio_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"RIFF") {
        "audio/wav"
    } else if bytes.starts_with(b"OggS") {
        "audio/ogg"
    } else if bytes.starts_with(b"fLaC") {
        "audio/flac"
    } else if bytes.starts_with(b"ID3")
        || (bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0)
    {
        "audio/mpeg"
    } else {
        "audio/wav"
    }
}

fn shortcut_uses_ctrl_win(shortcuts: &[ShortcutEntry]) -> bool {
    shortcuts.iter().any(|entry| {
        entry
            .all_key_combos()
            .into_iter()
            .any(|combo| combo.iter().any(|k| k == "Control") && combo.iter().any(|k| k == "Super"))
    })
}

fn build_transcribe_options(prefs: &UserPrefs, models_dir: &std::path::Path) -> TranscribeOptions {
    let profile = match prefs.asr_decoding_profile {
        AsrDecodingProfile::Fast => DecodingProfile::Fast,
        AsrDecodingProfile::Balanced => DecodingProfile::Balanced,
        AsrDecodingProfile::AccurateBangla => DecodingProfile::AccurateBangla,
    };
    let enable_vad_server = models_dir.join("silero_vad.onnx").is_file();
    TranscribeOptions {
        profile,
        enable_vad_server,
    }
}

fn resolve_audio_device_id(prefs: &UserPrefs) -> Option<String> {
    let devices = list_input_devices();
    let mut ranked: Vec<String> = Vec::new();
    if let Some(id) = prefs
        .override_audio_device_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "default")
    {
        ranked.push(id.to_string());
    }
    for pref in &prefs.preferred_audio_device_ids {
        let trimmed = pref.trim();
        if !trimmed.is_empty() && !ranked.iter().any(|x| x == trimmed) {
            ranked.push(trimmed.to_string());
        }
    }
    resolve_preferred_device(&devices, &ranked, prefs.show_virtual_audio_devices)
}

fn is_app_blocklisted(ctx: &ActiveWindowContext, blocklist: &[String]) -> bool {
    if blocklist.is_empty() {
        return false;
    }
    let app_low = ctx.app_name.to_ascii_lowercase();
    let proc_low = ctx.process_or_bundle_id.to_ascii_lowercase();
    let title_low = ctx.window_title.to_ascii_lowercase();
    blocklist.iter().any(|raw| {
        let entry = raw.trim().to_ascii_lowercase();
        !entry.is_empty()
            && (app_low.contains(&entry) || proc_low.contains(&entry) || title_low.contains(&entry))
    })
}

fn enabled_rule_texts(rules: &[TransformRule]) -> Vec<String> {
    rules
        .iter()
        .filter(|r| r.enabled && !r.text.trim().is_empty())
        .map(|r| r.text.clone())
        .collect()
}

fn parse_shortcut_action(raw: &str) -> Result<ShortcutAction, String> {
    let s = raw.trim();
    if let Some(slot_str) = s
        .strip_prefix("transform_slot:")
        .or_else(|| s.strip_prefix("transform_slot_"))
    {
        let slot = slot_str
            .parse::<u8>()
            .map_err(|_| format!("Invalid transform slot '{s}'"))?;
        return Ok(ShortcutAction::TransformSlot(slot));
    }
    if let Ok(parsed) = serde_json::from_str::<ShortcutAction>(&format!("\"{s}\"")) {
        return Ok(parsed);
    }
    match s.to_ascii_lowercase().replace('-', "_").as_str() {
        "pushtotalk" | "push_to_talk" => Ok(ShortcutAction::PushToTalk),
        "handsfree" | "hands_free" => Ok(ShortcutAction::HandsFree),
        "commandmode" | "command_mode" => Ok(ShortcutAction::CommandMode),
        "dismiss" | "cancel" => Ok(ShortcutAction::Dismiss),
        "pastelasttext" | "paste_last_text" => Ok(ShortcutAction::PasteLastText),
        "copylasttext" | "copy_last_text" => Ok(ShortcutAction::CopyLastText),
        "openmeetingrecorder" | "open_meeting_recorder" => Ok(ShortcutAction::OpenMeetingRecorder),
        "polish" => Ok(ShortcutAction::Polish),
        "polishprompt1" | "polish_prompt_1" | "polish_prompt1" => Ok(ShortcutAction::PolishPrompt1),
        "viewdiff" | "view_diff" => Ok(ShortcutAction::ViewDiff),
        "toggletranslation" | "toggle_translation" => Ok(ShortcutAction::ToggleTranslation),
        _ => Err(format!("Unknown shortcut action '{s}'")),
    }
}

#[cfg(desktop)]
fn send_ctrl_z_best_effort() {
    #[cfg(target_os = "linux")]
    {
        let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        if is_wayland {
            let ok = std::process::Command::new("wtype")
                .args(["-M", "ctrl", "z", "-m", "ctrl"])
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                let _ = std::process::Command::new("ydotool")
                    .args(["key", "29:1", "44:1", "44:0", "29:0"])
                    .status();
            }
        } else {
            let _ = std::process::Command::new("xdotool")
                .args(["key", "--clearmodifiers", "ctrl+z"])
                .status();
        }
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-WindowStyle",
                "Hidden",
                "-Command",
                "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait('^z')",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}

fn resolve_meeting_languages(audio_language: Option<&str>, fallback: &[String]) -> Vec<String> {
    match audio_language
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("bn") | Some("bengali") | Some("bangla") => vec!["bn".into()],
        Some("en") | Some("english") => vec!["en".into()],
        Some("bilingual") => vec!["bn".into(), "en".into()],
        _ if !fallback.is_empty() => fallback.to_vec(),
        _ => vec!["bn".into(), "en".into()],
    }
}

fn spawn_model_prewarm(models_dir: PathBuf, prefs: UserPrefs) {
    // Smart Lazy Warmup: warm Whisper ASR only at startup (uncontested CPU threads + respecting use_gpu).
    // Local llama-server stays on-demand with 5m idle unload so laptops keep RAM & CPU free until needed.
    if let AsrProviderConfig::LocalWhisper { model_id, use_gpu } = prefs.asr_provider.clone() {
        tauri::async_runtime::spawn(async move {
            prewarm_local_asr(&models_dir, &model_id, use_gpu).await;
        });
    }
}

impl AppController {
    fn broadcast_state(&self, app: &AppHandle) {
        if let Ok(guard) = self.shared.lock() {
            let _ = app.emit("local-flow://state", &*guard);
        }
    }

    fn cancel_in_flight_dictation(&self) -> u64 {
        let next = self
            .dictation_gen
            .fetch_add(1, Ordering::SeqCst)
            .saturating_add(1);
        let _ = self.dictation_cancel_tx.send(next);
        next
    }

    fn save_prefs_to_disk(&self, prefs: &UserPrefs) {
        if let Some(parent) = self.config_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(prefs) {
            let _ = std::fs::write(&self.config_path, json);
        }
    }

    fn is_configured_asr_ready(&self, prefs: &UserPrefs) -> bool {
        match &prefs.asr_provider {
            AsrProviderConfig::LocalWhisper { model_id, .. } => {
                local_flow_asr::resolve_model_path(&self.models_dir, model_id).is_some()
            }
            AsrProviderConfig::LocalOnnx { .. } => false,
            AsrProviderConfig::ByokOpenAiCompatible { api_key, .. }
            | AsrProviderConfig::ByokDeepgram { api_key, .. } => !api_key.trim().is_empty(),
        }
    }

    fn refresh_stats(&self) {
        let baseline_wpm = self
            .shared
            .lock()
            .map(|g| g.prefs.typing_baseline_wpm)
            .unwrap_or(45);
        if let Ok(stats) =
            self.db
                .compute_usage_stats_with_range(Utc::now(), InsightsRange::Days28, baseline_wpm)
        {
            let unread = self
                .db
                .list_notifications()
                .map(|ns| ns.into_iter().filter(|n| !n.is_read).count())
                .unwrap_or(0);
            if let Ok(mut guard) = self.shared.lock() {
                guard.stats = stats;
                guard.unread_notifications = unread;
                let ready = self.is_configured_asr_ready(&guard.prefs);
                guard.active_model_ready = ready;
            }
        }
    }

    async fn sync_mcp_server(&self, prefs: &UserPrefs) -> mcp::McpStatus {
        let mut slot = self.mcp_handle.lock().await;
        let port = if prefs.mcp_port == 0 {
            49152
        } else {
            prefs.mcp_port
        };
        let token = prefs.mcp_token.as_deref().unwrap_or("").trim().to_string();
        if !prefs.mcp_enabled {
            mcp::stop_mcp_server(&mut slot);
            return mcp::McpStatus {
                running: false,
                url: format!("http://127.0.0.1:{port}/mcp"),
                port,
                has_token: !token.is_empty(),
                last_error: None,
            };
        }
        mcp::spawn_or_restart_mcp_server(&mut slot, Arc::clone(&self.db), port, token)
    }

    async fn stop_mcp_server(&self) {
        let mut slot = self.mcp_handle.lock().await;
        mcp::stop_mcp_server(&mut slot);
    }
}

fn load_prefs_from_disk(path: &PathBuf) -> UserPrefs {
    if let Ok(raw) = std::fs::read_to_string(path) {
        if let Ok(mut parsed) = serde_json::from_str::<UserPrefs>(&raw) {
            parsed.ensure_migrations_and_defaults();
            return parsed;
        }
    }
    UserPrefs::default()
}

fn paste_last_shortcut_label(prefs: &UserPrefs) -> String {
    prefs
        .shortcuts
        .iter()
        .find(|s| s.action == ShortcutAction::PasteLastText && !s.keys.is_empty())
        .map(|s| s.label.clone())
        .unwrap_or_else(|| "Alt+Shift+Z".to_string())
}

fn schedule_clear_flow_bar_notice(
    app: AppHandle,
    ctrl: Arc<AppController>,
    expected: String,
    secs: u64,
) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
        let cleared = if let Ok(mut guard) = ctrl.shared.lock() {
            if guard.flow_bar_notice.as_deref() == Some(expected.as_str()) {
                guard.flow_bar_notice = None;
                true
            } else {
                false
            }
        } else {
            false
        };
        if cleared {
            ctrl.broadcast_state(&app);
        }
    });
}

fn spawn_kb_index_source(
    ctrl: Arc<AppController>,
    source_type: &'static str,
    source_id: String,
    source_title: String,
    full_text: String,
    created_at: String,
) {
    tauri::async_runtime::spawn(async move {
        let chunks_text: Vec<String> = if source_type == "history" {
            if full_text.trim().is_empty() {
                Vec::new()
            } else {
                vec![full_text.trim().to_string()]
            }
        } else {
            chunk_text_for_kb(&full_text, 1600, 180)
        };
        let initial: Vec<(i32, String, Option<Vec<f32>>)> = chunks_text
            .into_iter()
            .enumerate()
            .map(|(i, s)| (i as i32, s, None))
            .collect();
        let _ = ctrl.db.replace_kb_chunks_for_source(
            source_type,
            &source_id,
            &source_title,
            &initial,
            &created_at,
        );
        if resolve_embedding_model_path(&ctrl.models_dir).is_some() {
            spawn_kb_backfill_embeddings(ctrl);
        }
    });
}

fn spawn_kb_backfill_embeddings(ctrl: Arc<AppController>) {
    if ctrl
        .kb_backfill_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    struct BackfillResetGuard(Arc<AppController>);
    impl Drop for BackfillResetGuard {
        fn drop(&mut self) {
            self.0.kb_backfill_running.store(false, Ordering::SeqCst);
        }
    }
    tauri::async_runtime::spawn(async move {
        let _reset_guard = BackfillResetGuard(Arc::clone(&ctrl));
        if resolve_embedding_model_path(&ctrl.models_dir).is_none() {
            return;
        }
        for _ in 0..10 {
            let db = Arc::clone(&ctrl.db);
            let pending = tokio::task::spawn_blocking(move || {
                db.list_kb_null_embedding_chunks(64).unwrap_or_default()
            })
            .await
            .unwrap_or_default();
            if pending.is_empty() {
                break;
            }
            let mut updated_any = false;
            for (chunk_id, text) in pending {
                if let Ok(vec) = compute_embedding(&ctrl.models_dir, &text, false).await {
                    if !vec.is_empty() {
                        let db_set = Arc::clone(&ctrl.db);
                        if tokio::task::spawn_blocking(move || {
                            db_set.set_kb_chunk_embedding(&chunk_id, &vec).is_ok()
                        })
                        .await
                        .unwrap_or(false)
                        {
                            updated_any = true;
                        }
                    }
                }
            }
            if !updated_any {
                break;
            }
        }
    });
}

fn parse_flexible_datetime(raw: &str) -> Option<chrono::DateTime<Utc>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in ["%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            if let Some(local_dt) = chrono::Local.from_local_datetime(&naive).single() {
                return Some(local_dt.with_timezone(&Utc));
            }
            return Some(chrono::DateTime::<Utc>::from_naive_utc_and_offset(
                naive, Utc,
            ));
        }
    }
    None
}

fn maybe_notify_missing_llm(app: &AppHandle, ctrl: &Arc<AppController>) {
    if !ctrl
        .translation_hint_shown
        .swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        let _ = ctrl.db.push_notification(
            "suggestion",
            "Download an AI model in Settings -> Models to enable translation",
            "Download Qwen3 1.7B or Gemma 3 4B in Settings -> Models (or configure Ollama/BYOK) for offline Live Translate & বাংলা শুদ্ধি.",
        );
        let msg = "Need AI model in Models tab".to_string();
        if let Ok(mut guard) = ctrl.shared.lock() {
            guard.flow_bar_notice = Some(msg.clone());
        }
        ctrl.refresh_stats();
        ctrl.broadcast_state(app);
        schedule_clear_flow_bar_notice(app.clone(), Arc::clone(ctrl), msg, 4);
    }
}

fn schedule_hide_action_chips(app: AppHandle, ctrl: Arc<AppController>, delay_ms: u64) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        let now_ms = Utc::now().timestamp_millis();
        let cleared = if let Ok(mut guard) = ctrl.shared.lock() {
            if let Some(ref ld) = guard.last_dictation {
                if ld.active_chip.is_none() && now_ms >= ld.chips_hidden_until {
                    guard.last_dictation = None;
                    true
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        };
        if cleared {
            ctrl.broadcast_state(&app);
        }
    });
}

// -----------------------------------------------------------------------------
// Dictation Pipeline
// -----------------------------------------------------------------------------

fn ensure_android_mic_permission() -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let perm = local_flow_platform::android::query_android_permission_status();
        if !perm.mic {
            let _ = local_flow_platform::android::request_android_permissions();
            return Err(
                "Microphone permission is required — tap Allow in the prompt, then tap Speak again."
                    .to_string(),
            );
        }
    }
    Ok(())
}

async fn wait_for_cancel(rx: &mut tokio::sync::watch::Receiver<u64>, expected: u64) {
    loop {
        if *rx.borrow() != expected {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

async fn start_dictation_internal(
    app: &AppHandle,
    ctrl: &AppController,
    mode: &str,
) -> Result<(), String> {
    let next_gen = {
        let mut guard = ctrl.shared.lock().map_err(|e| e.to_string())?;
        if !matches!(
            guard.dictation_phase,
            DictationPhase::Idle | DictationPhase::Error(_)
        ) {
            return Ok(());
        }
        let next_gen = ctrl.cancel_in_flight_dictation();
        ctrl.chip_gen.invalidate();
        guard.last_dictation = None;
        if guard
            .flow_bar_notice
            .as_deref()
            .is_some_and(|n| n.starts_with("Mic seems silent"))
        {
            guard.flow_bar_notice = None;
        }
        next_gen
    };
    if let Ok(mut chunk) = ctrl.live_dictation_chunk.lock() {
        *chunk = LiveDictationChunkState {
            gen_ticket: next_gen,
            ..Default::default()
        };
    }
    if let Some(prev_task) = ctrl.live_dictation_task.lock().await.take() {
        prev_task.abort();
    }
    if let Ok(mut target) = ctrl.last_paste_target.lock() {
        *target = None;
    }

    let (prefs, sounds_on, asr_missing) = {
        let guard = ctrl.shared.lock().map_err(|e| e.to_string())?;
        let missing = match &guard.prefs.asr_provider {
            AsrProviderConfig::LocalWhisper { model_id, .. }
                if local_flow_asr::resolve_model_path(&ctrl.models_dir, model_id).is_none() =>
            {
                Some(model_id.clone())
            }
            _ => None,
        };
        (guard.prefs.clone(), guard.prefs.enable_sounds, missing)
    };
    if let Some(model_id) = asr_missing {
        let msg =
            format!("Download speech model '{model_id}' first in Settings -> Offline Models.");
        if let Ok(mut guard) = ctrl.shared.lock() {
            guard.dictation_phase = DictationPhase::Error(msg.clone());
            guard.active_model_ready = false;
        }
        ctrl.broadcast_state(app);
        return Err(msg);
    }

    if let Err(msg) = ensure_android_mic_permission() {
        if let Ok(mut guard) = ctrl.shared.lock() {
            guard.dictation_phase = DictationPhase::Error(msg.clone());
        }
        ctrl.broadcast_state(app);
        return Err(msg);
    }

    let ctx = ctrl.platform.detect_active_context();
    #[cfg(target_os = "android")]
    let session = {
        let _ = &prefs;
        let sess = RecordingSession::new_manual_buffer();
        let pusher = sess.pusher();
        local_flow_platform::android::set_android_audio_sink(Some(move |pcm: &[f32]| {
            pusher.push_mono_16k(pcm);
        }));
        if let Err(e) = local_flow_platform::android::start_android_audio_capture() {
            local_flow_platform::android::set_android_audio_sink::<fn(&[f32])>(None);
            let msg = e.to_string();
            if let Ok(mut guard) = ctrl.shared.lock() {
                guard.dictation_phase = DictationPhase::Error(msg.clone());
            }
            local_flow_platform::android::set_android_overlay_status("error", 0.0, &msg);
            ctrl.broadcast_state(app);
            return Err(msg);
        }
        sess
    };

    #[cfg(not(target_os = "android"))]
    let session = {
        let resolved_device = resolve_audio_device_id(&prefs);
        match RecordingSession::start(resolved_device.as_deref()) {
            Ok(s) => s,
            Err(e) => {
                let msg = e.to_string();
                if let Ok(mut guard) = ctrl.shared.lock() {
                    guard.dictation_phase = DictationPhase::Error(msg.clone());
                }
                ctrl.broadcast_state(app);
                return Err(msg);
            }
        }
    };

    if let Ok(mut rec) = ctrl.recording.lock() {
        *rec = Some(session);
    }

    let next_phase = match mode {
        "ptt" => DictationPhase::RecordingPushToTalk,
        "command" => DictationPhase::RecordingCommand,
        _ => DictationPhase::RecordingHandsFree,
    };

    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.dictation_phase = next_phase;
        guard.active_context = ctx;
        guard.audio_levels = vec![0.1; 16];
    }
    if sounds_on {
        play_chime_async(ChimeKind::DictationStart);
    }
    ctrl.broadcast_state(app);
    Ok(())
}

async fn stop_and_discard_to_idle(app: &AppHandle, ctrl: &AppController) {
    ctrl.cancel_in_flight_dictation();
    ctrl.chip_gen.invalidate();
    if let Ok(mut chunk) = ctrl.live_dictation_chunk.lock() {
        *chunk = LiveDictationChunkState::default();
    }
    if let Some(task) = ctrl.live_dictation_task.lock().await.take() {
        task.abort();
    }
    #[cfg(target_os = "android")]
    {
        local_flow_platform::android::stop_android_audio_capture();
        local_flow_platform::android::set_android_audio_sink::<fn(&[f32])>(None);
        local_flow_platform::android::set_android_overlay_status("idle", 0.0, "");
    }
    if let Ok(mut rec) = ctrl.recording.lock() {
        let _ = rec.take();
    }
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.dictation_phase = DictationPhase::Idle;
        guard.is_translating = false;
    }
    ctrl.broadcast_state(app);
}

async fn stop_and_transcribe_internal(
    app: &AppHandle,
    ctrl: &Arc<AppController>,
) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        local_flow_platform::android::stop_android_audio_capture();
        local_flow_platform::android::set_android_audio_sink::<fn(&[f32])>(None);
    }
    let session = {
        let mut rec = ctrl.recording.lock().map_err(|e| e.to_string())?;
        rec.take()
    };
    let Some(session) = session else {
        return Ok(());
    };

    let was_silent = session.is_mic_silent();
    let gen_ticket = ctrl.dictation_gen.load(Ordering::SeqCst);
    let mut cancel_rx = ctrl.dictation_cancel_rx.clone();
    let is_cancelled = || ctrl.dictation_gen.load(Ordering::SeqCst) != gen_ticket;

    let started = std::time::Instant::now();
    let (was_command, prefs, ctx) = {
        let mut guard = ctrl.shared.lock().map_err(|e| e.to_string())?;
        let is_cmd = matches!(guard.dictation_phase, DictationPhase::RecordingCommand);
        guard.dictation_phase = if was_silent {
            DictationPhase::Idle
        } else {
            DictationPhase::Processing
        };
        (is_cmd, guard.prefs.clone(), guard.active_context.clone())
    };
    if prefs.enable_sounds {
        play_chime_async(ChimeKind::DictationStop);
    }
    if was_silent {
        if let Ok(mut chunk) = ctrl.live_dictation_chunk.lock() {
            *chunk = LiveDictationChunkState::default();
        }
        if let Some(task) = ctrl.live_dictation_task.lock().await.take() {
            task.abort();
        }
        let _ = session.stop_and_take_samples();
        let msg = "Mic seems silent — check input device".to_string();
        if let Ok(mut guard) = ctrl.shared.lock() {
            guard.dictation_phase = DictationPhase::Idle;
            guard.flow_bar_notice = Some(msg.clone());
        }
        ctrl.broadcast_state(app);
        schedule_clear_flow_bar_notice(app.clone(), Arc::clone(ctrl), msg, 5);
        return Ok(());
    }
    ctrl.broadcast_state(app);

    let samples = session.stop_and_take_samples();
    let duration_secs = samples.len() as f64 / 16_000.0;
    let speech_secs = estimate_speech_duration_secs(&samples);

    // Wait briefly for any in-flight pause-chunk transcription matching this dictation so we never
    // re-decode already finished speech clauses.
    if let Some(chunk_handle) = ctrl.live_dictation_task.lock().await.take() {
        tokio::select! {
            _ = chunk_handle => {}
            _ = wait_for_cancel(&mut cancel_rx, gen_ticket) => {
                return Ok(());
            }
        }
    }
    if is_cancelled() {
        return Ok(());
    }

    let (chunk_prefix_text, chunk_prefix_lang, chunk_offset) = ctrl
        .live_dictation_chunk
        .lock()
        .map(|mut ch| {
            if ch.gen_ticket == gen_ticket && ch.transcribed_until <= samples.len() {
                let res = (
                    ch.accumulated_text.clone(),
                    ch.detected_language.clone(),
                    ch.transcribed_until,
                );
                *ch = LiveDictationChunkState::default();
                res
            } else {
                *ch = LiveDictationChunkState::default();
                (String::new(), None, 0)
            }
        })
        .unwrap_or((String::new(), None, 0));

    let dict_terms = ctrl.db.top_dictionary_prompt_terms().unwrap_or_default();
    let asr_opts = build_transcribe_options(&prefs, &ctrl.models_dir);
    let tail_slice = if !was_command && chunk_offset > 0 {
        let overlap_start = chunk_offset.saturating_sub(3_200);
        &samples[overlap_start..]
    } else {
        samples.as_slice()
    };
    let asr_res = tokio::select! {
        res = transcribe_audio_with_options(
            &prefs.asr_provider,
            &ctrl.models_dir,
            tail_slice,
            &prefs.selected_languages,
            &dict_terms,
            asr_opts,
        ) => res,
        _ = wait_for_cancel(&mut cancel_rx, gen_ticket) => {
            return Ok(());
        }
    };
    if is_cancelled() {
        return Ok(());
    }

    let output = match asr_res {
        Ok(mut o) => {
            if !was_command && !chunk_prefix_text.trim().is_empty() {
                o.text = merge_overlapping_transcripts(&chunk_prefix_text, &o.text);
                if o.detected_language.is_none() {
                    o.detected_language = chunk_prefix_lang;
                }
            }
            o
        }
        Err(err) => {
            if is_cancelled() {
                return Ok(());
            }
            if !was_command && !chunk_prefix_text.trim().is_empty() {
                local_flow_asr::TranscriptionOutput {
                    text: chunk_prefix_text,
                    detected_language: chunk_prefix_lang,
                    provider_used: "Local Whisper (Chunked)".to_string(),
                }
            } else {
                if prefs.enable_sounds {
                    play_chime_async(ChimeKind::Error);
                }
                if let Ok(mut guard) = ctrl.shared.lock() {
                    guard.dictation_phase = DictationPhase::Error(err.to_string());
                }
                ctrl.broadcast_state(app);
                return Err(err.to_string());
            }
        }
    };

    if output.text.trim().is_empty() {
        if let Ok(mut guard) = ctrl.shared.lock() {
            guard.dictation_phase = DictationPhase::Idle;
        }
        ctrl.broadcast_state(app);
        return Ok(());
    }

    let mut final_text = String::new();
    let mut command_label: Option<String> = None;
    let mut num_corrected = 0;
    let mut num_dict_rep = 0;
    let mut applied_style = FlowStyle::Formal;
    let mut is_web_search = false;

    if was_command {
        let selected = ctrl.platform.read_selected_text();
        command_label = Some(output.text.clone());
        let cmd_res = tokio::select! {
            res = execute_command_mode(
                &output.text,
                selected.as_deref(),
                prefs.effective_general_provider(),
            ) => res,
            _ = wait_for_cancel(&mut cancel_rx, gen_ticket) => {
                return Ok(());
            }
        };
        if is_cancelled() {
            return Ok(());
        }
        match cmd_res {
            Ok(CommandOutcome::OpenWebSearchUrl(url)) => {
                if url.starts_with("https://") {
                    #[allow(deprecated)]
                    {
                        let _ = tauri_plugin_shell::ShellExt::shell(app).open(&url, None);
                    }
                }
                final_text = output.text.clone();
                is_web_search = true;
            }
            Ok(CommandOutcome::InsertText(txt)) => {
                final_text = txt;
            }
            Err(e) => {
                if let Ok(mut guard) = ctrl.shared.lock() {
                    guard.dictation_phase = DictationPhase::Error(e.to_string());
                }
                ctrl.broadcast_state(app);
                return Err(e.to_string());
            }
        }
    }

    let llm_provider = prefs.effective_general_provider().clone();
    let llm_ready = has_usable_llm(&llm_provider);

    if !was_command {
        let dict_entries = ctrl.db.list_dictionary(None).unwrap_or_default();
        let outcome = if prefs.translate_before_paste {
            tokio::select! {
                res = process_dictation(
                    &output.text,
                    prefs.cleanup_level,
                    prefs.ai_formatting,
                    &dict_entries,
                    &prefs.category_styles,
                    &ctx,
                    prefs.ide_file_tagging,
                    &llm_provider,
                ) => res,
                _ = wait_for_cancel(&mut cancel_rx, gen_ticket) => {
                    return Ok(());
                }
            }
        } else {
            // Instant-paste deterministic path (<2 ms): never block cursor paste on local LLM startup/inference.
            process_dictation_fast(
                &output.text,
                prefs.cleanup_level,
                prefs.ai_formatting,
                &dict_entries,
                &prefs.category_styles,
                &ctx,
                prefs.ide_file_tagging,
            )
        };
        if is_cancelled() {
            return Ok(());
        }
        let _ = ctrl
            .db
            .record_dictionary_usage(&outcome.matched_dictionary_ids);
        num_corrected = outcome.num_words_corrected;
        num_dict_rep = outcome.num_dictionary_replacements;
        applied_style = outcome.applied_style;
        final_text = outcome.formatted_text;
    }

    // Auto-apply matching Transform card when opted in (category override first, then global id).
    if !was_command
        && !is_web_search
        && prefs.transforms_opted_in
        && !final_text.trim().is_empty()
        && llm_ready
    {
        let auto_card = prefs
            .transform_cards
            .iter()
            .find(|c| c.enabled && c.auto_apply_categories.contains(&ctx.category))
            .or_else(|| {
                prefs.auto_apply_transform_id.as_deref().and_then(|aid| {
                    prefs
                        .transform_cards
                        .iter()
                        .find(|c| c.enabled && c.id == aid)
                })
            })
            .cloned();
        if let Some(card) = auto_card {
            let rules = enabled_rule_texts(&card.rules);
            let tr_res = tokio::select! {
                res = run_transform_with_rules(
                    &llm_provider,
                    &card.prompt,
                    &rules,
                    &card.writing_samples,
                    &final_text,
                ) => res,
                _ = wait_for_cancel(&mut cancel_rx, gen_ticket) => {
                    return Ok(());
                }
            };
            if is_cancelled() {
                return Ok(());
            }
            if let Ok(transformed) = tr_res {
                if !transformed.trim().is_empty() {
                    final_text = transformed;
                }
            }
        }
    }

    let detected_lang = output
        .detected_language
        .clone()
        .or_else(|| detect_text_language(&final_text));
    let should_proofread_bn = !is_web_search
        && prefs.proofread_bn_auto
        && (detected_lang.as_deref() == Some("bn") || is_predominantly_bengali(&final_text));
    let should_translate = !is_web_search && prefs.translation_enabled;

    let mut pre_translated_text: Option<String> = None;
    let mut text_to_paste = final_text.clone();

    if prefs.translate_before_paste
        && (should_proofread_bn || should_translate)
        && !final_text.trim().is_empty()
    {
        if !llm_ready {
            maybe_notify_missing_llm(app, ctrl);
        } else {
            if let Ok(mut guard) = ctrl.shared.lock() {
                guard.is_translating = true;
            }
            ctrl.broadcast_state(app);

            let mut working = final_text.clone();
            if should_proofread_bn {
                let pr_res = tokio::select! {
                    res = proofread_bengali_text(&working, &llm_provider) => res,
                    _ = wait_for_cancel(&mut cancel_rx, gen_ticket) => {
                        if let Ok(mut guard) = ctrl.shared.lock() {
                            guard.is_translating = false;
                        }
                        return Ok(());
                    }
                };
                if is_cancelled() {
                    return Ok(());
                }
                if let Ok(proofed) = pr_res {
                    if !proofed.trim().is_empty() {
                        working = proofed;
                        if !should_translate {
                            text_to_paste = working.clone();
                            final_text = working.clone();
                        }
                    }
                }
            }
            if should_translate {
                let tr_res = tokio::select! {
                    res = translate_text(
                        &working,
                        prefs.translation_direction,
                        applied_style,
                        &llm_provider,
                    ) => res,
                    _ = wait_for_cancel(&mut cancel_rx, gen_ticket) => {
                        if let Ok(mut guard) = ctrl.shared.lock() {
                            guard.is_translating = false;
                        }
                        return Ok(());
                    }
                };
                if is_cancelled() {
                    return Ok(());
                }
                if let Ok(tr) = tr_res {
                    if !tr.trim().is_empty() {
                        text_to_paste = tr.clone();
                        pre_translated_text = Some(tr);
                    }
                }
            }
            if let Ok(mut guard) = ctrl.shared.lock() {
                guard.is_translating = false;
            }
        }
    }

    if is_cancelled() {
        return Ok(());
    }

    let is_blocked = ctx.is_sensitive_field || is_app_blocklisted(&ctx, &prefs.app_blocklist);
    if !ctx.is_sensitive_field && !text_to_paste.is_empty() {
        let shift_ins = prefers_shift_insert(&ctx.app_name);
        let _ = ctrl
            .platform
            .paste_text_into_active_app(&text_to_paste, shift_ins);
        if let Ok(mut tgt) = ctrl.last_paste_target.lock() {
            *tgt = Some((ctx.app_name.clone(), ctx.window_title.clone()));
        }
        #[cfg(target_os = "android")]
        {
            local_flow_platform::android::set_android_overlay_status("copied", 0.0, "Copied ✓");
        }
        if prefs.enable_sounds {
            play_chime_async(ChimeKind::Paste);
        }
    }

    let now = Utc::now();
    let id = Uuid::new_v4().to_string();
    let word_count = final_text.split_whitespace().count() as i32;
    let persist_history =
        !matches!(prefs.local_data_policy, LocalDataPolicy::NeverStore) && !is_blocked;
    let wav_blob = if persist_history {
        encode_wav_16k(&samples).ok()
    } else {
        None
    };
    let audio_mime = wav_blob.as_ref().map(|_| "audio/wav".to_string());
    let audio_expires_at = if wav_blob.is_some() && prefs.audio_retention_days > 0 {
        Some(fmt_db_rfc3339(
            now + chrono::Duration::days(prefs.audio_retention_days as i64),
        ))
    } else {
        None
    };
    let item = HistoryItem {
        transcript_entity_id: id.clone(),
        asr_text: output.text,
        formatted_text: final_text.clone(),
        edited_text: None,
        tone_matched_text: None,
        timestamp: now,
        duration_secs,
        speech_duration_secs: speech_secs,
        num_words: word_count,
        app: if ctx.app_name.is_empty() {
            None
        } else {
            Some(ctx.app_name)
        },
        url: ctx.url,
        platform: ctrl.platform.platform_name().to_string(),
        e2e_latency_ms: started.elapsed().as_secs_f64() * 1000.0,
        language: prefs.selected_languages.first().cloned(),
        detected_language: detected_lang.clone(),
        transcript_command: command_label,
        has_reverted_ai: false,
        num_words_corrected: num_corrected,
        num_dictionary_replacements: num_dict_rep,
        is_archived: false,
        has_audio_blob: wav_blob.is_some(),
        feedback: None,
        translated_text: pre_translated_text.clone(),
        is_flagged: false,
        audio_mime,
        audio_expires_at,
    };

    if persist_history {
        let _ = ctrl.db.insert_history(&item, wav_blob.as_deref());
        let _ = ctrl.db.enforce_retention_policy(prefs.local_data_policy);
        let _ = ctrl.db.purge_expired_audio(prefs.audio_retention_days);
        let mut kb_txt = item.formatted_text.clone();
        if let Some(ref tr) = item.translated_text {
            kb_txt.push('\n');
            kb_txt.push_str(tr);
        }
        spawn_kb_index_source(
            Arc::clone(ctrl),
            "history",
            item.transcript_entity_id.clone(),
            item.app.clone().unwrap_or_else(|| "Dictation".to_string()),
            kb_txt,
            item.timestamp.to_rfc3339(),
        );
    }

    // Gentle language-detected nudge when user speaks a language not enabled in Languages.
    let lang_nudge: Option<String> = {
        let has_auto = prefs
            .selected_languages
            .iter()
            .any(|l| l.trim().eq_ignore_ascii_case("auto"));
        if has_auto || is_blocked {
            None
        } else {
            let has_bn = prefs
                .selected_languages
                .iter()
                .any(|l| matches!(l.trim().to_ascii_lowercase().as_str(), "bn" | "ben"));
            let has_en = prefs
                .selected_languages
                .iter()
                .any(|l| matches!(l.trim().to_ascii_lowercase().as_str(), "en" | "eng"));
            match detected_lang.as_deref() {
                Some("bn") | Some("ben") if !has_bn => {
                    Some("Speaking বাংলা? Enable বাংলা in Languages".to_string())
                }
                Some("en") | Some("eng") if !has_en => {
                    Some("Speaking English? Enable EN in Languages".to_string())
                }
                _ => None,
            }
        }
    };

    #[cfg(desktop)]
    let show_chips = !was_command
        && !is_web_search
        && !is_blocked
        && prefs.action_chips_enabled
        && !prefs.action_chips.is_empty()
        && !text_to_paste.trim().is_empty();
    #[cfg(not(desktop))]
    let show_chips = false;

    let mut shown_notice: Option<String> = None;
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.dictation_phase = DictationPhase::Idle;
        if !is_blocked {
            guard.last_transcript_id = Some(id.clone());
            guard.last_transcript_text = Some(text_to_paste.clone());
        }
        if pre_translated_text.is_some() {
            let msg = "🌐 Translated ✓".to_string();
            guard.flow_bar_notice = Some(msg.clone());
            shown_notice = Some(msg);
        } else if let Some(ref nudge) = lang_nudge {
            if guard.flow_bar_notice.is_none() {
                guard.flow_bar_notice = Some(nudge.clone());
                shown_notice = Some(nudge.clone());
            }
        }
        if show_chips {
            ctrl.chip_gen.invalidate();
            ctrl.last_chip_replaced_paste.store(false, Ordering::SeqCst);
            guard.last_dictation = Some(LastDictation {
                history_id: id.clone(),
                original: text_to_paste.clone(),
                current: text_to_paste.clone(),
                previous: None,
                active_chip: None,
                can_undo: false,
                chips_hidden_until: Utc::now().timestamp_millis() + 8_000,
            });
        }
    }
    if show_chips {
        schedule_hide_action_chips(app.clone(), Arc::clone(ctrl), 8_200);
    }
    if let Some(msg) = shown_notice {
        let secs = if msg.starts_with("Speaking ") { 6 } else { 4 };
        schedule_clear_flow_bar_notice(app.clone(), Arc::clone(ctrl), msg, secs);
    }

    let should_medium_llm = !was_command
        && !is_web_search
        && prefs.ai_formatting
        && prefs.cleanup_level == CleanupLevel::Medium;

    if !prefs.translate_before_paste
        && (should_medium_llm || should_proofread_bn || should_translate)
        && !final_text.trim().is_empty()
    {
        if !llm_ready {
            if should_proofread_bn || should_translate {
                maybe_notify_missing_llm(app, ctrl);
            }
            ctrl.refresh_stats();
            ctrl.broadcast_state(app);
            return Ok(());
        }

        let show_translating = should_proofread_bn || should_translate;
        if show_translating {
            if let Ok(mut guard) = ctrl.shared.lock() {
                guard.is_translating = true;
            }
        }
        ctrl.broadcast_state(app);

        let app_bg = app.clone();
        let ctrl_bg = Arc::clone(ctrl);
        let hist_id = id;
        let orig_text = final_text;
        let dir = prefs.translation_direction;
        let paste_label = paste_last_shortcut_label(&prefs);

        tauri::async_runtime::spawn(async move {
            let mut working = orig_text.clone();
            if should_medium_llm {
                if let Some(polished) =
                    refine_dictation_with_llm(&working, applied_style, &llm_provider).await
                {
                    working = polished;
                }
            }
            if should_proofread_bn {
                if let Ok(proofed) = proofread_bengali_text(&working, &llm_provider).await {
                    if !proofed.trim().is_empty() {
                        working = proofed;
                    }
                }
            }

            let still_current = ctrl_bg.dictation_gen.load(Ordering::SeqCst) == gen_ticket;
            let mut notice_msg: Option<String> = None;
            if should_translate {
                if let Ok(tr) = translate_text(&working, dir, applied_style, &llm_provider).await {
                    if !tr.trim().is_empty() {
                        if persist_history {
                            let _ = ctrl_bg.db.update_history_translation(&hist_id, &tr);
                            if working != orig_text {
                                let _ = ctrl_bg.db.update_history_text(&hist_id, &working);
                            }
                        }
                        if still_current && !is_blocked {
                            let msg = format!("Translated ✓ — {paste_label}");
                            if let Ok(mut guard) = ctrl_bg.shared.lock() {
                                guard.last_transcript_text = Some(tr.clone());
                                guard.flow_bar_notice = Some(msg.clone());
                                if let Some(ref mut ld) = guard.last_dictation {
                                    if ld.history_id == hist_id
                                        && ld.active_chip.is_none()
                                        && !ld.can_undo
                                    {
                                        ld.current = tr;
                                    }
                                }
                            }
                            notice_msg = Some(msg);
                        }
                    }
                }
            } else if working != orig_text {
                if persist_history {
                    let _ = ctrl_bg.db.update_history_text(&hist_id, &working);
                }
                if still_current && !is_blocked {
                    let tag = if should_proofread_bn {
                        "বাংলা শুদ্ধি ✓"
                    } else {
                        "Polished ✓"
                    };
                    let msg = format!("{tag} — {paste_label}");
                    if let Ok(mut guard) = ctrl_bg.shared.lock() {
                        guard.last_transcript_text = Some(working.clone());
                        guard.flow_bar_notice = Some(msg.clone());
                        if let Some(ref mut ld) = guard.last_dictation {
                            if ld.history_id == hist_id && ld.active_chip.is_none() && !ld.can_undo
                            {
                                ld.current = working;
                            }
                        }
                    }
                    notice_msg = Some(msg);
                }
            }

            if let Ok(mut guard) = ctrl_bg.shared.lock() {
                guard.is_translating = false;
            }
            ctrl_bg.refresh_stats();
            ctrl_bg.broadcast_state(&app_bg);
            if let Some(msg) = notice_msg {
                schedule_clear_flow_bar_notice(app_bg, ctrl_bg, msg, 5);
            }
        });
        return Ok(());
    }

    ctrl.refresh_stats();
    ctrl.broadcast_state(app);
    Ok(())
}

// -----------------------------------------------------------------------------
// Tauri IPC Commands
// -----------------------------------------------------------------------------

#[tauri::command]
fn get_shared_state(ctrl: State<'_, Arc<AppController>>) -> Result<SharedAppState, String> {
    ctrl.refresh_stats();
    ctrl.shared
        .lock()
        .map(|g| g.clone())
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn update_prefs(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    prefs: UserPrefs,
) -> Result<(), String> {
    ctrl.save_prefs_to_disk(&prefs);
    if let Ok(mut sm) = ctrl.shortcut_sm.lock() {
        sm.update_all_bindings(&prefs.shortcuts, prefs.triple_tap_notetaker);
    }
    set_ctrl_win_swallow_enabled(shortcut_uses_ctrl_win(&prefs.shortcuts));
    let ready = ctrl.is_configured_asr_ready(&prefs);
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.prefs = prefs.clone();
        guard.active_model_ready = ready;
    }
    ctrl.refresh_stats();
    ctrl.broadcast_state(&app);
    spawn_model_prewarm(ctrl.models_dir.clone(), prefs);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
async fn start_dictation(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    mode: String,
) -> Result<(), String> {
    start_dictation_internal(&app, &ctrl, &mode).await
}

#[tauri::command]
async fn stop_and_transcribe(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
) -> Result<(), String> {
    stop_and_transcribe_internal(&app, &ctrl).await
}

#[tauri::command]
fn cancel_dictation(app: AppHandle, ctrl: State<'_, Arc<AppController>>) -> Result<(), String> {
    ctrl.cancel_in_flight_dictation();
    ctrl.chip_gen.invalidate();
    #[cfg(target_os = "android")]
    {
        local_flow_platform::android::stop_android_audio_capture();
        local_flow_platform::android::set_android_audio_sink::<fn(&[f32])>(None);
        local_flow_platform::android::set_android_overlay_status("idle", 0.0, "");
    }
    if let Ok(mut rec) = ctrl.recording.lock() {
        let _ = rec.take();
    }
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.dictation_phase = DictationPhase::Idle;
        guard.is_translating = false;
    }
    ctrl.broadcast_state(&app);
    Ok(())
}

#[tauri::command]
fn dismiss_flow_bar_notice(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
) -> Result<(), String> {
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.flow_bar_notice = None;
    }
    ctrl.broadcast_state(&app);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
fn run_action_chip(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    chip: String,
) -> Result<(), String> {
    let (history_id, input_text, app_name, provider, can_persist) = {
        let mut guard = ctrl.shared.lock().map_err(|e| e.to_string())?;
        let app_name = guard.active_context.app_name.clone();
        let provider = guard.prefs.effective_general_provider().clone();
        let can_persist = !matches!(guard.prefs.local_data_policy, LocalDataPolicy::NeverStore);
        let Some(ref mut ld) = guard.last_dictation else {
            return Ok(());
        };
        let hid = ld.history_id.clone();
        let input = ld.current.clone();
        ld.active_chip = Some(chip.clone());
        ld.chips_hidden_until = Utc::now().timestamp_millis() + 12_000;
        (hid, input, app_name, provider, can_persist)
    };

    let ticket = ctrl.chip_gen.next_ticket();
    ctrl.broadcast_state(&app);

    let is_extract_todos = chip.trim().eq_ignore_ascii_case("Extract todos");
    let app_bg = app.clone();
    let ctrl_bg = Arc::clone(&ctrl);
    tauri::async_runtime::spawn(async move {
        let res = run_post_dictation_chip(&chip, &input_text, &provider).await;
        if !ctrl_bg.chip_gen.is_current(ticket) {
            return;
        }
        match res {
            Ok(updated) if !updated.trim().is_empty() => {
                let mut notice_msg: Option<String> = None;
                if is_extract_todos {
                    let now = Utc::now();
                    let mut inserted = 0usize;
                    let mut seen_titles = HashSet::new();
                    for line in updated.lines() {
                        let trimmed = line.trim();
                        let rest = trimmed
                            .strip_prefix("- [ ] ")
                            .or_else(|| trimmed.strip_prefix("* [ ] "))
                            .or_else(|| trimmed.strip_prefix("- "));
                        let Some(raw_todo) = rest else {
                            continue;
                        };
                        let (clean, parsed_due) = parse_action_item_with_due_local(raw_todo);
                        let key = clean.to_lowercase();
                        if clean.len() >= 3 && seen_titles.insert(key) {
                            if ctrl_bg
                                .db
                                .upsert_todo(&TodoItem {
                                    id: Uuid::new_v4().to_string(),
                                    meeting_id: None,
                                    title: clean.chars().take(160).collect(),
                                    status: "open".to_string(),
                                    sort_order: 0,
                                    created_at: now,
                                    modified_at: now,
                                    due_at: parsed_due,
                                    remind_at: parsed_due,
                                    fired_at: None,
                                    assignee_contact_id: None,
                                    priority: None,
                                })
                                .is_ok()
                            {
                                inserted += 1;
                            }
                        }
                    }
                    if can_persist {
                        let _ = ctrl_bg.db.update_history_text(&history_id, &updated);
                    }
                    ctrl_bg
                        .last_chip_replaced_paste
                        .store(false, Ordering::SeqCst);
                    notice_msg = Some(if inserted > 0 {
                        format!("Added {inserted} todo(s) ✓")
                    } else {
                        "No actionable todos found".to_string()
                    });
                } else {
                    if can_persist {
                        let _ = ctrl_bg.db.update_history_text(&history_id, &updated);
                    }
                    let shift_ins = prefers_shift_insert(&app_name);
                    let paste_target = ctrl_bg
                        .last_paste_target
                        .lock()
                        .ok()
                        .and_then(|g| g.clone());
                    let current_ctx = ctrl_bg.platform.detect_active_context();
                    let target_matches = paste_target.as_ref().is_some_and(|(a, t)| {
                        !a.is_empty()
                            && current_ctx.app_name == *a
                            && current_ctx.window_title == *t
                    });
                    if target_matches {
                        #[cfg(desktop)]
                        {
                            let _ = tokio::task::spawn_blocking(send_ctrl_z_best_effort).await;
                            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
                        }
                        let _ = ctrl_bg
                            .platform
                            .paste_text_into_active_app(&updated, shift_ins);
                        ctrl_bg
                            .last_chip_replaced_paste
                            .store(true, Ordering::SeqCst);
                    } else {
                        let _ = ctrl_bg.platform.copy_text_to_clipboard(&updated);
                        ctrl_bg
                            .last_chip_replaced_paste
                            .store(false, Ordering::SeqCst);
                        notice_msg = Some("Copied refined text (window changed)".to_string());
                    }
                }

                if let Ok(mut guard) = ctrl_bg.shared.lock() {
                    if let Some(ref mut ld) = guard.last_dictation {
                        ld.previous = Some(ld.current.clone());
                        ld.current = updated.clone();
                        ld.can_undo = !is_extract_todos;
                        ld.active_chip = None;
                        ld.chips_hidden_until = Utc::now().timestamp_millis() + 8_000;
                    }
                    if !is_extract_todos {
                        guard.last_transcript_text = Some(updated.clone());
                    }
                    if let Some(ref m) = notice_msg {
                        guard.flow_bar_notice = Some(m.clone());
                    }
                }
                ctrl_bg.broadcast_state(&app_bg);
                if let Some(m) = notice_msg {
                    schedule_clear_flow_bar_notice(app_bg.clone(), Arc::clone(&ctrl_bg), m, 4);
                }
                schedule_hide_action_chips(app_bg, ctrl_bg, 8_200);
            }
            Ok(_) => {
                if let Ok(mut guard) = ctrl_bg.shared.lock() {
                    if let Some(ref mut ld) = guard.last_dictation {
                        ld.active_chip = None;
                        ld.chips_hidden_until = Utc::now().timestamp_millis() + 8_000;
                    }
                }
                ctrl_bg.broadcast_state(&app_bg);
                schedule_hide_action_chips(app_bg, ctrl_bg, 8_200);
            }
            Err(err) => {
                if let Ok(mut guard) = ctrl_bg.shared.lock() {
                    if let Some(ref mut ld) = guard.last_dictation {
                        ld.active_chip = None;
                        ld.chips_hidden_until = Utc::now().timestamp_millis() + 5_000;
                    }
                }
                if !has_usable_llm(&provider) {
                    maybe_notify_missing_llm(&app_bg, &ctrl_bg);
                } else {
                    let msg = format!("{}", err);
                    if let Ok(mut guard) = ctrl_bg.shared.lock() {
                        guard.flow_bar_notice = Some(msg.clone());
                    }
                    ctrl_bg.broadcast_state(&app_bg);
                    schedule_clear_flow_bar_notice(app_bg.clone(), Arc::clone(&ctrl_bg), msg, 4);
                }
            }
        }
    });
    Ok(())
}

#[tauri::command]
fn undo_action_chip(app: AppHandle, ctrl: State<'_, Arc<AppController>>) -> Result<(), String> {
    ctrl.chip_gen.invalidate();
    let (history_id, restored, app_name, can_persist) = {
        let mut guard = ctrl.shared.lock().map_err(|e| e.to_string())?;
        let app_name = guard.active_context.app_name.clone();
        let can_persist = !matches!(guard.prefs.local_data_policy, LocalDataPolicy::NeverStore);
        let Some(ref mut ld) = guard.last_dictation else {
            return Ok(());
        };
        let hid = ld.history_id.clone();
        let target = ld.previous.take().unwrap_or_else(|| ld.original.clone());
        ld.current = target.clone();
        ld.can_undo = false;
        ld.active_chip = None;
        ld.chips_hidden_until = Utc::now().timestamp_millis() + 8_000;
        guard.last_transcript_text = Some(target.clone());
        (hid, target, app_name, can_persist)
    };
    if can_persist {
        let _ = ctrl.db.update_history_text(&history_id, &restored);
    }
    let replaced = ctrl.last_chip_replaced_paste.swap(false, Ordering::SeqCst);
    ctrl.broadcast_state(&app);
    let app_bg = app.clone();
    let ctrl_bg = Arc::clone(&ctrl);
    tauri::async_runtime::spawn(async move {
        let paste_target = ctrl_bg
            .last_paste_target
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let current_ctx = ctrl_bg.platform.detect_active_context();
        let target_matches = paste_target.as_ref().is_some_and(|(a, t)| {
            !a.is_empty() && current_ctx.app_name == *a && current_ctx.window_title == *t
        });
        if replaced && target_matches {
            #[cfg(desktop)]
            {
                let _ = tokio::task::spawn_blocking(send_ctrl_z_best_effort).await;
                tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            }
            let _ = ctrl_bg
                .platform
                .paste_text_into_active_app(&restored, prefers_shift_insert(&app_name));
        } else {
            let _ = ctrl_bg.platform.copy_text_to_clipboard(&restored);
        }
        schedule_hide_action_chips(app_bg, ctrl_bg, 8_200);
    });
    Ok(())
}

#[tauri::command]
fn dismiss_action_chips(app: AppHandle, ctrl: State<'_, Arc<AppController>>) -> Result<(), String> {
    ctrl.chip_gen.invalidate();
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.last_dictation = None;
    }
    ctrl.broadcast_state(&app);
    Ok(())
}

#[tauri::command]
fn list_history(ctrl: State<'_, Arc<AppController>>) -> Result<Vec<HistoryItem>, String> {
    ctrl.db.list_history(200, 0).map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn get_history_audio(
    ctrl: State<'_, Arc<AppController>>,
    id: String,
) -> Result<Option<String>, String> {
    let Some(bytes) = ctrl.db.get_history_audio(&id).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let mime = detect_audio_mime(&bytes);
    Ok(Some(format!(
        "data:{mime};base64,{}",
        encode_base64(&bytes)
    )))
}

#[tauri::command(rename_all = "snake_case")]
fn toggle_flag_history(
    ctrl: State<'_, Arc<AppController>>,
    id: String,
    flagged: bool,
) -> Result<Option<HistoryItem>, String> {
    ctrl.db
        .toggle_flag_history(&id, flagged)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn toggle_revert_ai(
    ctrl: State<'_, Arc<AppController>>,
    id: String,
    reverted: bool,
) -> Result<Option<HistoryItem>, String> {
    ctrl.db
        .toggle_revert_ai(&id, reverted)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn delete_history_item(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    id: String,
) -> Result<(), String> {
    ctrl.db
        .delete_history_item(&id)
        .map_err(|e| e.to_string())?;
    ctrl.refresh_stats();
    ctrl.broadcast_state(&app);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
async fn retry_history_audio(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    id: String,
) -> Result<(), String> {
    let Some(wav_bytes) = ctrl.db.get_history_audio(&id).map_err(|e| e.to_string())? else {
        return Err("No saved audio found for this dictation".to_string());
    };
    let samples = decode_wav_16k_to_f32(&wav_bytes).map_err(|e| e.to_string())?;
    let (prefs, ctx) = {
        let guard = ctrl.shared.lock().map_err(|e| e.to_string())?;
        (guard.prefs.clone(), guard.active_context.clone())
    };
    let dict_terms = ctrl.db.top_dictionary_prompt_terms().unwrap_or_default();
    let asr_opts = build_transcribe_options(&prefs, &ctrl.models_dir);
    let out = transcribe_audio_with_options(
        &prefs.asr_provider,
        &ctrl.models_dir,
        &samples,
        &prefs.selected_languages,
        &dict_terms,
        asr_opts,
    )
    .await
    .map_err(|e| e.to_string())?;

    let dict_entries = ctrl.db.list_dictionary(None).unwrap_or_default();
    let outcome = process_dictation(
        &out.text,
        prefs.cleanup_level,
        prefs.ai_formatting,
        &dict_entries,
        &prefs.category_styles,
        &ctx,
        prefs.ide_file_tagging,
        prefs.effective_general_provider(),
    )
    .await;
    let _ = ctrl
        .db
        .record_dictionary_usage(&outcome.matched_dictionary_ids);
    let updated_text = outcome.formatted_text;
    let updated_item = ctrl
        .db
        .update_history_text(&id, &updated_text)
        .map_err(|e| e.to_string())?;
    if let Some(item) = updated_item {
        let mut kb_txt = updated_text.clone();
        if let Some(ref tr) = item.translated_text {
            kb_txt.push('\n');
            kb_txt.push_str(tr);
        }
        spawn_kb_index_source(
            Arc::clone(&ctrl),
            "history",
            item.transcript_entity_id,
            item.app.unwrap_or_else(|| "Dictation".to_string()),
            kb_txt,
            item.timestamp.to_rfc3339(),
        );
    }
    ctrl.db
        .push_notification("suggestion", "Retry Complete", &updated_text)
        .map_err(|e| e.to_string())?;
    let _ = app.emit("local-flow://history-updated", &id);
    ctrl.refresh_stats();
    ctrl.broadcast_state(&app);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
fn copy_text(ctrl: State<'_, Arc<AppController>>, text: String) -> Result<(), String> {
    ctrl.platform
        .copy_text_to_clipboard(&text)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn list_dictionary(
    ctrl: State<'_, Arc<AppController>>,
    is_snippet: Option<bool>,
) -> Result<Vec<DictionaryEntry>, String> {
    ctrl.db
        .list_dictionary(is_snippet)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn upsert_dictionary_entry(
    ctrl: State<'_, Arc<AppController>>,
    phrase: String,
    replacement: Option<String>,
    is_snippet: bool,
) -> Result<DictionaryEntry, String> {
    ctrl.db
        .upsert_dictionary_entry(&phrase, replacement.as_deref(), None, is_snippet, "manual")
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn update_dictionary_entry(
    ctrl: State<'_, Arc<AppController>>,
    entry: DictionaryEntry,
) -> Result<Option<DictionaryEntry>, String> {
    let updated = ctrl
        .db
        .update_dictionary_entry(
            &entry.id,
            &entry.phrase,
            entry.replacement.as_deref(),
            entry.replacement_html.as_deref(),
            entry.case_sensitive,
            entry.whole_word,
            entry.category.as_deref(),
        )
        .map_err(|e| e.to_string())?;
    if let Some(ref cur) = updated {
        if cur.is_starred != entry.is_starred {
            return ctrl
                .db
                .toggle_star_dictionary(&cur.id, entry.is_starred)
                .map_err(|e| e.to_string());
        }
    }
    Ok(updated)
}

#[tauri::command(rename_all = "snake_case")]
fn toggle_star_dictionary(
    ctrl: State<'_, Arc<AppController>>,
    id: String,
    starred: bool,
) -> Result<Option<DictionaryEntry>, String> {
    ctrl.db
        .toggle_star_dictionary(&id, starred)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn bulk_delete_dictionary(
    ctrl: State<'_, Arc<AppController>>,
    ids: Vec<String>,
) -> Result<usize, String> {
    ctrl.db
        .bulk_delete_dictionary(&ids)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn export_dictionary_csv(
    ctrl: State<'_, Arc<AppController>>,
    is_snippet: Option<bool>,
) -> Result<String, String> {
    ctrl.db
        .export_dictionary_csv(is_snippet)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn list_dictionary_suggestions(
    ctrl: State<'_, Arc<AppController>>,
    status: Option<String>,
) -> Result<Vec<DictionarySuggestion>, String> {
    ctrl.db
        .list_dictionary_suggestions(status.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn accept_dictionary_suggestion(
    ctrl: State<'_, Arc<AppController>>,
    id: String,
) -> Result<Option<DictionaryEntry>, String> {
    ctrl.db
        .accept_dictionary_suggestion(&id)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn dismiss_dictionary_suggestion(
    ctrl: State<'_, Arc<AppController>>,
    id: String,
) -> Result<bool, String> {
    ctrl.db
        .dismiss_dictionary_suggestion(&id)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn delete_dictionary_entry(ctrl: State<'_, Arc<AppController>>, id: String) -> Result<(), String> {
    ctrl.db
        .delete_dictionary_entry(&id)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn import_dictionary_csv(
    ctrl: State<'_, Arc<AppController>>,
    csv_text: String,
) -> Result<usize, String> {
    ctrl.db
        .import_dictionary_csv(&csv_text)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_notes(ctrl: State<'_, Arc<AppController>>) -> Result<Vec<NoteItem>, String> {
    ctrl.db.list_notes().map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn upsert_note(
    ctrl: State<'_, Arc<AppController>>,
    note: NoteItem,
    save_version_source: Option<String>,
) -> Result<(), String> {
    ctrl.db
        .upsert_note(&note, save_version_source.as_deref())
        .map_err(|e| e.to_string())?;
    if note.is_deleted {
        let _ = ctrl.db.soft_delete_kb_source("note", &note.id);
    } else {
        let full = format!("{}\n\n{}", note.title, note.content);
        spawn_kb_index_source(
            Arc::clone(&ctrl),
            "note",
            note.id,
            note.title,
            full,
            note.modified_at.to_rfc3339(),
        );
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
fn delete_note(ctrl: State<'_, Arc<AppController>>, id: String) -> Result<bool, String> {
    ctrl.db.delete_note(&id).map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn list_note_versions(
    ctrl: State<'_, Arc<AppController>>,
    note_id: String,
) -> Result<Vec<NoteVersion>, String> {
    ctrl.db
        .list_note_versions(&note_id)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
async fn run_transform_card(
    ctrl: State<'_, Arc<AppController>>,
    card_id: String,
    input_text: String,
) -> Result<String, String> {
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    let card = prefs
        .transform_cards
        .iter()
        .find(|c| c.id == card_id)
        .cloned()
        .ok_or_else(|| "Transform card not found".to_string())?;
    let rules = enabled_rule_texts(&card.rules);
    run_transform_with_rules(
        prefs.effective_general_provider(),
        &card.prompt,
        &rules,
        &card.writing_samples,
        &input_text,
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
async fn run_transform_with_rules_cmd(
    ctrl: State<'_, Arc<AppController>>,
    prompt: String,
    rules: Vec<String>,
    writing_samples: Vec<String>,
    input_text: String,
) -> Result<String, String> {
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    run_transform_with_rules(
        prefs.effective_general_provider(),
        &prompt,
        &rules,
        &writing_samples,
        &input_text,
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
async fn run_custom_prompt_on_text(
    ctrl: State<'_, Arc<AppController>>,
    instruction: String,
    input_text: String,
) -> Result<String, String> {
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    run_transform_with_rules(
        prefs.effective_general_provider(),
        &instruction,
        &[],
        &[],
        &input_text,
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_meetings(ctrl: State<'_, Arc<AppController>>) -> Result<Vec<MeetingItem>, String> {
    ctrl.db.list_meetings().map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn delete_meeting(ctrl: State<'_, Arc<AppController>>, id: String) -> Result<(), String> {
    if let Ok(Some(audio_path)) = ctrl.db.get_meeting_audio_path(&id) {
        if !audio_path.trim().is_empty() {
            let _ = std::fs::remove_file(&audio_path);
        }
        let _ = ctrl.db.set_meeting_audio_path(&id, None);
    }
    ctrl.db.soft_delete_meeting(&id).map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn assign_meeting_folder(
    ctrl: State<'_, Arc<AppController>>,
    id: String,
    folder_id: Option<String>,
) -> Result<(), String> {
    ctrl.db
        .assign_meeting_folder(&id, folder_id.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_folders(ctrl: State<'_, Arc<AppController>>) -> Result<Vec<FolderItem>, String> {
    ctrl.db.list_folders().map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn create_folder(
    ctrl: State<'_, Arc<AppController>>,
    name: String,
    description: String,
) -> Result<FolderItem, String> {
    ctrl.db
        .upsert_folder(&Uuid::new_v4().to_string(), &name, &description)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_todos(ctrl: State<'_, Arc<AppController>>) -> Result<Vec<TodoItem>, String> {
    ctrl.db.list_todos(None).map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn toggle_todo(ctrl: State<'_, Arc<AppController>>, id: String, done: bool) -> Result<(), String> {
    ctrl.db
        .toggle_todo_status(&id, done)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn delete_todo(ctrl: State<'_, Arc<AppController>>, id: String) -> Result<(), String> {
    ctrl.db.delete_todo(&id).map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn add_todo(
    ctrl: State<'_, Arc<AppController>>,
    meeting_id: Option<String>,
    title: String,
    due_at: Option<String>,
    remind_at: Option<String>,
) -> Result<(), String> {
    let now = Utc::now();
    let (clean_title, parsed_due) = parse_action_item_with_due_local(&title);
    let final_due = due_at
        .as_deref()
        .and_then(parse_flexible_datetime)
        .or(parsed_due);
    let final_rem = remind_at.as_deref().and_then(parse_flexible_datetime);
    ctrl.db
        .upsert_todo(&TodoItem {
            id: Uuid::new_v4().to_string(),
            meeting_id,
            title: clean_title,
            status: "open".into(),
            sort_order: 0,
            created_at: now,
            modified_at: now,
            due_at: final_due,
            remind_at: final_rem,
            fired_at: None,
            assignee_contact_id: None,
            priority: None,
        })
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn update_todo_schedule(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    id: String,
    due_at: Option<String>,
    remind_at: Option<String>,
) -> Result<(), String> {
    let due_dt = due_at.as_deref().and_then(parse_flexible_datetime);
    let rem_dt = remind_at.as_deref().and_then(parse_flexible_datetime);
    ctrl.db
        .update_todo_schedule(&id, due_dt, rem_dt)
        .map_err(|e| e.to_string())?;
    ctrl.broadcast_state(&app);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
fn list_upcoming_todos(
    ctrl: State<'_, Arc<AppController>>,
    days: Option<i64>,
) -> Result<Vec<(TodoItem, String)>, String> {
    ctrl.db
        .list_upcoming_todos(Utc::now(), days.unwrap_or(7).clamp(1, 30))
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn export_meeting_ics(
    ctrl: State<'_, Arc<AppController>>,
    meeting_id: String,
) -> Result<(String, String), String> {
    let meetings = ctrl.db.list_meetings().map_err(|e| e.to_string())?;
    let title = meetings
        .iter()
        .find(|m| m.id == meeting_id)
        .map(|m| m.title.clone())
        .unwrap_or_else(|| "Local Flow Meeting".to_string());
    let todos = ctrl
        .db
        .list_todos(Some(&meeting_id))
        .map_err(|e| e.to_string())?;
    let ics = generate_meeting_ics(&title, &meeting_id, &todos, Utc::now());

    let slug: String = title
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(36)
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    let file_name = format!(
        "{}-action-items.ics",
        if slug.is_empty() { "local-flow" } else { &slug }
    );
    let downloads_dir = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|h| std::path::PathBuf::from(h).join("Downloads"))
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    let dest = downloads_dir.join(&file_name);
    let saved_path = match std::fs::write(&dest, ics.as_bytes()) {
        Ok(()) => dest.display().to_string(),
        Err(_) => file_name,
    };
    Ok((saved_path, ics))
}

#[tauri::command]
fn list_audio_devices() -> Vec<AudioInputDevice> {
    list_input_devices()
}

#[tauri::command(rename_all = "snake_case")]
fn save_overlay_position(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    x: i32,
    y: i32,
) -> Result<(), String> {
    if let Ok(mut pre) = ctrl.overlay_pre_chip_pos.lock() {
        *pre = None;
    }
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.prefs.overlay_pos_x = Some(x);
        guard.prefs.overlay_pos_y = Some(y);
        ctrl.save_prefs_to_disk(&guard.prefs);
    }
    ctrl.broadcast_state(&app);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
fn validate_shortcut_cmd(
    action: String,
    binding: String,
    existing: Vec<ShortcutEntry>,
) -> Result<String, String> {
    let parsed_action = parse_shortcut_action(&action)?;
    let canonical =
        validate_shortcut_binding(parsed_action, &binding).map_err(|e| e.to_string())?;
    let baseline_warnings: HashSet<String> =
        detect_shortcut_conflicts(&existing).into_iter().collect();
    let mut candidate = existing;
    if let Some(entry) = candidate.iter_mut().find(|e| e.action == parsed_action) {
        let mut all = entry.all_bindings();
        if !all.iter().any(|b| b.eq_ignore_ascii_case(&canonical)) {
            all.push(canonical.clone());
        }
        entry.set_bindings(all);
    } else {
        let mut entry = ShortcutEntry {
            action: parsed_action,
            label: String::new(),
            keys: Vec::new(),
            extra_bindings: Vec::new(),
        };
        entry.set_bindings(vec![canonical.clone()]);
        candidate.push(entry);
    }
    let new_warnings: Vec<String> = detect_shortcut_conflicts(&candidate)
        .into_iter()
        .filter(|w| !baseline_warnings.contains(w))
        .collect();
    if !new_warnings.is_empty() {
        return Err(new_warnings.join("; "));
    }
    Ok(canonical)
}

#[tauri::command]
fn get_cloud_ai_presets() -> Vec<AiProfileConfig> {
    recommended_cloud_presets()
}

#[tauri::command]
async fn regenerate_mcp_token(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
) -> Result<String, String> {
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let updated_prefs = {
        let mut guard = ctrl.shared.lock().map_err(|e| e.to_string())?;
        guard.prefs.mcp_token = Some(token.clone());
        ctrl.save_prefs_to_disk(&guard.prefs);
        guard.prefs.clone()
    };
    if updated_prefs.mcp_enabled {
        let _ = ctrl.sync_mcp_server(&updated_prefs).await;
    }
    ctrl.broadcast_state(&app);
    Ok(token)
}

#[tauri::command(rename_all = "snake_case")]
fn get_usage_stats_range(
    ctrl: State<'_, Arc<AppController>>,
    range: String,
) -> Result<UsageStats, String> {
    let parsed_range = match range.trim().to_ascii_lowercase().as_str() {
        "90d" | "90" | "days90" | "days_90" => InsightsRange::Days90,
        _ => InsightsRange::Days28,
    };
    let baseline = ctrl
        .shared
        .lock()
        .map(|g| g.prefs.typing_baseline_wpm)
        .unwrap_or(45);
    ctrl.db
        .compute_usage_stats_with_range(Utc::now(), parsed_range, baseline)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn set_active_style(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    category: AppCategory,
    style: FlowStyle,
) -> Result<(), String> {
    let tab: StyleTab = category.into();
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.prefs.category_styles.insert(tab, style);
        ctrl.save_prefs_to_disk(&guard.prefs);
    }
    ctrl.broadcast_state(&app);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
fn start_meeting_recording(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    source: Option<NotetakerCaptureSource>,
    folder_id: Option<String>,
    title: Option<String>,
    audio_language: Option<String>,
    summary_language: Option<String>,
) -> Result<(), String> {
    if ctrl
        .meeting_recording
        .lock()
        .map_err(|e| e.to_string())?
        .is_some()
    {
        return Err("A meeting recording is already in progress.".to_string());
    }
    ensure_android_mic_permission()?;
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    let capture_source = source.unwrap_or(prefs.notetaker_capture_source);
    #[cfg(target_os = "android")]
    let session = {
        if matches!(capture_source, NotetakerCaptureSource::SystemOnly) {
            return Err(
                "System-only loopback isn't supported on Android; use Import Video/Audio or Mic + Note."
                    .to_string(),
            );
        }
        let sess = RecordingSession::new_manual_buffer();
        let pusher = sess.pusher();
        local_flow_platform::android::set_android_audio_sink(Some(move |pcm: &[f32]| {
            pusher.push_mono_16k(pcm);
        }));
        if let Err(e) = local_flow_platform::android::start_android_audio_capture() {
            local_flow_platform::android::set_android_audio_sink::<fn(&[f32])>(None);
            return Err(e.to_string());
        }
        sess
    };

    #[cfg(not(target_os = "android"))]
    let session = {
        let resolved_device = resolve_audio_device_id(&prefs);
        RecordingSession::start_with_source(resolved_device.as_deref(), capture_source)
            .map_err(|e| e.to_string())?
    };
    let meeting_id = Uuid::new_v4().to_string();
    let now = Utc::now();
    let source_label = match capture_source {
        NotetakerCaptureSource::MicAndSystem => "You + System/Video",
        NotetakerCaptureSource::SystemOnly => "Video/System Audio",
        NotetakerCaptureSource::MicOnly => "You (Mic)",
    };
    let persist_meeting = !matches!(prefs.local_data_policy, LocalDataPolicy::NeverStore);
    if persist_meeting {
        ctrl.db
            .upsert_meeting(&MeetingItem {
                id: meeting_id.clone(),
                title: title
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| format!("Note {}", now.format("%b %d, %H:%M"))),
                created_at: now,
                modified_at: now,
                ended_at: None,
                recorded_ms: 0,
                notes: String::new(),
                summary: String::new(),
                transcript: Vec::new(),
                participant_names: vec![source_label.into()],
                calendar_event_id: None,
                folder_id,
                is_deleted: false,
                decisions_md: None,
                discussed_md: None,
                summary_language: summary_language.clone(),
                import_source: Some("live".to_string()),
                has_audio_blob: false,
            })
            .map_err(|e| e.to_string())?;
    }

    let live_ticket = ctrl
        .live_gen
        .fetch_add(1, Ordering::SeqCst)
        .saturating_add(1);
    let live_audio_lang = audio_language.clone();
    if let Ok(mut mr) = ctrl.meeting_recording.lock() {
        *mr = Some(ActiveMeetingCapture {
            meeting_id: meeting_id.clone(),
            session,
            audio_language,
            summary_language,
            live_ticket,
        });
    }
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.meeting_phase = MeetingPhase::Recording {
            meeting_id: meeting_id.clone(),
            started_at: now,
            elapsed_secs: 0,
        };
    }

    // Live streaming meeting transcript worker (~12s incremental chunks, guarded by live_gen).
    if prefs.live_transcript_enabled {
        let ctrl_live = Arc::clone(&ctrl);
        let app_live = app.clone();
        let live_mid = meeting_id;
        let langs =
            resolve_meeting_languages(live_audio_lang.as_deref(), &prefs.selected_languages);
        let dict_terms = ctrl.db.top_dictionary_prompt_terms().unwrap_or_default();
        let asr_opts = build_transcribe_options(&prefs, &ctrl.models_dir);
        let asr_provider = prefs.asr_provider.clone();
        tauri::async_runtime::spawn(async move {
            let mut offset: usize = 0;
            let mut live_segments: Vec<TranscriptSegment> = Vec::new();
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(12)).await;
                if ctrl_live.live_gen.load(Ordering::SeqCst) != live_ticket {
                    break;
                }
                let snap = {
                    let Ok(mr) = ctrl_live.meeting_recording.lock() else {
                        break;
                    };
                    let Some(ref cap) = *mr else {
                        break;
                    };
                    if cap.meeting_id != live_mid || cap.live_ticket != live_ticket {
                        break;
                    }
                    // RecordingSession::snapshot_samples clones the buffered PCM; cap live previews at 45 min.
                    if cap.session.duration_secs() > 2700.0 {
                        break;
                    }
                    cap.session.snapshot_samples()
                };
                if snap.len() <= offset + 16_000 {
                    continue;
                }
                let start_ms = ((offset as f64 / 16_000.0) * 1000.0) as u64;
                let end_ms = ((snap.len() as f64 / 16_000.0) * 1000.0) as u64;
                let chunk = snap[offset..].to_vec();
                offset = snap.len();

                let trimmed = trim_silence_adaptive_16k(&chunk);
                if trimmed.len() < 4_800 {
                    continue;
                }
                let res = transcribe_audio_with_options(
                    &asr_provider,
                    &ctrl_live.models_dir,
                    &trimmed,
                    &langs,
                    &dict_terms,
                    asr_opts,
                )
                .await;
                if ctrl_live.live_gen.load(Ordering::SeqCst) != live_ticket {
                    break;
                }
                if let Ok(out) = res {
                    let text = out.text.trim();
                    if !text.is_empty() {
                        live_segments.push(TranscriptSegment {
                            entry_id: Uuid::new_v4().to_string(),
                            speaker_id: "speaker_live".into(),
                            speaker_name: "Live Transcript".into(),
                            speaker_color: "#054D3D".into(),
                            start_ms,
                            end_ms: end_ms.max(start_ms + 1000),
                            text: text.to_string(),
                        });
                        let _ = app_live.emit(
                            "local-flow://meeting-live-transcript",
                            serde_json::json!({
                                "meeting_id": live_mid,
                                "segments": &live_segments,
                            }),
                        );
                    }
                }
            }
        });
    }

    ctrl.broadcast_state(&app);
    Ok(())
}

#[tauri::command]
async fn stop_meeting_recording(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
) -> Result<(), String> {
    // Invalidate live transcript worker immediately so no stale chunks leak after stop.
    ctrl.live_gen.fetch_add(1, Ordering::SeqCst);
    let taken = ctrl
        .meeting_recording
        .lock()
        .map_err(|e| e.to_string())?
        .take();
    let Some(capture) = taken else {
        return Ok(());
    };
    let meeting_id = capture.meeting_id;
    let audio_language = capture.audio_language;
    let summary_language = capture.summary_language;
    let samples = capture.session.stop_and_take_samples();
    let recorded_ms = ((samples.len() as f64 / 16_000.0) * 1000.0) as i64;
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    let persist_meeting = !matches!(prefs.local_data_policy, LocalDataPolicy::NeverStore);

    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.meeting_phase = MeetingPhase::Summarizing {
            meeting_id: meeting_id.clone(),
        };
    }
    ctrl.broadcast_state(&app);

    let dict_terms = ctrl.db.top_dictionary_prompt_terms().unwrap_or_default();
    let langs = resolve_meeting_languages(audio_language.as_deref(), &prefs.selected_languages);
    let out_lang = SummaryOutputLang::from_str_opt(summary_language.as_deref());
    let asr_opts = build_transcribe_options(&prefs, &ctrl.models_dir);
    let segments: Vec<TranscriptSegment> = match transcribe_long_audio_chunked_with_options(
        &prefs.asr_provider,
        &ctrl.models_dir,
        &samples,
        &langs,
        &dict_terms,
        asr_opts,
    )
    .await
    {
        Ok(chunks) if !chunks.is_empty() => chunks
            .into_iter()
            .map(|c| TranscriptSegment {
                entry_id: Uuid::new_v4().to_string(),
                speaker_id: "speaker_audio".into(),
                speaker_name: "Captured Audio".into(),
                speaker_color: "#054D3D".into(),
                start_ms: c.start_ms,
                end_ms: c.end_ms,
                text: c.text,
            })
            .collect(),
        Ok(_) => Vec::new(),
        Err(e) => vec![TranscriptSegment {
            entry_id: Uuid::new_v4().to_string(),
            speaker_id: "speaker_err".into(),
            speaker_name: "System".into(),
            speaker_color: "#8B3A3A".into(),
            start_ms: 0,
            end_ms: recorded_ms.max(0) as u64,
            text: format!("[Transcription skipped: {e}]"),
        }],
    };

    if persist_meeting {
        let archived_audio_path: Option<String> =
            if prefs.audio_retention_days > 0 && !samples.is_empty() {
                let audio_dir = ctrl.data_dir.join("meeting_audio");
                if std::fs::create_dir_all(&audio_dir).is_ok() {
                    if let Ok(wav_bytes) = encode_wav_16k(&samples) {
                        let dest = audio_dir.join(format!("{meeting_id}.wav"));
                        if std::fs::write(&dest, &wav_bytes).is_ok() {
                            Some(dest.display().to_string())
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };

        if let Ok(mut meetings) = ctrl.db.list_meetings() {
            if let Some(m) = meetings.iter_mut().find(|m| m.id == meeting_id) {
                m.ended_at = Some(Utc::now());
                m.modified_at = Utc::now();
                m.recorded_ms = recorded_ms;
                m.transcript = segments.clone();
                m.summary_language = summary_language.clone();
                let summary_md = summarize_meeting_with_options(
                    prefs.effective_summarizer_provider(),
                    &m.title,
                    &segments,
                    &m.notes,
                    SummaryStyle::Balanced,
                    out_lang,
                )
                .await
                .unwrap_or_default();
                let structured = parse_structured_summary(&summary_md);
                m.decisions_md = if structured.decisions_md.trim().is_empty() {
                    None
                } else {
                    Some(structured.decisions_md)
                };
                m.discussed_md = if structured.discussed_md.trim().is_empty() {
                    None
                } else {
                    Some(structured.discussed_md)
                };
                m.summary = summary_md;
                let _ = ctrl.db.upsert_meeting(m);
                if let Some(ref audio_path) = archived_audio_path {
                    let _ = ctrl.db.set_meeting_audio_path(&m.id, Some(audio_path));
                }
                extract_todos_from_summary(&ctrl.db, Some(&m.id), &m.summary);
                let mut kb_full = format!("Meeting: {}\n{}\n{}\n", m.title, m.summary, m.notes);
                for s in &m.transcript {
                    kb_full.push_str(&format!("{}: {}\n", s.speaker_name, s.text));
                }
                spawn_kb_index_source(
                    Arc::clone(&ctrl),
                    "meeting",
                    m.id.clone(),
                    m.title.clone(),
                    kb_full,
                    m.modified_at.to_rfc3339(),
                );
            }
        }
    }

    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.meeting_phase = MeetingPhase::Idle;
    }
    ctrl.broadcast_state(&app);
    Ok(())
}

async fn process_decoded_media_into_meeting(
    ctrl: &Arc<AppController>,
    app: &AppHandle,
    samples_16k: Vec<f32>,
    default_title: String,
    title: Option<String>,
    folder_id: Option<String>,
    audio_language: Option<String>,
    summary_language: Option<String>,
) -> Result<MeetingItem, String> {
    let meeting_id = Uuid::new_v4().to_string();
    let now = Utc::now();
    let recorded_ms = ((samples_16k.len() as f64 / 16_000.0) * 1000.0) as i64;
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();

    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.meeting_phase = MeetingPhase::Summarizing {
            meeting_id: meeting_id.clone(),
        };
    }
    ctrl.broadcast_state(app);

    let dict_terms = ctrl.db.top_dictionary_prompt_terms().unwrap_or_default();
    let langs = resolve_meeting_languages(audio_language.as_deref(), &prefs.selected_languages);
    let out_lang = SummaryOutputLang::from_str_opt(summary_language.as_deref());
    let asr_opts = build_transcribe_options(&prefs, &ctrl.models_dir);
    let segments: Vec<TranscriptSegment> = match transcribe_long_audio_chunked_with_options(
        &prefs.asr_provider,
        &ctrl.models_dir,
        &samples_16k,
        &langs,
        &dict_terms,
        asr_opts,
    )
    .await
    {
        Ok(chunks) => chunks
            .into_iter()
            .map(|c| TranscriptSegment {
                entry_id: Uuid::new_v4().to_string(),
                speaker_id: "speaker_video".into(),
                speaker_name: "Video Audio".into(),
                speaker_color: "#054D3D".into(),
                start_ms: c.start_ms,
                end_ms: c.end_ms,
                text: c.text,
            })
            .collect(),
        Err(e) => {
            if let Ok(mut guard) = ctrl.shared.lock() {
                guard.meeting_phase = MeetingPhase::Idle;
            }
            ctrl.broadcast_state(app);
            return Err(format!("Video transcription failed: {e}"));
        }
    };

    let final_title = title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or(default_title);
    let summary = summarize_meeting_with_options(
        prefs.effective_summarizer_provider(),
        &final_title,
        &segments,
        "",
        SummaryStyle::Balanced,
        out_lang,
    )
    .await
    .unwrap_or_default();
    let structured = parse_structured_summary(&summary);

    let item = MeetingItem {
        id: meeting_id,
        title: final_title,
        created_at: now,
        modified_at: Utc::now(),
        ended_at: Some(Utc::now()),
        recorded_ms,
        notes: String::new(),
        summary: summary.clone(),
        transcript: segments,
        participant_names: vec!["Video Audio".into()],
        calendar_event_id: None,
        folder_id,
        is_deleted: false,
        decisions_md: if structured.decisions_md.trim().is_empty() {
            None
        } else {
            Some(structured.decisions_md)
        },
        discussed_md: if structured.discussed_md.trim().is_empty() {
            None
        } else {
            Some(structured.discussed_md)
        },
        summary_language,
        import_source: Some("media_import".to_string()),
        has_audio_blob: false,
    };
    if !matches!(prefs.local_data_policy, LocalDataPolicy::NeverStore) {
        ctrl.db.upsert_meeting(&item).map_err(|e| e.to_string())?;
        extract_todos_from_summary(&ctrl.db, Some(&item.id), &summary);
        let mut kb_full = format!("Meeting: {}\n{}\n", item.title, item.summary);
        for s in &item.transcript {
            kb_full.push_str(&format!("{}: {}\n", s.speaker_name, s.text));
        }
        spawn_kb_index_source(
            Arc::clone(ctrl),
            "meeting",
            item.id.clone(),
            item.title.clone(),
            kb_full,
            item.modified_at.to_rfc3339(),
        );
    }

    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.meeting_phase = MeetingPhase::Idle;
    }
    ctrl.broadcast_state(app);
    Ok(item)
}

fn extract_todos_from_summary(db: &Database, meeting_id: Option<&str>, summary: &str) {
    let mut existing: HashSet<String> = db
        .list_todos(meeting_id)
        .unwrap_or_default()
        .into_iter()
        .map(|t| t.title.to_lowercase())
        .collect();
    let now = Utc::now();
    for line in summary.lines() {
        let trimmed = line.trim();
        let rest = if let Some(r) = trimmed.strip_prefix("- [ ] ") {
            r
        } else if let Some(r) = trimmed.strip_prefix("* [ ] ") {
            r
        } else {
            continue;
        };
        let (clean, parsed_due) = parse_action_item_with_due_local(rest);
        let key = clean.to_lowercase();
        if clean.len() >= 6 && existing.insert(key) {
            let _ = db.upsert_todo(&TodoItem {
                id: Uuid::new_v4().to_string(),
                meeting_id: meeting_id.map(str::to_string),
                title: clean.chars().take(160).collect(),
                status: "open".to_string(),
                sort_order: 0,
                created_at: now,
                modified_at: now,
                due_at: parsed_due,
                remind_at: parsed_due,
                fired_at: None,
                assignee_contact_id: None,
                priority: None,
            });
        }
    }
}

#[tauri::command(rename_all = "snake_case")]
async fn import_media_file_for_notetaker(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    path: String,
    title: Option<String>,
    folder_id: Option<String>,
    audio_language: Option<String>,
    summary_language: Option<String>,
) -> Result<MeetingItem, String> {
    let trimmed = path.trim().trim_matches('"').to_string();
    let p = PathBuf::from(&trimmed);
    let default_title = p
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| "Video Note".to_string());
    let decoded = tokio::task::spawn_blocking(move || decode_media_to_mono_16k(&p))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    process_decoded_media_into_meeting(
        &ctrl,
        &app,
        decoded.samples_16k,
        default_title,
        title,
        folder_id,
        audio_language,
        summary_language,
    )
    .await
}

#[tauri::command(rename_all = "snake_case")]
async fn import_media_bytes_for_notetaker(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    file_name: String,
    bytes: Vec<u8>,
    title: Option<String>,
    folder_id: Option<String>,
    audio_language: Option<String>,
    summary_language: Option<String>,
) -> Result<MeetingItem, String> {
    let default_title = std::path::Path::new(&file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| "Video Note".to_string());
    let fname_clone = file_name.clone();
    let decoded =
        tokio::task::spawn_blocking(move || decode_media_bytes_to_mono_16k(&fname_clone, &bytes))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
    process_decoded_media_into_meeting(
        &ctrl,
        &app,
        decoded.samples_16k,
        default_title,
        title,
        folder_id,
        audio_language,
        summary_language,
    )
    .await
}

#[tauri::command(rename_all = "snake_case")]
fn save_meeting_notes(
    ctrl: State<'_, Arc<AppController>>,
    id: String,
    title: String,
    notes: String,
) -> Result<(), String> {
    let mut meetings = ctrl.db.list_meetings().map_err(|e| e.to_string())?;
    if let Some(m) = meetings.iter_mut().find(|m| m.id == id) {
        m.title = title;
        m.notes = notes;
        m.modified_at = Utc::now();
        ctrl.db.upsert_meeting(m).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
async fn regenerate_meeting_summary(
    ctrl: State<'_, Arc<AppController>>,
    id: String,
    profile_id: Option<String>,
    summary_style: Option<String>,
    summary_language: Option<String>,
) -> Result<String, String> {
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    let provider = profile_id
        .as_deref()
        .and_then(|pid| prefs.ai_profiles.iter().find(|p| p.id == pid))
        .map(|p| p.provider.clone())
        .unwrap_or_else(|| prefs.effective_summarizer_provider().clone());
    let style = SummaryStyle::from_str_opt(summary_style.as_deref());
    let out_lang = SummaryOutputLang::from_str_opt(summary_language.as_deref());
    let mut meetings = ctrl.db.list_meetings().map_err(|e| e.to_string())?;
    let m = meetings
        .iter_mut()
        .find(|m| m.id == id)
        .ok_or_else(|| "Meeting not found".to_string())?;
    let summary = summarize_meeting_with_options(
        &provider,
        &m.title,
        &m.transcript,
        &m.notes,
        style,
        out_lang,
    )
    .await
    .map_err(|e| e.to_string())?;
    let structured = parse_structured_summary(&summary);
    m.decisions_md = if structured.decisions_md.trim().is_empty() {
        None
    } else {
        Some(structured.decisions_md)
    };
    m.discussed_md = if structured.discussed_md.trim().is_empty() {
        None
    } else {
        Some(structured.discussed_md)
    };
    m.summary_language = summary_language;
    m.summary = summary.clone();
    m.modified_at = Utc::now();
    ctrl.db.upsert_meeting(m).map_err(|e| e.to_string())?;
    extract_todos_from_summary(&ctrl.db, Some(&m.id), &summary);
    let mut kb_full = format!("Meeting: {}\n{}\n{}\n", m.title, m.summary, m.notes);
    for s in &m.transcript {
        kb_full.push_str(&format!("{}: {}\n", s.speaker_name, s.text));
    }
    spawn_kb_index_source(
        Arc::clone(&ctrl),
        "meeting",
        m.id.clone(),
        m.title.clone(),
        kb_full,
        m.modified_at.to_rfc3339(),
    );
    Ok(summary)
}

#[tauri::command(rename_all = "snake_case")]
async fn discover_ollama_models_cmd(endpoint: Option<String>) -> Result<Vec<String>, String> {
    local_flow_llm::discover_ollama_models(endpoint.as_deref().unwrap_or("http://127.0.0.1:11434"))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
async fn test_ai_provider(provider: LlmProviderConfig) -> Result<String, String> {
    let started = std::time::Instant::now();
    if matches!(provider, LlmProviderConfig::DeterministicOnly) {
        return Ok(
            "Offline Extractive Engine ready (0 ms latency, no external downloads needed).".into(),
        );
    }
    let reply = run_llm_prompt(
        &provider,
        "Reply briefly with OK and your model name.",
        "Health check ping.",
    )
    .await
    .map_err(|e| e.to_string())?;
    let ms = started.elapsed().as_millis();
    Ok(format!(
        "Connected ({ms} ms): {}",
        reply.lines().next().unwrap_or("OK")
    ))
}

const SPEAKER_COLORS: [&str; 6] = [
    "#054D3D", "#2563EB", "#9333EA", "#B45309", "#BE123C", "#0F766E",
];

fn speaker_color_for(name: &str) -> String {
    let mut hash = 0usize;
    for b in name.bytes() {
        hash = hash.wrapping_mul(31).wrapping_add(b as usize);
    }
    SPEAKER_COLORS[hash % SPEAKER_COLORS.len()].to_string()
}

fn speaker_id_for(name: &str) -> String {
    let slug: String = name
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    let cleaned = slug.trim_matches('_').to_string();
    if cleaned.is_empty() {
        "speaker_1".to_string()
    } else {
        format!("spk_{cleaned}")
    }
}

fn parse_timestamp_to_ms(raw: &str) -> Option<u64> {
    let cleaned = raw.trim().replace(',', ".");
    let parts: Vec<&str> = cleaned.split(':').collect();
    match parts.as_slice() {
        [mm, ss] => {
            let m: u64 = mm.trim().parse().ok()?;
            let s: f64 = ss.trim().parse().ok()?;
            Some((m * 60_000).saturating_add((s * 1000.0).round() as u64))
        }
        [hh, mm, ss] => {
            let h: u64 = hh.trim().parse().ok()?;
            let m: u64 = mm.trim().parse().ok()?;
            let s: f64 = ss.trim().parse().ok()?;
            Some((h * 3_600_000 + m * 60_000).saturating_add((s * 1000.0).round() as u64))
        }
        _ => None,
    }
}

fn strip_simple_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.trim().to_string()
}

fn split_speaker_prefix(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("**") {
        if let Some((spk, after)) = rest.split_once(":**") {
            let s = spk.trim();
            let t = after.trim();
            if !s.is_empty() && s.chars().count() <= 40 && !t.is_empty() {
                return Some((s.to_string(), t.to_string()));
            }
        }
        if let Some((spk, after)) = rest.split_once("**") {
            let after_t = after.trim().strip_prefix(':')?.trim();
            let s = spk.trim();
            if !s.is_empty() && s.chars().count() <= 40 && !after_t.is_empty() {
                return Some((s.to_string(), after_t.to_string()));
            }
        }
    }
    let (left, right) = trimmed.split_once(':')?;
    let speaker = left.trim();
    let text = right.trim();
    if speaker.is_empty()
        || text.is_empty()
        || speaker.chars().count() > 40
        || speaker.eq_ignore_ascii_case("http")
        || speaker.eq_ignore_ascii_case("https")
        || speaker.contains('/')
        || speaker.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    Some((speaker.to_string(), text.to_string()))
}

fn extract_leading_timestamp(line: &str) -> (Option<u64>, &str) {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some((ts_str, after)) = rest.split_once(']') {
            if let Some(ms) = parse_timestamp_to_ms(ts_str) {
                return (Some(ms), after.trim());
            }
        }
    }
    (None, trimmed)
}

fn make_segment(speaker: &str, start_ms: u64, end_ms: u64, text: &str) -> TranscriptSegment {
    let spk = if speaker.trim().is_empty() {
        "Speaker 1"
    } else {
        speaker.trim()
    };
    TranscriptSegment {
        entry_id: Uuid::new_v4().to_string(),
        speaker_id: speaker_id_for(spk),
        speaker_name: spk.to_string(),
        speaker_color: speaker_color_for(spk),
        start_ms,
        end_ms: end_ms.max(start_ms),
        text: text.trim().to_string(),
    }
}

fn parse_srt_or_vtt(content: &str, is_vtt: bool) -> Vec<TranscriptSegment> {
    let mut segments = Vec::new();
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let body = if is_vtt {
        normalized
            .trim_start_matches('\u{feff}')
            .strip_prefix("WEBVTT")
            .unwrap_or(&normalized)
    } else {
        normalized.trim_start_matches('\u{feff}')
    };

    for block in body.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }
        if is_vtt
            && (lines[0].starts_with("NOTE")
                || lines[0].starts_with("STYLE")
                || lines[0].starts_with("REGION"))
        {
            continue;
        }
        let Some(ts_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let ts_line = lines[ts_idx];
        let Some((start_raw, end_raw_full)) = ts_line.split_once("-->") else {
            continue;
        };
        let start_ms = parse_timestamp_to_ms(start_raw).unwrap_or(0);
        let end_raw = end_raw_full.split_whitespace().next().unwrap_or("");
        let end_ms = parse_timestamp_to_ms(end_raw).unwrap_or(start_ms + 3000);

        let text_raw = lines[(ts_idx + 1)..].join(" ");
        if text_raw.trim().is_empty() {
            continue;
        }
        let mut speaker = "Speaker 1".to_string();
        let mut cleaned = text_raw.as_str();
        if let Some(after_v) = text_raw.strip_prefix("<v ") {
            if let Some((v_name, rest)) = after_v.split_once('>') {
                if !v_name.trim().is_empty() {
                    speaker = v_name.trim().to_string();
                }
                cleaned = rest;
            }
        }
        let plain = strip_simple_tags(cleaned);
        if plain.is_empty() {
            continue;
        }
        if speaker == "Speaker 1" {
            if let Some((sp, tx)) = split_speaker_prefix(&plain) {
                segments.push(make_segment(&sp, start_ms, end_ms, &tx));
                continue;
            }
        }
        segments.push(make_segment(&speaker, start_ms, end_ms, &plain));
    }
    segments
}

fn parse_otter_txt(content: &str) -> Vec<TranscriptSegment> {
    let mut segments = Vec::new();
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let mut cur_speaker: Option<String> = None;
    let mut cur_ms: u64 = 0;
    let mut cur_lines: Vec<String> = Vec::new();

    let flush = |segs: &mut Vec<TranscriptSegment>,
                 spk: &mut Option<String>,
                 ms: u64,
                 lines: &mut Vec<String>| {
        if !lines.is_empty() {
            let txt = lines.join(" ").trim().to_string();
            if !txt.is_empty() {
                let s = spk.as_deref().unwrap_or("Speaker 1");
                segs.push(make_segment(s, ms, ms + 5000, &txt));
            }
            lines.clear();
        }
    };

    for raw in normalized.lines() {
        let line = raw.trim();
        if line.is_empty() {
            flush(&mut segments, &mut cur_speaker, cur_ms, &mut cur_lines);
            continue;
        }
        // Otter exports headers like "Speaker 1  0:05" or "Alice Smith  12:34"
        if let Some((left, right)) = line.rsplit_once("  ") {
            let right_t = right.trim();
            if let Some(ms) = parse_timestamp_to_ms(right_t) {
                flush(&mut segments, &mut cur_speaker, cur_ms, &mut cur_lines);
                cur_speaker = Some(left.trim().to_string());
                cur_ms = ms;
                continue;
            }
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() >= 2 && tokens.len() <= 5 {
            if let Some(ms) = parse_timestamp_to_ms(tokens[tokens.len() - 1]) {
                let name = tokens[..tokens.len() - 1].join(" ");
                if !name.is_empty() && name.chars().count() <= 40 && !name.ends_with(':') {
                    flush(&mut segments, &mut cur_speaker, cur_ms, &mut cur_lines);
                    cur_speaker = Some(name);
                    cur_ms = ms;
                    continue;
                }
            }
        }
        let (ts_opt, rest) = extract_leading_timestamp(line);
        if let Some(ms) = ts_opt {
            flush(&mut segments, &mut cur_speaker, cur_ms, &mut cur_lines);
            cur_ms = ms;
            if let Some((sp, tx)) = split_speaker_prefix(rest) {
                cur_speaker = Some(sp);
                cur_lines.push(tx);
            } else if !rest.is_empty() {
                cur_lines.push(rest.to_string());
            }
            continue;
        }
        if let Some((sp, tx)) = split_speaker_prefix(line) {
            flush(&mut segments, &mut cur_speaker, cur_ms, &mut cur_lines);
            cur_speaker = Some(sp);
            cur_lines.push(tx);
            cur_ms = cur_ms.saturating_add(4000);
            continue;
        }
        cur_lines.push(line.to_string());
    }
    flush(&mut segments, &mut cur_speaker, cur_ms, &mut cur_lines);
    segments
}

fn json_ts_to_ms(v: Option<&serde_json::Value>) -> Option<u64> {
    let val = v?;
    if let Some(f) = val.as_f64() {
        if f > 100_000.0 {
            return Some(f.round() as u64);
        }
        return Some((f * 1000.0).round() as u64);
    }
    if let Some(s) = val.as_str() {
        if let Some(ms) = parse_timestamp_to_ms(s) {
            return Some(ms);
        }
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
            return Some(dt.timestamp_millis().max(0) as u64);
        }
    }
    None
}

fn parse_json_transcript(content: &str) -> (Vec<TranscriptSegment>, String, &'static str) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(content.trim_start_matches('\u{feff}'))
    else {
        return (parse_plain_or_markdown(content), String::new(), "plain");
    };

    let mut segments = Vec::new();
    let mut notes = String::new();
    let mut detected = "json_import";

    if let Some(monologues) = val.get("monologues").and_then(serde_json::Value::as_array) {
        detected = "otter_json";
        for mono in monologues {
            let speaker = match mono.get("speaker") {
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(serde_json::Value::Number(n)) => format!("Speaker {n}"),
                _ => "Speaker 1".to_string(),
            };
            let mut text_parts = Vec::new();
            let mut start_ms: Option<u64> = None;
            let mut end_ms: u64 = 0;
            if let Some(elements) = mono.get("elements").and_then(serde_json::Value::as_array) {
                for el in elements {
                    if let Some(s) = el.get("value").and_then(serde_json::Value::as_str) {
                        text_parts.push(s);
                    }
                    if start_ms.is_none() {
                        start_ms = json_ts_to_ms(el.get("ts"));
                    }
                    if let Some(e) = json_ts_to_ms(el.get("end_ts")) {
                        end_ms = e;
                    }
                }
            } else if let Some(t) = mono.get("text").and_then(serde_json::Value::as_str) {
                text_parts.push(t);
            }
            let joined = text_parts.join("").trim().to_string();
            if !joined.is_empty() {
                let s_ms = start_ms.unwrap_or(segments.len() as u64 * 5000);
                segments.push(make_segment(
                    &speaker,
                    s_ms,
                    end_ms.max(s_ms + 3000),
                    &joined,
                ));
            }
        }
    }

    if segments.is_empty() {
        let arr_opt = val
            .get("transcript")
            .and_then(serde_json::Value::as_array)
            .or_else(|| val.get("segments").and_then(serde_json::Value::as_array))
            .or_else(|| val.as_array());
        if let Some(arr) = arr_opt {
            detected = if val.get("notes").is_some() || val.get("document").is_some() {
                "granola_json"
            } else {
                "otter_json"
            };
            let mut base_ms: Option<u64> = None;
            for (i, item) in arr.iter().enumerate() {
                let Some(text) = item
                    .get("text")
                    .or_else(|| item.get("value"))
                    .or_else(|| item.get("content"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let speaker = item
                    .get("speaker")
                    .or_else(|| item.get("speaker_name"))
                    .or_else(|| item.get("source"))
                    .and_then(|v| match v {
                        serde_json::Value::String(s) => Some(s.clone()),
                        serde_json::Value::Number(n) => Some(format!("Speaker {n}")),
                        _ => None,
                    })
                    .unwrap_or_else(|| "Speaker 1".to_string());
                let raw_start = json_ts_to_ms(
                    item.get("start_ms")
                        .or_else(|| item.get("start"))
                        .or_else(|| item.get("ts"))
                        .or_else(|| item.get("start_timestamp")),
                );
                let raw_end = json_ts_to_ms(
                    item.get("end_ms")
                        .or_else(|| item.get("end"))
                        .or_else(|| item.get("end_ts"))
                        .or_else(|| item.get("end_timestamp")),
                );
                let start_ms = match raw_start {
                    Some(ms) if ms > 1_000_000_000_000 => {
                        let base = *base_ms.get_or_insert(ms);
                        ms.saturating_sub(base)
                    }
                    Some(ms) => ms,
                    None => i as u64 * 4000,
                };
                let end_ms = match raw_end {
                    Some(ms) if ms > 1_000_000_000_000 => {
                        let base = *base_ms.get_or_insert(ms);
                        ms.saturating_sub(base)
                    }
                    Some(ms) => ms,
                    None => start_ms + 3500,
                };
                segments.push(make_segment(&speaker, start_ms, end_ms, text));
            }
        }
    }

    if let Some(n) = val
        .get("notes")
        .or_else(|| val.get("notes_markdown"))
        .or_else(|| val.get("summary"))
        .and_then(serde_json::Value::as_str)
    {
        notes = n.trim().to_string();
        if detected == "json_import" {
            detected = "granola_json";
        }
    }
    if segments.is_empty() && !notes.is_empty() {
        segments = parse_plain_or_markdown(&notes);
    }
    (segments, notes, detected)
}

fn parse_plain_or_markdown(content: &str) -> Vec<TranscriptSegment> {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let mut text = normalized.trim_start_matches('\u{feff}');
    // Strip optional YAML frontmatter.
    if let Some(rest) = text.strip_prefix("---\n") {
        if let Some((_, after)) = rest.split_once("\n---") {
            text = after.trim_start();
        }
    }
    // Prefer ## Transcript section if present (Granola markdown export).
    if let Some(pos) = text
        .lines()
        .position(|l| l.trim().eq_ignore_ascii_case("## transcript"))
    {
        let tail: Vec<&str> = text.lines().skip(pos + 1).collect();
        let joined = tail.join("\n");
        let parsed = parse_otter_txt(&joined);
        if !parsed.is_empty() {
            return parsed;
        }
    }

    let mut segments = Vec::new();
    let mut cursor_ms = 0u64;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line == "---" {
            continue;
        }
        let (ts_opt, rest) = extract_leading_timestamp(line);
        if let Some(ms) = ts_opt {
            cursor_ms = ms;
        }
        let (speaker, body) = split_speaker_prefix(rest)
            .unwrap_or_else(|| ("Speaker 1".to_string(), rest.to_string()));
        if body.trim().is_empty() {
            continue;
        }
        segments.push(make_segment(&speaker, cursor_ms, cursor_ms + 4000, &body));
        cursor_ms = cursor_ms.saturating_add(4500);
    }
    segments
}

fn parse_transcript_content(
    content: &str,
    format_hint: Option<&str>,
) -> (Vec<TranscriptSegment>, String, &'static str) {
    let hint = format_hint
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let trimmed = content.trim_start_matches('\u{feff}').trim_start();

    match hint.as_str() {
        "srt" => (parse_srt_or_vtt(content, false), String::new(), "srt"),
        "vtt" | "webvtt" => (parse_srt_or_vtt(content, true), String::new(), "vtt"),
        "otter_json" | "granola_json" | "json" => parse_json_transcript(content),
        "otter" | "otter_txt" => (parse_otter_txt(content), String::new(), "otter_txt"),
        "granola" | "granola_md" | "md" | "markdown" => (
            parse_plain_or_markdown(content),
            String::new(),
            "granola_md",
        ),
        "txt" | "plain" => (parse_plain_or_markdown(content), String::new(), "plain"),
        _ => {
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                parse_json_transcript(content)
            } else if trimmed.starts_with("WEBVTT") {
                (parse_srt_or_vtt(content, true), String::new(), "vtt")
            } else if content.contains("-->")
                && content
                    .lines()
                    .any(|l| l.contains(',') && l.contains("-->"))
            {
                (parse_srt_or_vtt(content, false), String::new(), "srt")
            } else if content.lines().any(|l| {
                l.trim().eq_ignore_ascii_case("## transcript") || l.trim().starts_with("**")
            }) {
                (
                    parse_plain_or_markdown(content),
                    String::new(),
                    "granola_md",
                )
            } else {
                let otter = parse_otter_txt(content);
                if !otter.is_empty() {
                    (otter, String::new(), "otter_txt")
                } else {
                    (parse_plain_or_markdown(content), String::new(), "plain")
                }
            }
        }
    }
}

fn tokenize_search_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| {
                !c.is_alphanumeric() && !('\u{0980}'..='\u{09FF}').contains(&c)
            })
            .to_lowercase()
        })
        .filter(|w| w.chars().count() >= 2)
        .collect()
}

fn score_meeting_for_query(m: &MeetingItem, query_lower: &str, words: &[String]) -> i64 {
    let title_l = m.title.to_lowercase();
    let summary_l = m.summary.to_lowercase();
    let dec_l = m.decisions_md.as_deref().unwrap_or("").to_lowercase();
    let disc_l = m.discussed_md.as_deref().unwrap_or("").to_lowercase();
    let notes_l = m.notes.to_lowercase();
    let mut score = 0i64;
    if !query_lower.is_empty() {
        if title_l.contains(query_lower) {
            score += 12;
        }
        if summary_l.contains(query_lower) || dec_l.contains(query_lower) {
            score += 6;
        }
    }
    for w in words {
        if title_l.contains(w) {
            score += 5;
        }
        if summary_l.contains(w) {
            score += 3;
        }
        if dec_l.contains(w) || disc_l.contains(w) {
            score += 3;
        }
        if notes_l.contains(w) {
            score += 2;
        }
    }
    let mut seg_hits = 0i64;
    for seg in &m.transcript {
        let low = seg.text.to_lowercase();
        let hits = words.iter().filter(|w| low.contains(w.as_str())).count() as i64;
        if hits > 0 {
            seg_hits += 1;
            score += hits.min(4);
            if seg_hits >= 10 {
                break;
            }
        }
    }
    score
}

fn detect_pending_folder_action(
    question: &str,
    meeting_id: Option<&str>,
    meetings: &[MeetingItem],
    folders: &[FolderItem],
) -> Option<PendingFolderAction> {
    let trimmed = question.trim().trim_end_matches(['.', '!', '?']);
    let low = trimmed.to_lowercase();

    for prefix in [
        "create a folder called ",
        "create a folder named ",
        "create folder called ",
        "create folder named ",
        "create folder ",
        "make a folder called ",
        "make folder ",
        "new folder ",
    ] {
        if low.starts_with(prefix) {
            let name = trimmed[prefix.len()..]
                .trim()
                .trim_matches(|c| matches!(c, '"' | '\'' | '`'))
                .trim();
            if !name.is_empty() && name.chars().count() <= 80 {
                return Some(PendingFolderAction {
                    kind: "create_folder".to_string(),
                    folder_name: name.to_string(),
                    folder_id: None,
                    meeting_id: None,
                    meeting_title: None,
                    description: format!("Create a new meeting folder named \"{name}\"?"),
                });
            }
        }
    }

    let move_rest = low
        .strip_prefix("move ")
        .or_else(|| low.strip_prefix("put "));
    if let Some(rest_low) = move_rest {
        let sep = if rest_low.contains(" to folder ") {
            Some(" to folder ")
        } else if rest_low.contains(" into folder ") {
            Some(" into folder ")
        } else if rest_low.contains(" to ") {
            Some(" to ")
        } else if rest_low.contains(" into ") {
            Some(" into ")
        } else {
            None
        };
        if let Some(s) = sep {
            let orig_prefix_len = trimmed.len() - rest_low.len();
            let orig_rest = &trimmed[orig_prefix_len..];
            if let Some(pos) = rest_low.rfind(s) {
                let target_raw = orig_rest[..pos]
                    .trim()
                    .trim_matches(|c| matches!(c, '"' | '\'' | '`'));
                let folder_raw = orig_rest[(pos + s.len())..]
                    .trim()
                    .trim_matches(|c| matches!(c, '"' | '\'' | '`'))
                    .trim_end_matches(" folder")
                    .trim();
                if !folder_raw.is_empty() && folder_raw.chars().count() <= 80 {
                    let target_low = target_raw.to_lowercase();
                    let matched_meeting = if matches!(
                        target_low.as_str(),
                        "this" | "this meeting" | "this note" | "it" | "current meeting"
                    ) {
                        meeting_id.and_then(|mid| meetings.iter().find(|m| m.id == mid))
                    } else {
                        meetings
                            .iter()
                            .find(|m| m.title.to_lowercase().contains(&target_low))
                            .or_else(|| {
                                meeting_id.and_then(|mid| meetings.iter().find(|m| m.id == mid))
                            })
                    };
                    if let Some(m) = matched_meeting {
                        let matched_folder = folders
                            .iter()
                            .find(|f| f.name.eq_ignore_ascii_case(folder_raw));
                        return Some(PendingFolderAction {
                            kind: "move_meeting".to_string(),
                            folder_name: matched_folder
                                .map(|f| f.name.clone())
                                .unwrap_or_else(|| folder_raw.to_string()),
                            folder_id: matched_folder.map(|f| f.id.clone()),
                            meeting_id: Some(m.id.clone()),
                            meeting_title: Some(m.title.clone()),
                            description: format!(
                                "Move meeting \"{}\" into folder \"{}\"?",
                                m.title, folder_raw
                            ),
                        });
                    }
                }
            }
        }
    }
    None
}

fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let stripped = raw
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?;
    let mut parts = stripped.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

#[tauri::command(rename_all = "snake_case")]
async fn ask_notetaker(
    ctrl: State<'_, Arc<AppController>>,
    meeting_id: Option<String>,
    question: String,
    scope: Option<String>,
    chat_id: Option<String>,
) -> Result<AskNotetakerReply, String> {
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    let use_everything = scope.as_deref() == Some("everything");
    let provider = prefs.effective_summarizer_provider().clone();
    let resolved_chat_id = chat_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if use_everything {
                "kb_global".to_string()
            } else {
                meeting_id.clone().unwrap_or_else(|| "global".into())
            }
        });

    let all_meetings = ctrl.db.list_meetings().unwrap_or_default();
    let all_folders = ctrl.db.list_folders().unwrap_or_default();
    if let Some(pending) = detect_pending_folder_action(
        &question,
        meeting_id.as_deref(),
        &all_meetings,
        &all_folders,
    ) {
        let answer = format!(
            "Please confirm: **{}**\n\nI won't modify your folders until you approve this action.",
            pending.description
        );
        let scope_tag = if use_everything {
            "everything"
        } else {
            "meeting"
        };
        let _ = ctrl.db.append_notetaker_chat_with_citations(
            &resolved_chat_id,
            meeting_id.as_deref(),
            "Ask Local Flow",
            "user",
            &question,
            Some(scope_tag),
            &[],
        );
        let _ = ctrl.db.append_notetaker_chat_with_citations(
            &resolved_chat_id,
            meeting_id.as_deref(),
            "Ask Local Flow",
            "assistant",
            &answer,
            Some(scope_tag),
            &[],
        );
        return Ok(AskNotetakerReply {
            answer,
            citations: Vec::new(),
            chat_id: Some(resolved_chat_id),
            pending_action: Some(pending),
        });
    }

    // Load recent conversation turns so follow-up questions keep multi-turn context.
    let history_turns = ctrl
        .db
        .list_notetaker_chat_messages(&resolved_chat_id)
        .unwrap_or_default();
    let recent_history_blob = history_turns
        .iter()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|m| {
            let role_label = if m.role == "user" {
                "User"
            } else {
                "Assistant"
            };
            let snippet: String = m.content.chars().take(400).collect();
            format!("{role_label}: {snippet}")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let history_section = if recent_history_blob.is_empty() {
        String::new()
    } else {
        format!("Previous turns:\n{recent_history_blob}\n\n")
    };

    let (answer, citations) = if use_everything {
        let q_vec = if resolve_embedding_model_path(&ctrl.models_dir).is_some() {
            compute_embedding(&ctrl.models_dir, &question, true)
                .await
                .ok()
        } else {
            None
        };
        let mut hits = ctrl
            .db
            .search_kb_hybrid(&question, q_vec.as_deref(), 8)
            .map_err(|e| e.to_string())?;
        if hits.is_empty() {
            let db_rb = Arc::clone(&ctrl.db);
            let _ = tokio::task::spawn_blocking(move || db_rb.rebuild_kb_text_from_sources()).await;
            hits = ctrl
                .db
                .search_kb_hybrid(&question, q_vec.as_deref(), 8)
                .map_err(|e| e.to_string())?;
        }
        let rag_ctx = hits
            .iter()
            .map(|h| {
                let ts_short: String = h.created_at.chars().take(16).collect();
                format!(
                    "[{} · {} · {}]\n{}",
                    h.source_type, h.source_title, ts_short, h.snippet
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n---\n\n");

        let ans = if hits.is_empty() {
            "No matching records found across your dictations, Scratchpad notes, or meetings yet."
                .to_string()
        } else if !has_usable_llm(&provider) {
            format!("Top matching sources across your Knowledge Base:\n\n{rag_ctx}")
        } else {
            let sys = "You are Local Flow Knowledge Base assistant. Answer concisely using ONLY the retrieved context blocks below, preserve English or বাংলা (Bengali), and cite exact sources inline in square brackets like `[meeting · Title · Time]`, `[note · Title]`, or `[history · Title · Time]`.";
            let user_msg =
                format!("{history_section}Question: {question}\n\nRetrieved Context:\n{rag_ctx}");
            run_llm_prompt(&provider, sys, &user_msg)
                .await
                .unwrap_or_else(|_| format!("Matching sources:\n\n{rag_ctx}"))
        };
        (ans, hits)
    } else {
        let query_lower = question.trim().to_lowercase();
        let q_words = tokenize_search_words(&question);
        let selected_meetings: Vec<&MeetingItem> = if let Some(ref mid) = meeting_id {
            all_meetings.iter().filter(|m| &m.id == mid).collect()
        } else {
            let mut ranked: Vec<(i64, &MeetingItem)> = all_meetings
                .iter()
                .map(|m| (score_meeting_for_query(m, &query_lower, &q_words), m))
                .collect();
            ranked.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.modified_at.cmp(&a.1.modified_at))
            });
            let positive: Vec<&MeetingItem> = ranked
                .iter()
                .filter(|(score, _)| *score > 0)
                .take(5)
                .map(|(_, m)| *m)
                .collect();
            if positive.is_empty() {
                all_meetings.iter().take(5).collect()
            } else {
                positive
            }
        };

        let context_blob = selected_meetings
            .iter()
            .map(|m| {
                let t = m
                    .transcript
                    .iter()
                    .map(|s| format!("[{}] {}", s.speaker_name, s.text))
                    .collect::<Vec<_>>()
                    .join("\n");
                format!(
                    "### {}\nSummary:\n{}\nDecisions:\n{}\nDiscussed:\n{}\nNotes:\n{}\nTranscript:\n{}",
                    m.title,
                    m.summary,
                    m.decisions_md.as_deref().unwrap_or(""),
                    m.discussed_md.as_deref().unwrap_or(""),
                    m.notes,
                    t
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n---\n\n");

        let citations: Vec<KbSearchResult> = selected_meetings
            .iter()
            .enumerate()
            .map(|(idx, m)| {
                let snippet_src = if !m.summary.trim().is_empty() {
                    m.summary.as_str()
                } else if let Some(seg) = m.transcript.iter().find(|seg| {
                    let low = seg.text.to_lowercase();
                    q_words.iter().any(|w| low.contains(w.as_str()))
                }) {
                    seg.text.as_str()
                } else {
                    m.transcript
                        .first()
                        .map(|s| s.text.as_str())
                        .unwrap_or(&m.notes)
                };
                let snippet: String = snippet_src.chars().take(200).collect();
                KbSearchResult {
                    chunk_id: format!("meeting_{}_{idx}", m.id),
                    source_type: "meeting".to_string(),
                    source_id: m.id.clone(),
                    source_title: m.title.clone(),
                    snippet,
                    created_at: m.modified_at.to_rfc3339(),
                    score: 1.0 - (idx as f32 * 0.05),
                }
            })
            .collect();

        let ans = if !has_usable_llm(&provider) {
            let mut hits: Vec<String> = Vec::new();
            'outer: for m in &selected_meetings {
                for seg in &m.transcript {
                    let low = seg.text.to_lowercase();
                    if q_words.is_empty() || q_words.iter().any(|w| low.contains(w)) {
                        let mins = seg.start_ms / 60_000;
                        let secs = (seg.start_ms % 60_000) / 1000;
                        hits.push(format!(
                            "- **{}** [{mins:02}:{secs:02}]: {}",
                            m.title, seg.text
                        ));
                        if hits.len() >= 6 {
                            break 'outer;
                        }
                    }
                }
            }
            if hits.is_empty() {
                "No exact keyword matches found in your recorded transcripts. Download a Local GGUF or configure Ollama/BYOK in Settings -> AI Engines for conversational Q&A.".into()
            } else {
                format!("Matching transcript excerpts:\n\n{}", hits.join("\n"))
            }
        } else {
            let sys = "You are Local Flow Ask Anything. Answer concisely using ONLY the provided meeting or video records, preserving the user's language (English or Bengali বাংলা).";
            let user_msg =
                format!("{history_section}Question: {question}\n\nRecords:\n{context_blob}");
            run_llm_prompt(&provider, sys, &user_msg)
                .await
                .unwrap_or_else(|e| format!("AI Q&A fallback ({e}):\n\n{context_blob}"))
        };
        (ans, citations)
    };

    let scope_tag = if use_everything {
        "everything"
    } else {
        "meeting"
    };
    let chat_title: String = question.trim().chars().take(48).collect();
    let title_label = if chat_title.is_empty() {
        "Ask Local Flow"
    } else {
        chat_title.as_str()
    };
    let _ = ctrl.db.append_notetaker_chat_with_citations(
        &resolved_chat_id,
        meeting_id.as_deref(),
        title_label,
        "user",
        &question,
        Some(scope_tag),
        &[],
    );
    let _ = ctrl.db.append_notetaker_chat_with_citations(
        &resolved_chat_id,
        meeting_id.as_deref(),
        title_label,
        "assistant",
        &answer,
        Some(scope_tag),
        &citations,
    );
    Ok(AskNotetakerReply {
        answer,
        citations,
        chat_id: Some(resolved_chat_id),
        pending_action: None,
    })
}

#[tauri::command]
async fn get_mcp_status(ctrl: State<'_, Arc<AppController>>) -> Result<mcp::McpStatus, String> {
    let (enabled, port, has_token) = {
        let guard = ctrl.shared.lock().map_err(|e| e.to_string())?;
        let has_tok = guard
            .prefs
            .mcp_token
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty());
        let port = if guard.prefs.mcp_port == 0 {
            49152
        } else {
            guard.prefs.mcp_port
        };
        (guard.prefs.mcp_enabled, port, has_tok)
    };
    let slot = ctrl.mcp_handle.lock().await;
    if let Some(ref handle) = *slot {
        return Ok(handle.status(has_token));
    }
    Ok(mcp::McpStatus {
        running: false,
        url: format!("http://127.0.0.1:{port}/mcp"),
        port,
        has_token,
        last_error: if enabled && !has_token {
            Some("Generate an MCP bearer token before starting the server.".into())
        } else {
            None
        },
    })
}

#[tauri::command(rename_all = "snake_case")]
fn rename_folder(
    ctrl: State<'_, Arc<AppController>>,
    id: String,
    name: String,
    description: Option<String>,
) -> Result<Option<FolderItem>, String> {
    ctrl.db
        .rename_folder(&id, &name, description.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn delete_folder(ctrl: State<'_, Arc<AppController>>, id: String) -> Result<bool, String> {
    ctrl.db.delete_folder(&id).map_err(|e| e.to_string())
}

#[tauri::command]
fn list_contacts(ctrl: State<'_, Arc<AppController>>) -> Result<Vec<ContactItem>, String> {
    ctrl.db.list_contacts().map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn upsert_contact(
    ctrl: State<'_, Arc<AppController>>,
    contact: ContactItem,
) -> Result<ContactItem, String> {
    ctrl.db.upsert_contact(&contact).map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn delete_contact(ctrl: State<'_, Arc<AppController>>, id: String) -> Result<bool, String> {
    ctrl.db.delete_contact(&id).map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn list_meeting_mentions(
    ctrl: State<'_, Arc<AppController>>,
    meeting_id: String,
) -> Result<Vec<MeetingMention>, String> {
    ctrl.db
        .list_meeting_mentions(&meeting_id)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn add_meeting_mention(
    ctrl: State<'_, Arc<AppController>>,
    mention: MeetingMention,
) -> Result<MeetingMention, String> {
    ctrl.db
        .add_meeting_mention(&mention)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn delete_meeting_mention(ctrl: State<'_, Arc<AppController>>, id: String) -> Result<bool, String> {
    ctrl.db
        .delete_meeting_mention(&id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_ask_skills(ctrl: State<'_, Arc<AppController>>) -> Result<Vec<AskSkill>, String> {
    ctrl.db.list_ask_skills().map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn upsert_ask_skill(
    ctrl: State<'_, Arc<AppController>>,
    skill: AskSkill,
) -> Result<AskSkill, String> {
    ctrl.db.upsert_ask_skill(&skill).map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn delete_ask_skill(ctrl: State<'_, Arc<AppController>>, id: String) -> Result<bool, String> {
    ctrl.db.delete_ask_skill(&id).map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn list_notetaker_chats(
    ctrl: State<'_, Arc<AppController>>,
    meeting_id: Option<String>,
) -> Result<Vec<NotetakerChatThread>, String> {
    ctrl.db
        .list_notetaker_chats(meeting_id.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn list_notetaker_chat_messages(
    ctrl: State<'_, Arc<AppController>>,
    chat_id: String,
) -> Result<Vec<NotetakerChatMessage>, String> {
    ctrl.db
        .list_notetaker_chat_messages(&chat_id)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn clear_notetaker_chat(
    ctrl: State<'_, Arc<AppController>>,
    chat_id: String,
) -> Result<usize, String> {
    ctrl.db
        .clear_notetaker_chat(&chat_id)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn update_meeting_speakers(
    ctrl: State<'_, Arc<AppController>>,
    meeting_id: String,
    rename_map: HashMap<String, String>,
) -> Result<MeetingItem, String> {
    let mut meeting = ctrl
        .db
        .get_meeting(&meeting_id)
        .map_err(|e| e.to_string())?
        .filter(|m| !m.is_deleted)
        .ok_or_else(|| "Meeting not found".to_string())?;

    let mut clean_map = HashMap::new();
    for (k, v) in rename_map {
        let new_name = v.trim();
        if !new_name.is_empty() {
            clean_map.insert(k, new_name.to_string());
        }
    }

    for seg in &mut meeting.transcript {
        if let Some(target) = clean_map
            .get(&seg.speaker_id)
            .or_else(|| clean_map.get(&seg.speaker_name))
        {
            seg.speaker_name = target.clone();
            seg.speaker_color = speaker_color_for(target);
        }
    }

    let mut participants: Vec<String> = Vec::new();
    for p in &meeting.participant_names {
        let mapped = clean_map.get(p).cloned().unwrap_or_else(|| p.clone());
        let trimmed = mapped.trim();
        if !trimmed.is_empty() && !participants.iter().any(|x| x.eq_ignore_ascii_case(trimmed)) {
            participants.push(trimmed.to_string());
        }
    }
    for seg in &meeting.transcript {
        let trimmed = seg.speaker_name.trim();
        if !trimmed.is_empty() && !participants.iter().any(|x| x.eq_ignore_ascii_case(trimmed)) {
            participants.push(trimmed.to_string());
        }
    }
    meeting.participant_names = participants;
    meeting.modified_at = Utc::now();

    ctrl.db
        .upsert_meeting(&meeting)
        .map_err(|e| e.to_string())?;
    let mut kb_full = format!(
        "Meeting: {}\n{}\n{}\n",
        meeting.title, meeting.summary, meeting.notes
    );
    for s in &meeting.transcript {
        kb_full.push_str(&format!("{}: {}\n", s.speaker_name, s.text));
    }
    spawn_kb_index_source(
        Arc::clone(&ctrl),
        "meeting",
        meeting.id.clone(),
        meeting.title.clone(),
        kb_full,
        meeting.modified_at.to_rfc3339(),
    );
    Ok(meeting)
}

#[tauri::command(rename_all = "snake_case")]
async fn import_transcript_file(
    ctrl: State<'_, Arc<AppController>>,
    title: String,
    content: String,
    format: Option<String>,
) -> Result<MeetingItem, String> {
    if content.trim().is_empty() {
        return Err("Transcript content cannot be empty.".to_string());
    }
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    let (segments, imported_notes, detected_fmt) =
        parse_transcript_content(&content, format.as_deref());
    if segments.is_empty() && imported_notes.trim().is_empty() {
        return Err("Could not parse any transcript segments from the provided content.".into());
    }

    let final_title = if title.trim().is_empty() {
        format!("Imported Transcript ({detected_fmt})")
    } else {
        title.trim().to_string()
    };
    let recorded_ms = segments.iter().map(|s| s.end_ms).max().unwrap_or(0) as i64;
    let mut participants: Vec<String> = Vec::new();
    for seg in &segments {
        if !participants
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&seg.speaker_name))
        {
            participants.push(seg.speaker_name.clone());
        }
    }

    let summary_md = summarize_meeting_with_options(
        prefs.effective_summarizer_provider(),
        &final_title,
        &segments,
        &imported_notes,
        SummaryStyle::Balanced,
        SummaryOutputLang::Auto,
    )
    .await
    .unwrap_or_default();
    let structured = parse_structured_summary(&summary_md);
    let now = Utc::now();
    let meeting = MeetingItem {
        id: Uuid::new_v4().to_string(),
        title: final_title,
        created_at: now,
        modified_at: now,
        ended_at: Some(now),
        recorded_ms,
        notes: imported_notes,
        summary: summary_md.clone(),
        transcript: segments,
        participant_names: participants,
        calendar_event_id: None,
        folder_id: None,
        is_deleted: false,
        decisions_md: if structured.decisions_md.trim().is_empty() {
            None
        } else {
            Some(structured.decisions_md)
        },
        discussed_md: if structured.discussed_md.trim().is_empty() {
            None
        } else {
            Some(structured.discussed_md)
        },
        summary_language: None,
        import_source: Some(detected_fmt.to_string()),
        has_audio_blob: false,
    };

    if !matches!(prefs.local_data_policy, LocalDataPolicy::NeverStore) {
        ctrl.db
            .upsert_meeting(&meeting)
            .map_err(|e| e.to_string())?;
        extract_todos_from_summary(&ctrl.db, Some(&meeting.id), &summary_md);
        let mut kb_full = format!(
            "Meeting: {}\n{}\n{}\n",
            meeting.title, meeting.summary, meeting.notes
        );
        for s in &meeting.transcript {
            kb_full.push_str(&format!("{}: {}\n", s.speaker_name, s.text));
        }
        spawn_kb_index_source(
            Arc::clone(&ctrl),
            "meeting",
            meeting.id.clone(),
            meeting.title.clone(),
            kb_full,
            meeting.modified_at.to_rfc3339(),
        );
    }
    Ok(meeting)
}

#[tauri::command(rename_all = "snake_case")]
async fn run_ask_skill_on_meeting(
    ctrl: State<'_, Arc<AppController>>,
    skill_id: String,
    meeting_id: Option<String>,
    profile_id: Option<String>,
) -> Result<AskNotetakerResponse, String> {
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    let provider = profile_id
        .as_deref()
        .and_then(|pid| prefs.ai_profiles.iter().find(|p| p.id == pid))
        .map(|p| p.provider.clone())
        .unwrap_or_else(|| prefs.effective_summarizer_provider().clone());

    let skills = ctrl.db.list_ask_skills().map_err(|e| e.to_string())?;
    let skill = skills
        .into_iter()
        .find(|s| s.id == skill_id || s.name.eq_ignore_ascii_case(&skill_id))
        .ok_or_else(|| "Ask skill not found".to_string())?;

    let (context_blob, citations) = if let Some(ref mid) = meeting_id {
        let m = ctrl
            .db
            .get_meeting(mid)
            .map_err(|e| e.to_string())?
            .filter(|m| !m.is_deleted)
            .ok_or_else(|| "Meeting not found".to_string())?;
        let mut t = String::new();
        for s in &m.transcript {
            let mins = s.start_ms / 60_000;
            let secs = (s.start_ms % 60_000) / 1000;
            t.push_str(&format!(
                "[{mins:02}:{secs:02}] {}: {}\n",
                s.speaker_name, s.text
            ));
        }
        let ctx = format!(
            "Title: {}\nParticipants: {}\nSummary:\n{}\nDecisions:\n{}\nDiscussed:\n{}\nNotes:\n{}\nTranscript:\n{}",
            m.title,
            m.participant_names.join(", "),
            m.summary,
            m.decisions_md.as_deref().unwrap_or(""),
            m.discussed_md.as_deref().unwrap_or(""),
            m.notes,
            t
        );
        let cit = vec![KbSearchResult {
            chunk_id: format!("skill_meeting_{}", m.id),
            source_type: "meeting".to_string(),
            source_id: m.id.clone(),
            source_title: m.title.clone(),
            snippet: m.summary.chars().take(200).collect(),
            created_at: m.modified_at.to_rfc3339(),
            score: 1.0,
        }];
        (ctx, cit)
    } else {
        let meetings = ctrl.db.list_meetings().map_err(|e| e.to_string())?;
        let top: Vec<MeetingItem> = meetings.into_iter().take(5).collect();
        let ctx = top
            .iter()
            .map(|m| {
                format!(
                    "### {}\nSummary:\n{}\nDecisions:\n{}",
                    m.title,
                    m.summary,
                    m.decisions_md.as_deref().unwrap_or("")
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n---\n\n");
        let cit = top
            .iter()
            .enumerate()
            .map(|(i, m)| KbSearchResult {
                chunk_id: format!("skill_global_{}_{i}", m.id),
                source_type: "meeting".to_string(),
                source_id: m.id.clone(),
                source_title: m.title.clone(),
                snippet: m.summary.chars().take(200).collect(),
                created_at: m.modified_at.to_rfc3339(),
                score: 1.0 - (i as f32 * 0.05),
            })
            .collect();
        (ctx, cit)
    };

    let lang_directive = match skill
        .output_language
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("bn") | Some("bengali") | Some("bangla") => {
            "\nWrite the final response strictly in natural Bengali (বাংলা)."
        }
        Some("en") | Some("english") => "\nWrite the final response in clear English.",
        _ => "",
    };

    let answer = if has_usable_llm(&provider) {
        let sys = format!(
            "You are Local Flow executing the reusable Ask Skill '{}'. Follow the instructions carefully and stay strictly grounded in the provided meeting context.{lang_directive}",
            skill.name
        );
        let user_msg = format!(
            "Skill Instructions:\n{}\n\nContext:\n{context_blob}",
            skill.prompt_template
        );
        run_llm_prompt(&provider, &sys, &user_msg)
            .await
            .unwrap_or_else(|e| {
                format!(
                    "### {} (Prompt Ready — AI error: {e})\n\n{}\n\n---\n\n{}",
                    skill.name, skill.prompt_template, context_blob
                )
            })
    } else {
        format!(
            "### {} (Prompt Ready)\n\nNo AI engine is active yet. Copy this prompt into your preferred AI tool, connect Claude/Gemini via Local MCP, or configure an engine in Settings -> AI Engines.\n\n**Instructions:**\n{}\n\n**Context:**\n{}",
            skill.name,
            skill.prompt_template,
            context_blob.chars().take(2400).collect::<String>()
        )
    };

    Ok(AskNotetakerResponse { answer, citations })
}

#[tauri::command]
async fn check_for_updates_cmd() -> Result<UpdateCheckResult, String> {
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let default_res = UpdateCheckResult {
        current_version: current_version.clone(),
        latest_version: None,
        release_url: GITHUB_LATEST_RELEASE_PAGE.to_string(),
        update_available: false,
        notes_snippet: None,
    };

    #[cfg(target_os = "android")]
    {
        Ok(default_res)
    }

    #[cfg(not(target_os = "android"))]
    {
        let ua = format!("LocalFlow/{}", current_version);
        let mut cmd = tokio::process::Command::new("curl");
        cmd.args([
            "-sS",
            "-L",
            "--max-redirs",
            "3",
            "--max-time",
            "6",
            "-H",
            &format!("User-Agent: {ua}"),
            "-H",
            "Accept: application/vnd.github+json",
            GITHUB_LATEST_RELEASE_API,
        ]);
        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let output =
            match tokio::time::timeout(std::time::Duration::from_secs(7), cmd.output()).await {
                Ok(Ok(o)) if o.status.success() => o,
                _ => return Ok(default_res),
            };

        let Ok(json) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else {
            return Ok(default_res);
        };
        let Some(tag) = json
            .get("tag_name")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Ok(default_res);
        };

        let latest_clean = tag.trim_start_matches(['v', 'V']).to_string();
        let update_available = match (
            parse_semver_tuple(&current_version),
            parse_semver_tuple(&latest_clean),
        ) {
            (Some(cur), Some(lat)) => lat > cur,
            _ => false,
        };
        let release_url = json
            .get("html_url")
            .and_then(serde_json::Value::as_str)
            .filter(|u| u.starts_with("https://"))
            .unwrap_or(GITHUB_LATEST_RELEASE_PAGE)
            .to_string();
        let notes_snippet = json
            .get("body")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .map(|b| {
                let s: String = b.chars().take(280).collect();
                if b.chars().count() > 280 {
                    format!("{s}…")
                } else {
                    s
                }
            });

        Ok(UpdateCheckResult {
            current_version,
            latest_version: Some(latest_clean),
            release_url,
            update_available,
            notes_snippet,
        })
    }
}

#[tauri::command(rename_all = "snake_case")]
async fn search_knowledge_base(
    ctrl: State<'_, Arc<AppController>>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<KbSearchResult>, String> {
    let stats = ctrl
        .db
        .kb_stats(resolve_embedding_model_path(&ctrl.models_dir).is_some())
        .unwrap_or_default();
    if stats.total_chunks == 0 {
        let db_rb = Arc::clone(&ctrl.db);
        let _ = tokio::task::spawn_blocking(move || db_rb.rebuild_kb_text_from_sources()).await;
    }
    let q_vec = if resolve_embedding_model_path(&ctrl.models_dir).is_some() {
        compute_embedding(&ctrl.models_dir, &query, true).await.ok()
    } else {
        None
    };
    ctrl.db
        .search_kb_hybrid(&query, q_vec.as_deref(), limit.unwrap_or(18))
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_kb_stats(ctrl: State<'_, Arc<AppController>>) -> Result<KbStats, String> {
    ctrl.db
        .kb_stats(resolve_embedding_model_path(&ctrl.models_dir).is_some())
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn rebuild_kb_index(ctrl: State<'_, Arc<AppController>>) -> Result<KbStats, String> {
    let db_rb = Arc::clone(&ctrl.db);
    let _ = tokio::task::spawn_blocking(move || db_rb.rebuild_kb_text_from_sources())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let ready = resolve_embedding_model_path(&ctrl.models_dir).is_some();
    if ready {
        spawn_kb_backfill_embeddings(Arc::clone(&ctrl));
    }
    ctrl.db.kb_stats(ready).map_err(|e| e.to_string())
}

#[tauri::command]
fn list_models(ctrl: State<'_, Arc<AppController>>) -> Vec<ModelCatalogEntry> {
    builtin_model_catalog(&ctrl.models_dir)
}

#[tauri::command(rename_all = "snake_case")]
async fn download_model(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    model_id: String,
) -> Result<String, String> {
    let cancel = {
        let mut map = ctrl.downloads.lock().map_err(|e| e.to_string())?;
        if map.contains_key(&model_id) {
            return Err(format!("{model_id} is already downloading"));
        }
        let flag = Arc::new(AtomicBool::new(false));
        map.insert(model_id.clone(), Arc::clone(&flag));
        flag
    };

    let set_dl_state = |status: &str, done: u64, total: u64, err: Option<String>| {
        let percent = if status == "completed" {
            100
        } else if total > 0 {
            ((done as f64 / total as f64) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u32
        } else {
            0
        };
        if let Ok(mut guard) = ctrl.shared.lock() {
            guard.active_download = Some(ModelDownloadProgress {
                model_id: model_id.clone(),
                status: status.to_string(),
                downloaded_bytes: done,
                total_bytes: total,
                percent,
                error: err,
            });
        }
        ctrl.broadcast_state(&app);
    };

    set_dl_state("downloading", 0, 0, None);

    let event_id = model_id.clone();
    let emit_app = app.clone();
    let shared_cb = Arc::clone(&ctrl.shared);
    let result = download_model_resumable(&ctrl.models_dir, &model_id, Arc::clone(&cancel), {
        let mut last_emit: u64 = 0;
        move |done, total| {
            // Throttle to ~8 events/second at most to keep the WebView smooth.
            if done != total && done.saturating_sub(last_emit) < 512 * 1024 {
                return;
            }
            last_emit = done;
            let percent_f = if total > 0 {
                ((done as f64 / total as f64) * 100.0).min(100.0)
            } else {
                0.0
            };
            if let Ok(mut guard) = shared_cb.lock() {
                guard.active_download = Some(ModelDownloadProgress {
                    model_id: event_id.clone(),
                    status: "downloading".to_string(),
                    downloaded_bytes: done,
                    total_bytes: total,
                    percent: percent_f.round() as u32,
                    error: None,
                });
                let _ = emit_app.emit("local-flow://state", &*guard);
            }
            let _ = emit_app.emit(
                "local-flow://model-progress",
                serde_json::json!({
                    "model_id": event_id,
                    "downloaded": done,
                    "total": total,
                    "percent": percent_f,
                }),
            );
        }
    })
    .await;

    if let Ok(mut map) = ctrl.downloads.lock() {
        map.remove(&model_id);
    }

    match result {
        Ok(path) => {
            let final_size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(1);
            // If this is a Whisper model and the configured local model wasn't installed yet,
            // switch active dictation to this model immediately so Dictate works out of the box.
            let is_whisper = builtin_model_catalog(&ctrl.models_dir)
                .into_iter()
                .any(|m| m.id == model_id && matches!(m.kind, ModelKind::AsrWhisper));
            if is_whisper {
                let updated_prefs = {
                    let mut guard = ctrl.shared.lock().ok();
                    guard.as_mut().and_then(|g| {
                        let needs_switch = match &g.prefs.asr_provider {
                            AsrProviderConfig::LocalWhisper { model_id: cur, .. } => {
                                local_flow_asr::resolve_model_path(&ctrl.models_dir, cur).is_none()
                            }
                            _ => false,
                        };
                        if needs_switch {
                            g.prefs.asr_provider = AsrProviderConfig::LocalWhisper {
                                model_id: model_id.clone(),
                                use_gpu: true,
                            };
                            Some(g.prefs.clone())
                        } else {
                            None
                        }
                    })
                };
                if let Some(p) = updated_prefs {
                    ctrl.save_prefs_to_disk(&p);
                }
            }

            if model_id == "multilingual-e5-small-q8" {
                let db_rb = Arc::clone(&ctrl.db);
                let _ =
                    tokio::task::spawn_blocking(move || db_rb.rebuild_kb_text_from_sources()).await;
                spawn_kb_backfill_embeddings(Arc::clone(&ctrl));
            }

            set_dl_state("completed", final_size, final_size, None);
            ctrl.refresh_stats();
            ctrl.broadcast_state(&app);
            let _ = app.emit(
                "local-flow://model-progress",
                serde_json::json!({
                    "model_id": model_id,
                    "downloaded": final_size,
                    "total": final_size,
                    "percent": 100.0,
                    "done": true,
                }),
            );
            Ok(format!("Downloaded to {}", path.display()))
        }
        Err(e) => {
            let msg = e.to_string();
            let status = if msg.to_ascii_lowercase().contains("cancel") {
                "cancelled"
            } else {
                "error"
            };
            set_dl_state(status, 0, 0, Some(msg.clone()));
            Err(msg)
        }
    }
}

/// Stop an in-flight download. The partial `.part` file is kept and resumes later.
#[tauri::command(rename_all = "snake_case")]
fn cancel_model_download(
    ctrl: State<'_, Arc<AppController>>,
    model_id: String,
) -> Result<(), String> {
    if let Ok(map) = ctrl.downloads.lock() {
        if let Some(flag) = map.get(&model_id) {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    Ok(())
}

/// Delete a downloaded model (or its partial file) so it can be fetched again.
#[tauri::command(rename_all = "snake_case")]
async fn remove_model(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    model_id: String,
) -> Result<(), String> {
    let had_active = if let Ok(map) = ctrl.downloads.lock() {
        if let Some(flag) = map.get(&model_id) {
            flag.store(true, Ordering::SeqCst);
            true
        } else {
            false
        }
    } else {
        false
    };
    if had_active {
        for _ in 0..40 {
            let still_running = ctrl
                .downloads
                .lock()
                .map(|m| m.contains_key(&model_id))
                .unwrap_or(false);
            if !still_running {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }
    delete_model(&ctrl.models_dir, &model_id)
        .await
        .map_err(|e| e.to_string())?;
    ctrl.refresh_stats();
    ctrl.broadcast_state(&app);
    Ok(())
}

/// Where models are stored, so the UI can show a real folder path.
#[tauri::command]
fn models_directory(ctrl: State<'_, Arc<AppController>>) -> String {
    ctrl.models_dir.display().to_string()
}

/// Android asks for the two one-time grants from native code (MainActivity),
/// so this command only nudges that path; harmless elsewhere.
#[tauri::command]
fn get_android_permission_status() -> AndroidPermissionStatus {
    #[cfg(target_os = "android")]
    {
        local_flow_platform::android::query_android_permission_status()
    }
    #[cfg(not(target_os = "android"))]
    {
        AndroidPermissionStatus::default()
    }
}

#[tauri::command]
fn request_android_runtime_permissions() -> Result<AndroidPermissionStatus, String> {
    #[cfg(target_os = "android")]
    {
        local_flow_platform::android::request_android_permissions().map_err(|e| e.to_string())?;
        Ok(local_flow_platform::android::query_android_permission_status())
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(AndroidPermissionStatus::default())
    }
}

#[tauri::command(rename_all = "snake_case")]
fn open_android_permission_settings(target: Option<String>) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let tgt = target.as_deref().unwrap_or("app_info");
        local_flow_platform::android::open_android_permission_target(tgt)
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = target;
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
fn set_android_overlay_bubble(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        local_flow_platform::android::set_android_overlay_bubble(enabled)
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = enabled;
    }
    Ok(())
}

#[tauri::command]
fn take_android_pending_action() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        local_flow_platform::android::take_pending_android_action()
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

#[tauri::command]
fn open_models_folder(ctrl: State<'_, Arc<AppController>>) -> Result<(), String> {
    let dir = ctrl.models_dir.clone();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(desktop)]
    {
        #[cfg(target_os = "windows")]
        {
            let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
        }
        #[cfg(target_os = "macos")]
        {
            let _ = std::process::Command::new("open").arg(&dir).spawn();
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
        }
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
fn export_backup_zip(ctrl: State<'_, Arc<AppController>>, path: String) -> Result<(), String> {
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    ctrl.db
        .export_backup_zip(path, &prefs)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
fn import_backup_zip(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    path: String,
) -> Result<(), String> {
    let existing = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    let mut prefs = ctrl.db.import_backup_zip(path).map_err(|e| e.to_string())?;
    prefs.restore_empty_secrets_from(&existing);
    prefs.ensure_migrations_and_defaults();
    ctrl.save_prefs_to_disk(&prefs);
    if let Ok(mut sm) = ctrl.shortcut_sm.lock() {
        sm.update_all_bindings(&prefs.shortcuts, prefs.triple_tap_notetaker);
    }
    set_ctrl_win_swallow_enabled(shortcut_uses_ctrl_win(&prefs.shortcuts));
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.prefs = prefs.clone();
    }
    let _ = ctrl.db.rebuild_kb_text_from_sources();
    if resolve_embedding_model_path(&ctrl.models_dir).is_some() {
        spawn_kb_backfill_embeddings(Arc::clone(&ctrl));
    }
    spawn_model_prewarm(ctrl.models_dir.clone(), prefs);
    ctrl.refresh_stats();
    ctrl.broadcast_state(&app);
    Ok(())
}

#[tauri::command]
fn list_notifications(
    ctrl: State<'_, Arc<AppController>>,
) -> Result<Vec<NotificationItem>, String> {
    ctrl.db.list_notifications().map_err(|e| e.to_string())
}

#[tauri::command]
fn mark_notifications_read(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
) -> Result<(), String> {
    ctrl.db
        .mark_all_notifications_read()
        .map_err(|e| e.to_string())?;
    ctrl.refresh_stats();
    ctrl.broadcast_state(&app);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
fn open_hub_window(app: AppHandle, target: Option<String>) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("hub") {
        #[cfg(desktop)]
        {
            let _ = w.unminimize();
        }
        let _ = w.show();
        let _ = w.set_focus();
    }
    if let Some(tab) = target.filter(|t| !t.trim().is_empty()) {
        let _ = app.emit("local-flow://navigate", tab);
    }
    Ok(())
}

#[tauri::command]
fn open_scratchpad_window(app: AppHandle) -> Result<(), String> {
    #[cfg(desktop)]
    {
        if let Some(w) = app.get_webview_window("scratchpad") {
            let _ = w.show();
            let _ = w.set_focus();
            return Ok(());
        }
        let _ = WebviewWindowBuilder::new(
            &app,
            "scratchpad",
            WebviewUrl::App("index.html?view=scratchpad".into()),
        )
        .title("Local Flow Scratchpad")
        .inner_size(940.0, 680.0)
        .build();
    }
    #[cfg(not(desktop))]
    {
        let _ = app;
    }
    Ok(())
}

#[tauri::command]
fn open_context_menu(app: AppHandle) -> Result<(), String> {
    #[cfg(desktop)]
    {
        if let Some(w) = app.get_webview_window("context_menu") {
            let _ = w.show();
            let _ = w.set_focus();
            return Ok(());
        }
        let _ = WebviewWindowBuilder::new(
            &app,
            "context_menu",
            WebviewUrl::App("index.html?view=context_menu".into()),
        )
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .inner_size(240.0, 230.0)
        .build();
    }
    #[cfg(not(desktop))]
    {
        let _ = app;
    }
    Ok(())
}

#[tauri::command]
fn close_context_menu(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("context_menu") {
        let _ = w.hide();
    }
    Ok(())
}

/// Shrink/grow the transparent overlay window to exactly fit its pill.
/// Without this the overlay keeps a fixed 250×58 window and the leftover
/// transparent pixels read as a stray rectangle floating on the desktop.
#[tauri::command(rename_all = "snake_case")]
fn resize_overlay(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
    width: f64,
    height: f64,
) -> Result<(), String> {
    let Some(win) = app.get_webview_window("overlay") else {
        return Ok(());
    };
    let width = width.clamp(40.0, 620.0);
    let height = height.clamp(36.0, 160.0);
    let _ = win.set_size(tauri::LogicalSize::new(width, height));

    #[cfg(desktop)]
    if let (Ok(pos), Ok(scale)) = (win.outer_position(), win.scale_factor()) {
        if let Some(rect) = ctrl.platform.cursor_monitor_work_area() {
            if height > 54.0 {
                let w_phys = (width * scale).round() as i32;
                let h_phys = (height * scale).round() as i32;
                let mut nx = pos.x;
                let mut ny = pos.y;
                if nx + w_phys > rect.x + rect.width - 6 {
                    nx = (rect.x + rect.width - w_phys - 6).max(rect.x + 6);
                }
                if ny + h_phys > rect.y + rect.height - 6 {
                    ny = (rect.y + rect.height - h_phys - 6).max(rect.y + 6);
                }
                if nx != pos.x || ny != pos.y {
                    if let Ok(mut pre) = ctrl.overlay_pre_chip_pos.lock() {
                        if pre.is_none() {
                            *pre = Some((pos.x, pos.y));
                        }
                    }
                    let _ = win.set_position(tauri::PhysicalPosition::new(nx, ny));
                }
            } else if let Ok(mut pre) = ctrl.overlay_pre_chip_pos.lock() {
                if let Some((ox, oy)) = pre.take() {
                    let _ = win.set_position(tauri::PhysicalPosition::new(ox, oy));
                }
            }
        }
    }
    #[cfg(not(desktop))]
    let _ = &ctrl;
    Ok(())
}

/// Let the user drag the floating bar anywhere on screen from its grip handle.
#[tauri::command]
fn start_drag_overlay(
    #[cfg_attr(not(desktop), allow(unused_variables))] app: AppHandle,
    #[cfg_attr(not(desktop), allow(unused_variables))] ctrl: State<'_, Arc<AppController>>,
) -> Result<(), String> {
    #[cfg(desktop)]
    {
        if let Ok(mut pre) = ctrl.overlay_pre_chip_pos.lock() {
            *pre = None;
        }
        if let Some(win) = app.get_webview_window("overlay") {
            let _ = win.start_dragging();
        }
    }
    Ok(())
}

/// Show the Flow Bar again after a snooze.
#[tauri::command]
fn show_flow_bar(app: AppHandle, ctrl: State<'_, Arc<AppController>>) -> Result<(), String> {
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.prefs.snoozed_until_epoch_ms = None;
        guard.prefs.show_flow_bar_always = true;
        ctrl.save_prefs_to_disk(&guard.prefs);
    }
    if let Some(w) = app.get_webview_window("overlay") {
        let _ = w.show();
    }
    ctrl.broadcast_state(&app);
    Ok(())
}

#[tauri::command]
fn snooze_flow_bar_1h(app: AppHandle, ctrl: State<'_, Arc<AppController>>) -> Result<(), String> {
    let until = Utc::now().timestamp_millis() + 3_600_000;
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.prefs.snoozed_until_epoch_ms = Some(until);
        guard.prefs.show_flow_bar_always = false;
        ctrl.save_prefs_to_disk(&guard.prefs);
    }
    if let Some(w) = app.get_webview_window("context_menu") {
        let _ = w.hide();
    }
    // Actually hide the bar — a snooze that only shrinks the pill is a bug.
    if let Some(w) = app.get_webview_window("overlay") {
        let _ = w.hide();
    }
    ctrl.broadcast_state(&app);
    Ok(())
}

/// Pause/resume global hotkeys while Settings captures a new keyboard binding.
#[tauri::command(rename_all = "snake_case")]
fn set_shortcut_recording(ctrl: State<'_, Arc<AppController>>, paused: bool) -> Result<(), String> {
    ctrl.shortcuts_paused
        .store(paused, std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut sm) = ctrl.shortcut_sm.lock() {
        sm.reset_pressed_keys();
    }
    Ok(())
}

// -----------------------------------------------------------------------------
// Entry Point (Desktop + Android)
// -----------------------------------------------------------------------------

/// Pick a directory that is definitely writable on every platform.
///
/// On Android a relative fallback such as `./local-flow-data` would resolve to
/// `/local-flow-data`, which is not writable — that is why model downloads and
/// settings silently failed on phones. Every candidate is created and probed
/// before it is accepted.
fn resolve_data_dir(app: &tauri::App) -> PathBuf {
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(p) = app.path().app_data_dir() {
        candidates.push(p);
    }
    if let Ok(p) = app.path().app_local_data_dir() {
        candidates.push(p);
    }
    if let Ok(p) = app.path().app_config_dir() {
        candidates.push(p);
    }
    candidates.push(std::env::temp_dir().join("local-flow-data"));
    candidates.push(PathBuf::from("./local-flow-data"));

    let writable = |dir: &PathBuf| -> bool {
        if std::fs::create_dir_all(dir).is_err() {
            return false;
        }
        let probe = dir.join(".write-probe");
        match std::fs::write(&probe, b"ok") {
            Ok(()) => {
                let _ = std::fs::remove_file(&probe);
                true
            }
            Err(_) => false,
        }
    };

    for dir in candidates {
        if writable(&dir) {
            let models = dir.join("models");
            let _ = std::fs::create_dir_all(&models);
            tracing::info!("local-flow data directory: {}", dir.display());
            return dir;
        }
    }

    tracing::error!("no writable data directory found; using current directory");
    PathBuf::from(".")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt::try_init();

    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default().plugin(tauri_plugin_shell::init());
    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            let _ = open_hub_window(app.clone(), None);
        }));
    }
    let app = builder
        .setup(|app| {
            let data_dir = resolve_data_dir(app);
            let db_path = data_dir.join("local_flow.sqlite");
            let config_path = data_dir.join("config.json");
            let models_dir = data_dir.join("models");
            local_flow_llm::set_models_dir(models_dir.clone());

            let db = Database::open(&db_path).unwrap_or_else(|err| {
                tracing::error!("failed to initialize local_flow.sqlite ({err}); falling back");
                let fallback = std::env::temp_dir().join("local_flow_fallback.sqlite");
                Database::open(&fallback).unwrap_or_else(|_| {
                    Database::open_in_memory().expect("in-memory sqlite failed")
                })
            });
            let prefs = load_prefs_from_disk(&config_path);
            let _ = db.purge_expired_audio(prefs.audio_retention_days);
            let _ = db.enforce_retention_policy(prefs.local_data_policy);
            set_ctrl_win_swallow_enabled(shortcut_uses_ctrl_win(&prefs.shortcuts));
            let shortcut_sm = Arc::new(Mutex::new(ShortcutStateMachine::new(
                &prefs.shortcuts,
                prefs.triple_tap_notetaker,
            )));
            let stats = db
                .compute_usage_stats_with_range(
                    Utc::now(),
                    InsightsRange::Days28,
                    prefs.typing_baseline_wpm,
                )
                .unwrap_or_default();
            let active_model_ready = match &prefs.asr_provider {
                AsrProviderConfig::LocalWhisper { model_id, .. } => {
                    local_flow_asr::resolve_model_path(&models_dir, model_id).is_some()
                }
                AsrProviderConfig::LocalOnnx { .. } => false,
                AsrProviderConfig::ByokOpenAiCompatible { api_key, .. }
                | AsrProviderConfig::ByokDeepgram { api_key, .. } => !api_key.trim().is_empty(),
            };

            let (dictation_cancel_tx, dictation_cancel_rx) = tokio::sync::watch::channel(0u64);
            let shared = Arc::new(Mutex::new(SharedAppState {
                dictation_phase: DictationPhase::Idle,
                meeting_phase: MeetingPhase::Idle,
                audio_levels: vec![0.1; 16],
                active_context: ActiveWindowContext::default(),
                last_transcript_id: None,
                last_transcript_text: None,
                unread_notifications: 0,
                prefs: prefs.clone(),
                stats,
                active_download: None,
                active_model_ready,
                is_translating: false,
                flow_bar_notice: None,
                last_dictation: None,
            }));

            let ctrl = Arc::new(AppController {
                db: Arc::new(db),
                platform: create_platform_bridge(),
                data_dir,
                config_path,
                models_dir,
                shared,
                recording: Arc::new(Mutex::new(None)),
                meeting_recording: Arc::new(Mutex::new(None)),
                shortcut_sm,
                shortcuts_paused: Arc::new(AtomicBool::new(false)),
                downloads: Arc::new(Mutex::new(HashMap::new())),
                translation_hint_shown: AtomicBool::new(false),
                kb_backfill_running: AtomicBool::new(false),
                live_dictation_chunk: Arc::new(Mutex::new(LiveDictationChunkState::default())),
                live_dictation_task: tokio::sync::Mutex::new(None),
                chip_gen: Arc::new(ChipGenerationTracker::new()),
                dictation_gen: Arc::new(AtomicU64::new(0)),
                live_gen: Arc::new(AtomicU64::new(0)),
                dictation_cancel_tx,
                dictation_cancel_rx,
                last_paste_target: Mutex::new(None),
                last_chip_replaced_paste: AtomicBool::new(false),
                overlay_pre_chip_pos: Mutex::new(None),
                mcp_handle: tokio::sync::Mutex::new(None),
            });
            app.manage(Arc::clone(&ctrl));
            spawn_model_prewarm(ctrl.models_dir.clone(), prefs.clone());
            if prefs.mcp_enabled {
                let ctrl_mcp = Arc::clone(&ctrl);
                let prefs_mcp = prefs.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = ctrl_mcp.sync_mcp_server(&prefs_mcp).await;
                });
            }

            // Background startup KB initial index/backfill + 60s desktop reminder, audio purge & idle LLM unload loop
            let app_bg_loop = app.handle().clone();
            let ctrl_bg_loop = Arc::clone(&ctrl);
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                if let Ok(st) = ctrl_bg_loop
                    .db
                    .kb_stats(resolve_embedding_model_path(&ctrl_bg_loop.models_dir).is_some())
                {
                    if st.total_chunks == 0 {
                        let db_rb = Arc::clone(&ctrl_bg_loop.db);
                        let _ = tokio::task::spawn_blocking(move || {
                            db_rb.rebuild_kb_text_from_sources()
                        })
                        .await;
                    }
                    if st.embedding_model_ready {
                        spawn_kb_backfill_embeddings(Arc::clone(&ctrl_bg_loop));
                    }
                }
                loop {
                    local_flow_llm::unload_idle_llama_servers(300).await;
                    let (reminders_enabled, retention_days) = ctrl_bg_loop
                        .shared
                        .lock()
                        .map(|g| {
                            (
                                g.prefs.notifications.reminders,
                                g.prefs.audio_retention_days,
                            )
                        })
                        .unwrap_or((true, 14));
                    let _ = ctrl_bg_loop.db.purge_expired_audio(retention_days);
                    if reminders_enabled {
                        if let Ok(due_items) = ctrl_bg_loop.db.claim_due_reminders(Utc::now()) {
                            let had_any = !due_items.is_empty();
                            for (todo, m_title) in due_items {
                                let title = format!("Reminder: {}", todo.title);
                                let body = format!("From: {m_title}");
                                let _ =
                                    ctrl_bg_loop.db.push_notification("reminder", &title, &body);
                                local_flow_platform::send_desktop_notification(&title, &body);
                            }
                            if had_any {
                                ctrl_bg_loop.refresh_stats();
                                ctrl_bg_loop.broadcast_state(&app_bg_loop);
                            }
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                }
            });

            // Create Desktop Overlay Flow Bar + System Tray + Close-to-Tray + Quiet Startup
            #[cfg(desktop)]
            {
                if let Some(hub_w) = app.get_webview_window("hub") {
                    if prefs.quiet_startup {
                        let _ = hub_w.hide();
                    }
                    let hw = hub_w.clone();
                    hub_w.on_window_event(move |ev| {
                        if let tauri::WindowEvent::CloseRequested { api, .. } = ev {
                            api.prevent_close();
                            let _ = hw.hide();
                        }
                    });
                }
                let overlay = WebviewWindowBuilder::new(
                    app,
                    "overlay",
                    WebviewUrl::App("index.html?view=overlay".into()),
                )
                .title("Local Flow Bar")
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .focused(false)
                .focusable(false)
                .visible(false)
                .inner_size(148.0, 44.0)
                .build();

                let now_ms = Utc::now().timestamp_millis();
                let is_snoozed = prefs
                    .snoozed_until_epoch_ms
                    .is_some_and(|until| until > now_ms);
                let should_show_bar = prefs.show_flow_bar_always && !is_snoozed;

                if let Ok(ov) = overlay {
                    #[cfg(target_os = "windows")]
                    if let Ok(hwnd) = ov.hwnd() {
                        let _ = ctrl.platform.set_window_non_activating(hwnd.0 as isize);
                    }
                    let work_area = ctrl.platform.cursor_monitor_work_area();
                    if let (Some(px), Some(py)) = (prefs.overlay_pos_x, prefs.overlay_pos_y) {
                        let (x, y) = if let Some(rect) = work_area {
                            (
                                px.clamp(rect.x + 6, (rect.x + rect.width - 154).max(rect.x + 6)),
                                py.clamp(rect.y + 6, (rect.y + rect.height - 50).max(rect.y + 6)),
                            )
                        } else {
                            (px, py)
                        };
                        let _ = ov.set_position(tauri::Position::Physical(
                            tauri::PhysicalPosition::new(x, y),
                        ));
                    } else if let Some(rect) = work_area {
                        let (x, y) = match prefs.dock_edge {
                            DockEdge::Bottom => {
                                (rect.x + (rect.width - 148) / 2, rect.y + rect.height - 62)
                            }
                            DockEdge::Left => (rect.x + 16, rect.y + rect.height / 2 - 22),
                            DockEdge::Right => {
                                (rect.x + rect.width - 164, rect.y + rect.height / 2 - 22)
                            }
                        };
                        let _ = ov.set_position(tauri::Position::Physical(
                            tauri::PhysicalPosition::new(x, y),
                        ));
                    }
                    // Show only once positioned and allowed by prefs/snooze state.
                    if should_show_bar {
                        let _ = ov.show();
                    }
                }

                let open_hub_i =
                    MenuItem::with_id(app, "open_hub", "Open Local Flow Hub", true, None::<&str>)?;
                let open_scratch_i = MenuItem::with_id(
                    app,
                    "open_scratchpad",
                    "Open Scratchpad",
                    true,
                    None::<&str>,
                )?;
                let quit_i = MenuItem::with_id(app, "quit", "Quit Local Flow", true, None::<&str>)?;
                let bar_i = MenuItem::with_id(
                    app,
                    "toggle_bar",
                    "Show / Hide Flow Bar",
                    true,
                    None::<&str>,
                )?;
                let tray_menu =
                    Menu::with_items(app, &[&open_hub_i, &open_scratch_i, &bar_i, &quit_i])?;
                let mut tray_builder = TrayIconBuilder::new()
                    .menu(&tray_menu)
                    .tooltip("Local Flow — Voice to Text");
                if let Some(icon) = app.default_window_icon() {
                    tray_builder = tray_builder.icon(icon.clone());
                }
                let _tray = tray_builder
                    .on_tray_icon_event(|tray, ev| {
                        if let TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        } = ev
                        {
                            let _ = open_hub_window(tray.app_handle().clone(), None);
                        }
                    })
                    .on_menu_event(|app, ev| match ev.id.as_ref() {
                        "open_hub" => {
                            let _ = open_hub_window(app.clone(), None);
                        }
                        "open_scratchpad" => {
                            let _ = open_scratchpad_window(app.clone());
                        }
                        "quit" => {
                            let app_q = app.clone();
                            tauri::async_runtime::spawn(async move {
                                let _ = tokio::time::timeout(
                                    std::time::Duration::from_secs(3),
                                    async {
                                        if let Some(ctrl) = app_q.try_state::<Arc<AppController>>()
                                        {
                                            ctrl.stop_mcp_server().await;
                                        }
                                        local_flow_asr::shutdown_warm_whisper_server().await;
                                        local_flow_llm::shutdown_warm_llama_servers().await;
                                    },
                                )
                                .await;
                                app_q.exit(0);
                            });
                        }
                        "toggle_bar" => {
                            if let Some(w) = app.get_webview_window("overlay") {
                                if w.is_visible().unwrap_or(false) {
                                    let _ = w.hide();
                                } else {
                                    let _ = w.show();
                                }
                            }
                        }
                        _ => {}
                    })
                    .build(app)?;

                // Global keyboard/mouse hook loop -> ShortcutStateMachine -> Non-Blocking Async Dispatcher
                let (key_tx, key_rx) = std::sync::mpsc::channel();
                let (sev_tx, mut sev_rx) = tokio::sync::mpsc::unbounded_channel::<ShortcutEvent>();
                let _ = ctrl.platform.start_global_key_listener(key_tx);
                let ctrl_hk = Arc::clone(&ctrl);
                let app_hk = app.handle().clone();

                tauri::async_runtime::spawn(async move {
                    let mut ptt_started_at: Option<std::time::Instant> = None;
                    while let Some(sev) = sev_rx.recv().await {
                        let c = Arc::clone(&ctrl_hk);
                        let a = app_hk.clone();
                        match sev {
                            ShortcutEvent::StartPushToTalk => {
                                ptt_started_at = Some(std::time::Instant::now());
                                let _ = start_dictation_internal(&a, &c, "ptt").await;
                            }
                            ShortcutEvent::StopPushToTalk => {
                                let too_short = ptt_started_at.take().is_some_and(|t| {
                                    t.elapsed() < std::time::Duration::from_millis(180)
                                });
                                if too_short {
                                    stop_and_discard_to_idle(&a, &c).await;
                                } else {
                                    tauri::async_runtime::spawn(async move {
                                        let _ = stop_and_transcribe_internal(&a, &c).await;
                                    });
                                }
                            }
                            ShortcutEvent::ToggleHandsFree => {
                                ptt_started_at = None;
                                let phase = c
                                    .shared
                                    .lock()
                                    .map(|g| g.dictation_phase.clone())
                                    .unwrap_or(DictationPhase::Idle);
                                match phase {
                                    DictationPhase::Processing => {
                                        // Guard against cancelling/overwriting active transcription.
                                        continue;
                                    }
                                    DictationPhase::RecordingHandsFree => {
                                        tauri::async_runtime::spawn(async move {
                                            let _ = stop_and_transcribe_internal(&a, &c).await;
                                        });
                                    }
                                    DictationPhase::RecordingPushToTalk
                                    | DictationPhase::RecordingCommand => {
                                        stop_and_discard_to_idle(&a, &c).await;
                                        let _ =
                                            start_dictation_internal(&a, &c, "hands_free").await;
                                    }
                                    DictationPhase::Error(_) => {
                                        if let Ok(mut g) = c.shared.lock() {
                                            g.dictation_phase = DictationPhase::Idle;
                                        }
                                        let _ =
                                            start_dictation_internal(&a, &c, "hands_free").await;
                                    }
                                    DictationPhase::Idle => {
                                        let _ =
                                            start_dictation_internal(&a, &c, "hands_free").await;
                                    }
                                }
                            }
                            ShortcutEvent::StartCommandMode => {
                                let _ = start_dictation_internal(&a, &c, "command").await;
                            }
                            ShortcutEvent::StopCommandMode => {
                                tauri::async_runtime::spawn(async move {
                                    let _ = stop_and_transcribe_internal(&a, &c).await;
                                });
                            }
                            ShortcutEvent::CancelActive => {
                                ptt_started_at = None;
                                stop_and_discard_to_idle(&a, &c).await;
                            }
                            ShortcutEvent::PasteLastText => {
                                if let Some(txt) = c
                                    .shared
                                    .lock()
                                    .ok()
                                    .and_then(|g| g.last_transcript_text.clone())
                                {
                                    let _ = c.platform.paste_text_into_active_app(&txt, false);
                                }
                            }
                            ShortcutEvent::CopyLastText => {
                                if let Some(txt) = c
                                    .shared
                                    .lock()
                                    .ok()
                                    .and_then(|g| g.last_transcript_text.clone())
                                {
                                    let _ = c.platform.copy_text_to_clipboard(&txt);
                                }
                            }
                            ShortcutEvent::TriggerNotetaker => {
                                let _ = open_hub_window(a, Some("notetaker".to_string()));
                            }
                            ShortcutEvent::TriggerPolish
                            | ShortcutEvent::TriggerCustomPolish
                            | ShortcutEvent::TriggerTransformSlot(_) => {
                                tauri::async_runtime::spawn(async move {
                                    let Some(selected) = c.platform.read_selected_text() else {
                                        return;
                                    };
                                    let prefs = c
                                        .shared
                                        .lock()
                                        .ok()
                                        .map(|g| g.prefs.clone())
                                        .unwrap_or_default();
                                    let card_opt = match sev {
                                        ShortcutEvent::TriggerPolish => prefs
                                            .transform_cards
                                            .iter()
                                            .find(|card| card.id == "polish" && card.enabled)
                                            .cloned(),
                                        ShortcutEvent::TriggerCustomPolish => prefs
                                            .transform_cards
                                            .iter()
                                            .find(|card| {
                                                card.id == "prompt_engineer" && card.enabled
                                            })
                                            .cloned(),
                                        ShortcutEvent::TriggerTransformSlot(slot) => prefs
                                            .transform_cards
                                            .iter()
                                            .filter(|card| !card.is_builtin)
                                            .nth(slot as usize)
                                            .filter(|card| card.enabled)
                                            .cloned(),
                                        _ => None,
                                    };
                                    if let Some(card) = card_opt {
                                        let rules = enabled_rule_texts(&card.rules);
                                        if let Ok(transformed) = run_transform_with_rules(
                                            prefs.effective_general_provider(),
                                            &card.prompt,
                                            &rules,
                                            &card.writing_samples,
                                            &selected,
                                        )
                                        .await
                                        {
                                            if prefs.polish_auto_paste {
                                                let _ = c.platform.paste_text_into_active_app(
                                                    &transformed,
                                                    false,
                                                );
                                            } else {
                                                let _ =
                                                    c.platform.copy_text_to_clipboard(&transformed);
                                            }
                                        }
                                    }
                                });
                            }
                            ShortcutEvent::ToggleTranslation => {
                                let msg = if let Ok(mut g) = c.shared.lock() {
                                    g.prefs.translation_enabled = !g.prefs.translation_enabled;
                                    c.save_prefs_to_disk(&g.prefs);
                                    if g.prefs.translation_enabled {
                                        "🌐 Translate ON".to_string()
                                    } else {
                                        "Translate OFF".to_string()
                                    }
                                } else {
                                    continue;
                                };
                                if let Ok(mut g) = c.shared.lock() {
                                    g.flow_bar_notice = Some(msg.clone());
                                }
                                c.broadcast_state(&a);
                                schedule_clear_flow_bar_notice(a.clone(), Arc::clone(&c), msg, 3);
                            }
                            ShortcutEvent::ViewDiff => {
                                let _ = open_hub_window(a, Some("home".to_string()));
                            }
                        }
                    }
                });

                let ctrl_sm_loop = Arc::clone(&ctrl);
                std::thread::spawn(move || {
                    while let Ok(ev) = key_rx.recv() {
                        if ctrl_sm_loop.shortcuts_paused.load(Ordering::SeqCst) {
                            continue;
                        }
                        let events = if let Ok(mut sm) = ctrl_sm_loop.shortcut_sm.lock() {
                            if ev.is_down {
                                sm.on_key_down(&ev.key, ev.timestamp_ms)
                            } else {
                                sm.on_key_up(&ev.key, ev.timestamp_ms)
                            }
                        } else {
                            Vec::new()
                        };

                        for sev in events {
                            let _ = sev_tx.send(sev);
                        }
                    }
                });
            }

            // 65ms reactive waveform, silent-mic warning, stuck-modifier watchdog, meeting timer & Android overlay bubble bridge loop
            let ctrl_loop = Arc::clone(&ctrl);
            let app_loop = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_millis(65));
                let mut tick_count: u64 = 0;
                let mut silent_warned = false;
                #[cfg(target_os = "android")]
                let mut last_android_phase = String::new();
                loop {
                    interval.tick().await;
                    tick_count = tick_count.wrapping_add(1);

                    // Periodically clear stuck modifier keys (~every 1s).
                    #[cfg(desktop)]
                    if tick_count % 16 == 0 {
                        let now_ms = Utc::now().timestamp_millis().max(0) as u64;
                        if let Ok(mut sm) = ctrl_loop.shortcut_sm.lock() {
                            let _ = sm
                                .clear_stuck_modifiers_if_stale(now_ms, STUCK_MODIFIER_TIMEOUT_MS);
                        }
                    }

                    #[cfg(target_os = "android")]
                    if let Some(ov_act) =
                        local_flow_platform::android::take_pending_overlay_action()
                    {
                        match ov_act.as_str() {
                            "bubble_start" => {
                                let is_idle = ctrl_loop
                                    .shared
                                    .lock()
                                    .map(|g| {
                                        matches!(
                                            g.dictation_phase,
                                            DictationPhase::Idle | DictationPhase::Error(_)
                                        )
                                    })
                                    .unwrap_or(true);
                                if is_idle {
                                    let _ = start_dictation_internal(
                                        &app_loop,
                                        &ctrl_loop,
                                        "hands_free",
                                    )
                                    .await;
                                }
                            }
                            "bubble_stop" => {
                                let _ = stop_and_transcribe_internal(&app_loop, &ctrl_loop).await;
                            }
                            "bubble_cancel" => {
                                stop_and_discard_to_idle(&app_loop, &ctrl_loop).await;
                            }
                            "bubble_open_hub" => {
                                let _ = open_hub_window(app_loop.clone(), None);
                            }
                            _ => {}
                        }
                    }

                    let mut state_changed = false;
                    let mut emitted_levels: Option<Vec<f32>> = None;
                    let mut pause_chunk_candidate: Option<(
                        Vec<f32>,
                        usize,
                        usize,
                        u64,
                        AsrProviderConfig,
                        Vec<String>,
                        TranscribeOptions,
                        Vec<String>,
                    )> = None;

                    let rec_snapshot = ctrl_loop.recording.lock().ok().and_then(|r| {
                        r.as_ref().map(|s| {
                            let tail = if tick_count % 6 == 0 {
                                s.tail_rms(10_400)
                            } else {
                                None
                            };
                            (s.current_levels(), s.is_mic_silent(), tail)
                        })
                    });
                    if let Some((lv, is_silent, tail_info)) = rec_snapshot {
                        #[cfg(target_os = "android")]
                        if tick_count % 2 == 0 {
                            let rms = lv.iter().copied().sum::<f32>() / (lv.len().max(1) as f32);
                            local_flow_platform::android::set_android_overlay_status(
                                "recording",
                                rms,
                                if is_silent {
                                    "Mic seems silent…"
                                } else {
                                    "Listening…"
                                },
                            );
                        }
                        emitted_levels = Some(lv.clone());
                        if let Ok(mut g) = ctrl_loop.shared.lock() {
                            g.audio_levels = lv;
                            if is_silent && !silent_warned {
                                silent_warned = true;
                                g.flow_bar_notice =
                                    Some("Mic seems silent — check input device".to_string());
                                state_changed = true;
                            } else if !is_silent && silent_warned {
                                silent_warned = false;
                                if g.flow_bar_notice
                                    .as_deref()
                                    .is_some_and(|n| n.starts_with("Mic seems silent"))
                                {
                                    g.flow_bar_notice = None;
                                }
                                state_changed = true;
                            }
                        }

                        // Background speech-pause clause chunking on desktop during long (>4s) dictations.
                        #[cfg(desktop)]
                        if !is_silent {
                            if let Some((total_len, tail_rms)) = tail_info {
                                let (is_dictating_text, prefs_snap) = ctrl_loop
                                    .shared
                                    .lock()
                                    .map(|g| {
                                        (
                                            matches!(
                                                g.dictation_phase,
                                                DictationPhase::RecordingPushToTalk
                                                    | DictationPhase::RecordingHandsFree
                                            ),
                                            g.prefs.clone(),
                                        )
                                    })
                                    .unwrap_or_default();
                                let cur_gen = ctrl_loop.dictation_gen.load(Ordering::SeqCst);
                                if is_dictating_text && tail_rms < 0.0028 {
                                    let maybe_range = ctrl_loop
                                        .live_dictation_chunk
                                        .lock()
                                        .ok()
                                        .and_then(|mut ch| {
                                            if ch.gen_ticket == cur_gen
                                                && !ch.in_flight
                                                && total_len.saturating_sub(ch.transcribed_until)
                                                    >= 64_000
                                            {
                                                let end_idx = total_len.saturating_sub(1_600);
                                                if end_idx > ch.transcribed_until + 32_000 {
                                                    ch.in_flight = true;
                                                    return Some((ch.transcribed_until, end_idx));
                                                }
                                            }
                                            None
                                        });
                                    if let Some((start_idx, end_idx)) = maybe_range {
                                        let slice_start = start_idx.saturating_sub(3_200);
                                        let pcm = ctrl_loop
                                            .recording
                                            .lock()
                                            .ok()
                                            .and_then(|r| {
                                                r.as_ref().map(|s| {
                                                    s.read_samples_range(slice_start, end_idx)
                                                })
                                            })
                                            .unwrap_or_default();
                                        if pcm.len() >= 16_000 {
                                            let dict_terms = ctrl_loop
                                                .db
                                                .top_dictionary_prompt_terms()
                                                .unwrap_or_default();
                                            let asr_opts = build_transcribe_options(
                                                &prefs_snap,
                                                &ctrl_loop.models_dir,
                                            );
                                            pause_chunk_candidate = Some((
                                                pcm,
                                                start_idx,
                                                end_idx,
                                                cur_gen,
                                                prefs_snap.asr_provider,
                                                prefs_snap.selected_languages,
                                                asr_opts,
                                                dict_terms,
                                            ));
                                        } else if let Ok(mut ch) =
                                            ctrl_loop.live_dictation_chunk.lock()
                                        {
                                            ch.in_flight = false;
                                        }
                                    }
                                }
                            }
                        }
                    } else if silent_warned {
                        silent_warned = false;
                    }

                    if let Some((
                        pcm,
                        _start_idx,
                        end_idx,
                        gen_ticket,
                        asr_provider,
                        langs,
                        asr_opts,
                        dict_terms,
                    )) = pause_chunk_candidate
                    {
                        if let Ok(mut slot) = ctrl_loop.live_dictation_task.try_lock() {
                            if slot.is_none() {
                                let ctrl_bg = Arc::clone(&ctrl_loop);
                                *slot = Some(tauri::async_runtime::spawn(async move {
                                    let res = transcribe_audio_with_options(
                                        &asr_provider,
                                        &ctrl_bg.models_dir,
                                        &pcm,
                                        &langs,
                                        &dict_terms,
                                        asr_opts,
                                    )
                                    .await;
                                    if let Ok(mut ch) = ctrl_bg.live_dictation_chunk.lock() {
                                        if ch.gen_ticket == gen_ticket {
                                            if let Ok(out) = res {
                                                let piece = out.text.trim();
                                                if !piece.is_empty() {
                                                    ch.accumulated_text =
                                                        if ch.accumulated_text.trim().is_empty() {
                                                            piece.to_string()
                                                        } else {
                                                            merge_overlapping_transcripts(
                                                                &ch.accumulated_text,
                                                                piece,
                                                            )
                                                        };
                                                    if ch.detected_language.is_none() {
                                                        ch.detected_language =
                                                            out.detected_language;
                                                    }
                                                }
                                                ch.transcribed_until = end_idx;
                                            }
                                            ch.in_flight = false;
                                        }
                                    }
                                    if let Ok(mut s) = ctrl_bg.live_dictation_task.try_lock() {
                                        *s = None;
                                    }
                                }));
                            } else if let Ok(mut ch) = ctrl_loop.live_dictation_chunk.lock() {
                                ch.in_flight = false;
                            }
                        } else if let Ok(mut ch) = ctrl_loop.live_dictation_chunk.lock() {
                            ch.in_flight = false;
                        }
                    }

                    if let Ok(mut g) = ctrl_loop.shared.lock() {
                        if let MeetingPhase::Recording {
                            started_at,
                            ref mut elapsed_secs,
                            ..
                        } = g.meeting_phase
                        {
                            let next_secs = (Utc::now() - started_at).num_seconds().max(0) as u64;
                            if next_secs != *elapsed_secs {
                                *elapsed_secs = next_secs;
                                state_changed = true;
                            }
                        }
                        #[cfg(target_os = "android")]
                        {
                            let (ph_tag, msg) = match &g.dictation_phase {
                                DictationPhase::Idle => ("idle", String::new()),
                                DictationPhase::RecordingPushToTalk
                                | DictationPhase::RecordingHandsFree
                                | DictationPhase::RecordingCommand => {
                                    ("recording", "Listening…".into())
                                }
                                DictationPhase::Processing => {
                                    ("processing", "Transcribing…".into())
                                }
                                DictationPhase::Error(e) => ("error", e.clone()),
                            };
                            let key = format!("{ph_tag}:{msg}");
                            if key != last_android_phase {
                                last_android_phase = key;
                                if ph_tag != "recording" {
                                    local_flow_platform::android::set_android_overlay_status(
                                        ph_tag, 0.0, &msg,
                                    );
                                }
                            }
                        }
                    }
                    if let Some(lv) = emitted_levels {
                        let _ = app_loop.emit("local-flow://audio-levels", &lv);
                    }
                    if state_changed {
                        ctrl_loop.broadcast_state(&app_loop);
                    }
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_shared_state,
            update_prefs,
            start_dictation,
            stop_and_transcribe,
            cancel_dictation,
            dismiss_flow_bar_notice,
            run_action_chip,
            undo_action_chip,
            dismiss_action_chips,
            list_history,
            get_history_audio,
            toggle_flag_history,
            toggle_revert_ai,
            delete_history_item,
            retry_history_audio,
            copy_text,
            list_dictionary,
            upsert_dictionary_entry,
            update_dictionary_entry,
            toggle_star_dictionary,
            bulk_delete_dictionary,
            export_dictionary_csv,
            list_dictionary_suggestions,
            accept_dictionary_suggestion,
            dismiss_dictionary_suggestion,
            delete_dictionary_entry,
            import_dictionary_csv,
            list_notes,
            upsert_note,
            delete_note,
            list_note_versions,
            run_transform_card,
            run_transform_with_rules_cmd,
            run_custom_prompt_on_text,
            list_meetings,
            delete_meeting,
            assign_meeting_folder,
            list_folders,
            create_folder,
            list_todos,
            add_todo,
            toggle_todo,
            delete_todo,
            update_todo_schedule,
            list_upcoming_todos,
            export_meeting_ics,
            list_audio_devices,
            save_overlay_position,
            validate_shortcut_cmd,
            get_cloud_ai_presets,
            regenerate_mcp_token,
            get_usage_stats_range,
            set_active_style,
            start_meeting_recording,
            stop_meeting_recording,
            import_media_file_for_notetaker,
            import_media_bytes_for_notetaker,
            save_meeting_notes,
            regenerate_meeting_summary,
            ask_notetaker,
            search_knowledge_base,
            get_kb_stats,
            rebuild_kb_index,
            discover_ollama_models_cmd,
            test_ai_provider,
            list_models,
            download_model,
            cancel_model_download,
            remove_model,
            models_directory,
            open_models_folder,
            get_android_permission_status,
            request_android_runtime_permissions,
            open_android_permission_settings,
            set_android_overlay_bubble,
            take_android_pending_action,
            export_backup_zip,
            import_backup_zip,
            list_notifications,
            mark_notifications_read,
            open_hub_window,
            open_scratchpad_window,
            open_context_menu,
            close_context_menu,
            resize_overlay,
            start_drag_overlay,
            show_flow_bar,
            snooze_flow_bar_1h,
            set_shortcut_recording,
            get_mcp_status,
            rename_folder,
            delete_folder,
            list_contacts,
            upsert_contact,
            delete_contact,
            list_meeting_mentions,
            add_meeting_mention,
            delete_meeting_mention,
            list_ask_skills,
            upsert_ask_skill,
            delete_ask_skill,
            list_notetaker_chats,
            list_notetaker_chat_messages,
            clear_notetaker_chat,
            update_meeting_speakers,
            import_transcript_file,
            run_ask_skill_on_meeting,
            check_for_updates_cmd,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Local Flow");

    app.run(|app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            if let Some(ctrl) = app_handle.try_state::<Arc<AppController>>() {
                let ctrl_exit = Arc::clone(&*ctrl);
                let _ = tauri::async_runtime::block_on(async move {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_secs(2),
                        ctrl_exit.stop_mcp_server(),
                    )
                    .await;
                });
            }
            #[cfg(desktop)]
            {
                let _ = tauri::async_runtime::block_on(async {
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), async {
                        local_flow_asr::shutdown_warm_whisper_server().await;
                        local_flow_llm::shutdown_warm_llama_servers().await;
                    })
                    .await;
                });
            }
        }
    });
}
