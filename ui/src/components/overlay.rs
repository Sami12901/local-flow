use crate::components::brand::{FlowLogoMark, SparkleMark};
use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{DictationPhase, MeetingPhase, SharedAppState};
use serde::Serialize;

#[derive(Serialize)]
struct ToggleDictationArgs {
    mode: String,
}

#[component]
pub fn OverlayView(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let phase = move || state.get().dictation_phase;
    let meeting = move || state.get().meeting_phase;
    let levels = move || state.get().audio_levels;
    let show_always = move || state.get().prefs.show_flow_bar_always;

    let start_hands_free = move |_| {
        wasm_bindgen_futures::spawn_local(async {
            let _ = tauri_bridge::invoke::<_, ()>(
                "start_dictation",
                &ToggleDictationArgs {
                    mode: "hands_free".into(),
                },
            )
            .await;
        });
    };

    let confirm_dictation = move |_| {
        wasm_bindgen_futures::spawn_local(async {
            let _ = tauri_bridge::invoke_empty::<()>("stop_and_transcribe").await;
        });
    };

    let cancel_dictation = move |_| {
        wasm_bindgen_futures::spawn_local(async {
            let _ = tauri_bridge::invoke_empty::<()>("cancel_dictation").await;
        });
    };

    let open_context_menu = move |ev: web_sys::MouseEvent| {
        ev.prevent_default();
        wasm_bindgen_futures::spawn_local(async {
            let _ = tauri_bridge::invoke_empty::<()>("open_context_menu").await;
        });
    };

    view! {
        <div class="overlay-stage" on:contextmenu=open_context_menu>
            {move || match phase() {
                DictationPhase::Idle => {
                    if let MeetingPhase::Recording { elapsed_secs, .. } = meeting() {
                        let mins = elapsed_secs / 60;
                        let secs = elapsed_secs % 60;
                        view! {
                            <div class="flow-pill recording" title="Live Meeting Recording">
                                <span style="width:10px;height:10px;border-radius:50%;background:#EF4444;display:inline-block;"></span>
                                <span class="mono-badge" style="background:transparent;color:#FDFBF2;border-color:rgba(255,255,255,0.2)">
                                    {format!("{mins:02}:{secs:02}")}
                                </span>
                                <button
                                    class="pill-circle-btn pill-confirm"
                                    title="Open Meeting Notepad"
                                    on:click=move |_| {
                                        wasm_bindgen_futures::spawn_local(async {
                                            let _ = tauri_bridge::invoke_empty::<()>("open_hub_window").await;
                                        });
                                    }
                                >
                                    "↗"
                                </button>
                            </div>
                        }.into_any()
                    } else if show_always() {
                        view! {
                            <div
                                class="flow-pill idle"
                                title="Click to dictate (or hold Ctrl+Win). Right-click for options."
                                on:click=start_hands_free
                            >
                                <FlowLogoMark size=16 />
                                <span style="font-size:0.78rem;font-weight:600;letter-spacing:0.01em;">
                                    "Local Flow"
                                </span>
                                <span style="color:#E8D5FF;display:inline-flex;">
                                    <SparkleMark size=12 />
                                </span>
                            </div>
                        }.into_any()
                    } else {
                        view! { <div></div> }.into_any()
                    }
                }
                DictationPhase::RecordingPushToTalk
                | DictationPhase::RecordingHandsFree
                | DictationPhase::RecordingCommand => {
                    let is_cmd = matches!(phase(), DictationPhase::RecordingCommand);
                    view! {
                        <div class="flow-pill recording">
                            <button
                                class="pill-circle-btn pill-cancel"
                                title="Cancel (Esc)"
                                on:click=cancel_dictation
                            >
                                "✕"
                            </button>
                            {if is_cmd {
                                view! {
                                    <span style="color:#E8D5FF;display:inline-flex;" title="Command Mode">
                                        <SparkleMark size=14 />
                                    </span>
                                }.into_any()
                            } else {
                                view! { <span></span> }.into_any()
                            }}
                            <div class="waveform">
                                {move || {
                                    let lv = levels();
                                    (0..16).map(|idx| {
                                        let v = lv.get(idx).copied().unwrap_or(0.15);
                                        let px = (4.0 + v * 18.0).round() as i32;
                                        view! {
                                            <span class="wave-bar" style=format!("height:{px}px;")></span>
                                        }
                                    }).collect_view()
                                }}
                            </div>
                            <button
                                class="pill-circle-btn pill-confirm"
                                title="Confirm & Paste"
                                on:click=confirm_dictation
                            >
                                "✓"
                            </button>
                        </div>
                    }.into_any()
                }
                DictationPhase::Processing => view! {
                    <div class="flow-pill recording">
                        <span style="color:#E8D5FF;display:inline-flex;">
                            <SparkleMark size=15 />
                        </span>
                        <span style="font-size:0.8rem;font-weight:600;">"Transcribing…"</span>
                    </div>
                }.into_any(),
                DictationPhase::Error(msg) => view! {
                    <div class="flow-pill recording" style="border-color:#EF4444;">
                        <span style="font-size:0.78rem;color:#FCA5A5;max-width:240px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">
                            {msg}
                        </span>
                        <button class="pill-circle-btn pill-cancel" on:click=cancel_dictation>"✕"</button>
                    </div>
                }.into_any(),
            }}
        </div>
    }
}

#[component]
pub fn ContextMenuView() -> impl IntoView {
    let act = move |cmd: &'static str| {
        move |_| {
            wasm_bindgen_futures::spawn_local(async move {
                let _ = tauri_bridge::invoke_empty::<()>(cmd).await;
            });
        }
    };

    view! {
        <div style="padding:10px;background:var(--bg-elevated);border:1px solid var(--border-strong);border-radius:14px;display:flex;flex-direction:column;gap:4px;height:100vh;">
            <button class="nav-item" on:click=act("open_hub_window")>"Open Local Flow Hub"</button>
            <button class="nav-item" on:click=act("open_scratchpad_window")>"Open Scratchpad"</button>
            <button class="nav-item" on:click=act("snooze_flow_bar_1h")>"Hide Flow Bar for 1 hour"</button>
            <button class="nav-item" on:click=act("start_meeting_recording")>"Start Meeting Notetaker"</button>
            <div style="border-top:1px solid var(--border-subtle);margin:4px 0;"></div>
            <button class="nav-item" on:click=act("close_context_menu")>"Dismiss Menu"</button>
        </div>
    }
}
