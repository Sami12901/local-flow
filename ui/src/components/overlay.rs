use crate::components::brand::{FlowMark, SparkleMark};
use crate::components::icons::{IconCheck, IconClose, IconGrip, IconPanelLeft};
use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{DictationPhase, MeetingPhase, SharedAppState, ShortcutAction};
use serde::Serialize;

#[derive(Serialize)]
struct ToggleDictationArgs {
    mode: String,
}

#[derive(Serialize)]
struct OverlaySizeArgs {
    width: f64,
    height: f64,
}

/// Keep the transparent overlay window glued to its content so no dead
/// transparent padding is ever left floating on the desktop.
fn sync_overlay_size(width: f64, height: f64) {
    wasm_bindgen_futures::spawn_local(async move {
        let _ = tauri_bridge::invoke::<_, ()>("resize_overlay", &OverlaySizeArgs { width, height })
            .await;
    });
}

#[component]
pub fn OverlayView(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let phase = move || state.get().dictation_phase;
    let meeting = move || state.get().meeting_phase;
    let levels = move || state.get().audio_levels;
    let show_always = move || state.get().prefs.show_flow_bar_always;

    // Re-fit the OS window whenever the visible pill changes shape.
    Effect::new(move |_| {
        let (w, h) = match phase() {
            DictationPhase::Idle => {
                if matches!(meeting(), MeetingPhase::Recording { .. }) {
                    (214.0, 44.0)
                } else if show_always() {
                    (170.0, 44.0)
                } else {
                    (86.0, 46.0)
                }
            }
            DictationPhase::Processing => (164.0, 44.0),
            DictationPhase::Error(_) => (324.0, 46.0),
            _ => (212.0, 44.0),
        };
        sync_overlay_size(w, h);
    });

    let open_hub = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        wasm_bindgen_futures::spawn_local(async {
            let _ = tauri_bridge::invoke_empty::<()>("open_hub_window").await;
        });
    };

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

    // The collapsed orb and the idle pill are click targets, so dragging is
    // exposed through the tray menu instead of a drag region that would eat
    // the click that starts dictation.

    view! {
        <div class="overlay-stage" on:contextmenu=open_context_menu>
            {move || match phase() {
                DictationPhase::Idle => {
                    if let MeetingPhase::Recording { elapsed_secs, .. } = meeting() {
                        let mins = elapsed_secs / 60;
                        let secs = elapsed_secs % 60;
                        view! {
                            <div class="flow-bar is-live" title="Meeting recording is running">
                                <span class="live-dot" data-tauri-drag-region=""></span>
                                <span class="flow-bar-clock" data-tauri-drag-region="">{format!("{mins:02}:{secs:02}")}</span>
                                <span class="flow-bar-sep"></span>
                                <button
                                    class="bar-btn bar-btn-quiet"
                                    title="Open Meeting Notepad"
                                    on:click=move |_| {
                                        wasm_bindgen_futures::spawn_local(async {
                                            let _ = tauri_bridge::invoke_empty::<()>("open_hub_window").await;
                                        });
                                    }
                                >
                                    "Open"
                                </button>
                            </div>
                        }.into_any()
                    } else if show_always() {
                        view! {
                            <div
                                class="flow-bar is-idle"
                                title="Click to dictate (Ctrl+Win). Drag grip to move. Right-click for options."
                                on:click=start_hands_free
                            >
                                <span
                                    class="flow-bar-grip"
                                    title="Drag to move"
                                    data-tauri-drag-region=""
                                    on:click=move |ev| ev.stop_propagation()
                                    on:mousedown=move |ev| {
                                        ev.stop_propagation();
                                        wasm_bindgen_futures::spawn_local(async {
                                            let _ = tauri_bridge::invoke_empty::<()>("start_drag_overlay").await;
                                        });
                                    }
                                >
                                    <IconGrip size=11 />
                                </span>
                                <span class="flow-bar-mic"><FlowMark size=16 tone="light" /></span>
                                <span class="flow-bar-label">"Dictate"</span>
                                <span class="idle-bars" aria-hidden="true">
                                    <span></span><span></span><span></span>
                                </span>
                                <button
                                    class="bar-btn bar-btn-quiet flow-hub-btn"
                                    title="Open Local Flow Hub"
                                    on:click=open_hub
                                >
                                    <IconPanelLeft size=12 />
                                </button>
                            </div>
                        }.into_any()
                    } else {
                        let ptt_label = state
                            .get()
                            .prefs
                            .shortcuts
                            .iter()
                            .find(|s| s.action == ShortcutAction::PushToTalk)
                            .map(|s| s.label.clone())
                            .unwrap_or_else(|| "Ctrl+Win".to_string());
                        // Collapsed: clean translucent orb with reveal-on-hover Open Hub pill.
                        view! {
                            <div class="flow-orb-wrap">
                                <button class="flow-orb" title=format!("Click to Dictate ({ptt_label})") on:click=start_hands_free>
                                    <FlowMark size=24 tone="light" />
                                </button>
                                <button
                                    class="flow-orb-hub"
                                    title="Open Local Flow Hub"
                                    on:click=open_hub
                                >
                                    <IconPanelLeft size=12 />
                                </button>
                            </div>
                        }.into_any()
                    }
                }
                DictationPhase::RecordingPushToTalk
                | DictationPhase::RecordingHandsFree
                | DictationPhase::RecordingCommand => {
                    let is_cmd = matches!(phase(), DictationPhase::RecordingCommand);
                    view! {
                        <div class="flow-bar is-recording">
                            <button
                                class="bar-btn bar-btn-ghost"
                                title="Cancel (Esc)"
                                on:click=cancel_dictation
                            >
                                <IconClose size=12 />
                            </button>
                            {if is_cmd {
                                view! {
                                    <span class="flow-bar-tag" title="Command Mode">
                                        <SparkleMark size=12 />
                                    </span>
                                }.into_any()
                            } else {
                                view! { <span></span> }.into_any()
                            }}
                            <div class="waveform">
                                {(0..14).map(|idx| {
                                    view! {
                                        <span
                                            class="wave-bar"
                                            style=move || {
                                                let lv = levels();
                                                let v = lv.get(idx).copied().unwrap_or(0.14).clamp(0.0, 1.0);
                                                let px = (3.0 + v * 17.0).round() as i32;
                                                format!("height:{px}px;")
                                            }
                                        ></span>
                                    }
                                }).collect_view()}
                            </div>
                            <button
                                class="bar-btn bar-btn-primary"
                                title="Confirm & paste (Enter)"
                                on:click=confirm_dictation
                            >
                                <IconCheck size=12 />
                            </button>
                        </div>
                    }.into_any()
                }
                DictationPhase::Processing => view! {
                    <div class="flow-bar is-processing">
                        <span class="flow-bar-spin"></span>
                        <span class="flow-bar-label">"Transcribing…"</span>
                    </div>
                }.into_any(),
                DictationPhase::Error(msg) => view! {
                    <div class="flow-bar is-error">
                        <span class="flow-bar-error-text" title=msg.clone()>{msg.clone()}</span>
                        <button class="bar-btn bar-btn-ghost" on:click=cancel_dictation><IconClose size=12 /></button>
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
        <div class="context-sheet">
            <button class="nav-item" on:click=act("open_hub_window")>"Open Local Flow Hub"</button>
            <button class="nav-item" on:click=act("open_scratchpad_window")>"Open Scratchpad"</button>
            <button class="nav-item" on:click=act("snooze_flow_bar_1h")>"Hide Flow Bar for 1 hour"</button>
            <button class="nav-item" on:click=act("show_flow_bar")>"Show Flow Bar now"</button>
            <button class="nav-item" on:click=act("start_meeting_recording")>"Start Meeting Notetaker"</button>
            <div class="context-sheet-sep"></div>
            <button class="nav-item" on:click=act("close_context_menu")>"Dismiss Menu"</button>
        </div>
    }
}
