use chrono::{TimeZone, Utc};
#[cfg(desktop)]
use local_flow_asr::prewarm_local_asr;
use local_flow_asr::{
    builtin_model_catalog, delete_model, download_model_resumable, transcribe_audio,
    transcribe_long_audio_chunked,
};
use local_flow_audio::{
    decode_media_bytes_to_mono_16k, decode_media_to_mono_16k, encode_wav_16k,
    estimate_speech_duration_secs, play_chime_async, ChimeKind, RecordingSession,
};
use local_flow_core::{
    ActiveWindowContext, AndroidPermissionStatus, AskNotetakerResponse, AsrProviderConfig,
    ChipGenerationTracker, DictationPhase, DictionaryEntry, FlowStyle, FolderItem, HistoryItem,
    KbSearchResult, KbStats, LastDictation, LlmProviderConfig, MeetingItem, MeetingPhase,
    ModelCatalogEntry, ModelDownloadProgress, ModelKind, NoteItem, NoteVersion,
    NotetakerCaptureSource, NotificationItem, SharedAppState, ShortcutAction, ShortcutStateMachine,
    TodoItem, TranscriptSegment, UserPrefs,
};
#[cfg(desktop)]
use local_flow_core::{DockEdge, ShortcutEvent};
use local_flow_db::{chunk_text_for_kb, Database};
#[cfg(desktop)]
use local_flow_llm::prewarm_local_llm;
use local_flow_llm::{
    compute_embedding, execute_command_mode, generate_meeting_ics, has_usable_llm,
    is_predominantly_bengali, parse_action_item_with_due, process_dictation,
    proofread_bengali_text, resolve_embedding_model_path, run_llm_prompt, run_post_dictation_chip,
    run_transform, summarize_meeting_with_options, translate_text, CommandOutcome,
    SummaryOutputLang, SummaryStyle,
};
use local_flow_platform::{create_platform_bridge, prefers_shift_insert, PlatformBridge};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};
use uuid::Uuid;

#[cfg(desktop)]
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    WebviewUrl, WebviewWindowBuilder,
};

pub struct ActiveMeetingCapture {
    pub meeting_id: String,
    pub session: RecordingSession,
    pub audio_language: Option<String>,
    pub summary_language: Option<String>,
}

pub struct AppController {
    pub db: Database,
    pub platform: Box<dyn PlatformBridge>,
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
    /// Monotonic generation tracker preventing stale post-dictation chip results from applying.
    pub chip_gen: Arc<ChipGenerationTracker>,
    /// Stores pre-expansion Flow Bar position so it glides back after chips auto-hide.
    pub overlay_pre_chip_pos: Mutex<Option<(i32, i32)>>,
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
    #[cfg(desktop)]
    {
        let asr_dir = models_dir.clone();
        if let AsrProviderConfig::LocalWhisper { model_id, .. } = prefs.asr_provider.clone() {
            tauri::async_runtime::spawn(async move {
                prewarm_local_asr(&asr_dir, &model_id).await;
            });
        }
        let llm_provider = prefs.effective_summarizer_provider().clone();
        if let LlmProviderConfig::LocalLlamaCpp { model_id } = llm_provider {
            tauri::async_runtime::spawn(async move {
                prewarm_local_llm(&models_dir, &model_id).await;
            });
        }
    }
    #[cfg(not(desktop))]
    let _ = (models_dir, prefs);
}

impl AppController {
    fn broadcast_state(&self, app: &AppHandle) {
        if let Ok(guard) = self.shared.lock() {
            let _ = app.emit("local-flow://state", &*guard);
        }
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
        if let Ok(stats) = self.db.compute_usage_stats(Utc::now()) {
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
    tauri::async_runtime::spawn(async move {
        if resolve_embedding_model_path(&ctrl.models_dir).is_none() {
            return;
        }
        for _ in 0..10 {
            let pending = ctrl
                .db
                .list_kb_null_embedding_chunks(64)
                .unwrap_or_default();
            if pending.is_empty() {
                break;
            }
            let mut updated_any = false;
            for (chunk_id, text) in pending {
                if let Ok(vec) = compute_embedding(&ctrl.models_dir, &text, false).await {
                    if !vec.is_empty() && ctrl.db.set_kb_chunk_embedding(&chunk_id, &vec).is_ok() {
                        updated_any = true;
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

async fn start_dictation_internal(
    app: &AppHandle,
    ctrl: &AppController,
    mode: &str,
) -> Result<(), String> {
    {
        let mut guard = ctrl.shared.lock().map_err(|e| e.to_string())?;
        if !matches!(
            guard.dictation_phase,
            DictationPhase::Idle | DictationPhase::Error(_)
        ) {
            return Ok(());
        }
        ctrl.chip_gen.invalidate();
        guard.last_dictation = None;
    }

    let (_device_id, sounds_on, asr_missing) = {
        let guard = ctrl.shared.lock().map_err(|e| e.to_string())?;
        let missing = match &guard.prefs.asr_provider {
            AsrProviderConfig::LocalWhisper { model_id, .. }
                if local_flow_asr::resolve_model_path(&ctrl.models_dir, model_id).is_none() =>
            {
                Some(model_id.clone())
            }
            _ => None,
        };
        (
            guard.prefs.override_audio_device_id.clone(),
            guard.prefs.enable_sounds,
            missing,
        )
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
    let session = match RecordingSession::start(_device_id.as_deref()) {
        Ok(s) => s,
        Err(e) => {
            let msg = e.to_string();
            if let Ok(mut guard) = ctrl.shared.lock() {
                guard.dictation_phase = DictationPhase::Error(msg.clone());
            }
            ctrl.broadcast_state(app);
            return Err(msg);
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

    let started = std::time::Instant::now();
    let (was_command, prefs, ctx) = {
        let mut guard = ctrl.shared.lock().map_err(|e| e.to_string())?;
        let is_cmd = matches!(guard.dictation_phase, DictationPhase::RecordingCommand);
        guard.dictation_phase = DictationPhase::Processing;
        (is_cmd, guard.prefs.clone(), guard.active_context.clone())
    };
    if prefs.enable_sounds {
        play_chime_async(ChimeKind::DictationStop);
    }
    ctrl.broadcast_state(app);

    let samples = session.stop_and_take_samples();
    let duration_secs = samples.len() as f64 / 16_000.0;
    let speech_secs = estimate_speech_duration_secs(&samples);

    let dict_terms = ctrl.db.top_dictionary_prompt_terms().unwrap_or_default();
    let asr_res = transcribe_audio(
        &prefs.asr_provider,
        &ctrl.models_dir,
        &samples,
        &prefs.selected_languages,
        &dict_terms,
    )
    .await;

    let output = match asr_res {
        Ok(o) => o,
        Err(err) => {
            if prefs.enable_sounds {
                play_chime_async(ChimeKind::Error);
            }
            if let Ok(mut guard) = ctrl.shared.lock() {
                guard.dictation_phase = DictationPhase::Error(err.to_string());
            }
            ctrl.broadcast_state(app);
            return Err(err.to_string());
        }
    };

    if output.text.trim().is_empty() {
        if let Ok(mut guard) = ctrl.shared.lock() {
            guard.dictation_phase = DictationPhase::Idle;
        }
        ctrl.broadcast_state(app);
        return Ok(());
    }

    let mut final_text: String;
    let mut command_label: Option<String> = None;
    let mut num_corrected = 0;
    let mut num_dict_rep = 0;
    let mut applied_style = FlowStyle::Formal;
    let mut is_web_search = false;

    if was_command {
        let selected = ctrl.platform.read_selected_text();
        command_label = Some(output.text.clone());
        match execute_command_mode(
            &output.text,
            selected.as_deref(),
            prefs.effective_general_provider(),
        )
        .await
        {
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
    } else {
        let dict_entries = ctrl.db.list_dictionary(None).unwrap_or_default();
        let outcome = process_dictation(
            &output.text,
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
        num_corrected = outcome.num_words_corrected;
        num_dict_rep = outcome.num_dictionary_replacements;
        applied_style = outcome.applied_style;
        final_text = outcome.formatted_text;
    }

    let llm_provider = prefs.effective_general_provider().clone();
    let should_proofread_bn = !is_web_search
        && prefs.proofread_bn_auto
        && (output.detected_language.as_deref() == Some("bn")
            || is_predominantly_bengali(&final_text));
    let should_translate = !is_web_search && prefs.translation_enabled;
    let llm_ready = has_usable_llm(&llm_provider);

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
                if let Ok(proofed) = proofread_bengali_text(&working, &llm_provider).await {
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
                if let Ok(tr) = translate_text(
                    &working,
                    prefs.translation_direction,
                    applied_style,
                    &llm_provider,
                )
                .await
                {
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

    if !ctx.is_sensitive_field && !text_to_paste.is_empty() {
        let shift_ins = prefers_shift_insert(&ctx.app_name);
        let _ = ctrl
            .platform
            .paste_text_into_active_app(&text_to_paste, shift_ins);
        #[cfg(target_os = "android")]
        {
            local_flow_platform::android::set_android_overlay_status("copied", 0.0, "Copied ✓");
        }
        if prefs.enable_sounds {
            play_chime_async(ChimeKind::Paste);
        }
    }

    let id = Uuid::new_v4().to_string();
    let word_count = final_text.split_whitespace().count() as i32;
    let wav_blob = encode_wav_16k(&samples).ok();
    let item = HistoryItem {
        transcript_entity_id: id.clone(),
        asr_text: output.text,
        formatted_text: final_text.clone(),
        edited_text: None,
        tone_matched_text: None,
        timestamp: Utc::now(),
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
        detected_language: output.detected_language,
        transcript_command: command_label,
        has_reverted_ai: false,
        num_words_corrected: num_corrected,
        num_dictionary_replacements: num_dict_rep,
        is_archived: false,
        has_audio_blob: wav_blob.is_some(),
        feedback: None,
        translated_text: pre_translated_text.clone(),
    };

    let persist_history = !matches!(
        prefs.local_data_policy,
        local_flow_core::LocalDataPolicy::NeverStore
    );
    if persist_history {
        let _ = ctrl.db.insert_history(&item, wav_blob.as_deref());
        let _ = ctrl.db.enforce_retention_policy(prefs.local_data_policy);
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

    #[cfg(desktop)]
    let show_chips = !was_command
        && !is_web_search
        && prefs.action_chips_enabled
        && !prefs.action_chips.is_empty()
        && !text_to_paste.trim().is_empty();
    #[cfg(not(desktop))]
    let show_chips = false;

    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.dictation_phase = DictationPhase::Idle;
        guard.last_transcript_id = Some(id.clone());
        guard.last_transcript_text = Some(text_to_paste.clone());
        if pre_translated_text.is_some() {
            guard.flow_bar_notice = Some("🌐 Translated ✓".to_string());
        }
        if show_chips {
            ctrl.chip_gen.invalidate();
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
    if pre_translated_text.is_some() {
        schedule_clear_flow_bar_notice(
            app.clone(),
            Arc::clone(ctrl),
            "🌐 Translated ✓".to_string(),
            4,
        );
    }

    if !prefs.translate_before_paste
        && (should_proofread_bn || should_translate)
        && !final_text.trim().is_empty()
    {
        if !llm_ready {
            ctrl.refresh_stats();
            ctrl.broadcast_state(app);
            maybe_notify_missing_llm(app, ctrl);
            return Ok(());
        }

        if let Ok(mut guard) = ctrl.shared.lock() {
            guard.is_translating = true;
        }
        ctrl.refresh_stats();
        ctrl.broadcast_state(app);

        let app_bg = app.clone();
        let ctrl_bg = Arc::clone(ctrl);
        let hist_id = id;
        let orig_text = final_text;
        let dir = prefs.translation_direction;
        let paste_label = paste_last_shortcut_label(&prefs);

        tauri::async_runtime::spawn(async move {
            let mut working = orig_text.clone();
            if should_proofread_bn {
                if let Ok(proofed) = proofread_bengali_text(&working, &llm_provider).await {
                    if !proofed.trim().is_empty() {
                        working = proofed;
                    }
                }
            }

            let mut notice_msg: Option<String> = None;
            if should_translate {
                if let Ok(tr) = translate_text(&working, dir, applied_style, &llm_provider).await {
                    if !tr.trim().is_empty() {
                        if persist_history {
                            let _ = ctrl_bg.db.update_history_translation(&hist_id, &tr);
                        }
                        let msg = format!("Translated ✓ — {paste_label}");
                        if let Ok(mut guard) = ctrl_bg.shared.lock() {
                            guard.last_transcript_text = Some(tr.clone());
                            guard.flow_bar_notice = Some(msg.clone());
                            if let Some(ref mut ld) = guard.last_dictation {
                                if ld.active_chip.is_none() && !ld.can_undo {
                                    ld.current = tr;
                                }
                            }
                        }
                        notice_msg = Some(msg);
                    }
                }
            } else if should_proofread_bn && working != orig_text {
                let msg = format!("বাংলা শুদ্ধি ✓ — {paste_label}");
                if let Ok(mut guard) = ctrl_bg.shared.lock() {
                    guard.last_transcript_text = Some(working);
                    guard.flow_bar_notice = Some(msg.clone());
                }
                notice_msg = Some(msg);
            }

            if let Ok(mut guard) = ctrl_bg.shared.lock() {
                guard.is_translating = false;
            }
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
        sm.update_bindings(&prefs.shortcuts, prefs.triple_tap_notetaker);
    }
    let ready = ctrl.is_configured_asr_ready(&prefs);
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.prefs = prefs.clone();
        guard.active_model_ready = ready;
    }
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
    let (input_text, app_name, provider) = {
        let mut guard = ctrl.shared.lock().map_err(|e| e.to_string())?;
        let app_name = guard.active_context.app_name.clone();
        let provider = guard.prefs.effective_general_provider().clone();
        let Some(ref mut ld) = guard.last_dictation else {
            return Ok(());
        };
        let input = ld.current.clone();
        ld.active_chip = Some(chip.clone());
        ld.chips_hidden_until = Utc::now().timestamp_millis() + 12_000;
        (input, app_name, provider)
    };

    let ticket = ctrl.chip_gen.next_ticket();
    ctrl.broadcast_state(&app);

    let app_bg = app.clone();
    let ctrl_bg = Arc::clone(&ctrl);
    tauri::async_runtime::spawn(async move {
        let res = run_post_dictation_chip(&chip, &input_text, &provider).await;
        if !ctrl_bg.chip_gen.is_current(ticket) {
            return;
        }
        match res {
            Ok(updated) if !updated.trim().is_empty() => {
                let shift_ins = prefers_shift_insert(&app_name);
                if let Ok(mut guard) = ctrl_bg.shared.lock() {
                    if let Some(ref mut ld) = guard.last_dictation {
                        ld.previous = Some(ld.current.clone());
                        ld.current = updated.clone();
                        ld.can_undo = true;
                        ld.active_chip = None;
                        ld.chips_hidden_until = Utc::now().timestamp_millis() + 8_000;
                    }
                    guard.last_transcript_text = Some(updated.clone());
                }
                ctrl_bg.broadcast_state(&app_bg);
                let _ = ctrl_bg
                    .platform
                    .paste_text_into_active_app(&updated, shift_ins);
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
    let (restored, app_name) = {
        let mut guard = ctrl.shared.lock().map_err(|e| e.to_string())?;
        let app_name = guard.active_context.app_name.clone();
        let Some(ref mut ld) = guard.last_dictation else {
            return Ok(());
        };
        let target = ld.previous.take().unwrap_or_else(|| ld.original.clone());
        ld.current = target.clone();
        ld.can_undo = false;
        ld.active_chip = None;
        ld.chips_hidden_until = Utc::now().timestamp_millis() + 8_000;
        guard.last_transcript_text = Some(target.clone());
        (target, app_name)
    };
    ctrl.broadcast_state(&app);
    let _ = ctrl
        .platform
        .paste_text_into_active_app(&restored, prefers_shift_insert(&app_name));
    schedule_hide_action_chips(app, Arc::clone(&ctrl), 8_200);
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
    let samples: Vec<f32> = wav_bytes
        .chunks_exact(2)
        .skip(22)
        .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / i16::MAX as f32)
        .collect();
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    let dict_terms = ctrl.db.top_dictionary_prompt_terms().unwrap_or_default();
    let out = transcribe_audio(
        &prefs.asr_provider,
        &ctrl.models_dir,
        &samples,
        &prefs.selected_languages,
        &dict_terms,
    )
    .await
    .map_err(|e| e.to_string())?;
    ctrl.db
        .push_notification("suggestion", "Retry Complete", &out.text)
        .map_err(|e| e.to_string())?;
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
    run_transform(
        prefs.effective_general_provider(),
        &card.prompt,
        &card.writing_samples,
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
    run_transform(
        prefs.effective_general_provider(),
        &instruction,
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
    let (clean_title, parsed_due) = parse_action_item_with_due(&title, now);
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
    ensure_android_mic_permission()?;
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    let _device_id = prefs.override_audio_device_id.clone();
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
    let session = RecordingSession::start_with_source(_device_id.as_deref(), capture_source)
        .map_err(|e| e.to_string())?;
    let meeting_id = Uuid::new_v4().to_string();
    let now = Utc::now();
    let source_label = match capture_source {
        NotetakerCaptureSource::MicAndSystem => "You + System/Video",
        NotetakerCaptureSource::SystemOnly => "Video/System Audio",
        NotetakerCaptureSource::MicOnly => "You (Mic)",
    };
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
        })
        .map_err(|e| e.to_string())?;

    if let Ok(mut mr) = ctrl.meeting_recording.lock() {
        *mr = Some(ActiveMeetingCapture {
            meeting_id: meeting_id.clone(),
            session,
            audio_language,
            summary_language,
        });
    }
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.meeting_phase = MeetingPhase::Recording {
            meeting_id,
            started_at: now,
            elapsed_secs: 0,
        };
    }
    ctrl.broadcast_state(&app);
    Ok(())
}

#[tauri::command]
async fn stop_meeting_recording(
    app: AppHandle,
    ctrl: State<'_, Arc<AppController>>,
) -> Result<(), String> {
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

    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.meeting_phase = MeetingPhase::Summarizing {
            meeting_id: meeting_id.clone(),
        };
    }
    ctrl.broadcast_state(&app);

    let dict_terms = ctrl.db.top_dictionary_prompt_terms().unwrap_or_default();
    let langs = resolve_meeting_languages(audio_language.as_deref(), &prefs.selected_languages);
    let out_lang = SummaryOutputLang::from_str_opt(summary_language.as_deref());
    let segments: Vec<TranscriptSegment> = match transcribe_long_audio_chunked(
        &prefs.asr_provider,
        &ctrl.models_dir,
        &samples,
        &langs,
        &dict_terms,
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

    if let Ok(mut meetings) = ctrl.db.list_meetings() {
        if let Some(m) = meetings.iter_mut().find(|m| m.id == meeting_id) {
            m.ended_at = Some(Utc::now());
            m.modified_at = Utc::now();
            m.recorded_ms = recorded_ms;
            m.transcript = segments.clone();
            m.summary = summarize_meeting_with_options(
                prefs.effective_summarizer_provider(),
                &m.title,
                &segments,
                &m.notes,
                SummaryStyle::Balanced,
                out_lang,
            )
            .await
            .unwrap_or_default();
            let _ = ctrl.db.upsert_meeting(m);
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
    let segments: Vec<TranscriptSegment> = match transcribe_long_audio_chunked(
        &prefs.asr_provider,
        &ctrl.models_dir,
        &samples_16k,
        &langs,
        &dict_terms,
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
    };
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

    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.meeting_phase = MeetingPhase::Idle;
    }
    ctrl.broadcast_state(app);
    Ok(item)
}

fn extract_todos_from_summary(db: &Database, meeting_id: Option<&str>, summary: &str) {
    let existing: Vec<String> = db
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
        let (clean, parsed_due) = parse_action_item_with_due(rest, now);
        if clean.len() >= 6 && !existing.contains(&clean.to_lowercase()) {
            let _ = db.upsert_todo(&TodoItem {
                id: Uuid::new_v4().to_string(),
                meeting_id: meeting_id.map(str::to_string),
                title: clean.chars().take(160).collect(),
                status: "open".to_string(),
                sort_order: 0,
                created_at: now,
                modified_at: now,
                due_at: parsed_due,
                remind_at: None,
                fired_at: None,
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

#[tauri::command(rename_all = "snake_case")]
async fn ask_notetaker(
    ctrl: State<'_, Arc<AppController>>,
    meeting_id: Option<String>,
    question: String,
    scope: Option<String>,
) -> Result<AskNotetakerResponse, String> {
    let prefs = ctrl.shared.lock().map_err(|e| e.to_string())?.prefs.clone();
    let use_everything = scope.as_deref() == Some("everything");
    let provider = prefs.effective_summarizer_provider().clone();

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
            .search_kb_hybrid(&question, q_vec.as_deref(), 5)
            .map_err(|e| e.to_string())?;
        if hits.is_empty() {
            let _ = ctrl.db.rebuild_kb_text_from_sources();
            hits = ctrl
                .db
                .search_kb_hybrid(&question, q_vec.as_deref(), 5)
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
            let sys = "You are Local Flow Knowledge Base assistant. Answer concisely using ONLY the retrieved context blocks below, preserve English or বাংলা (Bengali), and cite exact sources inline in square brackets like `[history · Title · Time]` or `[note · Title]`.";
            let user_msg = format!("Question: {question}\n\nRetrieved Context:\n{rag_ctx}");
            run_llm_prompt(&provider, sys, &user_msg)
                .await
                .unwrap_or_else(|_| format!("Matching sources:\n\n{rag_ctx}"))
        };
        (ans, hits)
    } else {
        let meetings = ctrl.db.list_meetings().map_err(|e| e.to_string())?;
        let context_blob = meetings
            .iter()
            .filter(|m| meeting_id.as_ref().is_none_or(|id| id == &m.id))
            .take(5)
            .map(|m| {
                let t = m
                    .transcript
                    .iter()
                    .map(|s| format!("[{}] {}", s.speaker_name, s.text))
                    .collect::<Vec<_>>()
                    .join("\n");
                format!(
                    "### {}\nSummary:\n{}\nNotes:\n{}\nTranscript:\n{}",
                    m.title, m.summary, m.notes, t
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n---\n\n");

        let ans = if !has_usable_llm(&provider) {
            let q_words: Vec<String> = question
                .split_whitespace()
                .map(|w| {
                    w.trim_matches(|c: char| !c.is_alphanumeric())
                        .to_lowercase()
                })
                .filter(|w| w.len() >= 3)
                .collect();
            let mut hits: Vec<String> = Vec::new();
            for m in meetings
                .iter()
                .filter(|m| meeting_id.as_ref().is_none_or(|id| id == &m.id))
                .take(5)
            {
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
                            break;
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
            let user_msg = format!("Question: {question}\n\nRecords:\n{context_blob}");
            run_llm_prompt(&provider, sys, &user_msg)
                .await
                .unwrap_or_else(|e| format!("AI Q&A fallback ({e}):\n\n{context_blob}"))
        };
        (ans, Vec::new())
    };

    let chat_id = if use_everything {
        "kb_global".to_string()
    } else {
        meeting_id.clone().unwrap_or_else(|| "global".into())
    };
    let _ = ctrl.db.append_notetaker_chat(
        &chat_id,
        meeting_id.as_deref(),
        "Ask Local Flow",
        "user",
        &question,
    );
    let _ = ctrl.db.append_notetaker_chat(
        &chat_id,
        meeting_id.as_deref(),
        "Ask Local Flow",
        "assistant",
        &answer,
    );
    Ok(AskNotetakerResponse { answer, citations })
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
        let _ = ctrl.db.rebuild_kb_text_from_sources();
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
    let _ = ctrl
        .db
        .rebuild_kb_text_from_sources()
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
                let _ = ctrl.db.rebuild_kb_text_from_sources();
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
    if let Ok(map) = ctrl.downloads.lock() {
        if let Some(flag) = map.get(&model_id) {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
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
    ctrl.save_prefs_to_disk(&prefs);
    if let Ok(mut guard) = ctrl.shared.lock() {
        guard.prefs = prefs;
    }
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

#[tauri::command]
fn open_hub_window(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("hub") {
        #[cfg(desktop)]
        {
            let _ = w.unminimize();
        }
        let _ = w.show();
        let _ = w.set_focus();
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
            let _ = open_hub_window(app.clone());
        }));
    }
    builder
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
            let shortcut_sm = Arc::new(Mutex::new(ShortcutStateMachine::new(
                &prefs.shortcuts,
                prefs.triple_tap_notetaker,
            )));
            let stats = db.compute_usage_stats(Utc::now()).unwrap_or_default();
            let active_model_ready = match &prefs.asr_provider {
                AsrProviderConfig::LocalWhisper { model_id, .. } => {
                    local_flow_asr::resolve_model_path(&models_dir, model_id).is_some()
                }
                AsrProviderConfig::LocalOnnx { .. } => false,
                AsrProviderConfig::ByokOpenAiCompatible { api_key, .. }
                | AsrProviderConfig::ByokDeepgram { api_key, .. } => !api_key.trim().is_empty(),
            };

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
                db,
                platform: create_platform_bridge(),
                config_path,
                models_dir,
                shared,
                recording: Arc::new(Mutex::new(None)),
                meeting_recording: Arc::new(Mutex::new(None)),
                shortcut_sm,
                shortcuts_paused: Arc::new(AtomicBool::new(false)),
                downloads: Arc::new(Mutex::new(HashMap::new())),
                translation_hint_shown: AtomicBool::new(false),
                chip_gen: Arc::new(ChipGenerationTracker::new()),
                overlay_pre_chip_pos: Mutex::new(None),
            });
            app.manage(Arc::clone(&ctrl));
            spawn_model_prewarm(ctrl.models_dir.clone(), prefs.clone());

            // Background startup KB initial index/backfill + 60s desktop reminder ticker
            let app_bg_loop = app.handle().clone();
            let ctrl_bg_loop = Arc::clone(&ctrl);
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                if let Ok(st) = ctrl_bg_loop
                    .db
                    .kb_stats(resolve_embedding_model_path(&ctrl_bg_loop.models_dir).is_some())
                {
                    if st.total_chunks == 0 {
                        let _ = ctrl_bg_loop.db.rebuild_kb_text_from_sources();
                    }
                    if st.embedding_model_ready {
                        spawn_kb_backfill_embeddings(Arc::clone(&ctrl_bg_loop));
                    }
                }
                loop {
                    let reminders_enabled = ctrl_bg_loop
                        .shared
                        .lock()
                        .map(|g| g.prefs.notifications.reminders)
                        .unwrap_or(true);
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

            // Create Desktop Overlay Flow Bar + System Tray + Close-to-Tray
            #[cfg(desktop)]
            {
                if let Some(hub_w) = app.get_webview_window("hub") {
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
                .visible(false)
                .inner_size(148.0, 44.0)
                .build();

                if let Ok(ov) = overlay {
                    if let Some(rect) = ctrl.platform.cursor_monitor_work_area() {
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
                        // Show only once it is positioned, so no stray frame flashes.
                        let _ = ov.show();
                    } else {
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
                            let _ = open_hub_window(tray.app_handle().clone());
                        }
                    })
                    .on_menu_event(|app, ev| match ev.id.as_ref() {
                        "open_hub" => {
                            let _ = open_hub_window(app.clone());
                        }
                        "open_scratchpad" => {
                            let _ = open_scratchpad_window(app.clone());
                        }
                        "quit" => {
                            app.exit(0);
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

                // Global keyboard/mouse hook loop -> ShortcutStateMachine -> Ordered Async Runner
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
                                    t.elapsed() < std::time::Duration::from_millis(380)
                                });
                                if too_short {
                                    stop_and_discard_to_idle(&a, &c).await;
                                } else {
                                    let _ = stop_and_transcribe_internal(&a, &c).await;
                                }
                            }
                            ShortcutEvent::ToggleHandsFree => {
                                ptt_started_at = None;
                                let is_hands_free = c
                                    .shared
                                    .lock()
                                    .map(|g| {
                                        matches!(
                                            g.dictation_phase,
                                            DictationPhase::RecordingHandsFree
                                        )
                                    })
                                    .unwrap_or(false);
                                if !is_hands_free {
                                    let currently_recording =
                                        c.recording.lock().map(|r| r.is_some()).unwrap_or(false);
                                    if currently_recording {
                                        stop_and_discard_to_idle(&a, &c).await;
                                    } else if let Ok(mut g) = c.shared.lock() {
                                        if matches!(
                                            g.dictation_phase,
                                            DictationPhase::Processing | DictationPhase::Error(_)
                                        ) {
                                            g.dictation_phase = DictationPhase::Idle;
                                        }
                                    }
                                    let _ = start_dictation_internal(&a, &c, "hands_free").await;
                                } else {
                                    let _ = stop_and_transcribe_internal(&a, &c).await;
                                }
                            }
                            ShortcutEvent::StartCommandMode => {
                                let _ = start_dictation_internal(&a, &c, "command").await;
                            }
                            ShortcutEvent::StopCommandMode => {
                                let _ = stop_and_transcribe_internal(&a, &c).await;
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
                                let _ = open_hub_window(a.clone());
                                let _ = a.emit("local-flow://navigate", "notetaker");
                            }
                            ShortcutEvent::TriggerPolish | ShortcutEvent::TriggerCustomPolish => {
                                let card_id = if matches!(sev, ShortcutEvent::TriggerPolish) {
                                    "polish"
                                } else {
                                    "prompt_engineer"
                                };
                                if let Some(selected) = c.platform.read_selected_text() {
                                    let prefs = c
                                        .shared
                                        .lock()
                                        .ok()
                                        .map(|g| g.prefs.clone())
                                        .unwrap_or_default();
                                    if let Some(card) = prefs
                                        .transform_cards
                                        .iter()
                                        .find(|card| card.id == card_id && card.enabled)
                                        .cloned()
                                    {
                                        if let Ok(transformed) = run_transform(
                                            prefs.effective_general_provider(),
                                            &card.prompt,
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
                                }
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
                                let _ = open_hub_window(a.clone());
                                let _ = a.emit("local-flow://navigate", "home");
                            }
                        }
                    }
                });

                let ctrl_sm_loop = Arc::clone(&ctrl);
                std::thread::spawn(move || {
                    while let Ok(ev) = key_rx.recv() {
                        if ctrl_sm_loop
                            .shortcuts_paused
                            .load(std::sync::atomic::Ordering::SeqCst)
                        {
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

            // 65ms reactive waveform, meeting timer & Android overlay bubble bridge loop
            let ctrl_loop = Arc::clone(&ctrl);
            let app_loop = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_millis(65));
                #[cfg(target_os = "android")]
                let mut last_android_phase = String::new();
                loop {
                    interval.tick().await;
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
                                let _ = open_hub_window(app_loop.clone());
                            }
                            _ => {}
                        }
                    }

                    let mut changed = false;
                    let levels = ctrl_loop
                        .recording
                        .lock()
                        .ok()
                        .and_then(|r| r.as_ref().map(|s| s.current_levels()));
                    if let Some(lv) = levels {
                        #[cfg(target_os = "android")]
                        {
                            let rms = lv.iter().copied().sum::<f32>() / (lv.len().max(1) as f32);
                            local_flow_platform::android::set_android_overlay_status(
                                "recording",
                                rms,
                                "Listening…",
                            );
                        }
                        if let Ok(mut g) = ctrl_loop.shared.lock() {
                            g.audio_levels = lv;
                            changed = true;
                        }
                    }
                    if let Ok(mut g) = ctrl_loop.shared.lock() {
                        if let MeetingPhase::Recording {
                            started_at,
                            ref mut elapsed_secs,
                            ..
                        } = g.meeting_phase
                        {
                            *elapsed_secs = (Utc::now() - started_at).num_seconds().max(0) as u64;
                            changed = true;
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
                    if changed {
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
            toggle_revert_ai,
            delete_history_item,
            retry_history_audio,
            copy_text,
            list_dictionary,
            upsert_dictionary_entry,
            delete_dictionary_entry,
            import_dictionary_csv,
            list_notes,
            upsert_note,
            list_note_versions,
            run_transform_card,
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
        ])
        .run(tauri::generate_context!())
        .expect("error while running Local Flow");
}
