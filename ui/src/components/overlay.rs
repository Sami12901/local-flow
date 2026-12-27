use crate::components::brand::{FlowMark, MicMark, SparkleMark};
use crate::components::icons::{IconAlert, IconCheck, IconClose, IconGrip, IconPanelLeft};
use crate::{tauri_bridge, AudioLevelsCtx};
use leptos::prelude::*;
use local_flow_core::{
    AppCategory, DictationPhase, FlowStyle, MeetingPhase, SharedAppState, ShortcutAction, StyleTab,
    ThemeMode, UserPrefs,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct ToggleDictationArgs {
    mode: String,
}

#[derive(Serialize)]
struct OverlaySizeArgs {
    width: f64,
    height: f64,
}

#[derive(Serialize)]
struct RunChipArgs {
    chip: String,
}

#[derive(Serialize)]
struct OpenHubArgs {
    target: Option<String>,
}

#[derive(Serialize)]
struct SetStyleArgs {
    category: AppCategory,
    style: FlowStyle,
}

#[derive(Serialize)]
struct UpdatePrefsArg {
    prefs: UserPrefs,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct AudioDeviceLite {
    id: String,
    name: String,
    is_default: bool,
    is_virtual: bool,
}

/// Keep the transparent overlay window glued to its content so no dead
/// transparent padding is ever left floating on the desktop.
/// Deduplicates dimensions so Win32 SetWindowPos isn't spammed on identical ticks.
fn sync_overlay_size(width: f64, height: f64) {
    let key = (width.round() as i32, height.round() as i32);
    thread_local! {
        static LAST_SIZE: std::cell::Cell<Option<(i32, i32)>> = const { std::cell::Cell::new(None) };
    }
    let changed = LAST_SIZE.with(|cell| {
        if cell.get() == Some(key) {
            false
        } else {
            cell.set(Some(key));
            true
        }
    });
    if !changed {
        return;
    }
    wasm_bindgen_futures::spawn_local(async move {
        let _ = tauri_bridge::invoke::<_, ()>("resize_overlay", &OverlaySizeArgs { width, height })
            .await;
    });
}

fn resolve_theme(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
        ThemeMode::System => {
            let prefers_dark = web_sys::window()
                .and_then(|w| w.match_media("(prefers-color-scheme: dark)").ok().flatten())
                .map(|m| m.matches())
                .unwrap_or(true);
            if prefers_dark {
                "dark"
            } else {
                "light"
            }
        }
    }
}

fn style_short_label(style: FlowStyle) -> &'static str {
    match style {
        FlowStyle::Formal => "Formal.",
        FlowStyle::Casual => "Casual",
        FlowStyle::VeryCasual => "very casual",
        FlowStyle::Excited => "Excited!",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NoticeKind {
    SilentMic,
    LanguageNudge,
    Info,
}

fn classify_notice(msg: &str) -> NoticeKind {
    let low = msg.to_ascii_lowercase();
    if low.contains("silent")
        || low.contains("no audio")
        || low.contains("check mic")
        || low.contains("check input")
    {
        NoticeKind::SilentMic
    } else if low.contains("speaking")
        || low.contains("enable বাংলা")
        || low.contains("enable bangla")
        || low.contains("languages")
    {
        NoticeKind::LanguageNudge
    } else {
        NoticeKind::Info
    }
}

fn shorten_mic_name(name: &str) -> String {
    let clean = name.trim();
    if clean.chars().count() <= 10 {
        clean.to_string()
    } else {
        let mut s: String = clean.chars().take(9).collect();
        s.push('…');
        s
    }
}

#[component]
pub fn OverlayView(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let (style_menu_open, set_style_menu_open) = signal(false);
    let (mic_menu_open, set_mic_menu_open) = signal(false);
    let (mic_devices, set_mic_devices) = signal::<Vec<AudioDeviceLite>>(Vec::new());

    let audio_ctx = use_context::<AudioLevelsCtx>();
    let phase = move || state.get().dictation_phase;
    let meeting = move || state.get().meeting_phase;
    let levels = move || {
        audio_ctx
            .map(|c| c.0.get())
            .unwrap_or_else(|| state.get().audio_levels)
    };
    let show_always = move || state.get().prefs.show_flow_bar_always;
    let is_translating = move || state.get().is_translating;
    let flow_notice = move || state.get().flow_bar_notice;
    let resolved_theme = move || resolve_theme(state.get().prefs.theme);

    let chips_visible = move || {
        let s = state.get();
        matches!(s.dictation_phase, DictationPhase::Idle)
            && s.prefs.action_chips_enabled
            && !s.prefs.action_chips.is_empty()
            && s.last_dictation.is_some()
    };

    let active_style = move || {
        let s = state.get();
        let tab = StyleTab::from(s.active_context.category);
        s.prefs
            .category_styles
            .get(&tab)
            .copied()
            .unwrap_or(FlowStyle::Formal)
    };

    let active_mic_badge = move || {
        let s = state.get();
        if let Some(ref ov) = s.prefs.override_audio_device_id {
            if let Some(dev) = mic_devices.get().into_iter().find(|d| &d.id == ov) {
                return shorten_mic_name(&dev.name);
            }
            return shorten_mic_name(ov);
        }
        "Mic".to_string()
    };

    // Re-fit the OS window whenever the visible pill, popovers, or action chips change shape.
    Effect::new(move |_| {
        let has_chips = chips_visible();
        let has_style = style_menu_open.get();
        let has_mic = mic_menu_open.get();
        let popover_h = if has_mic {
            122.0
        } else if has_style {
            46.0
        } else {
            0.0
        };
        let (w, h) = match phase() {
            DictationPhase::Idle => {
                if has_chips {
                    (580.0, 128.0)
                } else if is_translating() {
                    (206.0, 48.0)
                } else if let Some(msg) = flow_notice() {
                    match classify_notice(&msg) {
                        NoticeKind::SilentMic => (356.0, 50.0 + popover_h),
                        NoticeKind::LanguageNudge => (356.0, 50.0),
                        NoticeKind::Info => (310.0, 48.0),
                    }
                } else if matches!(meeting(), MeetingPhase::Recording { .. }) {
                    (236.0, 48.0)
                } else if show_always() {
                    (336.0, 50.0 + popover_h)
                } else {
                    (118.0, 50.0)
                }
            }
            DictationPhase::Processing => {
                if is_translating() {
                    (206.0, 48.0)
                } else {
                    (182.0, 48.0)
                }
            }
            DictationPhase::Error(_) => (356.0, 50.0),
            _ => (234.0, 48.0),
        };
        sync_overlay_size(w, h);
    });

    let open_hub = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        wasm_bindgen_futures::spawn_local(async {
            let _ = tauri_bridge::invoke::<_, ()>("open_hub_window", &OpenHubArgs { target: None })
                .await;
        });
    };

    let open_notetaker = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        wasm_bindgen_futures::spawn_local(async {
            let _ = tauri_bridge::invoke::<_, ()>(
                "open_hub_window",
                &OpenHubArgs {
                    target: Some("notetaker".to_string()),
                },
            )
            .await;
        });
    };

    let start_drag = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        wasm_bindgen_futures::spawn_local(async {
            let _ = tauri_bridge::invoke_empty::<()>("start_drag_overlay").await;
        });
    };

    let start_hands_free = move |_| {
        set_style_menu_open.set(false);
        set_mic_menu_open.set(false);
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

    let dismiss_notice = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        wasm_bindgen_futures::spawn_local(async {
            let _ = tauri_bridge::invoke_empty::<()>("dismiss_flow_bar_notice").await;
        });
    };

    let dismiss_chips = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        wasm_bindgen_futures::spawn_local(async {
            let _ = tauri_bridge::invoke_empty::<()>("dismiss_action_chips").await;
        });
    };

    let undo_chip = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        wasm_bindgen_futures::spawn_local(async {
            let _ = tauri_bridge::invoke_empty::<()>("undo_action_chip").await;
        });
    };

    let toggle_mic_menu = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        set_style_menu_open.set(false);
        let opening = !mic_menu_open.get_untracked();
        set_mic_menu_open.set(opening);
        if opening {
            wasm_bindgen_futures::spawn_local(async move {
                if let Ok(list) =
                    tauri_bridge::invoke_empty::<Vec<AudioDeviceLite>>("list_audio_devices").await
                {
                    set_mic_devices.set(list);
                }
            });
        }
    };

    let toggle_style_menu = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        set_mic_menu_open.set(false);
        set_style_menu_open.update(|v| *v = !*v);
    };

    let enable_bangla_quick = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        let mut p = state.get().prefs;
        if !p
            .selected_languages
            .iter()
            .any(|l| l.eq_ignore_ascii_case("bn"))
        {
            p.selected_languages.push("bn".to_string());
        }
        wasm_bindgen_futures::spawn_local(async move {
            let _ =
                tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
            let _ = tauri_bridge::invoke_empty::<()>("dismiss_flow_bar_notice").await;
        });
    };

    view! {
        <div
            class="overlay-stage"
            data-theme=resolved_theme
            on:contextmenu=open_context_menu
        >
            <div class="overlay-stack">
            {move || match phase() {
                DictationPhase::Idle => {
                    if is_translating() {
                        view! {
                            <div class="flow-bar is-processing" title="Translating in background…">
                                <span
                                    class="flow-bar-grip"
                                    title="Drag to move"
                                    data-tauri-drag-region=""
                                    on:click=move |ev| ev.stop_propagation()
                                    on:mousedown=start_drag
                                >
                                    <IconGrip size=11 />
                                </span>
                                <span class="flow-bar-spin"></span>
                                <span class="flow-bar-label">"Translating…"</span>
                            </div>
                        }.into_any()
                    } else if let Some(notice) = flow_notice() {
                        let kind = classify_notice(&notice);
                        let notice_title = notice.clone();
                        match kind {
                            NoticeKind::SilentMic => view! {
                                <div class="flow-bar is-warning" title=notice_title>
                                    <span
                                        class="flow-bar-grip"
                                        title="Drag to move"
                                        data-tauri-drag-region=""
                                        on:click=move |ev| ev.stop_propagation()
                                        on:mousedown=start_drag
                                    >
                                        <IconGrip size=11 />
                                    </span>
                                    <span style="display:inline-flex;color:var(--fb-warn);flex-shrink:0;">
                                        <IconAlert size=13 />
                                    </span>
                                    <span class="flow-bar-warning-text">{notice}</span>
                                    <button
                                        class="bar-mini-pill"
                                        title="Switch microphone"
                                        on:click=toggle_mic_menu
                                    >
                                        "Mic"
                                    </button>
                                    <button class="bar-btn bar-btn-ghost" title="Dismiss" on:click=dismiss_notice>
                                        <IconClose size=11 />
                                    </button>
                                </div>
                            }.into_any(),
                            NoticeKind::LanguageNudge => view! {
                                <div class="flow-bar is-lang-nudge" title=notice_title>
                                    <span
                                        class="flow-bar-grip"
                                        title="Drag to move"
                                        data-tauri-drag-region=""
                                        on:click=move |ev| ev.stop_propagation()
                                        on:mousedown=start_drag
                                    >
                                        <IconGrip size=11 />
                                    </span>
                                    <span class="flow-bar-lang-text">{notice}</span>
                                    <button
                                        class="bar-mini-pill"
                                        title="Enable বাংলা"
                                        on:click=enable_bangla_quick
                                    >
                                        "Enable"
                                    </button>
                                    <button class="bar-btn bar-btn-ghost" title="Dismiss" on:click=dismiss_notice>
                                        <IconClose size=11 />
                                    </button>
                                </div>
                            }.into_any(),
                            NoticeKind::Info => view! {
                                <div class="flow-bar is-notice" title=notice_title on:click=dismiss_notice>
                                    <span class="flow-bar-notice-text">{notice}</span>
                                    <button class="bar-btn bar-btn-ghost" title="Dismiss" on:click=dismiss_notice>
                                        <IconClose size=11 />
                                    </button>
                                </div>
                            }.into_any(),
                        }
                    } else if let MeetingPhase::Recording { elapsed_secs, .. } = meeting() {
                        let mins = elapsed_secs / 60;
                        let secs = elapsed_secs % 60;
                        view! {
                            <div class="flow-bar is-live" title="Meeting recording is running">
                                <span
                                    class="flow-bar-grip"
                                    title="Drag to move"
                                    data-tauri-drag-region=""
                                    on:click=move |ev| ev.stop_propagation()
                                    on:mousedown=start_drag
                                >
                                    <IconGrip size=11 />
                                </span>
                                <span class="live-dot" data-tauri-drag-region=""></span>
                                <span class="flow-bar-clock" data-tauri-drag-region="">{format!("{mins:02}:{secs:02}")}</span>
                                <span class="flow-bar-sep"></span>
                                <button
                                    class="bar-btn bar-btn-quiet"
                                    title="Open Meeting Notetaker"
                                    on:click=open_notetaker
                                >
                                    "Notetaker"
                                </button>
                            </div>
                        }.into_any()
                    } else if show_always() {
                        view! {
                            <div
                                class="flow-bar is-idle"
                                title="Click to dictate. Drag grip to move. Right-click for options."
                                on:click=start_hands_free
                            >
                                <span
                                    class="flow-bar-grip"
                                    title="Drag to move"
                                    data-tauri-drag-region=""
                                    on:click=move |ev| ev.stop_propagation()
                                    on:mousedown=start_drag
                                >
                                    <IconGrip size=11 />
                                </span>
                                <span class="flow-bar-mic">
                                    {move || if resolved_theme() == "light" {
                                        view! { <FlowMark size=15 tone="dark" /> }
                                    } else {
                                        view! { <FlowMark size=15 tone="light" /> }
                                    }}
                                </span>
                                <span class="flow-bar-label">"Dictate"</span>
                                <span class="idle-bars" aria-hidden="true">
                                    <span></span><span></span><span></span>
                                </span>
                                <span class="flow-bar-sep"></span>
                                <button
                                    class=move || if style_menu_open.get() { "bar-mini-pill active" } else { "bar-mini-pill" }
                                    title="Quick switch writing style"
                                    on:click=toggle_style_menu
                                >
                                    {move || style_short_label(active_style())}
                                </button>
                                <button
                                    class=move || if mic_menu_open.get() { "bar-mini-pill active" } else { "bar-mini-pill" }
                                    title="Quick switch microphone"
                                    on:click=toggle_mic_menu
                                >
                                    <MicMark size=11 />
                                    <span>{active_mic_badge}</span>
                                </button>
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
                        // Collapsed: translucent orb with drag grip and open hub button.
                        view! {
                            <div class="flow-orb-wrap">
                                <span
                                    class="flow-orb-grip"
                                    title="Drag to move"
                                    data-tauri-drag-region=""
                                    on:click=move |ev| ev.stop_propagation()
                                    on:mousedown=start_drag
                                >
                                    <IconGrip size=10 />
                                </span>
                                <button class="flow-orb" title=format!("Click to Dictate ({ptt_label})") on:click=start_hands_free>
                                    {move || if resolved_theme() == "light" {
                                        view! { <FlowMark size=22 tone="dark" /> }
                                    } else {
                                        view! { <FlowMark size=22 tone="light" /> }
                                    }}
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
                            <span
                                class="flow-bar-grip"
                                title="Drag to move"
                                data-tauri-drag-region=""
                                on:click=move |ev| ev.stop_propagation()
                                on:mousedown=start_drag
                            >
                                <IconGrip size=11 />
                            </span>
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
                        <span class="flow-bar-label">
                            {move || if is_translating() { "Translating…" } else { "Transcribing…" }}
                        </span>
                    </div>
                }.into_any(),
                DictationPhase::Error(msg) => view! {
                    <div class="flow-bar is-error">
                        <span class="flow-bar-error-text" title=msg.clone()>{msg.clone()}</span>
                        <button class="bar-btn bar-btn-ghost" on:click=cancel_dictation><IconClose size=12 /></button>
                    </div>
                }.into_any(),
            }}

            // Quick Style Switcher Popover
            <Show when=move || style_menu_open.get() && matches!(phase(), DictationPhase::Idle)>
                <div class="bar-popover" on:click=move |ev: web_sys::MouseEvent| ev.stop_propagation()>
                    {[
                        (FlowStyle::Formal, "Formal."),
                        (FlowStyle::Casual, "Casual"),
                        (FlowStyle::VeryCasual, "very casual"),
                        (FlowStyle::Excited, "Excited!"),
                    ].into_iter().map(|(st, label)| {
                        view! {
                            <button
                                class=move || if active_style() == st { "popover-opt active" } else { "popover-opt" }
                                on:click=move |_| {
                                    let cat = state.get().active_context.category;
                                    set_style_menu_open.set(false);
                                    wasm_bindgen_futures::spawn_local(async move {
                                        let _ = tauri_bridge::invoke::<_, ()>(
                                            "set_active_style",
                                            &SetStyleArgs {
                                                category: cat,
                                                style: st,
                                            },
                                        )
                                        .await;
                                    });
                                }
                            >
                                {label}
                            </button>
                        }
                    }).collect_view()}
                </div>
            </Show>

            // Quick Microphone Switcher Popover
            <Show when=move || mic_menu_open.get() && matches!(phase(), DictationPhase::Idle)>
                <div class="bar-popover mic-list" on:click=move |ev: web_sys::MouseEvent| ev.stop_propagation()>
                    <button
                        class=move || if state.get().prefs.override_audio_device_id.is_none() { "popover-opt active" } else { "popover-opt" }
                        on:click=move |_| {
                            let mut p = state.get().prefs;
                            p.override_audio_device_id = None;
                            set_mic_menu_open.set(false);
                            wasm_bindgen_futures::spawn_local(async move {
                                let _ = tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
                            });
                        }
                    >
                        <span>"System default (ranked)"</span>
                    </button>
                    <For
                        each=move || {
                            let show_virt = state.get().prefs.show_virtual_audio_devices;
                            mic_devices
                                .get()
                                .into_iter()
                                .filter(|d| show_virt || !d.is_virtual)
                                .collect::<Vec<_>>()
                        }
                        key=|d| format!("{}|{}", d.id, d.name)
                        children=move |dev| {
                            let dev_id = dev.id.clone();
                            let dev_id_check = dev.id.clone();
                            view! {
                                <button
                                    class=move || if state.get().prefs.override_audio_device_id.as_deref() == Some(dev_id_check.as_str()) { "popover-opt active" } else { "popover-opt" }
                                    on:click=move |_| {
                                        let mut p = state.get().prefs;
                                        p.override_audio_device_id = Some(dev_id.clone());
                                        set_mic_menu_open.set(false);
                                        wasm_bindgen_futures::spawn_local(async move {
                                            let _ = tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
                                        });
                                    }
                                >
                                    <span>{dev.name}</span>
                                </button>
                            }
                        }
                    />
                </div>
            </Show>

            // Post-dictation Action Chips Bar (wraps cleanly, zero silent clipping)
            {move || {
                if !chips_visible() {
                    return view! { <span></span> }.into_any();
                }
                let s = state.get();
                let chips = s.prefs.action_chips;
                let ld = s.last_dictation.unwrap_or_default();
                let active_chip = ld.active_chip;
                let can_undo = ld.can_undo;
                view! {
                    <div class="action-chips-bar" on:click=move |ev: web_sys::MouseEvent| ev.stop_propagation()>
                        {chips.into_iter().map(|chip| {
                            let chip_click = chip.clone();
                            let chip_title = format!("Apply {chip} and re-paste");
                            let is_busy = active_chip.as_deref() == Some(chip.as_str());
                            view! {
                                <button
                                    class=if is_busy { "chip-btn is-busy" } else { "chip-btn" }
                                    title=chip_title
                                    on:click=move |ev: web_sys::MouseEvent| {
                                        ev.stop_propagation();
                                        let c = chip_click.clone();
                                        wasm_bindgen_futures::spawn_local(async move {
                                            let _ = tauri_bridge::invoke::<_, ()>(
                                                "run_action_chip",
                                                &RunChipArgs { chip: c },
                                            ).await;
                                        });
                                    }
                                >
                                    {if is_busy {
                                        view! { <span class="chip-spin"></span> }.into_any()
                                    } else {
                                        view! { <span></span> }.into_any()
                                    }}
                                    <span>{chip}</span>
                                </button>
                            }
                        }).collect_view()}
                        {if can_undo {
                            view! {
                                <button
                                    class="chip-btn chip-undo"
                                    title="Restore previous text and re-paste"
                                    on:click=undo_chip
                                >
                                    "✓ Undo"
                                </button>
                            }.into_any()
                        } else {
                            view! { <span></span> }.into_any()
                        }}
                        <button class="chip-close" title="Dismiss action chips" on:click=dismiss_chips>
                            <IconClose size=10 />
                        </button>
                    </div>
                }.into_any()
            }}
            </div>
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
