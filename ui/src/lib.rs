pub mod components;
pub mod tauri_bridge;

use crate::components::brand::FlowLogoMark;
use crate::components::hub_dictionary::HubDictionaryView;
use crate::components::hub_home::HubHomeView;
use crate::components::hub_insights::HubInsightsView;
use crate::components::hub_notetaker::HubNotetakerView;
use crate::components::hub_scratchpad::HubScratchpadView;
use crate::components::hub_settings::HubSettingsView;
use crate::components::hub_style_transforms::{HubStyleView, HubTransformsView};
use crate::components::icons::{
    IconBell, IconCheck, IconChevronDown, IconChevronRight, IconClose, IconMenu, IconMonitor,
    IconMoon, IconPanelLeft, IconSearch, IconSun, NavIcon,
};
use crate::components::onboarding::OnboardingView;
use crate::components::overlay::{ContextMenuView, OverlayView};
use leptos::prelude::*;
use local_flow_core::{
    AndroidPermissionStatus, AsrProviderConfig, DictationPhase, KbSearchResult, NotificationItem,
    SharedAppState, ThemeMode, UserPrefs,
};
use serde::Serialize;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;

#[derive(Serialize)]
struct UpdatePrefsArg {
    prefs: UserPrefs,
}

#[derive(Serialize)]
struct KbSearchArg {
    query: String,
    limit: Option<usize>,
}

#[derive(Serialize)]
struct AndroidActionDictationArg {
    mode: String,
}

/// Deep-link context set when clicking a Knowledge Base search hit in the top header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KbDeepLink {
    pub source_type: String,
    pub source_id: String,
    pub query: String,
}

/// Shared signal allowing shell buttons/links to open Settings directly on a specific sub-tab.
#[derive(Clone, Copy)]
pub struct SettingsTargetTab(pub RwSignal<Option<&'static str>>);

/// Shared signal allowing KB search hits to deep-link into the target view.
#[derive(Clone, Copy)]
pub struct KbDeepLinkCtx(pub RwSignal<Option<KbDeepLink>>);

/// High-frequency decoupled audio equalizer signal updated at 65ms without replacing `SharedAppState`.
#[derive(Clone, Copy)]
pub struct AudioLevelsCtx(pub RwSignal<Vec<f32>>);

fn current_view_param() -> String {
    let Some(win) = web_sys::window() else {
        return "hub".to_string();
    };
    let search = win.location().search().unwrap_or_default();
    if let Some(rest) = search.strip_prefix("?view=") {
        return rest.split('&').next().unwrap_or("hub").to_string();
    }
    let hash = win.location().hash().unwrap_or_default();
    if let Some(rest) = hash.strip_prefix("#/") {
        return rest.to_string();
    }
    "hub".to_string()
}

fn apply_shell_prefs_to_dom(
    mode: ThemeMode,
    reduce_motion: bool,
    zoom_factor: f32,
    app_language: &str,
) {
    let clamped_zoom = if zoom_factor.is_finite() && zoom_factor >= 0.85 && zoom_factor <= 1.35 {
        zoom_factor
    } else {
        1.0
    };
    let zoom_pct = (clamped_zoom * 100.0).round() as u32;
    let lang = if app_language.eq_ignore_ascii_case("bn") {
        "bn"
    } else {
        "en"
    };

    thread_local! {
        static LAST_SHELL: std::cell::RefCell<Option<(ThemeMode, bool, u32, &'static str)>> =
            const { std::cell::RefCell::new(None) };
    }
    let key = (mode, reduce_motion, zoom_pct, lang);
    let unchanged = LAST_SHELL.with(|cell| {
        let mut guard = cell.borrow_mut();
        if guard.as_ref() == Some(&key) {
            true
        } else {
            *guard = Some(key);
            false
        }
    });
    if unchanged {
        return;
    }

    let Some(win) = web_sys::window() else { return };
    let Some(doc) = win.document() else { return };
    let Some(root) = doc.document_element() else {
        return;
    };

    let resolved = match mode {
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
        ThemeMode::System => {
            let prefers_dark = win
                .match_media("(prefers-color-scheme: dark)")
                .ok()
                .flatten()
                .map(|m| m.matches())
                .unwrap_or(false);
            if prefers_dark {
                "dark"
            } else {
                "light"
            }
        }
    };
    let _ = root.set_attribute("data-theme", resolved);

    let _ = root.set_attribute("data-zoom", &format!("{zoom_pct}"));
    if let Some(html_el) = root.dyn_ref::<web_sys::Element>() {
        let _ = html_el.set_attribute("style", &format!("font-size:{zoom_pct}%;"));
    }

    let _ = root.set_attribute("data-lang", lang);
    let _ = root.set_attribute("lang", lang);

    if let Some(body) = doc.body() {
        let cls = body.class_list();
        if reduce_motion {
            let _ = cls.add_1("reduce-motion");
        } else {
            let _ = cls.remove_1("reduce-motion");
        }
    }
}

fn nav_label(id: &'static str, is_bn: bool) -> &'static str {
    if is_bn {
        match id {
            "home" => "হোম",
            "notetaker" => "নোটটেকার",
            "insights" => "ইনসাইটস",
            "dictionary" => "অভিধান",
            "snippets" => "স্নাইপেট",
            "style" => "স্টাইল",
            "transforms" => "ট্রান্সফর্ম",
            "scratchpad" => "স্ক্র্যাচপ্যাড",
            "settings" => "সেটিংস",
            "help" => "গাইড ও অবদান",
            _ => "হোম",
        }
    } else {
        match id {
            "home" => "Home",
            "notetaker" => "Notetaker",
            "insights" => "Insights",
            "dictionary" => "Dictionary",
            "snippets" => "Snippets",
            "style" => "Style",
            "transforms" => "Transforms",
            "scratchpad" => "Scratchpad",
            "settings" => "Settings",
            "help" => "Guide & Contribute",
            _ => "Home",
        }
    }
}

fn map_navigate_target(raw: &str) -> (&'static str, Option<&'static str>) {
    match raw.trim().to_ascii_lowercase().as_str() {
        "notetaker" | "meetings" => ("notetaker", None),
        "insights" | "stats" => ("insights", None),
        "dictionary" | "dict" => ("dictionary", None),
        "snippets" => ("snippets", None),
        "style" | "styles" => ("style", None),
        "transforms" | "transform" => ("transforms", None),
        "scratchpad" | "notes" => ("scratchpad", None),
        "models" => ("settings", Some("models")),
        "audio" => ("settings", Some("audio")),
        "shortcuts" => ("settings", Some("shortcuts")),
        "settings" => ("settings", None),
        "help" | "guide" => ("help", None),
        _ => ("home", None),
    }
}

fn is_editable_target(target: Option<web_sys::EventTarget>) -> bool {
    let Some(t) = target else { return false };
    let Some(el) = t.dyn_ref::<web_sys::Element>() else {
        return false;
    };
    let tag = el.tag_name().to_ascii_uppercase();
    if matches!(tag.as_str(), "INPUT" | "TEXTAREA" | "SELECT") {
        return true;
    }
    el.get_attribute("contenteditable")
        .is_some_and(|v| v.is_empty() || v.eq_ignore_ascii_case("true"))
}

#[component]
pub fn App() -> impl IntoView {
    let view_kind = current_view_param();
    let (state, set_state) = signal(SharedAppState::default());
    let audio_levels = RwSignal::new(vec![0.1_f32; 16]);
    provide_context(AudioLevelsCtx(audio_levels));
    let (show_perm_popup, set_show_perm_popup) = signal(false);
    let (show_onboarding, set_show_onboarding) = signal(false);
    let (nav_request, set_nav_request) = signal::<Option<(u64, String)>>(None);
    let (nav_seq, set_nav_seq) = signal(0u64);

    if view_kind == "overlay" || view_kind == "context_menu" {
        if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
            if let Some(root) = doc.document_element() {
                let _ = root.class_list().add_1("overlay-html");
            }
            if let Some(body) = doc.body() {
                let _ = body.class_list().add_1("overlay-body");
            }
        }
    }

    // Initial state hydration & managed root Tauri event subscriptions (registered ONCE!)
    Effect::new(move |_| {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(initial) =
                tauri_bridge::invoke_empty::<SharedAppState>("get_shared_state").await
            {
                let prompt_seen = initial.prefs.android_permission_prompt_seen;
                let auto_tour = !initial.prefs.onboarding_completed
                    && initial.last_transcript_id.is_none()
                    && initial.stats.total_words == 0;
                apply_shell_prefs_to_dom(
                    initial.prefs.theme,
                    initial.prefs.reduce_motion,
                    initial.prefs.ui_zoom_factor,
                    &initial.prefs.app_language,
                );
                set_state.set(initial);
                if auto_tour {
                    set_show_onboarding.set(true);
                }
                if let Ok(perm) = tauri_bridge::invoke_empty::<AndroidPermissionStatus>(
                    "get_android_permission_status",
                )
                .await
                {
                    if perm.is_android {
                        if let Some(root) = web_sys::window()
                            .and_then(|w| w.document())
                            .and_then(|d| d.document_element())
                        {
                            let _ = root.class_list().add_1("is-android");
                        }
                        if !prompt_seen && !perm.mic {
                            set_show_perm_popup.set(true);
                        }
                    }
                }
            }
        });

        let state_guard = tauri_bridge::listen_event_managed("local-flow://state", move |val| {
            if let Ok(next) = serde_json::from_value::<SharedAppState>(val) {
                apply_shell_prefs_to_dom(
                    next.prefs.theme,
                    next.prefs.reduce_motion,
                    next.prefs.ui_zoom_factor,
                    &next.prefs.app_language,
                );
                audio_levels.set(next.audio_levels.clone());
                set_state.set(next);
            }
        });

        let audio_guard =
            tauri_bridge::listen_event_managed("local-flow://audio-levels", move |val| {
                if let Ok(lv) = serde_json::from_value::<Vec<f32>>(val) {
                    audio_levels.set(lv);
                }
            });

        let nav_guard = tauri_bridge::listen_event_managed("local-flow://navigate", move |val| {
            if let Some(target) = val.as_str() {
                let next_id = nav_seq.get_untracked().wrapping_add(1);
                set_nav_seq.set(next_id);
                set_nav_request.set(Some((next_id, target.to_string())));
            }
        });

        let state_guard_holder = StoredValue::new_local(state_guard);
        let audio_guard_holder = StoredValue::new_local(audio_guard);
        let nav_guard_holder = StoredValue::new_local(nav_guard);
        on_cleanup(move || {
            let _ = state_guard_holder.try_with_value(|g| g.unlisten());
            let _ = audio_guard_holder.try_with_value(|g| g.unlisten());
            let _ = nav_guard_holder.try_with_value(|g| g.unlisten());
        });
    });

    Effect::new(move |_| {
        let s = state.get();
        apply_shell_prefs_to_dom(
            s.prefs.theme,
            s.prefs.reduce_motion,
            s.prefs.ui_zoom_factor,
            &s.prefs.app_language,
        );
    });

    match view_kind.as_str() {
        "overlay" => view! { <OverlayView state=state /> }.into_any(),
        "context_menu" => view! { <ContextMenuView /> }.into_any(),
        "scratchpad" => {
            view! { <HubScratchpadView state=state standalone_window=true /> }.into_any()
        }
        "feature_tour" => {
            let on_finish = Callback::new(move |_| {
                wasm_bindgen_futures::spawn_local(async {
                    let _ = tauri_bridge::invoke_empty::<()>("open_hub_window").await;
                });
            });
            view! { <OnboardingView state=state on_finish=on_finish /> }.into_any()
        }
        _ => view! {
            <HubShell
                state=state
                nav_request=nav_request
                show_perm_popup=show_perm_popup
                set_show_perm_popup=set_show_perm_popup
                show_onboarding=show_onboarding
                set_show_onboarding=set_show_onboarding
            />
        }
        .into_any(),
    }
}

#[component]
fn HubShell(
    state: ReadSignal<SharedAppState>,
    nav_request: ReadSignal<Option<(u64, String)>>,
    show_perm_popup: ReadSignal<bool>,
    set_show_perm_popup: WriteSignal<bool>,
    show_onboarding: ReadSignal<bool>,
    set_show_onboarding: WriteSignal<bool>,
) -> impl IntoView {
    let (active_page, set_active_page) = signal("home");
    let (sidebar_collapsed, set_sidebar_collapsed) = signal(false);
    let (checklist_expanded, set_checklist_expanded) = signal(true);
    let (notif_open, set_notif_open) = signal(false);
    let (mobile_drawer_open, set_mobile_drawer_open) = signal(false);
    let (notifs, set_notifs) = signal::<Vec<NotificationItem>>(Vec::new());
    let (kb_query, set_kb_query) = signal(String::new());
    let (kb_results, set_kb_results) = signal::<Vec<KbSearchResult>>(Vec::new());
    let (kb_open, set_kb_open) = signal(false);

    let settings_tab_sig = RwSignal::new(None::<&'static str>);
    provide_context(SettingsTargetTab(settings_tab_sig));

    let kb_deeplink_sig = RwSignal::new(None::<KbDeepLink>);
    provide_context(KbDeepLinkCtx(kb_deeplink_sig));

    let run_kb_search = move |q: String| {
        if q.trim().is_empty() {
            set_kb_results.set(Vec::new());
            set_kb_open.set(false);
            return;
        }
        set_kb_open.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(hits) = tauri_bridge::invoke::<_, Vec<KbSearchResult>>(
                "search_knowledge_base",
                &KbSearchArg {
                    query: q,
                    limit: Some(15),
                },
            )
            .await
            {
                set_kb_results.set(hits);
            }
        });
    };

    let set_quick_lang = move |mode: &'static str| {
        let mut p = state.get().prefs;
        p.selected_languages = match mode {
            "bn" => vec!["bn".to_string()],
            "auto" => vec!["en".to_string(), "bn".to_string()],
            _ => vec!["en".to_string()],
        };
        wasm_bindgen_futures::spawn_local(async move {
            let _ =
                tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
        });
    };

    let lang_badge = move || {
        let l = &state.get().prefs.selected_languages;
        let has_bn = l.iter().any(|x| x.eq_ignore_ascii_case("bn"));
        let has_en = l.iter().any(|x| x.eq_ignore_ascii_case("en"));
        let has_auto = l.iter().any(|x| x.eq_ignore_ascii_case("auto"));
        if has_auto || (has_bn && has_en) {
            "auto"
        } else if has_bn {
            "bn"
        } else {
            "en"
        }
    };

    let is_bn_ui = move || state.get().prefs.app_language.eq_ignore_ascii_case("bn");

    let navigate_to = move |page: &'static str| {
        let (mapped, maybe_settings_tab) = map_navigate_target(page);
        if let Some(sub) = maybe_settings_tab {
            settings_tab_sig.set(Some(sub));
        }
        let cur = active_page.get_untracked();
        if cur != mapped {
            if let Some(win) = web_sys::window() {
                if let Ok(hist) = win.history() {
                    let _ = hist.push_state_with_url(
                        &wasm_bindgen::JsValue::from_str(mapped),
                        "",
                        Some(&format!("#/{mapped}")),
                    );
                }
            }
            set_active_page.set(mapped);
        }
        set_notif_open.set(false);
        set_mobile_drawer_open.set(false);
        set_kb_open.set(false);
    };

    // React to root-level `local-flow://navigate` events without leaking listeners across remounts
    let (last_nav_seq, set_last_nav_seq) = signal(0u64);
    Effect::new(move |_| {
        if let Some((seq, target)) = nav_request.get() {
            if seq != last_nav_seq.get_untracked() {
                set_last_nav_seq.set(seq);
                let (mapped, maybe_sub) = map_navigate_target(&target);
                if let Some(sub) = maybe_sub {
                    settings_tab_sig.set(Some(sub));
                }
                set_active_page.set(mapped);
                set_notif_open.set(false);
                set_mobile_drawer_open.set(false);
                set_kb_open.set(false);
            }
        }
    });

    // Keyboard shortcuts (Ctrl+E toggle sidebar, Escape close popovers) + popstate + focus actions
    Effect::new(move |_| {
        let Some(win) = web_sys::window() else { return };

        let on_keydown =
            Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
                let key = ev.key();
                if (ev.ctrl_key() || ev.meta_key())
                    && !ev.alt_key()
                    && !ev.shift_key()
                    && key.eq_ignore_ascii_case("e")
                {
                    if !is_editable_target(ev.target()) {
                        ev.prevent_default();
                        set_sidebar_collapsed.update(|v| *v = !*v);
                    }
                    return;
                }
                if key == "Escape" {
                    if kb_open.get_untracked() {
                        set_kb_open.set(false);
                    } else if notif_open.get_untracked() {
                        set_notif_open.set(false);
                    } else if mobile_drawer_open.get_untracked() {
                        set_mobile_drawer_open.set(false);
                    }
                }
            });
        let _ =
            win.add_event_listener_with_callback("keydown", on_keydown.as_ref().unchecked_ref());

        let on_pop = Closure::<dyn FnMut(web_sys::Event)>::new(move |_ev: web_sys::Event| {
            if show_perm_popup.get_untracked() {
                set_show_perm_popup.set(false);
                return;
            }
            if show_onboarding.get_untracked() {
                set_show_onboarding.set(false);
                return;
            }
            if mobile_drawer_open.get_untracked() {
                set_mobile_drawer_open.set(false);
                return;
            }
            if notif_open.get_untracked() {
                set_notif_open.set(false);
                return;
            }
            if kb_open.get_untracked() {
                set_kb_open.set(false);
                return;
            }
            let target = web_sys::window()
                .and_then(|w| w.location().hash().ok())
                .and_then(|h| h.strip_prefix("#/").map(str::to_string))
                .unwrap_or_else(|| "home".to_string());
            let (mapped, maybe_sub) = map_navigate_target(&target);
            if let Some(sub) = maybe_sub {
                settings_tab_sig.set(Some(sub));
            }
            set_active_page.set(mapped);
        });
        let _ = win.add_event_listener_with_callback("popstate", on_pop.as_ref().unchecked_ref());

        let check_pending_action = move || {
            wasm_bindgen_futures::spawn_local(async move {
                if let Ok(Some(act)) =
                    tauri_bridge::invoke_empty::<Option<String>>("take_android_pending_action")
                        .await
                {
                    if act == "toggle_dictation" {
                        set_active_page.set("home");
                        let phase = state.get_untracked().dictation_phase;
                        if matches!(phase, DictationPhase::Idle | DictationPhase::Error(_)) {
                            let _ = tauri_bridge::invoke::<_, ()>(
                                "start_dictation",
                                &AndroidActionDictationArg {
                                    mode: "hands_free".into(),
                                },
                            )
                            .await;
                        } else {
                            let _ = tauri_bridge::invoke_empty::<()>("stop_and_transcribe").await;
                        }
                    }
                }
            });
        };

        check_pending_action();
        let on_focus = Closure::<dyn FnMut(web_sys::Event)>::new(move |_ev: web_sys::Event| {
            check_pending_action();
        });
        let _ = win.add_event_listener_with_callback("focus", on_focus.as_ref().unchecked_ref());

        let keydown_holder = StoredValue::new_local(on_keydown);
        let pop_holder = StoredValue::new_local(on_pop);
        let focus_holder = StoredValue::new_local(on_focus);
        on_cleanup(move || {
            if let Some(w) = web_sys::window() {
                keydown_holder.with_value(|c| {
                    let _ = w
                        .remove_event_listener_with_callback("keydown", c.as_ref().unchecked_ref());
                });
                pop_holder.with_value(|c| {
                    let _ = w.remove_event_listener_with_callback(
                        "popstate",
                        c.as_ref().unchecked_ref(),
                    );
                });
                focus_holder.with_value(|c| {
                    let _ =
                        w.remove_event_listener_with_callback("focus", c.as_ref().unchecked_ref());
                });
            }
        });
    });

    let on_navigate = Callback::new(move |page: &'static str| {
        navigate_to(page);
    });

    let toggle_theme = move |_| {
        let mut p = state.get().prefs;
        p.theme = match p.theme {
            ThemeMode::System => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
            ThemeMode::Dark => ThemeMode::System,
        };
        wasm_bindgen_futures::spawn_local(async move {
            let _ =
                tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
        });
    };

    let dismiss_checklist = move |_| {
        let mut p = state.get().prefs;
        p.setup_checklist_dismissed = true;
        wasm_bindgen_futures::spawn_local(async move {
            let _ =
                tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
        });
    };

    // Exact Wispr Flow v1.6.1959 sidebar ordering
    let nav_items = [
        "home",
        "notetaker",
        "insights",
        "dictionary",
        "snippets",
        "style",
        "transforms",
        "scratchpad",
    ];
    let bottom_items = ["settings", "help"];

    let ptt_hint = move || {
        let raw = state
            .get()
            .prefs
            .shortcuts
            .iter()
            .find(|s| s.action == local_flow_core::ShortcutAction::PushToTalk)
            .map(|s| s.label.clone())
            .unwrap_or_else(|| "Ctrl+Win".to_string());
        tauri_bridge::format_hotkey_for_os(&raw)
    };
    let cmd_hint = move || {
        let raw = state
            .get()
            .prefs
            .shortcuts
            .iter()
            .find(|s| s.action == local_flow_core::ShortcutAction::CommandMode)
            .map(|s| s.label.clone())
            .unwrap_or_else(|| "Ctrl+Alt+Win".to_string());
        tauri_bridge::format_hotkey_for_os(&raw)
    };
    let meeting_hint = move || {
        let raw = state
            .get()
            .prefs
            .shortcuts
            .iter()
            .find(|s| s.action == local_flow_core::ShortcutAction::OpenMeetingRecorder)
            .map(|s| s.label.clone())
            .unwrap_or_else(|| "Alt+Win+M".to_string());
        tauri_bridge::format_hotkey_for_os(&raw)
    };

    view! {
        <Show
            when=move || !show_onboarding.get()
            fallback=move || {
                let done = Callback::new(move |_| set_show_onboarding.set(false));
                view! { <OnboardingView state=state on_finish=done /> }
            }
        >
            <div class="hub-shell">
                <aside
                    class=move || if sidebar_collapsed.get() { "sidebar collapsed" } else { "sidebar" }
                    aria-label="Primary Sidebar Navigation"
                >
                    <div class="brand-row">
                        <span style="color:var(--accent-teal);display:inline-flex;">
                            <FlowLogoMark size=24 />
                        </span>
                        <Show when=move || !sidebar_collapsed.get()>
                            <span class="brand-name">"Local Flow"</span>
                        </Show>
                    </div>

                    <nav class="nav-group" aria-label="Main Navigation">
                        {nav_items.into_iter().map(|id| view! {
                            <button
                                class=move || if active_page.get() == id { "nav-item active" } else { "nav-item" }
                                aria-current=move || if active_page.get() == id { Some("page") } else { None }
                                aria-label=move || nav_label(id, is_bn_ui())
                                title=move || nav_label(id, is_bn_ui())
                                on:click=move |_| navigate_to(id)
                            >
                                <span class="nav-icon"><NavIcon kind=id size=16 /></span>
                                <Show when=move || !sidebar_collapsed.get()>
                                    <span>{move || nav_label(id, is_bn_ui())}</span>
                                </Show>
                            </button>
                        }).collect_view()}
                    </nav>

                    // Collapsible Local Setup Checklist card
                    <Show when=move || !sidebar_collapsed.get() && !state.get().prefs.setup_checklist_dismissed>
                        {move || {
                            let s = state.get();
                            let step_model = s.active_model_ready;
                            let step_mic = s.prefs.override_audio_device_id.is_some()
                                || !s.prefs.preferred_audio_device_ids.is_empty();
                            let step_dict = s.stats.total_words > 0;
                            let step_note = s.stats.meeting_minutes_total > 0.0;
                            let done_count = [step_model, step_mic, step_dict, step_note]
                                .into_iter()
                                .filter(|&b| b)
                                .count();
                            let pct = (done_count as f64 / 4.0 * 100.0).round() as u32;
                            let bn = is_bn_ui();
                            view! {
                                <div class="setup-checklist-card" style="margin:10px 8px;padding:10px 10px 8px;border-radius:12px;border:1px solid var(--border-subtle);background:rgba(255,255,255,0.03);display:flex;flex-direction:column;gap:8px;">
                                    <div style="display:flex;align-items:center;justify-content:space-between;gap:6px;">
                                        <button
                                            style="display:flex;align-items:center;gap:6px;background:none;border:none;color:inherit;padding:0;cursor:pointer;font-size:0.78rem;font-weight:600;flex:1;text-align:left;"
                                            aria-expanded=move || if checklist_expanded.get() { "true" } else { "false" }
                                            aria-label="Toggle Local Setup Checklist"
                                            on:click=move |_| set_checklist_expanded.update(|v| *v = !*v)
                                        >
                                            {move || if checklist_expanded.get() {
                                                view! { <IconChevronDown size=12 /> }.into_any()
                                            } else {
                                                view! { <IconChevronRight size=12 /> }.into_any()
                                            }}
                                            <span>{if bn { "সেটআপ চেকলিস্ট" } else { "Local Setup" }}</span>
                                            <span class="mono-badge" style="margin-left:auto;font-size:0.68rem;padding:1px 5px;">{format!("{done_count}/4")}</span>
                                        </button>
                                        <button
                                            class="btn btn-sm btn-ghost"
                                            style="padding:2px 4px;min-height:unset;"
                                            aria-label="Dismiss setup checklist"
                                            title="Dismiss"
                                            on:click=dismiss_checklist
                                        >
                                            <IconClose size=11 />
                                        </button>
                                    </div>
                                    <div style="height:3px;border-radius:999px;background:var(--border-subtle);overflow:hidden;">
                                        <div style=format!("height:100%;width:{pct}%;background:var(--accent-teal);transition:width 0.2s;")></div>
                                    </div>
                                    <Show when=move || checklist_expanded.get()>
                                        <div style="display:flex;flex-direction:column;gap:4px;">
                                            <button
                                                class="checklist-step"
                                                style="display:flex;align-items:center;gap:7px;padding:4px 6px;border-radius:7px;border:none;background:transparent;color:inherit;cursor:pointer;text-align:left;font-size:0.75rem;"
                                                on:click=move |_| navigate_to("models")
                                            >
                                                <span style=if step_model { "color:var(--accent-teal);display:inline-flex;" } else { "opacity:0.45;display:inline-flex;" }>
                                                    <IconCheck size=12 />
                                                </span>
                                                <span style=if step_model { "text-decoration:line-through;opacity:0.65;" } else { "" }>
                                                    {if bn { "বাংলা/EN মডেল ডাউনলোড" } else { "Download বাংলা/EN model" }}
                                                </span>
                                            </button>
                                            <button
                                                class="checklist-step"
                                                style="display:flex;align-items:center;gap:7px;padding:4px 6px;border-radius:7px;border:none;background:transparent;color:inherit;cursor:pointer;text-align:left;font-size:0.75rem;"
                                                on:click=move |_| navigate_to("audio")
                                            >
                                                <span style=if step_mic { "color:var(--accent-teal);display:inline-flex;" } else { "opacity:0.45;display:inline-flex;" }>
                                                    <IconCheck size=12 />
                                                </span>
                                                <span style=if step_mic { "text-decoration:line-through;opacity:0.65;" } else { "" }>
                                                    {if bn { "মাইক্রোফোন নির্বাচন" } else { "Choose microphone" }}
                                                </span>
                                            </button>
                                            <button
                                                class="checklist-step"
                                                style="display:flex;align-items:center;gap:7px;padding:4px 6px;border-radius:7px;border:none;background:transparent;color:inherit;cursor:pointer;text-align:left;font-size:0.75rem;"
                                                on:click=move |_| navigate_to("home")
                                            >
                                                <span style=if step_dict { "color:var(--accent-teal);display:inline-flex;" } else { "opacity:0.45;display:inline-flex;" }>
                                                    <IconCheck size=12 />
                                                </span>
                                                <span style=if step_dict { "text-decoration:line-through;opacity:0.65;" } else { "" }>
                                                    {if bn { "ভয়েস ডিকটেশন চেষ্টা" } else { "Try dictation" }}
                                                </span>
                                            </button>
                                            <button
                                                class="checklist-step"
                                                style="display:flex;align-items:center;gap:7px;padding:4px 6px;border-radius:7px;border:none;background:transparent;color:inherit;cursor:pointer;text-align:left;font-size:0.75rem;"
                                                on:click=move |_| navigate_to("notetaker")
                                            >
                                                <span style=if step_note { "color:var(--accent-teal);display:inline-flex;" } else { "opacity:0.45;display:inline-flex;" }>
                                                    <IconCheck size=12 />
                                                </span>
                                                <span style=if step_note { "text-decoration:line-through;opacity:0.65;" } else { "" }>
                                                    {if bn { "নোটটেকার শুরু করুন" } else { "Start Notetaker" }}
                                                </span>
                                            </button>
                                        </div>
                                    </Show>
                                </div>
                            }
                        }}
                    </Show>

                    <div class="nav-bottom">
                        {bottom_items.into_iter().map(|id| view! {
                            <button
                                class=move || if active_page.get() == id { "nav-item active" } else { "nav-item" }
                                aria-current=move || if active_page.get() == id { Some("page") } else { None }
                                aria-label=move || nav_label(id, is_bn_ui())
                                title=move || nav_label(id, is_bn_ui())
                                on:click=move |_| navigate_to(id)
                            >
                                <span class="nav-icon"><NavIcon kind=id size=16 /></span>
                                <Show when=move || !sidebar_collapsed.get()>
                                    <span>{move || nav_label(id, is_bn_ui())}</span>
                                </Show>
                            </button>
                        }).collect_view()}
                    </div>
                </aside>

                <div class="main-area">
                    <header class="top-header">
                        <div style="display:flex;align-items:center;gap:8px;min-width:0;flex:1;">
                            <button
                                class="btn btn-sm btn-ghost sidebar-toggle-btn"
                                title="Toggle Sidebar (Ctrl+E)"
                                aria-label="Toggle sidebar"
                                aria-expanded=move || if sidebar_collapsed.get() { "false" } else { "true" }
                                on:click=move |_| set_sidebar_collapsed.update(|v| *v = !*v)
                            >
                                <IconPanelLeft size=16 />
                            </button>
                            <div class="mobile-brand">
                                <span style="color:var(--accent-teal);display:inline-flex;">
                                    <FlowLogoMark size=20 />
                                </span>
                                <span class="mobile-brand-name">"Local Flow"</span>
                            </div>
                            <button
                                class="mono-badge header-model-pill"
                                style="cursor:pointer;"
                                aria-label="Manage offline speech models and AI engines"
                                title="Click to manage offline speech models & API engines"
                                on:click=move |_| navigate_to("models")
                            >
                                <span class=move || if state.get().active_model_ready { "status-dot ready" } else { "status-dot missing" }></span>
                                {move || {
                                    let s = state.get();
                                    match &s.prefs.asr_provider {
                                        AsrProviderConfig::LocalWhisper { model_id, .. } => {
                                            if s.active_model_ready {
                                                format!("Local: {model_id}")
                                            } else {
                                                format!("Setup model: {model_id}")
                                            }
                                        }
                                        AsrProviderConfig::ByokOpenAiCompatible { provider_name, .. } => format!("BYOK: {provider_name}"),
                                        _ => "ASR Engine".into(),
                                    }
                                }}
                            </button>
                            // Search wrapper: KB popover is positioned RELATIVE to this container (fixes collapsed sidebar offset!)
                            <div class="desktop-only kb-search-anchor" style="position:relative;flex:1;max-width:340px;margin-left:6px;">
                                <span style="position:absolute;left:10px;top:50%;transform:translateY(-50%);color:var(--ink-muted);display:inline-flex;pointer-events:none;">
                                    <IconSearch size=13 />
                                </span>
                                <input
                                    class="input"
                                    style="height:32px;padding:4px 10px 4px 30px;font-size:0.82rem;width:100%;"
                                    placeholder=move || if is_bn_ui() { "নোট, হিস্ট্রি ও মিটিং খুঁজুন…" } else { "Search notes, history & meetings…" }
                                    aria-label="Search Knowledge Base"
                                    aria-expanded=move || if kb_open.get() { "true" } else { "false" }
                                    prop:value=kb_query
                                    on:input=move |ev| {
                                        let q = event_target_value(&ev);
                                        set_kb_query.set(q.clone());
                                        run_kb_search(q);
                                    }
                                    on:focus=move |_| {
                                        if !kb_query.get_untracked().trim().is_empty() {
                                            set_kb_open.set(true);
                                        }
                                    }
                                />
                                <Show when=move || kb_open.get()>
                                    <div
                                        class="card kb-search-popover"
                                        role="dialog"
                                        aria-label="Knowledge Base Search Results"
                                        style="position:absolute;top:calc(100% + 6px);left:0;width:min(540px, calc(100vw - 48px));max-height:420px;overflow-y:auto;z-index:60;box-shadow:0 18px 44px rgba(0,0,0,0.32);"
                                    >
                                        <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:8px;">
                                            <span style="font-weight:600;font-size:0.88rem;">"Knowledge Base Search"</span>
                                            <button
                                                class="btn btn-sm btn-ghost"
                                                aria-label="Close search results"
                                                on:click=move |_| set_kb_open.set(false)
                                            >
                                                <IconClose size=13 />
                                            </button>
                                        </div>
                                        <Show
                                            when=move || !kb_results.get().is_empty()
                                            fallback=|| view! { <div style="color:var(--ink-muted);font-size:0.84rem;">"No matches found across History, Notes, or Meetings."</div> }
                                        >
                                            {move || {
                                                let all = kb_results.get();
                                                let current_q = kb_query.get_untracked();
                                                [("history", "Dictation History", "home"), ("note", "Scratchpad Notes", "scratchpad"), ("meeting", "Meetings & Videos", "notetaker")]
                                                    .into_iter()
                                                    .filter_map(|(st, heading, target_tab)| {
                                                        let items: Vec<_> = all.iter().filter(|r| r.source_type == st).cloned().collect();
                                                        if items.is_empty() {
                                                            None
                                                        } else {
                                                            let q_clone = current_q.clone();
                                                            Some(view! {
                                                                <div style="margin-bottom:10px;">
                                                                    <div class="stat-label" style="margin-bottom:4px;">{heading}</div>
                                                                    {items.into_iter().map(|hit| {
                                                                        let ts: String = hit.created_at.chars().take(16).collect();
                                                                        let src_type = hit.source_type.clone();
                                                                        let src_id = hit.source_id.clone();
                                                                        let q_item = q_clone.clone();
                                                                        view! {
                                                                            <button
                                                                                style="display:block;width:100%;text-align:left;padding:7px 9px;margin-bottom:4px;border-radius:8px;border:1px solid var(--border-subtle);background:var(--bg-elevated);cursor:pointer;color:inherit;"
                                                                                on:click=move |_| {
                                                                                    kb_deeplink_sig.set(Some(KbDeepLink {
                                                                                        source_type: src_type.clone(),
                                                                                        source_id: src_id.clone(),
                                                                                        query: q_item.clone(),
                                                                                    }));
                                                                                    set_kb_open.set(false);
                                                                                    navigate_to(target_tab);
                                                                                }
                                                                            >
                                                                                <div style="display:flex;justify-content:space-between;gap:8px;font-size:0.78rem;color:var(--ink-muted);">
                                                                                    <strong>{hit.source_title}</strong>
                                                                                    <span>{ts}</span>
                                                                                </div>
                                                                                <div style="font-size:0.83rem;margin-top:2px;color:var(--ink-primary);">{hit.snippet}</div>
                                                                            </button>
                                                                        }
                                                                    }).collect_view()}
                                                                </div>
                                                            })
                                                        }
                                                    })
                                                    .collect_view()
                                            }}
                                        </Show>
                                    </div>
                                </Show>
                            </div>
                        </div>

                        <div class="header-actions">
                            <div class="segmented lang-header-switch" role="group" aria-label="Dictation Language Switch" title="Quick Switch Dictation Language (English / বাংলা / Auto)">
                                <button
                                    class=move || if lang_badge() == "en" { "seg-btn active" } else { "seg-btn" }
                                    style="padding:4px 9px;font-size:0.75rem;"
                                    aria-pressed=move || if lang_badge() == "en" { "true" } else { "false" }
                                    on:click=move |_| set_quick_lang("en")
                                >"EN"</button>
                                <button
                                    class=move || if lang_badge() == "bn" { "seg-btn active" } else { "seg-btn" }
                                    style="padding:4px 9px;font-size:0.75rem;"
                                    aria-pressed=move || if lang_badge() == "bn" { "true" } else { "false" }
                                    on:click=move |_| set_quick_lang("bn")
                                >"বাংলা"</button>
                                <button
                                    class=move || if lang_badge() == "auto" { "seg-btn active" } else { "seg-btn" }
                                    style="padding:4px 9px;font-size:0.75rem;"
                                    aria-pressed=move || if lang_badge() == "auto" { "true" } else { "false" }
                                    on:click=move |_| set_quick_lang("auto")
                                >"Auto"</button>
                            </div>
                            <button
                                class="btn btn-sm desktop-only"
                                on:click=move |_| set_show_onboarding.set(true)
                            >
                                {move || if is_bn_ui() { "নির্দেশিকা" } else { "How to Use" }}
                            </button>
                            <button
                                class="btn btn-sm"
                                title="Notifications"
                                aria-label="Toggle Notifications"
                                aria-expanded=move || if notif_open.get() { "true" } else { "false" }
                                on:click=move |_| {
                                    set_notif_open.update(|v| *v = !*v);
                                    set_kb_open.set(false);
                                    wasm_bindgen_futures::spawn_local(async move {
                                        if let Ok(list) = tauri_bridge::invoke_empty::<Vec<NotificationItem>>("list_notifications").await {
                                            set_notifs.set(list);
                                        }
                                        let _ = tauri_bridge::invoke_empty::<()>("mark_notifications_read").await;
                                    });
                                }
                            >
                                <span class="btn-icon"><IconBell size=14 /></span>
                                {move || {
                                    let unread = state.get().unread_notifications;
                                    if unread > 0 { format!("{unread}") } else { String::new() }
                                }}
                            </button>
                            <button
                                class="btn btn-sm"
                                on:click=toggle_theme
                                aria-label="Cycle visual theme"
                                title="Cycle Theme (Light / Dark / System)"
                            >
                                {move || match state.get().prefs.theme {
                                    ThemeMode::Light => view! { <span class="btn-icon"><IconSun size=14 /></span><span class="btn-theme-label">"Light"</span> }.into_any(),
                                    ThemeMode::Dark => view! { <span class="btn-icon"><IconMoon size=14 /></span><span class="btn-theme-label">"Dark"</span> }.into_any(),
                                    ThemeMode::System => view! { <span class="btn-icon"><IconMonitor size=14 /></span><span class="btn-theme-label">"System"</span> }.into_any(),
                                }}
                            </button>
                        </div>
                    </header>

                    <Show when=move || notif_open.get()>
                        <div
                            style="position:fixed;top:64px;right:24px;width:320px;z-index:55;box-shadow:0 18px 44px rgba(0,0,0,0.3);"
                            class="card"
                            role="dialog"
                            aria-label="Notifications"
                        >
                            <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:8px;">
                                <span style="font-weight:600;">"Notifications"</span>
                                <button class="btn btn-sm btn-ghost" aria-label="Close notifications" on:click=move |_| set_notif_open.set(false)><IconClose size=13 /></button>
                            </div>
                            <Show
                                when=move || !notifs.get().is_empty()
                                fallback=|| view! { <div style="color:var(--ink-muted);font-size:0.86rem;">"You're all caught up."</div> }
                            >
                                <For
                                    each=move || notifs.get()
                                    key=|n| format!("{}:{}", n.id, n.is_read)
                                    children=|n| view! {
                                        <div style="padding:8px 0;border-bottom:1px solid var(--border-subtle);">
                                            <div style="font-weight:600;font-size:0.86rem;">{n.title}</div>
                                            <div style="font-size:0.8rem;color:var(--ink-muted);">{n.body}</div>
                                        </div>
                                    }
                                />
                            </Show>
                        </div>
                    </Show>

                    <main class="page-scroll" role="main">
                        {move || match active_page.get() {
                            "home" => view! { <HubHomeView state=state on_navigate=on_navigate /> }.into_any(),
                            "notetaker" => view! { <HubNotetakerView state=state /> }.into_any(),
                            "dictionary" => view! { <HubDictionaryView initial_snippets=false /> }.into_any(),
                            "snippets" => view! { <HubDictionaryView initial_snippets=true /> }.into_any(),
                            "style" => view! { <HubStyleView state=state /> }.into_any(),
                            "transforms" => view! { <HubTransformsView state=state /> }.into_any(),
                            "scratchpad" => view! { <HubScratchpadView state=state standalone_window=false /> }.into_any(),
                            "insights" => view! { <HubInsightsView state=state /> }.into_any(),
                            "settings" => view! { <HubSettingsView state=state /> }.into_any(),
                            _ => view! {
                                <div class="page-container">
                                    <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px;">
                                        <div>
                                            <h1 class="display-title">"How to Use " <em>"Local Flow"</em></h1>
                                            <p style="margin:4px 0 0;color:var(--ink-muted);font-size:0.92rem;">
                                                "Quick guide for English, বাংলা & Banglish dictation, Video Notes, and AI Transforms."
                                            </p>
                                        </div>
                                        <button class="btn btn-lilac" on:click=move |_| set_show_onboarding.set(true)>
                                            "Launch Interactive Tour →"
                                        </button>
                                    </div>

                                    <div class="grid-3">
                                        <div class="card" style="display:flex;flex-direction:column;gap:8px;">
                                            <span class="mono-badge">"Step 1 · Model & ভাষা"</span>
                                            <div style="font-weight:600;">"Pick Offline Model & Language"</div>
                                            <p style="margin:0;font-size:0.86rem;color:var(--ink-muted);line-height:1.5;">
                                                "Use the EN / বাংলা / Auto switch in the top header anytime. Bangla Whisper Medium Q6_K (610 MB, Apache-2.0) gives crisp বাংলা ও English accuracy offline."
                                            </p>
                                        </div>
                                        <div class="card" style="display:flex;flex-direction:column;gap:8px;">
                                            <span class="mono-badge">"Step 2 · Dictate Anywhere"</span>
                                            <div style="font-weight:600;">"Speak in Any App"</div>
                                            <p style="margin:0;font-size:0.86rem;color:var(--ink-muted);line-height:1.5;">
                                                {move || format!(
                                                    "Hold {} (or double-tap for Hands-Free) on PC, or tap the glowing orb / floating bubble on Android. Spoken words insert right where your cursor is.",
                                                    ptt_hint()
                                                )}
                                            </p>
                                        </div>
                                        <div class="card" style="display:flex;flex-direction:column;gap:8px;">
                                            <span class="mono-badge">"Step 3 · Video & Meeting AI"</span>
                                            <div style="font-weight:600;">"Drop Videos for Instant Notes"</div>
                                            <p style="margin:0;font-size:0.86rem;color:var(--ink-muted);line-height:1.5;">
                                                "Open Notetaker, drag & drop any MP4/MKV/MP3 file (or record live audio), and generate structured Decisions, Discussion & Action Items."
                                            </p>
                                        </div>
                                    </div>

                                    <div class="card">
                                        <div class="stat-label" style="margin-bottom:10px;">"Active Keyboard Shortcuts & Spoken Punctuation"</div>
                                        <ul style="line-height:1.8;padding-left:20px;margin:0;">
                                            <li><strong>{move || format!("Hold {}", ptt_hint())}</strong>" — Push-to-Talk in any window"</li>
                                            <li><strong>{move || format!("Double-tap {}", ptt_hint())}</strong>" — Hands-Free Lock"</li>
                                            <li><strong>{move || cmd_hint()}</strong>" — Command Mode (rewrite selected text or ask)"</li>
                                            <li><strong>{move || format!("{} (or Triple-tap)", meeting_hint())}</strong>" — Meeting & Video Notetaker"</li>
                                            <li><strong>"Ctrl+E"</strong>" — Collapse / expand Hub sidebar"</li>
                                            <li><strong>"বাংলা বিরামচিহ্ন (Spoken)"</strong>" — বলুন 'দাঁড়ি' (।), 'কমা' (,), 'প্রশ্নবোধক' (?), 'নতুন লাইন'।"</li>
                                        </ul>
                                    </div>

                                    <div class="card-stone" style="display:flex;flex-direction:column;gap:12px;">
                                        <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:10px;">
                                            <div>
                                                <span class="mono-badge">"100% Open Source · MIT OR Apache-2.0"</span>
                                                <h2 style="font-family:var(--font-display);font-size:1.55rem;margin:6px 0 2px;">"Contribute to Local Flow (Zero Barriers)"</h2>
                                                <p style="margin:0;color:var(--ink-muted);font-size:0.88rem;line-height:1.5;">
                                                    "Anyone can help improve Local Flow — developers, testers, বাংলা/English speakers, and contributors helping via AI models."
                                                </p>
                                            </div>
                                        </div>
                                        <div class="grid-2" style="gap:10px;">
                                            <div class="history-row" style="flex-direction:column;gap:4px;">
                                                <strong>"Code, UI & Android PRs"</strong>
                                                <span style="font-size:0.83rem;color:var(--ink-muted);">"Fork the repo and submit fixes in Rust, Tauri v2, Leptos UI, or platform hooks — no gatekeeping."</span>
                                            </div>
                                            <div class="history-row" style="flex-direction:column;gap:4px;">
                                                <strong>"Help via Premium AI Models"</strong>
                                                <span style="font-size:0.83rem;color:var(--ink-muted);">"Use Claude, Gemini, GPT, Groq, or Whisper Large to tune summary prompts, improve বাংলা/English accuracy, or open AI-assisted PRs."</span>
                                            </div>
                                        </div>
                                        <div style="display:flex;gap:8px;flex-wrap:wrap;">
                                            <a href="https://github.com/Sami12901/local-flow/blob/main/CONTRIBUTING.md" target="_blank" rel="noopener noreferrer" class="btn btn-teal btn-sm" style="text-decoration:none;">
                                                "Read Contribution Guideline"
                                            </a>
                                            <a href="https://github.com/Sami12901/local-flow" target="_blank" rel="noopener noreferrer" class="btn btn-lilac btn-sm" style="text-decoration:none;">
                                                "GitHub Repo & Fork"
                                            </a>
                                            <a href="https://github.com/Sami12901/local-flow/issues/new/choose" target="_blank" rel="noopener noreferrer" class="btn btn-sm" style="text-decoration:none;">
                                                "Open Issue / Suggest AI Model"
                                            </a>
                                        </div>
                                    </div>
                                </div>
                            }.into_any(),
                        }}
                    </main>
                </div>

                // First-launch Android Permission Modal
                <Show when=move || show_perm_popup.get()>
                    <div
                        role="dialog"
                        aria-modal="true"
                        aria-label="Enable Voice Permissions"
                        style="position:fixed;inset:0;z-index:90;background:rgba(14,15,13,0.68);backdrop-filter:blur(6px);display:flex;align-items:center;justify-content:center;padding:18px;"
                    >
                        <div class="card" style="max-width:420px;width:100%;display:flex;flex-direction:column;gap:14px;padding:24px;box-shadow:0 24px 60px rgba(0,0,0,0.4);">
                            <div style="display:flex;align-items:center;gap:12px;">
                                <div style="width:42px;height:42px;border-radius:12px;background:rgba(5,77,61,0.14);color:var(--accent-teal);display:flex;align-items:center;justify-content:center;flex-shrink:0;">
                                    <NavIcon kind="notetaker" size=20 />
                                </div>
                                <div>
                                    <h2 style="margin:0;font-family:var(--font-display);font-size:1.4rem;">"Enable Voice Permissions"</h2>
                                    <div style="font-size:0.82rem;color:var(--ink-muted);">"Quick one-time setup"</div>
                                </div>
                            </div>
                            <p style="margin:0;color:var(--ink-muted);font-size:0.9rem;line-height:1.55;">
                                "Allow Microphone access so Local Flow can transcribe your voice and audio files 100% locally on your device. You can manage permissions anytime in Settings → Android."
                            </p>
                            <div style="display:flex;gap:8px;flex-wrap:wrap;justify-content:flex-end;">
                                <button
                                    class="btn btn-ghost"
                                    on:click=move |_| {
                                        let mut p = state.get().prefs;
                                        p.android_permission_prompt_seen = true;
                                        set_show_perm_popup.set(false);
                                        wasm_bindgen_futures::spawn_local(async move {
                                            let _ = tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
                                        });
                                    }
                                >
                                    "Not Now"
                                </button>
                                <button
                                    class="btn btn-teal"
                                    on:click=move |_| {
                                        let mut p = state.get().prefs;
                                        p.android_permission_prompt_seen = true;
                                        set_show_perm_popup.set(false);
                                        wasm_bindgen_futures::spawn_local(async move {
                                            let _ = tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
                                            let _ = tauri_bridge::invoke_empty::<AndroidPermissionStatus>("request_android_runtime_permissions").await;
                                        });
                                    }
                                >
                                    "Allow Microphone"
                                </button>
                            </div>
                        </div>
                    </div>
                </Show>

                // Mobile Overflow Drawer for Insights, Style, Transforms, Scratchpad, Models, Help
                <Show when=move || mobile_drawer_open.get()>
                    <div
                        class="mobile-drawer-backdrop"
                        role="dialog"
                        aria-modal="true"
                        aria-label="More navigation pages"
                        style="position:fixed;inset:0;z-index:85;background:rgba(0,0,0,0.55);backdrop-filter:blur(4px);display:flex;align-items:flex-end;"
                        on:click=move |_| set_mobile_drawer_open.set(false)
                    >
                        <div
                            class="card mobile-drawer-sheet"
                            style="width:100%;border-radius:20px 20px 0 0;padding:18px 16px 28px;display:flex;flex-direction:column;gap:12px;"
                            on:click=move |ev: web_sys::MouseEvent| ev.stop_propagation()
                        >
                            <div style="display:flex;justify-content:space-between;align-items:center;">
                                <span style="font-weight:600;font-size:0.95rem;">
                                    {move || if is_bn_ui() { "আরও পেজ" } else { "More Pages" }}
                                </span>
                                <button
                                    class="btn btn-sm btn-ghost"
                                    aria-label="Close more menu"
                                    on:click=move |_| set_mobile_drawer_open.set(false)
                                >
                                    <IconClose size=15 />
                                </button>
                            </div>
                            <div style="display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:8px;">
                                {["insights", "style", "transforms", "scratchpad", "models", "help"]
                                    .into_iter()
                                    .map(|id| {
                                        let icon_kind = if id == "models" { "settings" } else { id };
                                        let display_lbl = move || {
                                            if id == "models" {
                                                if is_bn_ui() { "মডেল" } else { "Models" }
                                            } else {
                                                nav_label(id, is_bn_ui())
                                            }
                                        };
                                        view! {
                                            <button
                                                class=move || if active_page.get() == id { "btn btn-teal" } else { "btn" }
                                                style="justify-content:flex-start;gap:8px;"
                                                on:click=move |_| navigate_to(id)
                                            >
                                                <NavIcon kind=icon_kind size=16 />
                                                <span>{display_lbl}</span>
                                            </button>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        </div>
                    </div>
                </Show>

                // Compact / Mobile Bottom Tab Bar (with More overflow menu!)
                <nav class="mobile-nav" aria-label="Mobile Navigation">
                    { [("home", "Home"), ("notetaker", "Notes"), ("dictionary", "Dict"), ("settings", "Settings")]
                        .into_iter()
                        .map(|(id, short_lbl)| view! {
                            <button
                                class=move || if active_page.get() == id { "mobile-tab active" } else { "mobile-tab" }
                                aria-current=move || if active_page.get() == id { Some("page") } else { None }
                                aria-label=move || nav_label(id, is_bn_ui())
                                on:click=move |_| navigate_to(id)
                            >
                                <NavIcon kind=id size=18 />
                                <span>{move || if is_bn_ui() { nav_label(id, true) } else { short_lbl }}</span>
                            </button>
                        })
                        .collect_view()
                    }
                    <button
                        class=move || if matches!(active_page.get(), "insights" | "style" | "transforms" | "scratchpad" | "snippets" | "help") || mobile_drawer_open.get() { "mobile-tab active" } else { "mobile-tab" }
                        aria-label="Open more pages"
                        aria-expanded=move || if mobile_drawer_open.get() { "true" } else { "false" }
                        on:click=move |_| set_mobile_drawer_open.update(|v| *v = !*v)
                    >
                        <IconMenu size=18 />
                        <span>{move || if is_bn_ui() { "আরও" } else { "More" }}</span>
                    </button>
                </nav>
            </div>
        </Show>
    }
}
