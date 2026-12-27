use crate::components::brand::{FlowMark, MicMark, SparkleMark};
use crate::components::icons::{
    IconAlert, IconCheck, IconClose, IconCopy, IconDownload, IconFlag, IconMore, IconPlay,
    IconSearch, IconStop,
};
use crate::{tauri_bridge, AudioLevelsCtx, KbDeepLinkCtx, SettingsTargetTab};
use chrono::Local;
use leptos::prelude::*;
use local_flow_core::{
    AsrProviderConfig, DictationPhase, HistoryItem, SharedAppState, ShortcutAction, TodoItem,
};
use serde::Serialize;

#[derive(Serialize)]
struct IdArg {
    id: String,
}

#[derive(Serialize)]
struct RevertArg {
    id: String,
    reverted: bool,
}

#[derive(Serialize)]
struct FlagArg {
    id: String,
    flagged: bool,
}

#[derive(Serialize)]
struct CopyArg {
    text: String,
}

#[derive(Serialize)]
struct StartDictationArg {
    mode: String,
}

#[derive(Serialize)]
struct UpcomingArg {
    days: Option<i64>,
}

fn shortcut_label_for(state: &SharedAppState, action: ShortcutAction, fallback: &str) -> String {
    let raw = state
        .prefs
        .shortcuts
        .iter()
        .find(|s| s.action == action)
        .map(|s| s.label.as_str())
        .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("not assigned"))
        .unwrap_or(fallback);
    tauri_bridge::format_hotkey_for_os(raw)
}

fn date_group_label(ts_utc: chrono::DateTime<chrono::Utc>) -> (String, String) {
    let local_dt = ts_utc.with_timezone(&Local);
    let today = Local::now().date_naive();
    let d = local_dt.date_naive();
    if d == today {
        (
            d.format("%Y-%m-%d").to_string(),
            "TODAY'S DICTATIONS".to_string(),
        )
    } else if d == today.pred_opt().unwrap_or(today) {
        (d.format("%Y-%m-%d").to_string(), "YESTERDAY".to_string())
    } else {
        (
            d.format("%Y-%m-%d").to_string(),
            local_dt.format("%B %e, %Y").to_string().to_uppercase(),
        )
    }
}

fn group_history_by_date(items: Vec<HistoryItem>) -> Vec<(String, String, Vec<HistoryItem>)> {
    let mut groups: Vec<(String, String, Vec<HistoryItem>)> = Vec::new();
    for item in items {
        let (key, heading) = date_group_label(item.timestamp);
        if let Some(last) = groups.last_mut() {
            if last.0 == key {
                last.2.push(item);
                continue;
            }
        }
        groups.push((key, heading, vec![item]));
    }
    groups
}

fn format_meeting_time(mins: f64) -> String {
    if mins < 1.0 {
        "0 min".to_string()
    } else if mins < 60.0 {
        format!("{} min", mins.round() as i64)
    } else {
        format!("{:.1} hrs", mins / 60.0)
    }
}

fn format_milestone(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{}k", (n as f64 / 1_000.0).round() as u64)
    } else {
        format!("{n}")
    }
}

#[component]
pub fn HubHomeView(
    state: ReadSignal<SharedAppState>,
    on_navigate: Callback<&'static str>,
) -> impl IntoView {
    let (history, set_history) = signal::<Vec<HistoryItem>>(Vec::new());
    let (upcoming, set_upcoming) = signal::<Vec<(TodoItem, String)>>(Vec::new());
    let (search, set_search) = signal(String::new());
    let (copied_id, set_copied_id) = signal::<Option<String>>(None);
    let (copy_seq, set_copy_seq) = signal(0u64);
    let (playing_id, set_playing_id) = signal::<Option<String>>(None);
    let (playing_src, set_playing_src) = signal::<Option<String>>(None);
    let (open_menu_id, set_open_menu_id) = signal::<Option<String>>(None);
    let (action_error, set_action_error) = signal::<Option<String>>(None);

    let kb_deeplink = use_context::<KbDeepLinkCtx>();
    let settings_tab = use_context::<SettingsTargetTab>();

    // Consume deep-link query when arriving from header KB search hit
    Effect::new(move |_| {
        if let Some(ctx) = kb_deeplink {
            if let Some(dl) = ctx.0.get() {
                if dl.source_type == "history" {
                    set_search.set(dl.query);
                    ctx.0.set(None);
                }
            }
        }
    });

    let load_history = move || {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(items) = tauri_bridge::invoke_empty::<Vec<HistoryItem>>("list_history").await
            {
                set_history.set(items);
            }
            if let Ok(due) = tauri_bridge::invoke::<_, Vec<(TodoItem, String)>>(
                "list_upcoming_todos",
                &UpcomingArg { days: Some(7) },
            )
            .await
            {
                set_upcoming.set(due);
            }
        });
    };

    Effect::new(move |_| {
        let _ = state.get().last_transcript_id;
        load_history();
    });

    let toggle_dictation = move |_| {
        set_action_error.set(None);
        let phase = state.get().dictation_phase;
        wasm_bindgen_futures::spawn_local(async move {
            let res = if matches!(phase, DictationPhase::Idle | DictationPhase::Error(_)) {
                tauri_bridge::invoke::<_, ()>(
                    "start_dictation",
                    &StartDictationArg {
                        mode: "hands_free".into(),
                    },
                )
                .await
            } else {
                tauri_bridge::invoke_empty::<()>("stop_and_transcribe").await
            };
            if let Err(err) = res {
                set_action_error.set(Some(err));
            }
        });
    };

    let trigger_copy = move |cid: String, txt: String| {
        let seq = copy_seq.get_untracked().wrapping_add(1);
        set_copy_seq.set(seq);
        wasm_bindgen_futures::spawn_local(async move {
            let _ = tauri_bridge::invoke::<_, ()>("copy_text", &CopyArg { text: txt }).await;
            set_copied_id.set(Some(cid));
            tauri_bridge::set_timeout_ms(1800, move || {
                if copy_seq.get_untracked() == seq {
                    set_copied_id.set(None);
                }
            });
        });
    };

    let toggle_audio_playback = move |id: String| {
        if playing_id.get_untracked().as_deref() == Some(id.as_str()) {
            set_playing_id.set(None);
            set_playing_src.set(None);
            return;
        }
        set_action_error.set(None);
        let id_req = id.clone();
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke::<_, Option<String>>(
                "get_history_audio",
                &IdArg { id: id_req.clone() },
            )
            .await
            {
                Ok(Some(data_uri)) if !data_uri.is_empty() => {
                    set_playing_id.set(Some(id_req));
                    set_playing_src.set(Some(data_uri));
                }
                Ok(_) => {
                    set_action_error.set(Some(
                        "Audio recording is no longer retained for this dictation.".into(),
                    ));
                }
                Err(err) => {
                    set_action_error.set(Some(format!("Could not load audio: {err}")));
                }
            }
        });
    };

    let grouped_history = move || {
        let q = search.get().to_lowercase();
        let filtered: Vec<HistoryItem> = history
            .get()
            .into_iter()
            .filter(|h| {
                q.is_empty()
                    || h.formatted_text.to_lowercase().contains(&q)
                    || h.translated_text
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q)
                    || h.asr_text.to_lowercase().contains(&q)
                    || h.app.as_deref().unwrap_or("").to_lowercase().contains(&q)
            })
            .collect();
        group_history_by_date(filtered)
    };

    let active_engine_subtitle = move || {
        let s = state.get();
        match &s.prefs.asr_provider {
            AsrProviderConfig::LocalWhisper { model_id, .. } => format!("Local · {model_id}"),
            AsrProviderConfig::LocalOnnx { model_id } => format!("ONNX · {model_id}"),
            AsrProviderConfig::ByokOpenAiCompatible { provider_name, .. } => {
                format!("BYOK · {provider_name}")
            }
            AsrProviderConfig::ByokDeepgram { model, .. } => format!("Deepgram · {model}"),
        }
    };

    view! {
        <div class="page-container home-v2-container">
            // Top Greeting & CTA Header
            <div style="display:flex;justify-content:space-between;align-items:flex-end;gap:16px;flex-wrap:wrap;">
                <div>
                    <h1 class="display-title">
                        "Welcome back, " <em>{move || state.get().prefs.display_name}</em>
                    </h1>
                    <p style="margin:6px 0 0;color:var(--ink-muted);font-size:0.93rem;">
                        "Speak naturally in English or বাংলা in any app. 100% local, free, and open-source."
                    </p>
                </div>
                <div style="display:flex;gap:10px;align-items:center;" class="desktop-only">
                    <span class="mono-badge">
                        {move || format!("Hold {}", shortcut_label_for(&state.get(), ShortcutAction::PushToTalk, "Ctrl+Win"))}
                    </span>
                    <button class="btn btn-lilac" on:click=toggle_dictation>
                        {move || if matches!(state.get().dictation_phase, DictationPhase::Idle | DictationPhase::Error(_)) {
                            view! {
                                <span class="btn-icon"><MicMark size=15 /></span>
                                <span>"Start Dictating"</span>
                            }.into_any()
                        } else {
                            view! {
                                <span class="btn-icon"><IconCheck size=14 /></span>
                                <span>"Stop & Paste"</span>
                            }.into_any()
                        }}
                    </button>
                </div>
            </div>

            // Mobile-first Voice Hero Card
            <div class="card mobile-voice-hero">
                <button
                    class=move || match state.get().dictation_phase {
                        DictationPhase::RecordingPushToTalk
                        | DictationPhase::RecordingHandsFree
                        | DictationPhase::RecordingCommand => "mobile-speak-orb is-live",
                        DictationPhase::Processing => "mobile-speak-orb is-busy",
                        _ => "mobile-speak-orb",
                    }
                    on:click=toggle_dictation
                    aria-label="Tap to Speak"
                >
                    <FlowMark size=32 tone="light" />
                </button>
                <div style="text-align:center;">
                    <div style="font-family:var(--font-display);font-size:1.35rem;line-height:1.2;">
                        {move || match state.get().dictation_phase {
                            DictationPhase::RecordingPushToTalk
                            | DictationPhase::RecordingHandsFree => "Listening… Tap to finish",
                            DictationPhase::RecordingCommand => "Command listening…",
                            DictationPhase::Processing => "Polishing transcript…",
                            _ => "Tap Logo to Speak",
                        }}
                    </div>
                    <div style="font-size:0.82rem;color:var(--ink-muted);margin-top:3px;">
                        {move || if state.get().active_model_ready {
                            "Offline Whisper ready · Auto-copies for paste"
                        } else {
                            "Download a free offline model below first"
                        }}
                    </div>
                </div>
            </div>

            // Active live recording / processing EQ bar
            <Show when=move || !matches!(state.get().dictation_phase, DictationPhase::Idle | DictationPhase::Error(_))>
                <div class="card live-voice-card">
                    <div style="display:flex;align-items:center;gap:12px;min-width:0;">
                        <span class="live-dot"></span>
                        <div class="voice-eq-bars" aria-hidden="true">
                            {(0..12).map(|idx| {
                                let audio_ctx = use_context::<AudioLevelsCtx>();
                                view! {
                                    <span
                                        class="voice-eq-bar"
                                        style=move || {
                                            let lv_vec = audio_ctx
                                                .map(|c| c.0.get())
                                                .unwrap_or_else(|| state.get().audio_levels);
                                            let lv = lv_vec
                                                .get(idx)
                                                .copied()
                                                .unwrap_or(0.12)
                                                .clamp(0.08, 1.0);
                                            let h = (lv * 26.0).round() as i32;
                                            format!("height:{h}px;")
                                        }
                                    ></span>
                                }
                            }).collect_view()}
                        </div>
                        <span style="font-weight:600;font-size:0.9rem;">
                            {move || match state.get().dictation_phase {
                                DictationPhase::RecordingCommand => "Voice Command…",
                                DictationPhase::Processing => "Transcribing & polishing…",
                                _ => "Listening offline…",
                            }}
                        </span>
                    </div>
                    <div style="display:flex;gap:8px;align-items:center;">
                        <Show when=move || !matches!(state.get().dictation_phase, DictationPhase::Processing)>
                            <button
                                class="btn btn-sm btn-teal"
                                on:click=move |_| {
                                    wasm_bindgen_futures::spawn_local(async {
                                        let _ = tauri_bridge::invoke_empty::<()>("stop_and_transcribe").await;
                                    });
                                }
                            >
                                <IconCheck size=13 /> " Done"
                            </button>
                            <button
                                class="btn btn-sm btn-ghost"
                                aria-label="Cancel dictation"
                                on:click=move |_| {
                                    wasm_bindgen_futures::spawn_local(async {
                                        let _ = tauri_bridge::invoke_empty::<()>("cancel_dictation").await;
                                    });
                                }
                            >
                                <IconClose size=13 />
                            </button>
                        </Show>
                    </div>
                </div>
            </Show>

            // Actionable error alert
            {move || {
                let err_msg = action_error.get().or_else(|| match state.get().dictation_phase {
                    DictationPhase::Error(m) => Some(m),
                    _ => None,
                });
                err_msg.map(|msg| view! {
                    <div class="card model-alert-banner error-banner" role="alert">
                        <div style="display:flex;align-items:center;gap:10px;min-width:0;flex:1;">
                            <span class="btn-icon" style="color:var(--danger);"><IconAlert size=18 /></span>
                            <span style="font-size:0.86rem;line-height:1.4;">{msg}</span>
                        </div>
                        <button
                            class="btn btn-sm btn-ghost"
                            aria-label="Dismiss error"
                            on:click=move |_| {
                                set_action_error.set(None);
                                wasm_bindgen_futures::spawn_local(async {
                                    let _ = tauri_bridge::invoke_empty::<()>("cancel_dictation").await;
                                });
                            }
                        >
                            <IconClose size=13 />
                        </button>
                    </div>
                })
            }}

            // Missing model warning
            <Show when=move || !state.get().active_model_ready>
                <div class="card model-alert-banner">
                    <div style="display:flex;align-items:center;gap:10px;min-width:0;">
                        <span class="btn-icon" style="color:#f59e0b;"><IconAlert size=18 /></span>
                        <div>
                            <div style="font-weight:600;font-size:0.94rem;">"Speech model not downloaded yet"</div>
                            <div style="font-size:0.84rem;color:var(--ink-muted);">"Download Bangla Whisper Medium Q6_K (610 MB) or Whisper Base (60 MB) once to enable offline dictation."</div>
                        </div>
                    </div>
                    <button
                        class="btn btn-lilac"
                        on:click=move |_| {
                            if let Some(ctx) = settings_tab {
                                ctx.0.set(Some("models"));
                            }
                            on_navigate.run("settings");
                        }
                    >
                        <span class="btn-icon"><IconDownload size=14 /></span>
                        <span>"Download Model"</span>
                    </button>
                </div>
            </Show>

            // Wispr v1.6.1959 2-Column Home Grid
            <div class="home-two-col" style="display:flex;gap:18px;align-items:flex-start;flex-wrap:wrap;">
                // LEFT COLUMN: Search + Date-Grouped Dictation History
                <div class="home-main-col" style="flex:1 1 520px;min-width:0;display:flex;flex-direction:column;gap:14px;">
                    <div class="card-stone" style="display:flex;justify-content:space-between;align-items:center;gap:16px;flex-wrap:wrap;padding:12px 16px;">
                        <div>
                            <div style="font-weight:600;font-size:0.96rem;">"Meeting Notetaker (Bot-free)"</div>
                            <div style="color:var(--ink-muted);font-size:0.84rem;margin-top:2px;">
                                "Capture mic + system audio locally with live transcript, Decisions, & Action Items."
                            </div>
                        </div>
                        <div style="display:flex;gap:8px;align-items:center;">
                            <span class="mono-badge desktop-only">
                                {move || shortcut_label_for(&state.get(), ShortcutAction::OpenMeetingRecorder, "Alt+Win+M")}
                            </span>
                            <button
                                class="btn btn-teal btn-sm"
                                on:click=move |_| {
                                    set_action_error.set(None);
                                    wasm_bindgen_futures::spawn_local(async move {
                                        if let Err(err) = tauri_bridge::invoke_empty::<()>("start_meeting_recording").await {
                                            set_action_error.set(Some(err));
                                        }
                                    });
                                    on_navigate.run("notetaker");
                                }
                            >
                                "Start Meeting"
                            </button>
                        </div>
                    </div>

                    <Show when=move || !upcoming.get().is_empty()>
                        <div class="card" style="display:flex;flex-direction:column;gap:8px;padding:12px 14px;">
                            <div style="display:flex;justify-content:space-between;align-items:center;">
                                <span class="stat-label">"Upcoming Action Items (Next 7 Days)"</span>
                                <button class="btn btn-sm btn-ghost" on:click=move |_| on_navigate.run("notetaker")>"Open Notetaker →"</button>
                            </div>
                            {move || upcoming.get().into_iter().take(5).map(|(todo, meeting_title)| {
                                // Local timezone display (fixes hardcoded UTC bug!)
                                let due_str = todo
                                    .due_at
                                    .map(|d| d.with_timezone(&Local).format("%b %d · %H:%M").to_string())
                                    .unwrap_or_default();
                                view! {
                                    <button
                                        style="display:flex;justify-content:space-between;align-items:center;gap:10px;padding:7px 10px;border-radius:8px;border:1px solid var(--border-subtle);background:var(--bg-elevated);cursor:pointer;text-align:left;color:inherit;"
                                        on:click=move |_| on_navigate.run("notetaker")
                                    >
                                        <span style="font-size:0.86rem;font-weight:500;">{todo.title}</span>
                                        <span class="mono-badge" style="flex-shrink:0;">{format!("{meeting_title} · {due_str}")}</span>
                                    </button>
                                }
                            }).collect_view()}
                        </div>
                    </Show>

                    // History search header
                    <div style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;">
                        <h2 style="font-family:var(--font-display);font-size:1.45rem;font-weight:400;margin:0;">
                            "Dictation History"
                        </h2>
                        <div style="position:relative;flex:1;max-width:300px;min-width:180px;">
                            <span style="position:absolute;left:10px;top:50%;transform:translateY(-50%);color:var(--ink-muted);display:inline-flex;pointer-events:none;">
                                <IconSearch size=13 />
                            </span>
                            <input
                                class="input"
                                style="width:100%;padding:6px 10px 6px 30px;font-size:0.84rem;"
                                placeholder="Search transcripts or apps…"
                                aria-label="Search dictation history"
                                prop:value=search
                                on:input=move |ev| set_search.set(event_target_value(&ev))
                            />
                        </div>
                    </div>

                    <div style="display:flex;flex-direction:column;gap:16px;">
                        <Show
                            when=move || !grouped_history().is_empty()
                            fallback=move || view! {
                                <div class="card" style="text-align:center;padding:34px;">
                                    <div style="font-family:var(--font-display);font-size:1.35rem;">"No dictations yet"</div>
                                    <p style="color:var(--ink-muted);margin:6px 0 0;">
                                        {format!(
                                            "Hold {} anywhere (or click Start Dictating above) to create your first transcript.",
                                            shortcut_label_for(&state.get(), ShortcutAction::PushToTalk, "Ctrl+Win")
                                        )}
                                    </p>
                                </div>
                            }
                        >
                            {move || {
                                let engine_sub = active_engine_subtitle();
                                grouped_history()
                                    .into_iter()
                                    .map(|(date_key, heading, items)| {
                                        let is_today = heading == "TODAY'S DICTATIONS";
                                        let heading_aria = heading.clone();
                                        let eng = engine_sub.clone();
                                        view! {
                                            <section class="history-date-group" aria-label=heading_aria style="display:flex;flex-direction:column;gap:8px;">
                                                <div style="display:flex;justify-content:space-between;align-items:baseline;gap:8px;padding:0 2px;">
                                                    <span style="font-size:0.72rem;font-weight:700;letter-spacing:0.08em;color:var(--ink-muted);">
                                                        {heading}
                                                    </span>
                                                    {if is_today {
                                                        view! {
                                                            <span style="font-size:0.74rem;color:var(--ink-muted);font-family:var(--font-mono);">
                                                                {eng}
                                                            </span>
                                                        }.into_any()
                                                    } else {
                                                        view! { <span></span> }.into_any()
                                                    }}
                                                </div>
                                                <div style="display:flex;flex-direction:column;gap:6px;" data-date-group=date_key>
                                                    <For
                                                        each=move || items.clone()
                                                        key=|item| {
                                                            let display_len = if item.has_reverted_ai {
                                                                item.asr_text.len()
                                                            } else {
                                                                item.formatted_text.len()
                                                            };
                                                            let tr_len = item.translated_text.as_deref().map(str::len).unwrap_or(0);
                                                            format!(
                                                                "{}:{}:{}:{}:{}",
                                                                item.transcript_entity_id,
                                                                item.is_flagged,
                                                                item.has_reverted_ai,
                                                                display_len,
                                                                tr_len
                                                            )
                                                        }
                                                        children=move |item: HistoryItem| {
                                                            let row_id = item.transcript_entity_id.clone();
                                                            let id_play = row_id.clone();
                                                            let id_play_lbl = row_id.clone();
                                                            let id_audio = row_id.clone();
                                                            let id_copy = row_id.clone();
                                                            let id_copy_badge = row_id.clone();
                                                            let id_flag = row_id.clone();
                                                            let id_menu = row_id.clone();
                                                            let id_menu_chk = row_id.clone();
                                                            let id_revert = row_id.clone();
                                                            let id_retry = row_id.clone();
                                                            let id_del = row_id.clone();
                                                            let is_cmd = item.transcript_command.is_some();
                                                            let reverted = item.has_reverted_ai;
                                                            let flagged = item.is_flagged;
                                                            let has_audio = item.has_audio_blob;
                                                            let display_text = if reverted {
                                                                item.asr_text.clone()
                                                            } else {
                                                                item.formatted_text.clone()
                                                            };
                                                            let text_for_copy = display_text.clone();
                                                            let tr_for_menu = item.translated_text.clone();
                                                            let time_label = item
                                                                .timestamp
                                                                .with_timezone(&Local)
                                                                .format("%H:%M")
                                                                .to_string();
                                                            let app_label = item.app.clone().unwrap_or_else(|| "Desktop".into());

                                                            view! {
                                                                <div class="history-row" style="position:relative;flex-direction:column;gap:8px;align-items:stretch;">
                                                                    <div style="display:flex;justify-content:space-between;align-items:flex-start;gap:12px;">
                                                                        <div style="min-width:0;flex:1;">
                                                                            <div style="display:flex;align-items:center;gap:7px;margin-bottom:5px;flex-wrap:wrap;">
                                                                                <span style="font-size:0.76rem;font-weight:600;color:var(--ink-muted);font-family:var(--font-mono);">
                                                                                    {time_label}
                                                                                </span>
                                                                                <span class="mono-badge">{app_label}</span>
                                                                                {if is_cmd {
                                                                                    view! {
                                                                                        <span class="mono-badge" style="background:var(--accent-lilac);color:#1A1A1A;">
                                                                                            <SparkleMark size=11 /> " Command"
                                                                                        </span>
                                                                                    }.into_any()
                                                                                } else {
                                                                                    view! { <span></span> }.into_any()
                                                                                }}
                                                                                {if reverted {
                                                                                    view! { <span class="mono-badge">"Raw ASR"</span> }.into_any()
                                                                                } else {
                                                                                    view! { <span></span> }.into_any()
                                                                                }}
                                                                                {if flagged {
                                                                                    view! {
                                                                                        <span class="mono-badge" style="background:rgba(245,158,11,0.18);color:#d97706;">
                                                                                            "Flagged"
                                                                                        </span>
                                                                                    }.into_any()
                                                                                } else {
                                                                                    view! { <span></span> }.into_any()
                                                                                }}
                                                                            </div>
                                                                            <div style="font-size:0.95rem;line-height:1.48;white-space:pre-wrap;">
                                                                                {display_text}
                                                                            </div>
                                                                        </div>

                                                                        // Hover-reveal + focusable actions bar
                                                                        <div class="history-actions" style="display:flex;align-items:center;gap:4px;flex-shrink:0;position:relative;">
                                                                            {if has_audio {
                                                                                view! {
                                                                                    <button
                                                                                        class="btn btn-sm btn-ghost"
                                                                                        aria-label="Play or stop dictation audio"
                                                                                        title="Play recording"
                                                                                        on:click=move |_| toggle_audio_playback(id_play.clone())
                                                                                    >
                                                                                        {move || {
                                                                                            if playing_id.get().as_deref() == Some(&id_play_lbl) {
                                                                                                view! { <IconStop size=12 /><span>" Stop"</span> }.into_any()
                                                                                            } else {
                                                                                                view! { <IconPlay size=12 /><span>" Play"</span> }.into_any()
                                                                                            }
                                                                                        }}
                                                                                    </button>
                                                                                }.into_any()
                                                                            } else {
                                                                                view! { <span></span> }.into_any()
                                                                            }}
                                                                            <button
                                                                                class="btn btn-sm btn-ghost"
                                                                                aria-label="Copy transcript"
                                                                                title="Copy"
                                                                                on:click=move |_| trigger_copy(id_copy.clone(), text_for_copy.clone())
                                                                            >
                                                                                <IconCopy size=12 />
                                                                                <span>
                                                                                    {move || if copied_id.get().as_deref() == Some(&id_copy_badge) { " Copied ✓" } else { " Copy" }}
                                                                                </span>
                                                                            </button>
                                                                            <button
                                                                                class="btn btn-sm btn-ghost"
                                                                                style=if flagged { "color:#d97706;" } else { "" }
                                                                                aria-label=if flagged { "Unflag dictation" } else { "Flag dictation" }
                                                                                title=if flagged { "Remove flag" } else { "Flag" }
                                                                                on:click=move |_| {
                                                                                    let id = id_flag.clone();
                                                                                    let next_flag = !flagged;
                                                                                    set_history.update(|list| {
                                                                                        if let Some(row) = list.iter_mut().find(|r| r.transcript_entity_id == id) {
                                                                                            row.is_flagged = next_flag;
                                                                                        }
                                                                                    });
                                                                                    wasm_bindgen_futures::spawn_local(async move {
                                                                                        let _ = tauri_bridge::invoke::<_, ()>(
                                                                                            "toggle_flag_history",
                                                                                            &FlagArg { id, flagged: next_flag },
                                                                                        ).await;
                                                                                        load_history();
                                                                                    });
                                                                                }
                                                                            >
                                                                                <IconFlag size=12 filled=flagged />
                                                                            </button>
                                                                            <button
                                                                                class="btn btn-sm btn-ghost"
                                                                                aria-label="More dictation actions"
                                                                                aria-expanded=move || if open_menu_id.get().as_deref() == Some(&id_menu_chk) { "true" } else { "false" }
                                                                                on:click=move |_| {
                                                                                    let mid = id_menu.clone();
                                                                                    set_open_menu_id.update(|cur| {
                                                                                        if cur.as_deref() == Some(mid.as_str()) {
                                                                                            *cur = None;
                                                                                        } else {
                                                                                            *cur = Some(mid);
                                                                                        }
                                                                                    });
                                                                                }
                                                                            >
                                                                                <IconMore size=14 />
                                                                            </button>

                                                                            {move || {
                                                                                if open_menu_id.get().as_deref() != Some(row_id.as_str()) {
                                                                                    return None;
                                                                                }
                                                                                let rev_id = id_revert.clone();
                                                                                let ret_id = id_retry.clone();
                                                                                let del_id = id_del.clone();
                                                                                let tr_opt = tr_for_menu.clone();
                                                                                Some(view! {
                                                                                    <div
                                                                                        class="card"
                                                                                        role="menu"
                                                                                        style="position:absolute;top:calc(100% + 4px);right:0;min-width:170px;padding:6px;z-index:40;display:flex;flex-direction:column;gap:2px;box-shadow:0 12px 32px rgba(0,0,0,0.32);"
                                                                                    >
                                                                                        <button
                                                                                            class="btn btn-sm btn-ghost"
                                                                                            role="menuitem"
                                                                                            style="justify-content:flex-start;"
                                                                                            on:click=move |_| {
                                                                                                let id = rev_id.clone();
                                                                                                set_open_menu_id.set(None);
                                                                                                wasm_bindgen_futures::spawn_local(async move {
                                                                                                    let _ = tauri_bridge::invoke::<_, Option<HistoryItem>>(
                                                                                                        "toggle_revert_ai",
                                                                                                        &RevertArg { id, reverted: !reverted },
                                                                                                    ).await;
                                                                                                    load_history();
                                                                                                });
                                                                                            }
                                                                                        >
                                                                                            {if reverted { "Redo AI" } else { "Undo AI" }}
                                                                                        </button>
                                                                                        {if has_audio {
                                                                                            view! {
                                                                                                <button
                                                                                                    class="btn btn-sm btn-ghost"
                                                                                                    role="menuitem"
                                                                                                    style="justify-content:flex-start;"
                                                                                                    on:click=move |_| {
                                                                                                        let id = ret_id.clone();
                                                                                                        set_open_menu_id.set(None);
                                                                                                        wasm_bindgen_futures::spawn_local(async move {
                                                                                                            let _ = tauri_bridge::invoke::<_, ()>("retry_history_audio", &IdArg { id }).await;
                                                                                                            load_history();
                                                                                                        });
                                                                                                    }
                                                                                                >
                                                                                                    "Retry Transcription"
                                                                                                </button>
                                                                                            }.into_any()
                                                                                        } else {
                                                                                            view! { <span></span> }.into_any()
                                                                                        }}
                                                                                        {tr_opt.map(|tr_txt| {
                                                                                            view! {
                                                                                                <button
                                                                                                    class="btn btn-sm btn-ghost"
                                                                                                    role="menuitem"
                                                                                                    style="justify-content:flex-start;"
                                                                                                    on:click=move |_| {
                                                                                                        set_open_menu_id.set(None);
                                                                                                        let txt = tr_txt.clone();
                                                                                                        wasm_bindgen_futures::spawn_local(async move {
                                                                                                            let _ = tauri_bridge::invoke::<_, ()>("copy_text", &CopyArg { text: txt }).await;
                                                                                                        });
                                                                                                    }
                                                                                                >
                                                                                                    "Copy Translation"
                                                                                                </button>
                                                                                            }
                                                                                        })}
                                                                                        <button
                                                                                            class="btn btn-sm btn-danger"
                                                                                            role="menuitem"
                                                                                            style="justify-content:flex-start;margin-top:2px;"
                                                                                            on:click=move |_| {
                                                                                                let id = del_id.clone();
                                                                                                set_open_menu_id.set(None);
                                                                                                wasm_bindgen_futures::spawn_local(async move {
                                                                                                    let _ = tauri_bridge::invoke::<_, ()>("delete_history_item", &IdArg { id }).await;
                                                                                                    load_history();
                                                                                                });
                                                                                            }
                                                                                        >
                                                                                            "Delete"
                                                                                        </button>
                                                                                    </div>
                                                                                })
                                                                            }}
                                                                        </div>
                                                                    </div>

                                                                    // Translated text block
                                                                    {item.translated_text.clone().map(|tr| {
                                                                        let badge = if item.detected_language.as_deref() == Some("bn") {
                                                                            "বাংলা→EN"
                                                                        } else {
                                                                            "Translated"
                                                                        };
                                                                        let tr_copy = tr.clone();
                                                                        view! {
                                                                            <div style="padding:8px 10px;border-radius:10px;background:var(--bg-elevated);border:1px solid var(--border-subtle);display:flex;justify-content:space-between;align-items:flex-start;gap:8px;">
                                                                                <div style="min-width:0;flex:1;">
                                                                                    <span class="mono-badge" style="margin-right:6px;">{badge}</span>
                                                                                    <span style="font-size:0.89rem;line-height:1.4;white-space:pre-wrap;">{tr}</span>
                                                                                </div>
                                                                                <button
                                                                                    class="btn btn-sm btn-ghost"
                                                                                    on:click=move |_| {
                                                                                        let txt = tr_copy.clone();
                                                                                        wasm_bindgen_futures::spawn_local(async move {
                                                                                            let _ = tauri_bridge::invoke::<_, ()>("copy_text", &CopyArg { text: txt }).await;
                                                                                        });
                                                                                    }
                                                                                >
                                                                                    "Copy Tr"
                                                                                </button>
                                                                            </div>
                                                                        }
                                                                    })}

                                                                    // Inline audio player when Play is active on this row
                                                                    <Show when=move || playing_id.get().as_deref() == Some(id_audio.as_str())>
                                                                        {move || playing_src.get().map(|src| view! {
                                                                            <div class="history-audio-player" style="padding:6px 8px;border-radius:10px;background:var(--bg-elevated);border:1px solid var(--border-subtle);display:flex;align-items:center;gap:8px;">
                                                                                <audio controls=true autoplay=true src=src style="width:100%;height:32px;" />
                                                                            </div>
                                                                        })}
                                                                    </Show>
                                                                </div>
                                                            }
                                                        }
                                                    />
                                                </div>
                                            </section>
                                        }
                                    })
                                    .collect_view()
                            }}
                        </Show>
                    </div>
                </div>

                // RIGHT RAIL: Compact Stats + Free Unlimited Local AI Pill + Voice Profile Progress
                <aside class="home-right-rail" style="flex:0 0 280px;width:280px;max-width:100%;display:flex;flex-direction:column;gap:12px;">
                    // Compact Stats Card
                    <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                        <div style="display:flex;justify-content:space-between;align-items:center;">
                            <span class="stat-label">"Your Activity"</span>
                            <button class="btn btn-sm btn-ghost" style="padding:2px 6px;font-size:0.75rem;" on:click=move |_| on_navigate.run("insights")>
                                "Insights →"
                            </button>
                        </div>
                        <div style="display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:8px;text-align:center;">
                            <div style="padding:8px 4px;border-radius:10px;background:var(--bg-elevated);border:1px solid var(--border-subtle);">
                                <div style="font-size:1.15rem;font-weight:700;">{move || state.get().stats.total_words}</div>
                                <div style="font-size:0.68rem;color:var(--ink-muted);margin-top:2px;">"Words"</div>
                            </div>
                            <div style="padding:8px 4px;border-radius:10px;background:var(--bg-elevated);border:1px solid var(--border-subtle);">
                                <div style="font-size:1.02rem;font-weight:700;">{move || format_meeting_time(state.get().stats.meeting_minutes_total)}</div>
                                <div style="font-size:0.68rem;color:var(--ink-muted);margin-top:2px;">"Notes"</div>
                            </div>
                            <div style="padding:8px 4px;border-radius:10px;background:var(--bg-elevated);border:1px solid var(--border-subtle);">
                                <div style="font-size:1.15rem;font-weight:700;">{move || format!("{}d", state.get().stats.day_streak)}</div>
                                <div style="font-size:0.68rem;color:var(--ink-muted);margin-top:2px;">"Streak"</div>
                            </div>
                        </div>
                        <div style="font-size:0.78rem;color:var(--ink-muted);display:flex;justify-content:space-between;">
                            <span>{move || format!("Today: {} w", state.get().stats.words_today)}</span>
                            <span>{move || format!("Best: {}d", state.get().stats.longest_streak)}</span>
                        </div>
                    </div>

                    // Free Unlimited Local AI + Active বাংলা/EN Model pill (replaces paywall!)
                    <div class="card-teal" style="display:flex;flex-direction:column;gap:8px;">
                        <div style="display:flex;justify-content:space-between;align-items:center;">
                            <span style="font-size:0.7rem;font-weight:700;letter-spacing:0.08em;text-transform:uppercase;opacity:0.85;">
                                "Free Unlimited Local AI"
                            </span>
                            <span class="mono-badge" style="background:rgba(255,255,255,0.16);color:#fff;">"Open Source"</span>
                        </div>
                        <div style="font-weight:600;font-size:0.95rem;line-height:1.35;">
                            {move || active_engine_subtitle()}
                        </div>
                        <div style="font-size:0.78rem;opacity:0.85;line-height:1.4;">
                            {move || if state.get().active_model_ready {
                                "বাংলা & English ready offline — no limits, no subscription."
                            } else {
                                "Download a free local model to unlock unlimited offline voice."
                            }}
                        </div>
                        <button
                            class="btn btn-sm"
                            style="align-self:flex-start;margin-top:2px;background:rgba(255,255,255,0.15);color:#fff;border-color:rgba(255,255,255,0.22);"
                            on:click=move |_| {
                                if let Some(ctx) = settings_tab {
                                    ctx.0.set(Some("models"));
                                }
                                on_navigate.run("settings");
                            }
                        >
                            "Switch Model"
                        </button>
                    </div>

                    // Your Voice Profile progress card
                    <div class="card voice-profile-card" style="display:flex;flex-direction:column;gap:9px;">
                        <div style="display:flex;justify-content:space-between;align-items:center;">
                            <span class="stat-label">"Your Voice Profile"</span>
                            <span class="mono-badge">
                                {move || {
                                    let s = state.get().stats;
                                    let baseline = s.typing_baseline_wpm.max(1) as f32;
                                    if s.average_wpm > 0 {
                                        format!("{:.1}x faster", s.average_wpm as f32 / baseline)
                                    } else {
                                        format!("{} wpm base", s.typing_baseline_wpm.max(45))
                                    }
                                }}
                            </span>
                        </div>
                        {move || {
                            let st = state.get().stats;
                            let words = st.total_words.max(0) as u64;
                            let cur_ms = st.voice_profile_milestone;
                            let next_ms = st.voice_profile_next_milestone.max(cur_ms.saturating_add(2_000));
                            let span = next_ms.saturating_sub(cur_ms).max(1);
                            let prog = words.saturating_sub(cur_ms).min(span);
                            let pct = ((prog as f64 / span as f64) * 100.0).clamp(0.0, 100.0);
                            view! {
                                <div style="display:flex;justify-content:space-between;font-size:0.78rem;color:var(--ink-muted);">
                                    <span>{format!("{} words", format_milestone(words))}</span>
                                    <span>{format!("Goal: {}", format_milestone(next_ms))}</span>
                                </div>
                                <div style="height:6px;border-radius:999px;background:var(--border-subtle);overflow:hidden;">
                                    <div style=format!("height:100%;width:{pct:.1}%;background:linear-gradient(90deg,#2c8c7f,#5ec4b3);border-radius:999px;transition:width 0.3s;")></div>
                                </div>
                                <div style="font-size:0.78rem;color:var(--ink-muted);line-height:1.4;">
                                    {format!(
                                        "Milestone {} → {} · Average speed: {} wpm",
                                        format_milestone(cur_ms),
                                        format_milestone(next_ms),
                                        st.average_wpm
                                    )}
                                </div>
                            }
                        }}
                    </div>
                </aside>
            </div>
        </div>
    }
}
