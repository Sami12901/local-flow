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
    IconBell, IconClose, IconMonitor, IconMoon, IconPanelLeft, IconSun, NavIcon,
};
use crate::components::onboarding::OnboardingView;
use crate::components::overlay::{ContextMenuView, OverlayView};
use leptos::prelude::*;
use local_flow_core::{
    AndroidPermissionStatus, DictationPhase, KbSearchResult, NotificationItem, SharedAppState,
    ThemeMode, UserPrefs,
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

fn apply_theme_to_dom(mode: ThemeMode, reduce_motion: bool) {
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

    if let Some(body) = doc.body() {
        let cls = body.class_list();
        if reduce_motion {
            let _ = cls.add_1("reduce-motion");
        } else {
            let _ = cls.remove_1("reduce-motion");
        }
    }
}

#[component]
pub fn App() -> impl IntoView {
    let view_kind = current_view_param();
    let (state, set_state) = signal(SharedAppState::default());
    let (show_perm_popup, set_show_perm_popup) = signal(false);
    let (show_onboarding, set_show_onboarding) = signal(false);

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

    // Initial state hydration & Tauri event subscription
    Effect::new(move |_| {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(initial) =
                tauri_bridge::invoke_empty::<SharedAppState>("get_shared_state").await
            {
                let prompt_seen = initial.prefs.android_permission_prompt_seen;
                let auto_tour = !initial.prefs.onboarding_completed
                    && initial.last_transcript_id.is_none()
                    && initial.stats.total_words == 0;
                apply_theme_to_dom(initial.prefs.theme, initial.prefs.reduce_motion);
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
        tauri_bridge::listen_event("local-flow://state", move |val| {
            if let Ok(next) = serde_json::from_value::<SharedAppState>(val) {
                apply_theme_to_dom(next.prefs.theme, next.prefs.reduce_motion);
                set_state.set(next);
            }
        });
    });

    Effect::new(move |_| {
        let s = state.get();
        apply_theme_to_dom(s.prefs.theme, s.prefs.reduce_motion);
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
    show_perm_popup: ReadSignal<bool>,
    set_show_perm_popup: WriteSignal<bool>,
    show_onboarding: ReadSignal<bool>,
    set_show_onboarding: WriteSignal<bool>,
) -> impl IntoView {
    let (active_page, set_active_page) = signal("home");
    let (sidebar_collapsed, set_sidebar_collapsed) = signal(false);
    let (notif_open, set_notif_open) = signal(false);
    let (notifs, set_notifs) = signal::<Vec<NotificationItem>>(Vec::new());
    let (kb_query, set_kb_query) = signal(String::new());
    let (kb_results, set_kb_results) = signal::<Vec<KbSearchResult>>(Vec::new());
    let (kb_open, set_kb_open) = signal(false);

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

    let navigate_to = move |page: &'static str| {
        let cur = active_page.get_untracked();
        if cur != page {
            if let Some(win) = web_sys::window() {
                if let Ok(hist) = win.history() {
                    let _ = hist.push_state_with_url(
                        &wasm_bindgen::JsValue::from_str(page),
                        "",
                        Some(&format!("#/{page}")),
                    );
                }
            }
            set_active_page.set(page);
        }
        set_notif_open.set(false);
    };

    // Handle Android Back button / WebView popstate + floating bubble intent actions
    Effect::new(move |_| {
        let Some(win) = web_sys::window() else { return };

        let on_pop = Closure::<dyn FnMut(web_sys::Event)>::new(move |_ev: web_sys::Event| {
            if show_perm_popup.get_untracked() {
                set_show_perm_popup.set(false);
                return;
            }
            if show_onboarding.get_untracked() {
                set_show_onboarding.set(false);
                return;
            }
            if notif_open.get_untracked() {
                set_notif_open.set(false);
                return;
            }
            let target = web_sys::window()
                .and_then(|w| w.location().hash().ok())
                .and_then(|h| h.strip_prefix("#/").map(str::to_string))
                .unwrap_or_else(|| "home".to_string());
            let mapped = match target.as_str() {
                "notetaker" => "notetaker",
                "dictionary" => "dictionary",
                "snippets" => "snippets",
                "style" => "style",
                "transforms" => "transforms",
                "scratchpad" => "scratchpad",
                "insights" => "insights",
                "settings" => "settings",
                "help" => "help",
                _ => "home",
            };
            set_active_page.set(mapped);
        });
        let _ = win.add_event_listener_with_callback("popstate", on_pop.as_ref().unchecked_ref());
        on_pop.forget();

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
        on_focus.forget();
    });

    tauri_bridge::listen_event("local-flow://navigate", move |val| {
        if let Some(target) = val.as_str() {
            let page = match target {
                "notetaker" => "notetaker",
                "dictionary" => "dictionary",
                "snippets" => "snippets",
                "settings" => "settings",
                "scratchpad" => "scratchpad",
                _ => "home",
            };
            navigate_to(page);
        }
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

    let nav_items = [
        ("home", "Home"),
        ("notetaker", "Notetaker"),
        ("dictionary", "Dictionary"),
        ("snippets", "Snippets"),
        ("style", "Style"),
        ("transforms", "Transforms"),
        ("scratchpad", "Scratchpad"),
        ("insights", "Insights"),
    ];

    let bottom_items = [("settings", "Settings"), ("help", "Guide & Contribute")];

    view! {
        <Show
            when=move || !show_onboarding.get()
            fallback=move || {
                let done = Callback::new(move |_| set_show_onboarding.set(false));
                view! { <OnboardingView state=state on_finish=done /> }
            }
        >
            <div class="hub-shell">
                <aside class=move || if sidebar_collapsed.get() { "sidebar collapsed" } else { "sidebar" }>
                    <div class="brand-row">
                        <span style="color:var(--accent-teal);display:inline-flex;">
                            <FlowLogoMark size=24 />
                        </span>
                        <Show when=move || !sidebar_collapsed.get()>
                            <span class="brand-name">"Local Flow"</span>
                        </Show>
                    </div>

                    <div class="nav-group">
                        {nav_items.into_iter().map(|(id, label)| view! {
                            <button
                                class=move || if active_page.get() == id { "nav-item active" } else { "nav-item" }
                                on:click=move |_| navigate_to(id)
                            >
                                <span class="nav-icon"><NavIcon kind=id size=16 /></span>
                                <Show when=move || !sidebar_collapsed.get()>
                                    <span>{label}</span>
                                </Show>
                            </button>
                        }).collect_view()}
                    </div>

                    <div class="nav-bottom">
                        {bottom_items.into_iter().map(|(id, label)| view! {
                            <button
                                class=move || if active_page.get() == id { "nav-item active" } else { "nav-item" }
                                on:click=move |_| navigate_to(id)
                            >
                                <span class="nav-icon"><NavIcon kind=id size=16 /></span>
                                <Show when=move || !sidebar_collapsed.get()>
                                    <span>{label}</span>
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
                                title="Click to manage offline speech models & API engines"
                                on:click=move |_| navigate_to("settings")
                            >
                                <span class=move || if state.get().active_model_ready { "status-dot ready" } else { "status-dot missing" }></span>
                                {move || {
                                    let s = state.get();
                                    match &s.prefs.asr_provider {
                                        local_flow_core::AsrProviderConfig::LocalWhisper { model_id, .. } => {
                                            if s.active_model_ready {
                                                format!("Local: {model_id}")
                                            } else {
                                                format!("Setup model: {model_id}")
                                            }
                                        }
                                        local_flow_core::AsrProviderConfig::ByokOpenAiCompatible { provider_name, .. } => format!("BYOK: {provider_name}"),
                                        _ => "ASR Engine".into(),
                                    }
                                }}
                            </button>
                            <div class="desktop-only" style="position:relative;flex:1;max-width:300px;margin-left:6px;">
                                <input
                                    class="input"
                                    style="height:32px;padding:4px 10px;font-size:0.82rem;"
                                    placeholder="Search all notes, history & meetings…"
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
                            </div>
                        </div>

                        <div class="header-actions">
                            <div class="segmented lang-header-switch" title="Quick Switch Dictation Language (English / বাংলা / Auto)">
                                <button
                                    class=move || if lang_badge() == "en" { "seg-btn active" } else { "seg-btn" }
                                    style="padding:4px 9px;font-size:0.75rem;"
                                    on:click=move |_| set_quick_lang("en")
                                >"EN"</button>
                                <button
                                    class=move || if lang_badge() == "bn" { "seg-btn active" } else { "seg-btn" }
                                    style="padding:4px 9px;font-size:0.75rem;"
                                    on:click=move |_| set_quick_lang("bn")
                                >"বাংলা"</button>
                                <button
                                    class=move || if lang_badge() == "auto" { "seg-btn active" } else { "seg-btn" }
                                    style="padding:4px 9px;font-size:0.75rem;"
                                    on:click=move |_| set_quick_lang("auto")
                                >"Auto"</button>
                            </div>
                            <button
                                class="btn btn-sm desktop-only"
                                on:click=move |_| set_show_onboarding.set(true)
                            >
                                "How to Use"
                            </button>
                            <button
                                class="btn btn-sm"
                                title="Notifications"
                                on:click=move |_| {
                                    set_notif_open.update(|v| *v = !*v);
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
                            <button class="btn btn-sm" on:click=toggle_theme title="Cycle Theme (Light / Dark / System)">
                                {move || match state.get().prefs.theme {
                                    ThemeMode::Light => view! { <span class="btn-icon"><IconSun size=14 /></span><span class="btn-theme-label">"Light"</span> }.into_any(),
                                    ThemeMode::Dark => view! { <span class="btn-icon"><IconMoon size=14 /></span><span class="btn-theme-label">"Dark"</span> }.into_any(),
                                    ThemeMode::System => view! { <span class="btn-icon"><IconMonitor size=14 /></span><span class="btn-theme-label">"System"</span> }.into_any(),
                                }}
                            </button>
                        </div>
                    </header>

                    <Show when=move || kb_open.get()>
                        <div style="position:fixed;top:62px;left:240px;right:24px;max-width:540px;max-height:420px;overflow-y:auto;z-index:55;" class="card">
                            <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:8px;">
                                <span style="font-weight:600;font-size:0.88rem;">"Knowledge Base Search"</span>
                                <button class="btn btn-sm btn-ghost" on:click=move |_| set_kb_open.set(false)><IconClose size=13 /></button>
                            </div>
                            <Show
                                when=move || !kb_results.get().is_empty()
                                fallback=|| view! { <div style="color:var(--ink-muted);font-size:0.84rem;">"No matches found across History, Notes, or Meetings."</div> }
                            >
                                {move || {
                                    let all = kb_results.get();
                                    [("history", "Dictation History", "home"), ("note", "Scratchpad Notes", "scratchpad"), ("meeting", "Meetings & Videos", "notetaker")]
                                        .into_iter()
                                        .filter_map(|(st, heading, target_tab)| {
                                            let items: Vec<_> = all.iter().filter(|r| r.source_type == st).cloned().collect();
                                            if items.is_empty() {
                                                None
                                            } else {
                                                Some(view! {
                                                    <div style="margin-bottom:10px;">
                                                        <div class="stat-label" style="margin-bottom:4px;">{heading}</div>
                                                        {items.into_iter().map(|hit| {
                                                            let ts: String = hit.created_at.chars().take(16).collect();
                                                            view! {
                                                                <button
                                                                    style="display:block;width:100%;text-align:left;padding:7px 9px;margin-bottom:4px;border-radius:8px;border:1px solid var(--border-subtle);background:var(--bg-elevated);cursor:pointer;"
                                                                    on:click=move |_| {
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

                    <Show when=move || notif_open.get()>
                        <div style="position:fixed;top:64px;right:24px;width:320px;z-index:50;" class="card">
                            <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:8px;">
                                <span style="font-weight:600;">"Notifications"</span>
                                <button class="btn btn-sm btn-ghost" on:click=move |_| set_notif_open.set(false)><IconClose size=13 /></button>
                            </div>
                            <Show
                                when=move || !notifs.get().is_empty()
                                fallback=|| view! { <div style="color:var(--ink-muted);font-size:0.86rem;">"You're all caught up."</div> }
                            >
                                <For
                                    each=move || notifs.get()
                                    key=|n| n.id.clone()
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

                    <main class="page-scroll">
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
                                            "Launch Motion-Graphics Tour →"
                                        </button>
                                    </div>

                                    <div class="grid-3">
                                        <div class="card" style="display:flex;flex-direction:column;gap:8px;">
                                            <span class="mono-badge">"Step 1 · Model & ভাষা"</span>
                                            <div style="font-weight:600;">"Pick Offline Model & Language"</div>
                                            <p style="margin:0;font-size:0.86rem;color:var(--ink-muted);line-height:1.5;">
                                                "Use the EN / বাংলা / Auto switch in the top header anytime. Whisper Small (190 MB) gives crisp বাংলা ও English accuracy completely offline."
                                            </p>
                                        </div>
                                        <div class="card" style="display:flex;flex-direction:column;gap:8px;">
                                            <span class="mono-badge">"Step 2 · Dictate Anywhere"</span>
                                            <div style="font-weight:600;">"Speak in Any App"</div>
                                            <p style="margin:0;font-size:0.86rem;color:var(--ink-muted);line-height:1.5;">
                                                "Hold Ctrl+Win (or double-tap for Hands-Free) on PC, or tap the glowing orb / floating bubble on Android. Spoken words insert right where your cursor is."
                                            </p>
                                        </div>
                                        <div class="card" style="display:flex;flex-direction:column;gap:8px;">
                                            <span class="mono-badge">"Step 3 · Video & Meeting AI"</span>
                                            <div style="font-weight:600;">"Drop Videos for Instant Notes"</div>
                                            <p style="margin:0;font-size:0.86rem;color:var(--ink-muted);line-height:1.5;">
                                                "Open Notetaker, drag & drop any MP4/MKV/MP3 file (or record live audio), and generate structured Key Takeaways, Chapters, & Action Items."
                                            </p>
                                        </div>
                                    </div>

                                    <div class="card">
                                        <div class="stat-label" style="margin-bottom:10px;">"All Keyboard Shortcuts & Spoken Punctuation"</div>
                                        <ul style="line-height:1.8;padding-left:20px;margin:0;">
                                            <li><strong>"Hold Ctrl+Win"</strong>" — Push-to-Talk in any window"</li>
                                            <li><strong>"Double-tap Ctrl+Win (or Ctrl+Win+Space)"</strong>" — Hands-Free Lock"</li>
                                            <li><strong>"Ctrl+Alt+Win"</strong>" — Command Mode (rewrite selected text or ask Perplexity)"</li>
                                            <li><strong>"Alt+Win+M (or Triple-tap)"</strong>" — Meeting & Video Notetaker"</li>
                                            <li><strong>"বাংলা বিরামচিহ্ন (Spoken)"</strong>" — বলুন 'দাঁড়ি' (।), 'কমা' (,), 'প্রশ্নবোধক' (?), 'নতুন লাইন'।"</li>
                                        </ul>
                                    </div>

                                    <div class="card-stone" style="display:flex;flex-direction:column;gap:12px;">
                                        <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:10px;">
                                            <div>
                                                <span class="mono-badge">"100% Open Source · MIT OR Apache-2.0"</span>
                                                <h2 style="font-family:var(--font-display);font-size:1.55rem;margin:6px 0 2px;">"Contribute to Local Flow (Zero Barriers)"</h2>
                                                <p style="margin:0;color:var(--ink-muted);font-size:0.88rem;line-height:1.5;">
                                                    "Anyone can help improve Local Flow — developers, testers, বাংলা/English speakers, and contributors helping via Premium AI models."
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
                                                <span style="font-size:0.83rem;color:var(--ink-muted);">"Use Claude, Gemini, GPT, Groq, or Whisper Large to tune summary prompts, improve বাংলা/English accuracy, add BYOK adapters, or open AI-assisted PRs."</span>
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

                // First-launch Android Permission Modal (single clean prompt inside the app)
                <Show when=move || show_perm_popup.get()>
                    <div style="position:fixed;inset:0;z-index:90;background:rgba(14,15,13,0.68);backdrop-filter:blur(6px);display:flex;align-items:center;justify-content:center;padding:18px;">
                        <div class="card" style="max-width:420px;width:100%;display:flex;flex-direction:column;gap:14px;padding:24px;box-shadow:0 24px 60px rgba(0,0,0,0.4);">
                            <div style="display:flex;align-items:center;gap:12px;">
                                <div style="width:42px;height:42px;border-radius:12px;background:rgba(5,77,61,0.14);color:var(--accent-teal);display:flex;align-items:center;justify-content:center;flex-shrink:0;">
                                    <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                                        <rect x="9" y="2.5" width="6" height="11" rx="3" />
                                        <path d="M5.5 11.5a6.5 6.5 0 0 0 13 0" />
                                        <path d="M12 18v3.5M8.5 21.5h7" />
                                    </svg>
                                </div>
                                <div>
                                    <h2 style="margin:0;font-family:var(--font-display);font-size:1.4rem;">"Enable Voice Permissions"</h2>
                                    <div style="font-size:0.82rem;color:var(--ink-muted);">"Quick one-time setup"</div>
                                </div>
                            </div>
                            <p style="margin:0;color:var(--ink-muted);font-size:0.9rem;line-height:1.55;">
                                "Allow Microphone access so Local Flow can transcribe your voice and audio files 100% locally on your device. You can manage permissions anytime in Settings -> Android."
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

                // Android / Compact Bottom Tab Bar
                <nav class="mobile-nav">
                    { [("home", "Home"), ("dictionary", "Dict"), ("snippets", "Snippets"), ("notetaker", "Notes"), ("settings", "Settings")]
                        .into_iter()
                        .map(|(id, label)| view! {
                            <button
                                class=move || if active_page.get() == id { "mobile-tab active" } else { "mobile-tab" }
                                on:click=move |_| navigate_to(id)
                            >
                                <NavIcon kind=id size=18 />
                                <span>{label}</span>
                            </button>
                        })
                        .collect_view()
                    }
                </nav>
            </div>
        </Show>
    }
}
