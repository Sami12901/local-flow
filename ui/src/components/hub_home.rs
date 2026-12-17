use crate::components::brand::{FlowMark, MicMark, SparkleMark};
use crate::components::icons::{IconAlert, IconCheck, IconClose, IconDownload};
use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{DictationPhase, HistoryItem, SharedAppState, ShortcutAction, TodoItem};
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
struct StartDictationArg {
    mode: String,
}

#[derive(Serialize)]
struct UpcomingArg {
    days: Option<i64>,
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
    let (action_error, set_action_error) = signal::<Option<String>>(None);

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

    let filtered_history = move || {
        let q = search.get().to_lowercase();
        history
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
            .collect::<Vec<_>>()
    };

    view! {
        <div class="page-container">
            <div style="display:flex;justify-content:space-between;align-items:flex-end;gap:16px;flex-wrap:wrap;">
                <div>
                    <h1 class="display-title">
                        "Welcome back, " <em>{move || state.get().prefs.display_name}</em>
                    </h1>
                    <p style="margin:6px 0 0;color:var(--ink-muted);font-size:0.95rem;">
                        "Speak naturally in any app. 100% local, free, and open-source."
                    </p>
                </div>
                <div style="display:flex;gap:10px;align-items:center;" class="desktop-only">
                    <span class="mono-badge">
                        {move || {
                            let label = state
                                .get()
                                .prefs
                                .shortcuts
                                .iter()
                                .find(|s| s.action == ShortcutAction::PushToTalk)
                                .map(|s| s.label.clone())
                                .unwrap_or_else(|| "Ctrl+Win".to_string());
                            format!("Hold {label}")
                        }}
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

            // Mobile-first Wispr Flow Voice Hero Card (with centered logo + pulsing speak orb)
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
                            "Download a 32–60 MB offline model below first"
                        }}
                    </div>
                </div>
            </div>

            // Active live recording / processing bar across both Desktop & Mobile
            <Show when=move || !matches!(state.get().dictation_phase, DictationPhase::Idle | DictationPhase::Error(_))>
                <div class="card live-voice-card">
                    <div style="display:flex;align-items:center;gap:12px;min-width:0;">
                        <span class="live-dot"></span>
                        <div class="voice-eq-bars" aria-hidden="true">
                            {(0..12).map(|idx| {
                                view! {
                                    <span
                                        class="voice-eq-bar"
                                        style=move || {
                                            let lv = state
                                                .get()
                                                .audio_levels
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

            // Clear actionable error alert (e.g. missing mic permission or model)
            {move || {
                let err_msg = action_error.get().or_else(|| match state.get().dictation_phase {
                    DictationPhase::Error(m) => Some(m),
                    _ => None,
                });
                err_msg.map(|msg| view! {
                    <div class="card model-alert-banner error-banner">
                        <div style="display:flex;align-items:center;gap:10px;min-width:0;flex:1;">
                            <span class="btn-icon" style="color:var(--danger);"><IconAlert size=18 /></span>
                            <span style="font-size:0.86rem;line-height:1.4;">{msg}</span>
                        </div>
                        <button
                            class="btn btn-sm btn-ghost"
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

            <Show when=move || !state.get().active_model_ready>
                <div class="card model-alert-banner">
                    <div style="display:flex;align-items:center;gap:10px;min-width:0;">
                        <span class="btn-icon" style="color:#f59e0b;"><IconAlert size=18 /></span>
                        <div>
                            <div style="font-weight:600;font-size:0.94rem;">"Speech model not downloaded yet"</div>
                            <div style="font-size:0.84rem;color:var(--ink-muted);">"Download a lightweight 32–60 MB offline Whisper model once (or add a BYOK API key) to enable voice dictation."</div>
                        </div>
                    </div>
                    <button class="btn btn-lilac" on:click=move |_| on_navigate.run("settings")>
                        <span class="btn-icon"><IconDownload size=14 /></span>
                        <span>"Download Model"</span>
                    </button>
                </div>
            </Show>

            <div class="grid-3">
                <div class="card">
                    <div class="stat-label">"Words this week"</div>
                    <div class="stat-value">{move || state.get().stats.words_this_week}</div>
                    <div style="margin-top:4px;font-size:0.8rem;color:var(--ink-muted);">
                        "Unlimited • Free forever"
                    </div>
                </div>
                <div class="card-teal">
                    <div class="stat-label">"Average speed"</div>
                    <div class="stat-value">{move || format!("{} wpm", state.get().stats.average_wpm)}</div>
                    <div style="margin-top:4px;font-size:0.8rem;opacity:0.8;">
                        "~4x faster than typing"
                    </div>
                </div>
                <div class="card">
                    <div class="stat-label">"Day streak"</div>
                    <div class="stat-value">{move || format!("{} days", state.get().stats.day_streak)}</div>
                    <div style="margin-top:4px;font-size:0.8rem;color:var(--ink-muted);">
                        {move || format!("{} total words", state.get().stats.total_words)}
                    </div>
                </div>
            </div>

            <div class="card-stone" style="display:flex;justify-content:space-between;align-items:center;gap:16px;flex-wrap:wrap;">
                <div>
                    <div style="font-weight:600;font-size:1rem;">"Meeting Notetaker (Bot-free)"</div>
                    <div style="color:var(--ink-muted);font-size:0.88rem;margin-top:2px;">
                        "Capture mic + system audio locally with live transcript, speaker tags, and AI summary."
                    </div>
                </div>
                <div style="display:flex;gap:8px;align-items:center;">
                    <span class="mono-badge desktop-only">"Alt+Win+M"</span>
                    <button
                        class="btn btn-teal"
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
                        let due_str = todo
                            .due_at
                            .map(|d| d.format("%b %d · %H:%M UTC").to_string())
                            .unwrap_or_default();
                        view! {
                            <button
                                style="display:flex;justify-content:space-between;align-items:center;gap:10px;padding:7px 10px;border-radius:8px;border:1px solid var(--border-subtle);background:var(--bg-elevated);cursor:pointer;text-align:left;"
                                on:click=move |_| on_navigate.run("notetaker")
                            >
                                <span style="font-size:0.86rem;font-weight:500;">{todo.title}</span>
                                <span class="mono-badge" style="flex-shrink:0;">{format!("{meeting_title} · {due_str}")}</span>
                            </button>
                        }
                    }).collect_view()}
                </div>
            </Show>

            <div style="display:flex;justify-content:space-between;align-items:center;gap:12px;">
                <h2 style="font-family:var(--font-display);font-size:1.5rem;font-weight:400;margin:0;">
                    "Recent Activity"
                </h2>
                <input
                    class="input"
                    style="max-width:280px;"
                    placeholder="Search transcripts or apps…"
                    prop:value=search
                    on:input=move |ev| set_search.set(event_target_value(&ev))
                />
            </div>

            <div style="display:flex;flex-direction:column;gap:10px;">
                <Show
                    when=move || !filtered_history().is_empty()
                    fallback=|| view! {
                        <div class="card" style="text-align:center;padding:34px;">
                            <div style="font-family:var(--font-display);font-size:1.35rem;">"No dictations yet"</div>
                            <p style="color:var(--ink-muted);margin:6px 0 0;">
                                "Hold Ctrl+Win anywhere (or click Start Dictating above) to create your first transcript."
                            </p>
                        </div>
                    }
                >
                    <For
                        each=filtered_history
                        key=|item| item.transcript_entity_id.clone()
                        children=move |item: HistoryItem| {
                            let id_copy = item.transcript_entity_id.clone();
                            let id_copy_badge = item.transcript_entity_id.clone();
                            let id_revert = item.transcript_entity_id.clone();
                            let id_retry = item.transcript_entity_id.clone();
                            let id_del = item.transcript_entity_id.clone();
                            let is_cmd = item.transcript_command.is_some();
                            let reverted = item.has_reverted_ai;
                            let display_text = if reverted {
                                item.asr_text.clone()
                            } else {
                                item.formatted_text.clone()
                            };
                            let text_for_copy = display_text.clone();
                            let time_label = item.timestamp.format("%b %d · %H:%M").to_string();
                            let app_label = item.app.clone().unwrap_or_else(|| "Desktop".into());

                            view! {
                                <div class="history-row">
                                    <div style="min-width:0;flex:1;">
                                        <div style="display:flex;align-items:center;gap:8px;margin-bottom:5px;flex-wrap:wrap;">
                                            <span style="font-size:0.78rem;font-weight:600;color:var(--ink-muted);">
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
                                        </div>
                                        <div style="font-size:0.96rem;line-height:1.45;white-space:pre-wrap;">
                                            {display_text}
                                        </div>
                                        {item.translated_text.clone().map(|tr| {
                                            let badge = if item.detected_language.as_deref() == Some("bn") {
                                                "বাংলা→EN"
                                            } else {
                                                "Translated"
                                            };
                                            let tr_copy = tr.clone();
                                            view! {
                                                <div style="margin-top:8px;padding:8px 10px;border-radius:10px;background:var(--bg-elevated);border:1px solid var(--border-subtle);display:flex;justify-content:space-between;align-items:flex-start;gap:8px;">
                                                    <div style="min-width:0;flex:1;">
                                                        <span class="mono-badge" style="margin-right:6px;">{badge}</span>
                                                        <span style="font-size:0.9rem;line-height:1.4;white-space:pre-wrap;">{tr}</span>
                                                    </div>
                                                    <button
                                                        class="btn btn-sm btn-ghost"
                                                        on:click=move |_| {
                                                            let txt = tr_copy.clone();
                                                            wasm_bindgen_futures::spawn_local(async move {
                                                                #[derive(Serialize)]
                                                                struct CopyArg { text: String }
                                                                let _ = tauri_bridge::invoke::<_, ()>("copy_text", &CopyArg { text: txt }).await;
                                                            });
                                                        }
                                                    >
                                                        "Copy Tr"
                                                    </button>
                                                </div>
                                            }
                                        })}
                                    </div>
                                    <div class="history-actions">
                                        <button
                                            class="btn btn-sm"
                                            on:click=move |_| {
                                                let txt = text_for_copy.clone();
                                                let cid = id_copy.clone();
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    #[derive(Serialize)]
                                                    struct CopyArg { text: String }
                                                    let _ = tauri_bridge::invoke::<_, ()>("copy_text", &CopyArg { text: txt }).await;
                                                    set_copied_id.set(Some(cid));
                                                });
                                            }
                                        >
                                            {move || if copied_id.get().as_deref() == Some(&id_copy_badge) { "Copied ✓" } else { "Copy" }}
                                        </button>
                                        <button
                                            class="btn btn-sm"
                                            title="Toggle between raw ASR and AI formatted text"
                                            on:click=move |_| {
                                                let id = id_revert.clone();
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
                                        {if item.has_audio_blob {
                                            view! {
                                                <button
                                                    class="btn btn-sm"
                                                    on:click=move |_| {
                                                        let id = id_retry.clone();
                                                        wasm_bindgen_futures::spawn_local(async move {
                                                            let _ = tauri_bridge::invoke::<_, ()>("retry_history_audio", &IdArg { id }).await;
                                                            load_history();
                                                        });
                                                    }
                                                >
                                                    "Retry"
                                                </button>
                                            }.into_any()
                                        } else {
                                            view! { <span></span> }.into_any()
                                        }}
                                        <button
                                            class="btn btn-sm btn-danger"
                                            on:click=move |_| {
                                                let id = id_del.clone();
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let _ = tauri_bridge::invoke::<_, ()>("delete_history_item", &IdArg { id }).await;
                                                    load_history();
                                                });
                                            }
                                        >
                                            "Delete"
                                        </button>
                                    </div>
                                </div>
                            }
                        }
                    />
                </Show>
            </div>
        </div>
    }
}
