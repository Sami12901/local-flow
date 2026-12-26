use crate::components::hub_models::ModelManager;
use crate::components::icons::{
    IconArrowDown, IconArrowUp, IconClose, IconCopy, IconMic, IconPlug, IconPlus, IconRefresh,
    IconSearch, IconShield, IconTrash,
};
use crate::{tauri_bridge, SettingsTargetTab};
use leptos::prelude::*;
use local_flow_core::{
    default_action_chips, default_shortcuts, detect_shortcut_conflicts, recommended_cloud_presets,
    validate_shortcut_binding, AiModelProfile, AiProfileConfig, AiProfileRole,
    AndroidPermissionStatus, AsrDecodingProfile, AsrProviderConfig, DockEdge, KbStats,
    LlmProviderConfig, LocalDataPolicy, NotetakerCaptureSource, SharedAppState, ShortcutAction,
    ShortcutEntry, ThemeMode, TranslationDirection, UserPrefs, MAX_BINDINGS_PER_ACTION,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct AudioInputDeviceDto {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    #[serde(default)]
    pub is_virtual: bool,
}

#[derive(Serialize)]
struct UpdatePrefsArg {
    prefs: UserPrefs,
}

#[derive(Serialize)]
struct BackupPathArg {
    path: String,
}

#[derive(Serialize)]
struct PauseShortcutArg {
    paused: bool,
}

#[derive(Serialize)]
struct ValidateShortcutArg {
    action: String,
    binding: String,
    existing: Vec<ShortcutEntry>,
}

#[derive(Serialize)]
struct OllamaDiscoverArg {
    endpoint: Option<String>,
}

#[derive(Serialize)]
struct TestAiArg {
    provider: LlmProviderConfig,
}

#[derive(Serialize)]
struct AndroidPermTargetArg {
    target: Option<String>,
}

#[derive(Serialize)]
struct AndroidBubbleArg {
    enabled: bool,
}

#[derive(Serialize)]
struct DlModelArg {
    model_id: String,
}

#[derive(Serialize)]
struct CopyArg {
    text: String,
}

fn describe_llm(p: &LlmProviderConfig) -> String {
    match p {
        LlmProviderConfig::DeterministicOnly => "Offline Extractive & Deterministic".to_string(),
        LlmProviderConfig::LocalLlamaCpp { model_id } => format!("Local GGUF · {model_id}"),
        LlmProviderConfig::LocalOllama { model, .. } => format!("Ollama · {model}"),
        LlmProviderConfig::ByokOpenAiCompatible {
            provider_name,
            model,
            ..
        } => format!("{provider_name} · {model}"),
        LlmProviderConfig::ByokGemini { model, .. } => format!("Gemini · {model}"),
        LlmProviderConfig::ByokAnthropic { model, .. } => format!("Claude · {model}"),
    }
}

fn action_title(action: ShortcutAction) -> String {
    match action {
        ShortcutAction::PushToTalk => "Push-to-Talk (Hold)".to_string(),
        ShortcutAction::HandsFree => "Hands-Free Lock (Toggle)".to_string(),
        ShortcutAction::CommandMode => "Command Mode (Rewrite / Ask)".to_string(),
        ShortcutAction::Dismiss => "Cancel / Dismiss".to_string(),
        ShortcutAction::PasteLastText => "Paste Last Dictation".to_string(),
        ShortcutAction::CopyLastText => "Copy Last Dictation".to_string(),
        ShortcutAction::OpenMeetingRecorder => "Open Meeting Notetaker".to_string(),
        ShortcutAction::Polish => "Transform: Polish Selected".to_string(),
        ShortcutAction::PolishPrompt1 => "Transform: Prompt Engineer".to_string(),
        ShortcutAction::ViewDiff => "View Diff / Recent Changes".to_string(),
        ShortcutAction::ToggleTranslation => "Toggle Live Translate (বাংলা ⇄ EN)".to_string(),
        ShortcutAction::TransformSlot(slot) => format!("Custom Transform Slot {}", slot + 1),
    }
}

fn action_serde_name(action: ShortcutAction) -> String {
    match action {
        ShortcutAction::PushToTalk => "push_to_talk".to_string(),
        ShortcutAction::HandsFree => "hands_free".to_string(),
        ShortcutAction::CommandMode => "command_mode".to_string(),
        ShortcutAction::Dismiss => "dismiss".to_string(),
        ShortcutAction::PasteLastText => "paste_last_text".to_string(),
        ShortcutAction::CopyLastText => "copy_last_text".to_string(),
        ShortcutAction::OpenMeetingRecorder => "open_meeting_recorder".to_string(),
        ShortcutAction::Polish => "polish".to_string(),
        ShortcutAction::PolishPrompt1 => "polish_prompt1".to_string(),
        ShortcutAction::ViewDiff => "view_diff".to_string(),
        ShortcutAction::ToggleTranslation => "toggle_translation".to_string(),
        ShortcutAction::TransformSlot(slot) => format!("transform_slot_{slot}"),
    }
}

fn is_modifier_token(tok: &str) -> bool {
    matches!(tok, "Control" | "Alt" | "Shift" | "Super")
}

fn normalize_code_token(ev: &web_sys::KeyboardEvent) -> Option<String> {
    let code = ev.code();
    let tok = match code.as_str() {
        "ControlLeft" | "ControlRight" => "Control",
        "AltLeft" | "AltRight" => "Alt",
        "ShiftLeft" | "ShiftRight" => "Shift",
        "MetaLeft" | "MetaRight" | "OSLeft" | "OSRight" => "Super",
        "Space" | "Escape" | "Enter" | "Tab" | "Backspace" | "CapsLock" | "Insert" | "Delete"
        | "Home" | "End" | "PageUp" | "PageDown" | "ArrowLeft" | "ArrowUp" | "ArrowRight"
        | "ArrowDown" | "PrintScreen" | "Backquote" | "Minus" | "Equal" | "BracketLeft"
        | "BracketRight" | "Backslash" | "Semicolon" | "Quote" | "Comma" | "Period" | "Slash" => {
            return Some(code);
        }
        other if other.starts_with("Key") || other.starts_with("Digit") => return Some(code),
        other
            if other.starts_with('F')
                && other[1..]
                    .parse::<u8>()
                    .is_ok_and(|n| (1..=24).contains(&n)) =>
        {
            return Some(code);
        }
        _ => match ev.key().as_str() {
            "Control" => "Control",
            "Alt" => "Alt",
            "Shift" => "Shift",
            "Meta" | "OS" => "Super",
            _ => return None,
        },
    };
    Some(tok.to_string())
}

fn collect_active_modifiers(ev: &web_sys::KeyboardEvent) -> Vec<String> {
    let mut mods = Vec::new();
    if ev.ctrl_key() {
        mods.push("Control".to_string());
    }
    if ev.alt_key() {
        mods.push("Alt".to_string());
    }
    if ev.shift_key() {
        mods.push("Shift".to_string());
    }
    if ev.meta_key() {
        mods.push("Super".to_string());
    }
    mods
}

/// Safe non-ASCII/Bangla profile ID slug generator (prevents empty/colliding slugs!).
fn make_profile_slug(name: &str, provider: &LlmProviderConfig) -> String {
    let ascii: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let trimmed = ascii
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if !trimmed.is_empty() {
        return format!("prof-{trimmed}");
    }
    // Stable FNV-1a hash for Bangla/Unicode names so two different Bangla profiles never collide!
    let mut hash: u64 = 0xcbf29ce484222325;
    let seed = format!("{name}:{}", describe_llm(provider));
    for b in seed.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("prof-u-{hash:08x}")
}

fn role_to_str(role: AiProfileRole) -> &'static str {
    match role {
        AiProfileRole::General => "general",
        AiProfileRole::Summarizer => "summarizer",
        AiProfileRole::FastTransform => "fast",
    }
}

#[derive(Clone, Copy)]
struct SettingsNavDef {
    id: &'static str,
    label: &'static str,
    group: &'static str,
    keywords: &'static str,
}

const SETTINGS_TABS: &[SettingsNavDef] = &[
    SettingsNavDef {
        id: "general",
        label: "General",
        group: "Core",
        keywords: "language theme dark light zoom name translate bangla proofread chips chimes motion",
    },
    SettingsNavDef {
        id: "audio",
        label: "Audio & Mic",
        group: "Core",
        keywords: "microphone mic device virtual routing decoding profile fast balanced accurate retention silent",
    },
    SettingsNavDef {
        id: "shortcuts",
        label: "Shortcuts",
        group: "Core",
        keywords: "hotkey keybind push to talk hands free command capslock mouse super win cmd",
    },
    SettingsNavDef {
        id: "models",
        label: "AI Engines & Models",
        group: "Intelligence",
        keywords: "whisper bangla medium q6_k q8_0 gemini claude anthropic openai groq openrouter ollama byok key gguf",
    },
    SettingsNavDef {
        id: "kb",
        label: "Knowledge Base",
        group: "Intelligence",
        keywords: "rag fts5 e5 embedding semantic search rebuild index",
    },
    SettingsNavDef {
        id: "system",
        label: "System & Flow Bar",
        group: "Desktop",
        keywords: "quiet startup login dock edge snooze screen capture command mode reminders",
    },
    SettingsNavDef {
        id: "vibe",
        label: "Vibe Coding",
        group: "Desktop",
        keywords: "ide vscode cursor windsurf variable file tagging",
    },
    SettingsNavDef {
        id: "notetaker",
        label: "Notetaker",
        group: "Desktop",
        keywords: "meeting triple tap live transcript capture source auto detect summary",
    },
    SettingsNavDef {
        id: "mcp",
        label: "MCP",
        group: "Integrations",
        keywords: "model context protocol claude desktop gemini cli cursor bearer token port http",
    },
    SettingsNavDef {
        id: "privacy",
        label: "Data & Privacy",
        group: "Security",
        keywords: "retention never store blocklist backup export import zip wpm baseline suggestions auto add",
    },
    SettingsNavDef {
        id: "android",
        label: "Android",
        group: "Mobile",
        keywords: "permissions overlay bubble shake wake ime keyboard",
    },
];

#[component]
pub fn HubSettingsView(
    state: ReadSignal<SharedAppState>,
    #[prop(default = "general")] initial_tab: &'static str,
) -> impl IntoView {
    let (tab, set_tab) = signal(initial_tab);
    let (settings_query, set_settings_query) = signal(String::new());
    let (download_status, set_download_status) = signal::<Option<(bool, String)>>(None);
    let (backup_path, set_backup_path) = signal("local_flow_backup.zip".to_string());

    // Audio devices
    let (audio_devices, set_audio_devices) = signal::<Vec<AudioInputDeviceDto>>(Vec::new());
    let (audio_error, set_audio_error) = signal::<Option<String>>(None);

    // Blocklist input
    let (new_block_app, set_new_block_app) = signal(String::new());

    // MCP token reveal
    let (mcp_token_visible, set_mcp_token_visible) = signal(false);

    // BYOK & Multi-AI local form state
    let (byok_asr_endpoint, set_byok_asr_endpoint) =
        signal("https://api.groq.com/openai/v1".to_string());
    let (byok_asr_model, set_byok_asr_model) = signal("whisper-large-v3-turbo".to_string());
    let (byok_asr_key, set_byok_asr_key) = signal(String::new());

    let (byok_llm_endpoint, set_byok_llm_endpoint) =
        signal("https://api.groq.com/openai/v1".to_string());
    let (byok_llm_model, set_byok_llm_model) = signal("gemini-2.5-flash".to_string());
    let (byok_llm_key, set_byok_llm_key) = signal(String::new());
    let (ai_kind, set_ai_kind) = signal("gemini".to_string());
    let (ai_profile_name, set_ai_profile_name) = signal("Google Gemini 2.5 Flash".to_string());
    let (ai_local_model_id, set_ai_local_model_id) = signal("qwen3-1.7b-instruct-q4".to_string());
    let (ai_provider_label, set_ai_provider_label) = signal("Groq".to_string());
    let (ai_profile_role, set_ai_profile_role) = signal(AiProfileRole::General);
    let (cloud_presets, set_cloud_presets) =
        signal::<Vec<AiProfileConfig>>(recommended_cloud_presets());
    let (ollama_models, set_ollama_models) = signal::<Vec<String>>(Vec::new());
    let (ai_test_status, set_ai_test_status) = signal::<Option<String>>(None);
    let (android_perms, set_android_perms) = signal(AndroidPermissionStatus::default());

    // Shortcuts v2 state (supports up to 4 bindings per action + fixed keyup commit!)
    let (recording_slot, set_recording_slot) =
        signal::<Option<(ShortcutAction, Option<usize>)>>(None);
    let (pending_keys, set_pending_keys) = signal::<Vec<String>>(Vec::new());
    let (pending_mod_only, set_pending_mod_only) = signal(false);
    let (shortcut_error, set_shortcut_error) = signal::<Option<String>>(None);

    let target_tab_ctx = use_context::<SettingsTargetTab>();

    // Consume deep-link settings tab signal from shell / checklist
    Effect::new(move |_| {
        if let Some(ctx) = target_tab_ctx {
            if let Some(sub) = ctx.0.get() {
                set_tab.set(sub);
                set_download_status.set(None);
                ctx.0.set(None);
            }
        }
    });

    let select_tab = move |id: &'static str| {
        set_tab.set(id);
        set_download_status.set(None); // fix: clear stale status notice when switching tabs!
        set_shortcut_error.set(None);
    };

    let refresh_audio_devices = move || {
        set_audio_error.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke_empty::<Vec<AudioInputDeviceDto>>("list_audio_devices").await
            {
                Ok(list) => set_audio_devices.set(list),
                Err(err) => set_audio_error.set(Some(err)),
            }
        });
    };

    let refresh_android_perms = move || {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(st) = tauri_bridge::invoke_empty::<AndroidPermissionStatus>(
                "get_android_permission_status",
            )
            .await
            {
                set_android_perms.set(st);
            }
        });
    };

    let (kb_stats, set_kb_stats) = signal::<Option<KbStats>>(None);
    let refresh_kb_stats = move || {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(st) = tauri_bridge::invoke_empty::<KbStats>("get_kb_stats").await {
                set_kb_stats.set(Some(st));
            }
        });
    };

    Effect::new(move |_| match tab.get() {
        "android" => refresh_android_perms(),
        "audio" => refresh_audio_devices(),
        "kb" => refresh_kb_stats(),
        "models" => {
            wasm_bindgen_futures::spawn_local(async move {
                if let Ok(list) =
                    tauri_bridge::invoke_empty::<Vec<AiProfileConfig>>("get_cloud_ai_presets").await
                {
                    if !list.is_empty() {
                        set_cloud_presets.set(list);
                    }
                }
            });
        }
        _ => {}
    });

    let build_draft_provider = move || -> LlmProviderConfig {
        match ai_kind.get().as_str() {
            "local_gguf" => LlmProviderConfig::LocalLlamaCpp {
                model_id: ai_local_model_id.get(),
            },
            "ollama" => LlmProviderConfig::LocalOllama {
                endpoint: byok_llm_endpoint.get(),
                model: byok_llm_model.get(),
            },
            "gemini" => LlmProviderConfig::ByokGemini {
                model: byok_llm_model.get(),
                api_key: byok_llm_key.get(),
            },
            "anthropic" => LlmProviderConfig::ByokAnthropic {
                model: byok_llm_model.get(),
                api_key: byok_llm_key.get(),
            },
            "deterministic" => LlmProviderConfig::DeterministicOnly,
            _ => LlmProviderConfig::ByokOpenAiCompatible {
                provider_name: ai_provider_label.get(),
                endpoint: byok_llm_endpoint.get(),
                model: byok_llm_model.get(),
                api_key: byok_llm_key.get(),
            },
        }
    };

    let set_hook_paused = move |paused: bool| {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = tauri_bridge::invoke::<_, ()>(
                "set_shortcut_recording",
                &PauseShortcutArg { paused },
            )
            .await;
        });
    };

    let save_prefs = move |prefs: UserPrefs| {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs }).await;
        });
    };

    let apply_preset_card = move |preset: AiProfileConfig| {
        set_ai_profile_name.set(preset.name);
        set_ai_profile_role.set(preset.role);
        match preset.provider {
            LlmProviderConfig::ByokGemini { model, .. } => {
                set_ai_kind.set("gemini".into());
                set_byok_llm_model.set(model);
            }
            LlmProviderConfig::ByokAnthropic { model, .. } => {
                set_ai_kind.set("anthropic".into());
                set_byok_llm_model.set(model);
            }
            LlmProviderConfig::ByokOpenAiCompatible {
                provider_name,
                endpoint,
                model,
                ..
            } => {
                set_ai_kind.set("openai_compat".into());
                set_ai_provider_label.set(provider_name);
                set_byok_llm_endpoint.set(endpoint);
                set_byok_llm_model.set(model);
            }
            LlmProviderConfig::LocalOllama { endpoint, model } => {
                set_ai_kind.set("ollama".into());
                set_byok_llm_endpoint.set(endpoint);
                set_byok_llm_model.set(model);
            }
            LlmProviderConfig::LocalLlamaCpp { model_id } => {
                set_ai_kind.set("local_gguf".into());
                set_ai_local_model_id.set(model_id);
            }
            LlmProviderConfig::DeterministicOnly => {
                set_ai_kind.set("deterministic".into());
            }
        }
        set_ai_test_status.set(Some(
            "Preset loaded — paste your API key below and click Save.".into(),
        ));
    };

    let commit_shortcut_binding =
        move |action: ShortcutAction, replace_idx: Option<usize>, keys: Vec<String>| {
            let raw_label = tauri_bridge::format_keys_for_os(&keys);
            // Immediate client-side validation via local_flow_core
            let canonical = match validate_shortcut_binding(action, &raw_label) {
                Ok(lbl) => lbl,
                Err(err) => {
                    set_shortcut_error.set(Some(format!("Invalid shortcut: {err}")));
                    set_recording_slot.set(None);
                    set_pending_keys.set(Vec::new());
                    set_pending_mod_only.set(false);
                    set_hook_paused(false);
                    return;
                }
            };

            let existing = state.get_untracked().prefs.shortcuts.clone();
            set_recording_slot.set(None);
            set_pending_keys.set(Vec::new());
            set_pending_mod_only.set(false);
            set_hook_paused(false);

            wasm_bindgen_futures::spawn_local(async move {
                // Optional live backend cross-check (falls back cleanly if unavailable)
                if tauri_bridge::has_tauri() {
                    if let Err(err) = tauri_bridge::invoke::<_, String>(
                        "validate_shortcut_cmd",
                        &ValidateShortcutArg {
                            action: action_serde_name(action),
                            binding: canonical.clone(),
                            existing: existing.clone(),
                        },
                    )
                    .await
                    {
                        // Ignore "command not found" style preview errors, show real validation errors
                        if !err.contains("unknown") && !err.contains("unavailable") {
                            set_shortcut_error.set(Some(err));
                            return;
                        }
                    }
                }

                let mut p = state.get_untracked().prefs;
                if let Some(entry) = p.shortcuts.iter_mut().find(|s| s.action == action) {
                    let mut list = entry.all_bindings();
                    if let Some(idx) = replace_idx {
                        if idx < list.len() {
                            list[idx] = canonical.clone();
                        } else {
                            list.push(canonical.clone());
                        }
                    } else {
                        list.push(canonical.clone());
                    }
                    entry.set_bindings(list);
                } else {
                    let mut entry = ShortcutEntry {
                        action,
                        label: canonical.clone(),
                        keys: local_flow_core::parse_binding_tokens(&canonical),
                        extra_bindings: Vec::new(),
                    };
                    entry.set_bindings(vec![canonical.clone()]);
                    p.shortcuts.push(entry);
                }

                let conflicts = detect_shortcut_conflicts(&p.shortcuts);
                if let Some(first_warn) = conflicts.first() {
                    set_shortcut_error.set(Some(first_warn.clone()));
                } else {
                    set_shortcut_error.set(None);
                }
                save_prefs(p);
            });
        };

    let filtered_tabs = move || {
        let q = settings_query.get().trim().to_lowercase();
        SETTINGS_TABS
            .iter()
            .copied()
            .filter(|t| {
                q.is_empty()
                    || t.label.to_lowercase().contains(&q)
                    || t.group.to_lowercase().contains(&q)
                    || t.keywords.contains(&q)
            })
            .collect::<Vec<_>>()
    };

    let copy_str = move |txt: String, msg: &'static str| {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = tauri_bridge::invoke::<_, ()>("copy_text", &CopyArg { text: txt }).await;
            set_download_status.set(Some((false, msg.to_string())));
        });
    };

    view! {
        <div class="page-container">
            <div>
                <h1 class="display-title">"App " <em>"Settings"</em></h1>
                <p style="margin:4px 0 0;color:var(--ink-muted);font-size:0.9rem;">
                    "Search or browse offline AI models, microphones, shortcuts, MCP integrations, and privacy controls."
                </p>
            </div>

            // Searchable 2-column Settings layout
            <div class="settings-layout" style="display:flex;gap:18px;align-items:flex-start;flex-wrap:wrap;">
                // Left Searchable Settings Sidebar
                <aside
                    class="card settings-sidebar"
                    style="flex:0 0 230px;width:230px;max-width:100%;padding:12px;display:flex;flex-direction:column;gap:10px;"
                    aria-label="Settings Navigation"
                >
                    <div style="position:relative;">
                        <span style="position:absolute;left:9px;top:50%;transform:translateY(-50%);color:var(--ink-muted);display:inline-flex;pointer-events:none;">
                            <IconSearch size=13 />
                        </span>
                        <input
                            class="input"
                            style="width:100%;padding:6px 10px 6px 28px;font-size:0.82rem;"
                            placeholder="Search settings…"
                            aria-label="Search settings"
                            prop:value=settings_query
                            on:input=move |ev| set_settings_query.set(event_target_value(&ev))
                        />
                    </div>
                    <nav style="display:flex;flex-direction:column;gap:3px;">
                        {move || filtered_tabs().into_iter().map(|t| view! {
                            <button
                                class=move || if tab.get() == t.id { "nav-item active" } else { "nav-item" }
                                style="padding:7px 10px;font-size:0.84rem;justify-content:space-between;"
                                aria-current=move || if tab.get() == t.id { Some("page") } else { None }
                                on:click=move |_| select_tab(t.id)
                            >
                                <span>{t.label}</span>
                                <span style="font-size:0.66rem;opacity:0.55;">{t.group}</span>
                            </button>
                        }).collect_view()}
                    </nav>
                </aside>

                // Right Active Settings Pane
                <div style="flex:1 1 520px;min-width:0;display:flex;flex-direction:column;gap:14px;">
                    <Show when=move || download_status.get().is_some()>
                        {move || download_status.get().map(|(is_err, msg)| view! {
                            <div
                                class="model-notice"
                                role="status"
                                style=if is_err {
                                    "color:var(--danger);border-color:var(--danger);display:flex;justify-content:space-between;align-items:center;"
                                } else {
                                    "display:flex;justify-content:space-between;align-items:center;"
                                }
                            >
                                <span>{msg}</span>
                                <button class="btn btn-sm btn-ghost" on:click=move |_| set_download_status.set(None)><IconClose size=12 /></button>
                            </div>
                        })}
                    </Show>

                    {move || match tab.get() {
                        "general" => view! {
                            <div class="card" style="display:flex;flex-direction:column;gap:16px;">
                                <div class="grid-3">
                                    <div>
                                        <div class="stat-label">"App Language"</div>
                                        <div class="segmented" style="margin-top:6px;">
                                            <button
                                                class=move || if !state.get().prefs.app_language.eq_ignore_ascii_case("bn") { "seg-btn active" } else { "seg-btn" }
                                                on:click=move |_| {
                                                    let mut p = state.get().prefs;
                                                    p.app_language = "en".into();
                                                    save_prefs(p);
                                                }
                                            >"EN"</button>
                                            <button
                                                class=move || if state.get().prefs.app_language.eq_ignore_ascii_case("bn") { "seg-btn active" } else { "seg-btn" }
                                                on:click=move |_| {
                                                    let mut p = state.get().prefs;
                                                    p.app_language = "bn".into();
                                                    save_prefs(p);
                                                }
                                            >"বাংলা"</button>
                                        </div>
                                    </div>
                                    <div>
                                        <div class="stat-label">"Theme"</div>
                                        <div class="segmented" style="margin-top:6px;">
                                            {[
                                                (ThemeMode::Light, "Light"),
                                                (ThemeMode::Dark, "Dark"),
                                                (ThemeMode::System, "System"),
                                            ].into_iter().map(|(tm, lbl)| view! {
                                                <button
                                                    class=move || if state.get().prefs.theme == tm { "seg-btn active" } else { "seg-btn" }
                                                    on:click=move |_| {
                                                        let mut p = state.get().prefs;
                                                        p.theme = tm;
                                                        save_prefs(p);
                                                    }
                                                >{lbl}</button>
                                            }).collect_view()}
                                        </div>
                                    </div>
                                    <div>
                                        <div class="stat-label">"UI Zoom"</div>
                                        <select
                                            class="select"
                                            style="margin-top:6px;width:100%;"
                                            aria-label="UI zoom factor"
                                            prop:value=move || {
                                                let z = (state.get().prefs.ui_zoom_factor * 100.0).round() as u32;
                                                format!("{z}")
                                            }
                                            on:change=move |ev| {
                                                if let Ok(pct) = event_target_value(&ev).parse::<f32>() {
                                                    let mut p = state.get().prefs;
                                                    p.ui_zoom_factor = (pct / 100.0).clamp(0.9, 1.25);
                                                    save_prefs(p);
                                                }
                                            }
                                        >
                                            <option value="90">"90% (Compact)"</option>
                                            <option value="100">"100% (Default)"</option>
                                            <option value="110">"110% (Large)"</option>
                                            <option value="125">"125% (Extra Large)"</option>
                                        </select>
                                    </div>
                                </div>

                                <div>
                                    <div class="stat-label">"Display Name"</div>
                                    <input
                                        class="input"
                                        style="margin-top:6px;max-width:340px;"
                                        prop:value=move || state.get().prefs.display_name
                                        on:change=move |ev| {
                                            let mut p = state.get().prefs;
                                            p.display_name = event_target_value(&ev);
                                            save_prefs(p);
                                        }
                                    />
                                </div>

                                <div>
                                    <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;">
                                        <div class="stat-label">"My Dictation Languages (EN / বাংলা / Bilingual Auto)"</div>
                                        <div class="segmented">
                                            <button
                                                class=move || if state.get().prefs.selected_languages == vec!["en".to_string()] { "seg-btn active" } else { "seg-btn" }
                                                on:click=move |_| {
                                                    let mut p = state.get().prefs;
                                                    p.selected_languages = vec!["en".to_string()];
                                                    save_prefs(p);
                                                }
                                            >"English"</button>
                                            <button
                                                class=move || if state.get().prefs.selected_languages == vec!["bn".to_string()] { "seg-btn active" } else { "seg-btn" }
                                                on:click=move |_| {
                                                    let mut p = state.get().prefs;
                                                    p.selected_languages = vec!["bn".to_string()];
                                                    save_prefs(p);
                                                }
                                            >"বাংলা (Bengali)"</button>
                                            <button
                                                class=move || {
                                                    let l = &state.get().prefs.selected_languages;
                                                    if (l.iter().any(|x| x == "bn") && l.iter().any(|x| x == "en")) || l.iter().any(|x| x == "auto") {
                                                        "seg-btn active"
                                                    } else {
                                                        "seg-btn"
                                                    }
                                                }
                                                on:click=move |_| {
                                                    let mut p = state.get().prefs;
                                                    p.selected_languages = vec!["en".to_string(), "bn".to_string()];
                                                    save_prefs(p);
                                                }
                                            >"EN + বাংলা Auto"</button>
                                        </div>
                                    </div>
                                    <input
                                        class="input"
                                        style="margin-top:8px;width:100%;"
                                        placeholder="Comma-separated ISO codes (e.g. en, bn, auto)"
                                        prop:value=move || state.get().prefs.selected_languages.join(", ")
                                        on:change=move |ev| {
                                            let mut p = state.get().prefs;
                                            p.selected_languages = event_target_value(&ev)
                                                .split(',')
                                                .map(|s| s.trim().to_string())
                                                .filter(|s| !s.is_empty())
                                                .collect();
                                            save_prefs(p);
                                        }
                                    />
                                </div>

                                <div class="card-stone" style="display:flex;flex-direction:column;gap:10px;padding:12px;">
                                    <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;">
                                        <div>
                                            <div class="stat-label">"Live Translate (বাংলা ⇄ English) & বাংলা শুদ্ধি"</div>
                                            <div style="font-size:0.78rem;color:var(--ink-muted);margin-top:2px;">
                                                "100% offline via local Qwen3 / Gemma 3 AI (or Ollama / BYOK)."
                                            </div>
                                        </div>
                                        <div class="segmented">
                                            {[
                                                (TranslationDirection::Auto, "Auto"),
                                                (TranslationDirection::BnToEn, "বাংলা → EN"),
                                                (TranslationDirection::EnToBn, "EN → বাংলা"),
                                            ].into_iter().map(|(dir, lbl)| view! {
                                                <button
                                                    class=move || if state.get().prefs.translation_direction == dir { "seg-btn active" } else { "seg-btn" }
                                                    on:click=move |_| {
                                                        let mut p = state.get().prefs;
                                                        p.translation_direction = dir;
                                                        save_prefs(p);
                                                    }
                                                >{lbl}</button>
                                            }).collect_view()}
                                        </div>
                                    </div>
                                    <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                        <input
                                            type="checkbox"
                                            prop:checked=move || state.get().prefs.translation_enabled
                                            on:change=move |ev| {
                                                let mut p = state.get().prefs;
                                                p.translation_enabled = event_target_checked(&ev);
                                                save_prefs(p);
                                            }
                                        />
                                        "Enable Live Translate (বাংলা ⇄ English) after dictation"
                                    </label>
                                    <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                        <input
                                            type="checkbox"
                                            prop:checked=move || state.get().prefs.translate_before_paste
                                            on:change=move |ev| {
                                                let mut p = state.get().prefs;
                                                p.translate_before_paste = event_target_checked(&ev);
                                                save_prefs(p);
                                            }
                                        />
                                        "Translate before pasting (Off = paste original instantly, translate in background)"
                                    </label>
                                    <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                        <input
                                            type="checkbox"
                                            prop:checked=move || state.get().prefs.proofread_bn_auto
                                            on:change=move |ev| {
                                                let mut p = state.get().prefs;
                                                p.proofread_bn_auto = event_target_checked(&ev);
                                                save_prefs(p);
                                            }
                                        />
                                        "Auto-proofread বাংলা spelling & grammar (বাংলা শুদ্ধি)"
                                    </label>
                                </div>

                                <div class="card-stone" style="display:flex;flex-direction:column;gap:8px;padding:12px;">
                                    <label style="display:flex;align-items:center;gap:8px;cursor:pointer;font-weight:600;">
                                        <input
                                            type="checkbox"
                                            prop:checked=move || state.get().prefs.action_chips_enabled
                                            on:change=move |ev| {
                                                let mut p = state.get().prefs;
                                                p.action_chips_enabled = event_target_checked(&ev);
                                                save_prefs(p);
                                            }
                                        />
                                        "Show Post-Dictation Action Chips under Flow Bar"
                                    </label>
                                    <div style="display:flex;gap:8px;flex-wrap:wrap;">
                                        {default_action_chips().into_iter().map(|chip| {
                                            let chip_lbl = chip.clone();
                                            let chip_chk = chip.clone();
                                            view! {
                                                <button
                                                    class=move || {
                                                        if state.get().prefs.action_chips.iter().any(|c| c == &chip_chk) {
                                                            "seg-btn active"
                                                        } else {
                                                            "seg-btn"
                                                        }
                                                    }
                                                    on:click=move |_| {
                                                        let mut p = state.get().prefs;
                                                        if let Some(pos) = p.action_chips.iter().position(|c| c == &chip) {
                                                            p.action_chips.remove(pos);
                                                        } else {
                                                            p.action_chips.push(chip.clone());
                                                        }
                                                        save_prefs(p);
                                                    }
                                                >{chip_lbl}</button>
                                            }
                                        }).collect_view()}
                                    </div>
                                </div>

                                <div style="display:flex;gap:18px;flex-wrap:wrap;">
                                    <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                        <input
                                            type="checkbox"
                                            prop:checked=move || state.get().prefs.enable_sounds
                                            on:change=move |ev| {
                                                let mut p = state.get().prefs;
                                                p.enable_sounds = event_target_checked(&ev);
                                                save_prefs(p);
                                            }
                                        />
                                        "Play tactile chimes"
                                    </label>
                                    <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                        <input
                                            type="checkbox"
                                            prop:checked=move || state.get().prefs.reduce_motion
                                            on:change=move |ev| {
                                                let mut p = state.get().prefs;
                                                p.reduce_motion = event_target_checked(&ev);
                                                save_prefs(p);
                                            }
                                        />
                                        "Reduce motion animations"
                                    </label>
                                </div>
                            </div>
                        }.into_any(),

                        "audio" => view! {
                            <div class="card" style="display:flex;flex-direction:column;gap:16px;">
                                <div style="display:flex;justify-content:space-between;align-items:center;gap:10px;flex-wrap:wrap;">
                                    <div>
                                        <div style="display:flex;align-items:center;gap:6px;font-weight:600;font-size:1rem;">
                                            <IconMic size=16 />
                                            <span>"Audio & Microphone Priority"</span>
                                        </div>
                                        <div style="font-size:0.82rem;color:var(--ink-muted);margin-top:2px;">
                                            "Local Flow tries your ranked microphones top-to-bottom and falls back automatically if one is unplugged."
                                        </div>
                                    </div>
                                    <button class="btn btn-sm" on:click=move |_| refresh_audio_devices()>
                                        <IconRefresh size=13 /> " Refresh Mics"
                                    </button>
                                </div>

                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;font-size:0.88rem;">
                                    <input
                                        type="checkbox"
                                        prop:checked=move || state.get().prefs.show_virtual_audio_devices
                                        on:change=move |ev| {
                                            let mut p = state.get().prefs;
                                            p.show_virtual_audio_devices = event_target_checked(&ev);
                                            save_prefs(p);
                                        }
                                    />
                                    "Show virtual & routing devices (e.g. VB-Cable, BlackHole, Monitor loopback)"
                                </label>

                                // Ranked preferred microphone list
                                <div class="card-stone" style="display:flex;flex-direction:column;gap:8px;padding:12px;">
                                    <div class="stat-label">"Preferred Microphone Ranking"</div>
                                    {move || {
                                        let ranked = state.get().prefs.preferred_audio_device_ids.clone();
                                        let all_devs = audio_devices.get();
                                        if ranked.is_empty() {
                                            view! {
                                                <div style="font-size:0.82rem;color:var(--ink-muted);">
                                                    "Using system default microphone. Add devices below to lock in a priority order."
                                                </div>
                                            }.into_any()
                                        } else {
                                            let len = ranked.len();
                                            view! {
                                                <div style="display:flex;flex-direction:column;gap:6px;">
                                                    {ranked.into_iter().enumerate().map(|(idx, dev_id)| {
                                                        let label = all_devs
                                                            .iter()
                                                            .find(|d| d.id == dev_id)
                                                            .map(|d| d.name.clone())
                                                            .unwrap_or_else(|| dev_id.clone());
                                                        let id_rm = dev_id.clone();
                                                        let is_first = idx == 0;
                                                        let is_last = idx + 1 >= len;
                                                        view! {
                                                            <div class="history-row" style="padding:7px 10px;align-items:center;justify-content:space-between;gap:8px;">
                                                                <div style="display:flex;align-items:center;gap:8px;min-width:0;">
                                                                    <span class="mono-badge">{format!("#{}", idx + 1)}</span>
                                                                    <span style="font-size:0.86rem;font-weight:500;">{label}</span>
                                                                </div>
                                                                <div style="display:flex;gap:4px;">
                                                                    <button
                                                                        class="btn btn-sm btn-ghost"
                                                                        disabled=is_first
                                                                        aria-label="Move microphone up"
                                                                        on:click=move |_| {
                                                                            if idx == 0 { return; }
                                                                            let mut p = state.get().prefs;
                                                                            if idx < p.preferred_audio_device_ids.len() {
                                                                                p.preferred_audio_device_ids.swap(idx, idx - 1);
                                                                                save_prefs(p);
                                                                            }
                                                                        }
                                                                    ><IconArrowUp size=12 /></button>
                                                                    <button
                                                                        class="btn btn-sm btn-ghost"
                                                                        disabled=is_last
                                                                        aria-label="Move microphone down"
                                                                        on:click=move |_| {
                                                                            let mut p = state.get().prefs;
                                                                            if idx + 1 < p.preferred_audio_device_ids.len() {
                                                                                p.preferred_audio_device_ids.swap(idx, idx + 1);
                                                                                save_prefs(p);
                                                                            }
                                                                        }
                                                                    ><IconArrowDown size=12 /></button>
                                                                    <button
                                                                        class="btn btn-sm btn-ghost"
                                                                        aria-label="Remove microphone from priority list"
                                                                        on:click=move |_| {
                                                                            let mut p = state.get().prefs;
                                                                            p.preferred_audio_device_ids.retain(|x| x != &id_rm);
                                                                            save_prefs(p);
                                                                        }
                                                                    ><IconTrash size=12 /></button>
                                                                </div>
                                                            </div>
                                                        }
                                                    }).collect_view()}
                                                </div>
                                            }.into_any()
                                        }
                                    }}
                                </div>

                                // Available devices list
                                <div style="display:flex;flex-direction:column;gap:6px;">
                                    <div class="stat-label">"Detected Input Devices"</div>
                                    <Show when=move || audio_error.get().is_some()>
                                        <div style="font-size:0.82rem;color:var(--danger);">
                                            {move || audio_error.get().unwrap_or_default()}
                                        </div>
                                    </Show>
                                    {move || {
                                        let show_virt = state.get().prefs.show_virtual_audio_devices;
                                        let ranked = state.get().prefs.preferred_audio_device_ids.clone();
                                        let visible: Vec<_> = audio_devices
                                            .get()
                                            .into_iter()
                                            .filter(|d| show_virt || !d.is_virtual)
                                            .collect();
                                        if visible.is_empty() {
                                            view! {
                                                <div style="font-size:0.82rem;color:var(--ink-muted);">
                                                    "No microphones enumerated yet. Click Refresh Mics inside the desktop/Android app."
                                                </div>
                                            }.into_any()
                                        } else {
                                            view! {
                                                <div style="display:flex;flex-direction:column;gap:6px;">
                                                    {visible.into_iter().map(|d| {
                                                        let already = ranked.iter().any(|x| x == &d.id);
                                                        let add_id = d.id.clone();
                                                        view! {
                                                            <div class="history-row" style="padding:8px 10px;align-items:center;justify-content:space-between;gap:8px;">
                                                                <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;">
                                                                    <span style="font-size:0.86rem;font-weight:500;">{d.name}</span>
                                                                    {if d.is_default {
                                                                        view! { <span class="mono-badge">"System Default"</span> }.into_any()
                                                                    } else {
                                                                        view! { <span></span> }.into_any()
                                                                    }}
                                                                    {if d.is_virtual {
                                                                        view! { <span class="mono-badge">"Virtual"</span> }.into_any()
                                                                    } else {
                                                                        view! { <span></span> }.into_any()
                                                                    }}
                                                                </div>
                                                                <button
                                                                    class=if already { "btn btn-sm btn-ghost" } else { "btn btn-sm btn-teal" }
                                                                    disabled=already
                                                                    on:click=move |_| {
                                                                        let mut p = state.get().prefs;
                                                                        if !p.preferred_audio_device_ids.contains(&add_id) {
                                                                            p.preferred_audio_device_ids.push(add_id.clone());
                                                                            save_prefs(p);
                                                                        }
                                                                    }
                                                                >
                                                                    {if already { "Ranked ✓" } else { "+ Add to Rank" }}
                                                                </button>
                                                            </div>
                                                        }
                                                    }).collect_view()}
                                                </div>
                                            }.into_any()
                                        }
                                    }}
                                </div>

                                <div class="grid-2">
                                    <div>
                                        <div class="stat-label">"Whisper Decoding Profile"</div>
                                        <div class="segmented" style="margin-top:6px;flex-wrap:wrap;">
                                            {[
                                                (AsrDecodingProfile::Fast, "Fast"),
                                                (AsrDecodingProfile::Balanced, "Balanced"),
                                                (AsrDecodingProfile::AccurateBangla, "Accurate বাংলা"),
                                            ].into_iter().map(|(prof, lbl)| view! {
                                                <button
                                                    class=move || if state.get().prefs.asr_decoding_profile == prof { "seg-btn active" } else { "seg-btn" }
                                                    on:click=move |_| {
                                                        let mut p = state.get().prefs;
                                                        p.asr_decoding_profile = prof;
                                                        save_prefs(p);
                                                    }
                                                >{lbl}</button>
                                            }).collect_view()}
                                        </div>
                                    </div>
                                    <div>
                                        <div class="stat-label">"Dictation Audio Retention (for Play / Retry)"</div>
                                        <select
                                            class="select"
                                            style="margin-top:6px;width:100%;"
                                            prop:value=move || format!("{}", state.get().prefs.audio_retention_days)
                                            on:change=move |ev| {
                                                if let Ok(days) = event_target_value(&ev).parse::<u32>() {
                                                    let mut p = state.get().prefs;
                                                    p.audio_retention_days = days;
                                                    save_prefs(p);
                                                }
                                            }
                                        >
                                            <option value="0">"0 days (Do not keep audio)"</option>
                                            <option value="7">"7 days"</option>
                                            <option value="14">"14 days (Recommended)"</option>
                                            <option value="30">"30 days"</option>
                                            <option value="90">"90 days"</option>
                                        </select>
                                    </div>
                                </div>

                                <div style="padding:10px 12px;border-radius:10px;border:1px solid var(--border-subtle);background:rgba(245,158,11,0.08);font-size:0.82rem;color:var(--ink-muted);line-height:1.45;">
                                    <strong style="color:var(--ink-primary);">"Silent-Mic Detection: "</strong>
                                    "If your active microphone sends near-zero volume while recording, Local Flow automatically shows a warning on the Flow Bar instead of transcribing background hiss."
                                </div>
                            </div>
                        }.into_any(),

                        "shortcuts" => view! {
                            <div class="card" style="display:flex;flex-direction:column;gap:14px;">
                                <div style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;">
                                    <div>
                                        <div style="font-weight:600;font-size:1rem;">"Global Shortcuts (Up to 4 bindings per action)"</div>
                                        <div style="font-size:0.82rem;color:var(--ink-muted);margin-top:2px;">
                                            {format!(
                                                "Using OS-aware labels ({}). Standalone CapsLock is allowed for Push-to-Talk & Hands-Free. OS-reserved combos are blocked automatically.",
                                                tauri_bridge::os_super_label()
                                            )}
                                        </div>
                                    </div>
                                    <button
                                        class="btn btn-sm btn-ghost"
                                        on:click=move |_| {
                                            let mut p = state.get().prefs;
                                            p.shortcuts = default_shortcuts();
                                            save_prefs(p);
                                            set_recording_slot.set(None);
                                            set_pending_keys.set(Vec::new());
                                            set_pending_mod_only.set(false);
                                            set_shortcut_error.set(None);
                                            set_hook_paused(false);
                                        }
                                    >
                                        "Reset Defaults"
                                    </button>
                                </div>

                                <Show when=move || shortcut_error.get().is_some()>
                                    <div style="padding:8px 12px;border-radius:10px;border:1px solid var(--danger);color:var(--danger);font-size:0.83rem;display:flex;justify-content:space-between;align-items:center;">
                                        <span>{move || shortcut_error.get().unwrap_or_default()}</span>
                                        <button class="btn btn-sm btn-ghost" on:click=move |_| set_shortcut_error.set(None)><IconClose size=12 /></button>
                                    </div>
                                </Show>

                                <div style="display:flex;flex-direction:column;gap:8px;">
                                    <For
                                        each=move || state.get().prefs.shortcuts
                                        key=|s| format!("{:?}:{}:{}", s.action, s.label, s.extra_bindings.join("|"))
                                        children=move |s: ShortcutEntry| {
                                            let action = s.action;
                                            let bindings = s.all_bindings();
                                            let can_add = bindings.len() < MAX_BINDINGS_PER_ACTION;
                                            let is_rec_add = move || recording_slot.get() == Some((action, None));
                                            view! {
                                                <div class="history-row" style="padding:10px 14px;gap:10px;flex-wrap:wrap;align-items:center;justify-content:space-between;">
                                                    <div style="min-width:190px;">
                                                        <div style="font-size:0.88rem;font-weight:600;">{action_title(action)}</div>
                                                        <div style="font-size:0.72rem;color:var(--ink-muted);">
                                                            {format!("{} / {} bindings", bindings.len(), MAX_BINDINGS_PER_ACTION)}
                                                        </div>
                                                    </div>
                                                    <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;">
                                                        {bindings.into_iter().enumerate().map(|(b_idx, b_lbl)| {
                                                            let display = tauri_bridge::format_hotkey_for_os(&b_lbl);
                                                            view! {
                                                                <span class="mono-badge" style="display:inline-flex;align-items:center;gap:5px;padding:3px 7px;">
                                                                    <span>{display}</span>
                                                                    <button
                                                                        style="background:none;border:none;color:inherit;opacity:0.65;cursor:pointer;padding:0;display:inline-flex;"
                                                                        aria-label="Remove binding"
                                                                        title="Remove binding"
                                                                        on:click=move |_| {
                                                                            let mut p = state.get().prefs;
                                                                            if let Some(entry) = p.shortcuts.iter_mut().find(|x| x.action == action) {
                                                                                let mut list = entry.all_bindings();
                                                                                if b_idx < list.len() {
                                                                                    list.remove(b_idx);
                                                                                    entry.set_bindings(list);
                                                                                    save_prefs(p);
                                                                                }
                                                                            }
                                                                        }
                                                                    >
                                                                        <IconClose size=10 />
                                                                    </button>
                                                                </span>
                                                            }
                                                        }).collect_view()}

                                                        <Show
                                                            when=is_rec_add
                                                            fallback=move || {
                                                                if can_add {
                                                                    view! {
                                                                        <button
                                                                            class="btn btn-sm"
                                                                            on:click=move |_| {
                                                                                set_pending_keys.set(Vec::new());
                                                                                set_pending_mod_only.set(true);
                                                                                set_shortcut_error.set(None);
                                                                                set_recording_slot.set(Some((action, None)));
                                                                                set_hook_paused(true);
                                                                            }
                                                                        >
                                                                            <IconPlus size=11 /> " Add"
                                                                        </button>
                                                                    }.into_any()
                                                                } else {
                                                                    view! { <span></span> }.into_any()
                                                                }
                                                            }
                                                        >
                                                            <input
                                                                class="input"
                                                                style="width:170px;padding:4px 10px;font-family:var(--font-mono);font-size:0.78rem;border-color:var(--accent-teal);"
                                                                readonly=true
                                                                autofocus=true
                                                                placeholder="Press keys…"
                                                                prop:value=move || {
                                                                    let cur = pending_keys.get();
                                                                    if cur.is_empty() {
                                                                        "Press keys…".to_string()
                                                                    } else {
                                                                        tauri_bridge::format_keys_for_os(&cur)
                                                                    }
                                                                }
                                                                on:keydown=move |ev: web_sys::KeyboardEvent| {
                                                                    ev.prevent_default();
                                                                    ev.stop_propagation();
                                                                    if ev.repeat() {
                                                                        return;
                                                                    }
                                                                    if let Some(tok) = normalize_code_token(&ev) {
                                                                        let mut combo = collect_active_modifiers(&ev);
                                                                        if !combo.contains(&tok) {
                                                                            combo.push(tok.clone());
                                                                        }
                                                                        if is_modifier_token(&tok) {
                                                                            set_pending_mod_only.set(true);
                                                                            set_pending_keys.update(|cur| {
                                                                                for k in combo {
                                                                                    if !cur.contains(&k) {
                                                                                        cur.push(k);
                                                                                    }
                                                                                }
                                                                            });
                                                                        } else {
                                                                            set_pending_mod_only.set(false);
                                                                            commit_shortcut_binding(action, None, combo);
                                                                        }
                                                                    }
                                                                }
                                                                on:keyup=move |ev: web_sys::KeyboardEvent| {
                                                                    ev.prevent_default();
                                                                    ev.stop_propagation();
                                                                    // Fixed keyup commit bug: only commit clean modifier-only chords once!
                                                                    if !pending_mod_only.get_untracked() {
                                                                        return;
                                                                    }
                                                                    let cur = pending_keys.get_untracked();
                                                                    if cur.len() >= 2 && cur.iter().all(|k| is_modifier_token(k)) {
                                                                        set_pending_mod_only.set(false);
                                                                        commit_shortcut_binding(action, None, cur);
                                                                    }
                                                                }
                                                                on:mousedown=move |ev: web_sys::MouseEvent| {
                                                                    let btn = ev.button();
                                                                    let tok = match btn {
                                                                        1 => Some("Mouse3".to_string()),
                                                                        3 => Some("Mouse4".to_string()),
                                                                        4 => Some("Mouse5".to_string()),
                                                                        _ => None,
                                                                    };
                                                                    if let Some(t) = tok {
                                                                        ev.prevent_default();
                                                                        set_pending_mod_only.set(false);
                                                                        commit_shortcut_binding(action, None, vec![t]);
                                                                    }
                                                                }
                                                            />
                                                            <button
                                                                class="btn btn-sm btn-ghost"
                                                                on:click=move |_| {
                                                                    set_recording_slot.set(None);
                                                                    set_pending_keys.set(Vec::new());
                                                                    set_pending_mod_only.set(false);
                                                                    set_hook_paused(false);
                                                                }
                                                            >"Cancel"</button>
                                                        </Show>
                                                    </div>
                                                </div>
                                            }
                                        }
                                    />
                                </div>
                            </div>
                        }.into_any(),

                        "models" => view! {
                            <div style="display:flex;flex-direction:column;gap:14px;">
                                <ModelManager state=state />

                                <div class="card" style="display:flex;flex-direction:column;gap:10px;">
                                    <div style="font-weight:600;">"Optional BYOK Cloud ASR (Groq Free Tier / OpenAI / Custom)"</div>
                                    <div class="grid-3">
                                        <input class="input" placeholder="Endpoint" prop:value=byok_asr_endpoint on:input=move |e| set_byok_asr_endpoint.set(event_target_value(&e)) />
                                        <input class="input" placeholder="Model" prop:value=byok_asr_model on:input=move |e| set_byok_asr_model.set(event_target_value(&e)) />
                                        <input class="input" type="password" placeholder="API Key" prop:value=byok_asr_key on:input=move |e| set_byok_asr_key.set(event_target_value(&e)) />
                                    </div>
                                    <button
                                        class="btn btn-sm btn-lilac"
                                        style="align-self:flex-start;"
                                        on:click=move |_| {
                                            let mut p = state.get().prefs;
                                            p.asr_provider = AsrProviderConfig::ByokOpenAiCompatible {
                                                provider_name: "BYOK ASR".into(),
                                                endpoint: byok_asr_endpoint.get(),
                                                model: byok_asr_model.get(),
                                                api_key: byok_asr_key.get(),
                                            };
                                            save_prefs(p);
                                            set_download_status.set(Some((false, "Saved BYOK ASR provider ✓".into())));
                                        }
                                    >"Activate BYOK ASR"</button>
                                </div>

                                // Multi-AI Engines & First-Class Cloud Preset Cards
                                <div class="card" style="display:flex;flex-direction:column;gap:14px;">
                                    <div>
                                        <div style="font-weight:600;font-size:1.02rem;">"Multi-AI Engines & Cloud Presets"</div>
                                        <div style="font-size:0.83rem;color:var(--ink-muted);">
                                            "Local GGUF & Ollama are free offline. Optional BYOK keys stay strictly on this device."
                                        </div>
                                    </div>

                                    // First-class Google Gemini & Anthropic Claude + OpenAI / Groq / OpenRouter preset cards
                                    <div style="display:grid;grid-template-columns:repeat(auto-fill,minmax(195px,1fr));gap:8px;">
                                        {move || cloud_presets.get().into_iter().map(|preset| {
                                            let is_featured = matches!(
                                                preset.provider,
                                                LlmProviderConfig::ByokGemini { .. } | LlmProviderConfig::ByokAnthropic { .. }
                                            );
                                            let badge = match &preset.provider {
                                                LlmProviderConfig::ByokGemini { .. } => "Google Gemini".to_string(),
                                                LlmProviderConfig::ByokAnthropic { .. } => "Anthropic Claude".to_string(),
                                                LlmProviderConfig::ByokOpenAiCompatible { provider_name, .. } => provider_name.clone(),
                                                _ => "Preset".to_string(),
                                            };
                                            let desc = describe_llm(&preset.provider);
                                            let preset_click = preset.clone();
                                            view! {
                                                <button
                                                    class="card-stone"
                                                    style=if is_featured {
                                                        "text-align:left;padding:10px 12px;cursor:pointer;border:1px solid rgba(44,140,127,0.45);display:flex;flex-direction:column;gap:3px;"
                                                    } else {
                                                        "text-align:left;padding:10px 12px;cursor:pointer;border:1px solid var(--border-subtle);display:flex;flex-direction:column;gap:3px;"
                                                    }
                                                    on:click=move |_| apply_preset_card(preset_click.clone())
                                                >
                                                    <div style="display:flex;justify-content:space-between;align-items:center;gap:4px;">
                                                        <span class=if is_featured { "mono-badge chip-active" } else { "mono-badge" } style="font-size:0.68rem;">{badge}</span>
                                                        <span style="font-size:0.68rem;color:var(--ink-muted);">{role_to_str(preset.role)}</span>
                                                    </div>
                                                    <div style="font-weight:600;font-size:0.84rem;margin-top:2px;">{preset.name}</div>
                                                    <div style="font-size:0.72rem;color:var(--ink-muted);font-family:var(--font-mono);">{desc}</div>
                                                </button>
                                            }
                                        }).collect_view()}
                                    </div>

                                    <div class="grid-2">
                                        <div class="card-stone" style="padding:10px 14px;">
                                            <div class="stat-label">"Active Default AI (Transforms & Chat)"</div>
                                            <div style="font-weight:600;margin-top:4px;">
                                                {move || describe_llm(state.get().prefs.effective_general_provider())}
                                            </div>
                                        </div>
                                        <div class="card-stone" style="padding:10px 14px;">
                                            <div class="stat-label">"Notetaker Auto-Summarizer AI"</div>
                                            <div style="font-weight:600;margin-top:4px;">
                                                {move || describe_llm(state.get().prefs.effective_summarizer_provider())}
                                            </div>
                                        </div>
                                    </div>

                                    <div style="display:flex;flex-direction:column;gap:8px;">
                                        <div class="stat-label">"Saved AI Profiles"</div>
                                        <For
                                            each=move || state.get().prefs.ai_profiles
                                            key=|p| format!("{}:{}:{:?}:{}", p.id, p.name, p.role, describe_llm(&p.provider))
                                            children=move |prof: AiModelProfile| {
                                                let pid_def = prof.id.clone();
                                                let pid_sum = prof.id.clone();
                                                let pid_del = prof.id.clone();
                                                let pid_act = prof.id.clone();
                                                let pid_issum = prof.id.clone();
                                                let prov_test = prof.provider.clone();
                                                let prov_desc = describe_llm(&prof.provider);
                                                let prov_def = prof.provider.clone();
                                                let role_label = match prof.role {
                                                    AiProfileRole::General => "General",
                                                    AiProfileRole::Summarizer => "Summarizer",
                                                    AiProfileRole::FastTransform => "Fast",
                                                };
                                                view! {
                                                    <div class="history-row" style="padding:10px 14px;gap:10px;flex-wrap:wrap;">
                                                        <div style="min-width:0;flex:1;">
                                                            <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;">
                                                                <span style="font-weight:600;">{prof.name.clone()}</span>
                                                                <span class="mono-badge">{role_label}</span>
                                                                {move || {
                                                                    let p = state.get().prefs;
                                                                    if p.active_ai_profile_id.as_deref() == Some(&pid_act) {
                                                                        view! { <span class="mono-badge" style="background:var(--accent-teal);color:#fdfbf2;">"Default"</span> }.into_any()
                                                                    } else {
                                                                        view! { <span/> }.into_any()
                                                                    }
                                                                }}
                                                                {move || {
                                                                    let p = state.get().prefs;
                                                                    if p.summarizer_ai_profile_id.as_deref() == Some(&pid_issum) {
                                                                        view! { <span class="mono-badge" style="background:var(--accent-lilac);color:#161714;">"Summarizer"</span> }.into_any()
                                                                    } else {
                                                                        view! { <span/> }.into_any()
                                                                    }
                                                                }}
                                                            </div>
                                                            <div style="font-size:0.78rem;color:var(--ink-muted);margin-top:2px;">{prov_desc}</div>
                                                        </div>
                                                        <div style="display:flex;gap:6px;flex-wrap:wrap;">
                                                            <button
                                                                class="btn btn-sm btn-teal"
                                                                on:click=move |_| {
                                                                    let mut p = state.get().prefs;
                                                                    p.active_ai_profile_id = Some(pid_def.clone());
                                                                    p.llm_provider = prov_def.clone();
                                                                    save_prefs(p);
                                                                    set_ai_test_status.set(Some("Activated as Default AI engine.".into()));
                                                                }
                                                            >"Use Default"</button>
                                                            <button
                                                                class="btn btn-sm btn-lilac"
                                                                on:click=move |_| {
                                                                    let mut p = state.get().prefs;
                                                                    p.summarizer_ai_profile_id = Some(pid_sum.clone());
                                                                    save_prefs(p);
                                                                    set_ai_test_status.set(Some("Assigned to Notetaker Summarizer.".into()));
                                                                }
                                                            >"Set Summarizer"</button>
                                                            <button
                                                                class="btn btn-sm"
                                                                on:click=move |_| {
                                                                    let prov = prov_test.clone();
                                                                    set_ai_test_status.set(Some("Testing model connection…".into()));
                                                                    wasm_bindgen_futures::spawn_local(async move {
                                                                        match tauri_bridge::invoke::<_, String>(
                                                                            "test_ai_provider",
                                                                            &TestAiArg { provider: prov },
                                                                        ).await {
                                                                            Ok(msg) => set_ai_test_status.set(Some(msg)),
                                                                            Err(err) => set_ai_test_status.set(Some(format!("Test failed: {err}"))),
                                                                        }
                                                                    });
                                                                }
                                                            >"Test"</button>
                                                            <button
                                                                class="btn btn-sm btn-ghost"
                                                                on:click=move |_| {
                                                                    let mut p = state.get().prefs;
                                                                    p.ai_profiles.retain(|x| x.id != pid_del);
                                                                    if p.active_ai_profile_id.as_deref() == Some(&pid_del) {
                                                                        p.active_ai_profile_id = None;
                                                                    }
                                                                    if p.summarizer_ai_profile_id.as_deref() == Some(&pid_del) {
                                                                        p.summarizer_ai_profile_id = None;
                                                                    }
                                                                    save_prefs(p);
                                                                }
                                                            >"Remove"</button>
                                                        </div>
                                                    </div>
                                                }
                                            }
                                        />
                                    </div>

                                    <hr style="border:none;border-top:1px solid var(--border-subtle);width:100%;" />

                                    <div style="font-weight:600;">"Add or Customize AI Engine"</div>
                                    <div style="display:flex;gap:6px;flex-wrap:wrap;">
                                        <button class=move || if ai_kind.get() == "local_gguf" { "seg-btn active" } else { "seg-btn" } on:click=move |_| {
                                            set_ai_kind.set("local_gguf".into());
                                            set_ai_profile_name.set("Local GGUF Model".into());
                                        }>"Local GGUF (Offline)"</button>
                                        <button class=move || if ai_kind.get() == "ollama" { "seg-btn active" } else { "seg-btn" } on:click=move |_| {
                                            set_ai_kind.set("ollama".into());
                                            set_byok_llm_endpoint.set("http://127.0.0.1:11434".into());
                                            set_byok_llm_model.set("qwen2.5:3b".into());
                                            set_ai_profile_name.set("Ollama Local".into());
                                        }>"Ollama"</button>
                                        <button class=move || if ai_kind.get() == "gemini" { "seg-btn active" } else { "seg-btn" } on:click=move |_| {
                                            set_ai_kind.set("gemini".into());
                                            set_byok_llm_model.set("gemini-2.5-flash".into());
                                            set_ai_profile_name.set("Google Gemini 2.5 Flash".into());
                                        }>"Gemini"</button>
                                        <button class=move || if ai_kind.get() == "anthropic" { "seg-btn active" } else { "seg-btn" } on:click=move |_| {
                                            set_ai_kind.set("anthropic".into());
                                            set_byok_llm_model.set("claude-sonnet-4-5".into());
                                            set_ai_profile_name.set("Anthropic Claude Sonnet 4.5".into());
                                        }>"Claude"</button>
                                        <button class=move || if ai_kind.get() == "openai_compat" && ai_provider_label.get() == "Groq" { "seg-btn active" } else { "seg-btn" } on:click=move |_| {
                                            set_ai_kind.set("openai_compat".into());
                                            set_ai_provider_label.set("Groq".into());
                                            set_byok_llm_endpoint.set("https://api.groq.com/openai/v1".into());
                                            set_byok_llm_model.set("llama-3.3-70b-versatile".into());
                                            set_ai_profile_name.set("Groq Llama 3.3 70B".into());
                                        }>"Groq"</button>
                                        <button class=move || if ai_kind.get() == "openai_compat" && ai_provider_label.get() == "OpenAI" { "seg-btn active" } else { "seg-btn" } on:click=move |_| {
                                            set_ai_kind.set("openai_compat".into());
                                            set_ai_provider_label.set("OpenAI".into());
                                            set_byok_llm_endpoint.set("https://api.openai.com/v1".into());
                                            set_byok_llm_model.set("gpt-4o-mini".into());
                                            set_ai_profile_name.set("OpenAI GPT-4o mini".into());
                                        }>"OpenAI"</button>
                                        <button class=move || if ai_kind.get() == "openai_compat" && ai_provider_label.get() == "OpenRouter" { "seg-btn active" } else { "seg-btn" } on:click=move |_| {
                                            set_ai_kind.set("openai_compat".into());
                                            set_ai_provider_label.set("OpenRouter".into());
                                            set_byok_llm_endpoint.set("https://openrouter.ai/api/v1".into());
                                            set_byok_llm_model.set("google/gemini-2.5-flash".into());
                                            set_ai_profile_name.set("OpenRouter Multi-Model".into());
                                        }>"OpenRouter"</button>
                                        <button class=move || if ai_kind.get() == "deterministic" { "seg-btn active" } else { "seg-btn" } on:click=move |_| {
                                            set_ai_kind.set("deterministic".into());
                                            set_ai_profile_name.set("Offline Smart Extractive".into());
                                        }>"Offline Extractive"</button>
                                    </div>

                                    <div class="grid-3">
                                        <input class="input" placeholder="Profile display name (EN or বাংলা)" prop:value=ai_profile_name on:input=move |e| set_ai_profile_name.set(event_target_value(&e)) />
                                        {move || match ai_kind.get().as_str() {
                                            "local_gguf" => view! {
                                                <select class="select" prop:value=ai_local_model_id on:change=move |e| set_ai_local_model_id.set(event_target_value(&e))>
                                                    <option value="qwen3-1.7b-instruct-q4">"Qwen3 1.7B Instruct (1.05 GB · বাংলা + EN)"</option>
                                                    <option value="gemma-3-4b-it-q4">"Gemma 3 4B Instruct (2.37 GB · Strong বাংলা + EN)"</option>
                                                    <option value="qwen2.5-0.5b-instruct-q4">"Qwen 2.5 0.5B Instruct (469 MB · Fast)"</option>
                                                    <option value="qwen2.5-1.5b-instruct-q4">"Qwen 2.5 1.5B Instruct (986 MB · Balanced)"</option>
                                                    <option value="llama3.2-1b-instruct-q4">"Llama 3.2 1B Instruct (770 MB)"</option>
                                                    <option value="qwen2.5-3b-instruct-q4">"Qwen 2.5 3B Instruct (2.0 GB · Pro)"</option>
                                                    <option value="llama3.2-3b-instruct-q4">"Llama 3.2 3B Instruct (1.9 GB · Pro)"</option>
                                                </select>
                                            }.into_any(),
                                            _ => view! {
                                                <input class="input" placeholder="Model ID" prop:value=byok_llm_model on:input=move |e| set_byok_llm_model.set(event_target_value(&e)) />
                                            }.into_any(),
                                        }}
                                        <select
                                            class="select"
                                            prop:value=move || role_to_str(ai_profile_role.get())
                                            on:change=move |e| {
                                                let r = match event_target_value(&e).as_str() {
                                                    "summarizer" => AiProfileRole::Summarizer,
                                                    "fast" => AiProfileRole::FastTransform,
                                                    _ => AiProfileRole::General,
                                                };
                                                set_ai_profile_role.set(r);
                                            }
                                        >
                                            <option value="general">"Role: General"</option>
                                            <option value="summarizer">"Role: Summarizer"</option>
                                            <option value="fast">"Role: Fast Transform"</option>
                                        </select>
                                    </div>

                                    <Show when=move || matches!(ai_kind.get().as_str(), "ollama" | "openai_compat" | "gemini" | "anthropic")>
                                        <div class="grid-2">
                                            <Show when=move || matches!(ai_kind.get().as_str(), "ollama" | "openai_compat")>
                                                <input class="input" placeholder="Endpoint URL" prop:value=byok_llm_endpoint on:input=move |e| set_byok_llm_endpoint.set(event_target_value(&e)) />
                                            </Show>
                                            <Show when=move || ai_kind.get() != "ollama">
                                                <input class="input" type="password" placeholder="API Key (stored locally)" prop:value=byok_llm_key on:input=move |e| set_byok_llm_key.set(event_target_value(&e)) />
                                            </Show>
                                        </div>
                                    </Show>

                                    <Show when=move || ai_kind.get() == "ollama">
                                        <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;">
                                            <button
                                                class="btn btn-sm"
                                                on:click=move |_| {
                                                    let ep = byok_llm_endpoint.get();
                                                    set_ai_test_status.set(Some("Scanning local Ollama models…".into()));
                                                    wasm_bindgen_futures::spawn_local(async move {
                                                        match tauri_bridge::invoke::<_, Vec<String>>(
                                                            "discover_ollama_models_cmd",
                                                            &OllamaDiscoverArg { endpoint: Some(ep) },
                                                        ).await {
                                                            Ok(list) => {
                                                                set_ai_test_status.set(Some(format!("Found {} installed Ollama model(s).", list.len())));
                                                                set_ollama_models.set(list);
                                                            }
                                                            Err(err) => set_ai_test_status.set(Some(err)),
                                                        }
                                                    });
                                                }
                                            >"Scan Installed Ollama Models"</button>
                                            {move || ollama_models.get().into_iter().map(|m| {
                                                let m_pick = m.clone();
                                                view! {
                                                    <button
                                                        class="btn btn-sm btn-ghost"
                                                        on:click=move |_| {
                                                            set_byok_llm_model.set(m_pick.clone());
                                                            set_ai_profile_name.set(format!("Ollama ({})", m_pick));
                                                        }
                                                    >{m}</button>
                                                }
                                            }).collect_view()}
                                        </div>
                                    </Show>

                                    <div style="display:flex;gap:8px;flex-wrap:wrap;">
                                        <button
                                            class="btn btn-sm btn-lilac"
                                            on:click=move |_| {
                                                let prov = build_draft_provider();
                                                let name = ai_profile_name.get();
                                                let slug = make_profile_slug(&name, &prov);
                                                let mut p = state.get().prefs;
                                                let entry = AiModelProfile {
                                                    id: slug.clone(),
                                                    name,
                                                    provider: prov.clone(),
                                                    role: ai_profile_role.get(),
                                                };
                                                if let Some(ex) = p.ai_profiles.iter_mut().find(|x| x.id == slug) {
                                                    *ex = entry;
                                                } else {
                                                    p.ai_profiles.push(entry);
                                                }
                                                p.active_ai_profile_id = Some(slug);
                                                p.llm_provider = prov;
                                                save_prefs(p);
                                                set_ai_test_status.set(Some("Saved profile & activated as Default AI!".into()));
                                            }
                                        >"Save Profile & Set Default"</button>
                                        <button
                                            class="btn btn-sm btn-teal"
                                            on:click=move |_| {
                                                let prov = build_draft_provider();
                                                let name = ai_profile_name.get();
                                                let slug = make_profile_slug(&name, &prov);
                                                let mut p = state.get().prefs;
                                                let entry = AiModelProfile {
                                                    id: slug.clone(),
                                                    name,
                                                    provider: prov,
                                                    role: AiProfileRole::Summarizer,
                                                };
                                                if let Some(ex) = p.ai_profiles.iter_mut().find(|x| x.id == slug) {
                                                    *ex = entry;
                                                } else {
                                                    p.ai_profiles.push(entry);
                                                }
                                                p.summarizer_ai_profile_id = Some(slug);
                                                save_prefs(p);
                                                set_ai_test_status.set(Some("Saved profile & assigned to Notetaker Summarizer!".into()));
                                            }
                                        >"Save & Set Summarizer"</button>
                                        <button
                                            class="btn btn-sm"
                                            on:click=move |_| {
                                                let prov = build_draft_provider();
                                                set_ai_test_status.set(Some("Testing AI connection…".into()));
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    match tauri_bridge::invoke::<_, String>(
                                                        "test_ai_provider",
                                                        &TestAiArg { provider: prov },
                                                    ).await {
                                                        Ok(msg) => set_ai_test_status.set(Some(msg)),
                                                        Err(err) => set_ai_test_status.set(Some(format!("Error: {err}"))),
                                                    }
                                                });
                                            }
                                        >"Test Engine"</button>
                                    </div>
                                    <Show when=move || ai_test_status.get().is_some()>
                                        <div class="card-stone" style="font-size:0.84rem;padding:8px 12px;">
                                            {move || ai_test_status.get().unwrap_or_default()}
                                        </div>
                                    </Show>
                                </div>
                            </div>
                        }.into_any(),

                        "kb" => view! {
                            <div class="card" style="display:flex;flex-direction:column;gap:14px;">
                                <div>
                                    <div style="font-weight:600;font-size:1.02rem;">"Personal Knowledge Base (Offline RAG + Semantic Search)"</div>
                                    <div style="font-size:0.84rem;color:var(--ink-muted);margin-top:2px;">
                                        "Indexes dictations, Scratchpad notes, and meetings locally in SQLite FTS5 + Multilingual E5 Small embeddings."
                                    </div>
                                </div>
                                {move || {
                                    let st = kb_stats.get().unwrap_or_default();
                                    let kb_size = st.index_bytes / 1024;
                                    view! {
                                        <div class="grid-3">
                                            <div class="card-stone">
                                                <div class="stat-label">"Indexed Chunks"</div>
                                                <div class="stat-value" style="font-size:1.4rem;">{st.total_chunks}</div>
                                            </div>
                                            <div class="card-stone">
                                                <div class="stat-label">"Semantic Vectors"</div>
                                                <div class="stat-value" style="font-size:1.4rem;">{st.embedded_chunks}</div>
                                            </div>
                                            <div class="card-stone">
                                                <div class="stat-label">"Index Size"</div>
                                                <div class="stat-value" style="font-size:1.4rem;">{format!("{kb_size} KB")}</div>
                                            </div>
                                        </div>
                                        <div class="history-row" style="padding:10px 14px;align-items:center;flex-wrap:wrap;gap:10px;">
                                            <div style="flex:1;">
                                                <div style="font-weight:600;font-size:0.92rem;">"Multilingual E5 Small (126 MB · বাংলা + EN)"</div>
                                                <div style="font-size:0.8rem;color:var(--ink-muted);">
                                                    {if st.embedding_model_ready {
                                                        "Ready ✓ — Hybrid FTS5 + semantic vector search active."
                                                    } else {
                                                        "Optional: FTS5 keyword search works immediately; download E5 (126 MB) for semantic RAG."
                                                    }}
                                                </div>
                                            </div>
                                            <div style="display:flex;gap:8px;flex-wrap:wrap;">
                                                <Show when=move || !st.embedding_model_ready>
                                                    <button
                                                        class="btn btn-sm btn-lilac"
                                                        on:click=move |_| {
                                                            set_download_status.set(Some((false, "Downloading Multilingual E5 Small (126 MB)…".into())));
                                                            wasm_bindgen_futures::spawn_local(async move {
                                                                match tauri_bridge::invoke::<_, String>(
                                                                    "download_model",
                                                                    &DlModelArg { model_id: "multilingual-e5-small-q8".into() },
                                                                ).await {
                                                                    Ok(msg) => set_download_status.set(Some((false, msg))),
                                                                    Err(e) => set_download_status.set(Some((true, format!("Error: {e}")))),
                                                                }
                                                                refresh_kb_stats();
                                                            });
                                                        }
                                                    >"Download E5 Model"</button>
                                                </Show>
                                                <button
                                                    class="btn btn-sm btn-teal"
                                                    on:click=move |_| {
                                                        set_download_status.set(Some((false, "Rebuilding Knowledge Base index…".into())));
                                                        wasm_bindgen_futures::spawn_local(async move {
                                                            match tauri_bridge::invoke_empty::<KbStats>("rebuild_kb_index").await {
                                                                Ok(st) => {
                                                                    set_kb_stats.set(Some(st.clone()));
                                                                    set_download_status.set(Some((false, format!("Rebuilt KB index ({} chunks) ✓", st.total_chunks))));
                                                                }
                                                                Err(e) => set_download_status.set(Some((true, e))),
                                                            }
                                                        });
                                                    }
                                                >"Rebuild Index"</button>
                                            </div>
                                        </div>
                                    }
                                }}
                            </div>
                        }.into_any(),

                        "system" => view! {
                            <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                    <input type="checkbox" prop:checked=move || state.get().prefs.quiet_startup on:change=move |e| { let mut p = state.get().prefs; p.quiet_startup = event_target_checked(&e); save_prefs(p); } />
                                    "Quiet startup (launch minimized to tray + Flow Bar)"
                                </label>
                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                    <input type="checkbox" prop:checked=move || state.get().prefs.launch_at_login on:change=move |e| { let mut p = state.get().prefs; p.launch_at_login = event_target_checked(&e); save_prefs(p); } />
                                    "Launch Local Flow automatically at login"
                                </label>
                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                    <input type="checkbox" prop:checked=move || state.get().prefs.show_flow_bar_always on:change=move |e| { let mut p = state.get().prefs; p.show_flow_bar_always = event_target_checked(&e); save_prefs(p); } />
                                    "Show Flow Bar floating pill at all times"
                                </label>
                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                    <input type="checkbox" prop:checked=move || state.get().prefs.hide_in_screen_capture on:change=move |e| { let mut p = state.get().prefs; p.hide_in_screen_capture = event_target_checked(&e); save_prefs(p); } />
                                    "Hide Flow Bar & Scratchpad in screen capture"
                                </label>
                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                    <input type="checkbox" prop:checked=move || state.get().prefs.command_mode_enabled on:change=move |e| { let mut p = state.get().prefs; p.command_mode_enabled = event_target_checked(&e); save_prefs(p); } />
                                    "Enable Experimental Command Mode"
                                </label>
                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                    <input type="checkbox" prop:checked=move || state.get().prefs.notifications.reminders on:change=move |e| { let mut p = state.get().prefs; p.notifications.reminders = event_target_checked(&e); save_prefs(p); } />
                                    "Enable Desktop Action Item Reminder Notifications"
                                </label>
                                <div>
                                    <div class="stat-label">"Flow Bar Edge Dock"</div>
                                    <div class="segmented" style="margin-top:6px;">
                                        {[(DockEdge::Bottom, "Bottom"), (DockEdge::Left, "Left"), (DockEdge::Right, "Right")].into_iter().map(|(edge, lbl)| view! {
                                            <button
                                                class=move || if state.get().prefs.dock_edge == edge { "seg-btn active" } else { "seg-btn" }
                                                on:click=move |_| { let mut p = state.get().prefs; p.dock_edge = edge; save_prefs(p); }
                                            >{lbl}</button>
                                        }).collect_view()}
                                    </div>
                                </div>
                                <div style="display:flex;gap:8px;flex-wrap:wrap;">
                                    <button
                                        class="btn btn-sm btn-teal"
                                        on:click=move |_| {
                                            wasm_bindgen_futures::spawn_local(async {
                                                let _ = tauri_bridge::invoke_empty::<()>("show_flow_bar").await;
                                            });
                                            set_download_status.set(Some((false, "Flow Bar shown.".into())));
                                        }
                                    >"Show Flow Bar now"</button>
                                    <button
                                        class="btn btn-sm"
                                        on:click=move |_| {
                                            wasm_bindgen_futures::spawn_local(async {
                                                let _ = tauri_bridge::invoke_empty::<()>("snooze_flow_bar_1h").await;
                                            });
                                            set_download_status.set(Some((false, "Flow Bar hidden for 1 hour.".into())));
                                        }
                                    >"Hide for 1 hour"</button>
                                </div>
                            </div>
                        }.into_any(),

                        "vibe" => view! {
                            <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                    <input type="checkbox" prop:checked=move || state.get().prefs.ide_variable_recognition on:change=move |e| { let mut p = state.get().prefs; p.ide_variable_recognition = event_target_checked(&e); save_prefs(p); } />
                                    "IDE Variable & Function Recognition (VS Code / Cursor / Windsurf)"
                                </label>
                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                    <input type="checkbox" prop:checked=move || state.get().prefs.ide_file_tagging on:change=move |e| { let mut p = state.get().prefs; p.ide_file_tagging = event_target_checked(&e); save_prefs(p); } />
                                    "Automatic Voice @File Tagging in AI Chat Panels"
                                </label>
                            </div>
                        }.into_any(),

                        "notetaker" => view! {
                            <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                    <input type="checkbox" prop:checked=move || state.get().prefs.triple_tap_notetaker on:change=move |e| { let mut p = state.get().prefs; p.triple_tap_notetaker = event_target_checked(&e); save_prefs(p); } />
                                    "Triple-tap dictation key to start Meeting Notetaker"
                                </label>
                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                    <input type="checkbox" prop:checked=move || state.get().prefs.live_transcript_enabled on:change=move |e| { let mut p = state.get().prefs; p.live_transcript_enabled = event_target_checked(&e); save_prefs(p); } />
                                    "Show live transcript during meetings"
                                </label>
                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                    <input type="checkbox" prop:checked=move || state.get().prefs.auto_detect_meetings on:change=move |e| { let mut p = state.get().prefs; p.auto_detect_meetings = event_target_checked(&e); save_prefs(p); } />
                                    "Auto-detect active calls (Zoom, Meet, Teams)"
                                </label>
                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;">
                                    <input type="checkbox" prop:checked=move || state.get().prefs.auto_open_summary on:change=move |e| { let mut p = state.get().prefs; p.auto_open_summary = event_target_checked(&e); save_prefs(p); } />
                                    "Auto-open summary when meeting recording stops"
                                </label>
                                <div>
                                    <div class="stat-label">"Default Capture Source"</div>
                                    <div class="segmented" style="margin-top:6px;">
                                        {[
                                            (NotetakerCaptureSource::MicAndSystem, "Mic + System"),
                                            (NotetakerCaptureSource::SystemOnly, "System Only"),
                                            (NotetakerCaptureSource::MicOnly, "Mic Only"),
                                        ].into_iter().map(|(src, lbl)| view! {
                                            <button
                                                class=move || if state.get().prefs.notetaker_capture_source == src { "seg-btn active" } else { "seg-btn" }
                                                on:click=move |_| { let mut p = state.get().prefs; p.notetaker_capture_source = src; save_prefs(p); }
                                            >{lbl}</button>
                                        }).collect_view()}
                                    </div>
                                </div>
                            </div>
                        }.into_any(),

                        "mcp" => view! {
                            <div class="card" style="display:flex;flex-direction:column;gap:14px;">
                                <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:8px;">
                                    <div style="display:flex;align-items:center;gap:8px;">
                                        <IconPlug size=16 />
                                        <span style="font-weight:600;font-size:1.02rem;">"Local MCP Server (Opt-in)"</span>
                                        <span class="mono-badge">"Preview · v0.4.1"</span>
                                    </div>
                                </div>

                                <div style="padding:10px 12px;border-radius:10px;border:1px solid rgba(245,158,11,0.45);background:rgba(245,158,11,0.08);font-size:0.84rem;line-height:1.45;">
                                    <strong>"Important: "</strong>
                                    "v0.4.1 activates the live HTTP listener — meetings, folders, and todos only, zero raw dictations. You can pre-configure your port, bearer token, and client configs now."
                                </div>

                                <label style="display:flex;align-items:center;gap:8px;cursor:pointer;font-weight:600;">
                                    <input
                                        type="checkbox"
                                        prop:checked=move || state.get().prefs.mcp_enabled
                                        on:change=move |e| {
                                            let mut p = state.get().prefs;
                                            p.mcp_enabled = event_target_checked(&e);
                                            save_prefs(p);
                                        }
                                    />
                                    "Enable local-only MCP integration (127.0.0.1)"
                                </label>

                                <div class="grid-2">
                                    <div>
                                        <div class="stat-label">"Local Port"</div>
                                        <input
                                            class="input"
                                            type="number"
                                            min="1024"
                                            max="65535"
                                            style="margin-top:6px;width:100%;"
                                            prop:value=move || format!("{}", state.get().prefs.mcp_port)
                                            on:change=move |e| {
                                                if let Ok(port) = event_target_value(&e).parse::<u16>() {
                                                    if port >= 1024 {
                                                        let mut p = state.get().prefs;
                                                        p.mcp_port = port;
                                                        save_prefs(p);
                                                    }
                                                }
                                            }
                                        />
                                    </div>
                                    <div>
                                        <div class="stat-label">"Bearer Token"</div>
                                        <div style="display:flex;gap:6px;margin-top:6px;">
                                            <input
                                                class="input"
                                                style="flex:1;font-family:var(--font-mono);font-size:0.78rem;"
                                                readonly=true
                                                type=move || if mcp_token_visible.get() { "text" } else { "password" }
                                                prop:value=move || state.get().prefs.mcp_token.unwrap_or_else(|| "Not generated yet".into())
                                            />
                                            <button class="btn btn-sm" on:click=move |_| set_mcp_token_visible.update(|v| *v = !*v)>
                                                {move || if mcp_token_visible.get() { "Hide" } else { "Show" }}
                                            </button>
                                            <button
                                                class="btn btn-sm"
                                                on:click=move |_| {
                                                    if let Some(tok) = state.get().prefs.mcp_token {
                                                        copy_str(tok, "Copied MCP bearer token ✓");
                                                    }
                                                }
                                            ><IconCopy size=12 /></button>
                                            <button
                                                class="btn btn-sm btn-teal"
                                                on:click=move |_| {
                                                    wasm_bindgen_futures::spawn_local(async move {
                                                        match tauri_bridge::invoke_empty::<String>("regenerate_mcp_token").await {
                                                            Ok(new_tok) => {
                                                                let mut p = state.get_untracked().prefs;
                                                                p.mcp_token = Some(new_tok);
                                                                save_prefs(p);
                                                                set_download_status.set(Some((false, "Regenerated MCP bearer token ✓".into())));
                                                            }
                                                            Err(err) => {
                                                                set_download_status.set(Some((true, format!("Token regeneration failed: {err}"))));
                                                            }
                                                        }
                                                    });
                                                }
                                            >"Regenerate"</button>
                                        </div>
                                    </div>
                                </div>

                                // Ready-to-copy connector snippets for Claude Desktop, Gemini CLI, and Cursor
                                {move || {
                                    let port = state.get().prefs.mcp_port;
                                    let tok = state.get().prefs.mcp_token.unwrap_or_else(|| "<YOUR_MCP_TOKEN>".into());
                                    let claude_json = format!(
                                        "{{\n  \"mcpServers\": {{\n    \"local-flow\": {{\n      \"url\": \"http://127.0.0.1:{port}/mcp\",\n      \"headers\": {{ \"Authorization\": \"Bearer {tok}\" }}\n    }}\n  }}\n}}"
                                    );
                                    let gemini_cli = format!(
                                        "gemini mcp add --transport http local-flow http://127.0.0.1:{port}/mcp --header \"Authorization: Bearer {tok}\""
                                    );
                                    let cursor_json = format!(
                                        "{{\n  \"mcpServers\": {{\n    \"local-flow\": {{\n      \"url\": \"http://127.0.0.1:{port}/mcp\",\n      \"headers\": {{ \"Authorization\": \"Bearer {tok}\" }}\n    }}\n  }}\n}}"
                                    );
                                    let claude_copy = claude_json.clone();
                                    let gemini_copy = gemini_cli.clone();
                                    let cursor_copy = cursor_json.clone();
                                    view! {
                                        <div style="display:flex;flex-direction:column;gap:10px;">
                                            <div class="card-stone" style="padding:10px 12px;">
                                                <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:6px;">
                                                    <span class="stat-label">"Claude Desktop (claude_desktop_config.json)"</span>
                                                    <button class="btn btn-sm" on:click=move |_| copy_str(claude_copy.clone(), "Copied Claude Desktop config ✓")>
                                                        <IconCopy size=12 /> " Copy JSON"
                                                    </button>
                                                </div>
                                                <pre style="margin:0;font-family:var(--font-mono);font-size:0.75rem;overflow-x:auto;white-space:pre;">{claude_json}</pre>
                                            </div>
                                            <div class="card-stone" style="padding:10px 12px;">
                                                <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:6px;">
                                                    <span class="stat-label">"Gemini CLI"</span>
                                                    <button class="btn btn-sm" on:click=move |_| copy_str(gemini_copy.clone(), "Copied Gemini CLI command ✓")>
                                                        <IconCopy size=12 /> " Copy CLI"
                                                    </button>
                                                </div>
                                                <pre style="margin:0;font-family:var(--font-mono);font-size:0.75rem;overflow-x:auto;white-space:pre-wrap;word-break:break-all;">{gemini_cli}</pre>
                                            </div>
                                            <div class="card-stone" style="padding:10px 12px;">
                                                <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:6px;">
                                                    <span class="stat-label">"Cursor (.cursor/mcp.json)"</span>
                                                    <button class="btn btn-sm" on:click=move |_| copy_str(cursor_copy.clone(), "Copied Cursor MCP config ✓")>
                                                        <IconCopy size=12 /> " Copy JSON"
                                                    </button>
                                                </div>
                                                <pre style="margin:0;font-family:var(--font-mono);font-size:0.75rem;overflow-x:auto;white-space:pre;">{cursor_json}</pre>
                                            </div>
                                        </div>
                                    }
                                }}
                            </div>
                        }.into_any(),

                        "privacy" => view! {
                            <div class="card" style="display:flex;flex-direction:column;gap:16px;">
                                <div style="display:flex;align-items:center;gap:8px;font-weight:600;font-size:1rem;">
                                    <IconShield size=16 />
                                    <span>"Data, Privacy & Local Backup"</span>
                                </div>

                                <div>
                                    <div class="stat-label">"Local History Retention"</div>
                                    <div class="segmented" style="margin-top:6px;">
                                        {[
                                            (LocalDataPolicy::StoreNormally, "Store Locally"),
                                            (LocalDataPolicy::Keep24Hours, "24 Hours"),
                                            (LocalDataPolicy::NeverStore, "Never Store"),
                                        ].into_iter().map(|(pol, lbl)| view! {
                                            <button
                                                class=move || if state.get().prefs.local_data_policy == pol { "seg-btn active" } else { "seg-btn" }
                                                on:click=move |_| { let mut p = state.get().prefs; p.local_data_policy = pol; save_prefs(p); }
                                            >{lbl}</button>
                                        }).collect_view()}
                                    </div>
                                </div>

                                // App blocklist editor
                                <div class="card-stone" style="display:flex;flex-direction:column;gap:8px;padding:12px;">
                                    <div class="stat-label">"App Blocklist (never save history or audio)"</div>
                                    <div style="display:flex;gap:8px;flex-wrap:wrap;">
                                        <input
                                            class="input"
                                            style="flex:1;min-width:180px;"
                                            placeholder="e.g. 1Password, Signal, KeePass…"
                                            prop:value=new_block_app
                                            on:input=move |e| set_new_block_app.set(event_target_value(&e))
                                        />
                                        <button
                                            class="btn btn-sm btn-teal"
                                            on:click=move |_| {
                                                let app = new_block_app.get().trim().to_string();
                                                if app.is_empty() { return; }
                                                let mut p = state.get().prefs;
                                                if !p.app_blocklist.iter().any(|x| x.eq_ignore_ascii_case(&app)) {
                                                    p.app_blocklist.push(app);
                                                    save_prefs(p);
                                                }
                                                set_new_block_app.set(String::new());
                                            }
                                        >"+ Block App"</button>
                                    </div>
                                    <div style="display:flex;gap:6px;flex-wrap:wrap;">
                                        {move || {
                                            let items = state.get().prefs.app_blocklist.clone();
                                            if items.is_empty() {
                                                view! { <span style="font-size:0.78rem;color:var(--ink-muted);">"No apps blocked yet. Password managers & OTP fields are always skipped automatically."</span> }.into_any()
                                            } else {
                                                view! {
                                                    <div style="display:flex;gap:6px;flex-wrap:wrap;">
                                                        {items.into_iter().map(|app| {
                                                            let rm = app.clone();
                                                            view! {
                                                                <span class="mono-badge" style="display:inline-flex;align-items:center;gap:5px;">
                                                                    <span>{app}</span>
                                                                    <button
                                                                        style="background:none;border:none;color:inherit;cursor:pointer;padding:0;display:inline-flex;"
                                                                        aria-label="Remove blocked app"
                                                                        on:click=move |_| {
                                                                            let mut p = state.get().prefs;
                                                                            p.app_blocklist.retain(|x| x != &rm);
                                                                            save_prefs(p);
                                                                        }
                                                                    ><IconClose size=10 /></button>
                                                                </span>
                                                            }
                                                        }).collect_view()}
                                                    </div>
                                                }.into_any()
                                            }
                                        }}
                                    </div>
                                </div>

                                <div class="grid-2">
                                    <label style="display:flex;align-items:center;gap:8px;cursor:pointer;font-size:0.88rem;">
                                        <input
                                            type="checkbox"
                                            prop:checked=move || state.get().prefs.auto_add_dictionary_suggestions
                                            on:change=move |e| {
                                                let mut p = state.get().prefs;
                                                p.auto_add_dictionary_suggestions = event_target_checked(&e);
                                                save_prefs(p);
                                            }
                                        />
                                        "Auto-learn Dictionary Suggestions from repeated edits (opt-in)"
                                    </label>
                                    <div>
                                        <div class="stat-label">"Your Typing Baseline Speed (WPM)"</div>
                                        <input
                                            class="input"
                                            type="number"
                                            min="10"
                                            max="200"
                                            style="margin-top:6px;width:140px;"
                                            prop:value=move || format!("{}", state.get().prefs.typing_baseline_wpm)
                                            on:change=move |e| {
                                                if let Ok(wpm) = event_target_value(&e).parse::<u32>() {
                                                    let mut p = state.get().prefs;
                                                    p.typing_baseline_wpm = wpm.clamp(10, 200);
                                                    save_prefs(p);
                                                }
                                            }
                                        />
                                    </div>
                                </div>

                                // ZIP Backup Export/Import showing REAL errors!
                                <div class="card-stone" style="display:flex;flex-direction:column;gap:8px;padding:12px;">
                                    <div class="stat-label">"Encrypted / Redacted Local ZIP Backup (API keys stripped)"</div>
                                    <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;">
                                        <input class="input" style="flex:1;min-width:220px;max-width:360px;" prop:value=backup_path on:input=move |e| set_backup_path.set(event_target_value(&e)) />
                                        <button
                                            class="btn btn-teal btn-sm"
                                            on:click=move |_| {
                                                let p = backup_path.get();
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    match tauri_bridge::invoke::<_, ()>("export_backup_zip", &BackupPathArg { path: p }).await {
                                                        Ok(_) => set_download_status.set(Some((false, "Exported ZIP backup ✓".into()))),
                                                        Err(err) => set_download_status.set(Some((true, format!("Export failed: {err}")))),
                                                    }
                                                });
                                            }
                                        >"Export ZIP Backup"</button>
                                        <button
                                            class="btn btn-sm"
                                            on:click=move |_| {
                                                let p = backup_path.get();
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    match tauri_bridge::invoke::<_, ()>("import_backup_zip", &BackupPathArg { path: p }).await {
                                                        Ok(_) => set_download_status.set(Some((false, "Imported ZIP backup ✓".into()))),
                                                        Err(err) => set_download_status.set(Some((true, format!("Import failed: {err}")))),
                                                    }
                                                });
                                            }
                                        >"Import ZIP Backup"</button>
                                    </div>
                                </div>
                            </div>
                        }.into_any(),

                        "android" => view! {
                            <div style="display:flex;flex-direction:column;gap:14px;">
                                <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                                    <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;">
                                        <div style="font-weight:600;">"Android App Permissions"</div>
                                        <button class="btn btn-sm" on:click=move |_| refresh_android_perms()>"Refresh Status"</button>
                                    </div>
                                    <p style="margin:0;color:var(--ink-muted);font-size:0.86rem;line-height:1.5;">
                                        "Allow only the permissions you want to use. Dictation and Video/Audio Notes work locally inside the app with Microphone permission alone."
                                    </p>
                                    <div class="history-row" style="padding:10px 14px;gap:10px;flex-wrap:wrap;">
                                        <div>
                                            <div style="font-weight:600;font-size:0.9rem;">"Microphone (Voice Dictation & Notes)"</div>
                                            <div style="font-size:0.78rem;color:var(--ink-muted);">
                                                {move || if android_perms.get().mic { "Granted" } else { "Not yet allowed" }}
                                            </div>
                                        </div>
                                        <button
                                            class="btn btn-sm btn-teal"
                                            on:click=move |_| {
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    if let Ok(st) = tauri_bridge::invoke_empty::<AndroidPermissionStatus>(
                                                        "request_android_runtime_permissions",
                                                    ).await {
                                                        set_android_perms.set(st);
                                                    }
                                                });
                                            }
                                        >
                                            {move || if android_perms.get().mic { "Allowed ✓" } else { "Allow Now" }}
                                        </button>
                                    </div>
                                    <div class="history-row" style="padding:10px 14px;gap:10px;flex-wrap:wrap;">
                                        <div>
                                            <div style="font-weight:600;font-size:0.9rem;">"Display Over Other Apps (Optional Floating Bubble)"</div>
                                            <div style="font-size:0.78rem;color:var(--ink-muted);">
                                                {move || if android_perms.get().overlay { "Allowed" } else { "Optional — tap to grant" }}
                                            </div>
                                        </div>
                                        <button
                                            class="btn btn-sm btn-lilac"
                                            on:click=move |_| {
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let _ = tauri_bridge::invoke::<_, ()>(
                                                        "open_android_permission_settings",
                                                        &AndroidPermTargetArg { target: Some("overlay".into()) },
                                                    ).await;
                                                });
                                            }
                                        >
                                            {move || if android_perms.get().overlay { "Configure" } else { "Allow Overlay" }}
                                        </button>
                                    </div>
                                    <div style="display:flex;gap:8px;flex-wrap:wrap;">
                                        <button
                                            class="btn btn-sm"
                                            on:click=move |_| {
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let _ = tauri_bridge::invoke::<_, ()>(
                                                        "open_android_permission_settings",
                                                        &AndroidPermTargetArg { target: Some("ime".into()) },
                                                    ).await;
                                                });
                                            }
                                        >"Voice Keyboard Settings"</button>
                                        <button
                                            class="btn btn-sm"
                                            on:click=move |_| {
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let _ = tauri_bridge::invoke::<_, ()>(
                                                        "open_android_permission_settings",
                                                        &AndroidPermTargetArg { target: Some("app_info".into()) },
                                                    ).await;
                                                });
                                            }
                                        >"Open System App Settings"</button>
                                    </div>
                                </div>
                                <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                                    <label style="display:flex;align-items:center;gap:8px;">
                                        <input type="checkbox" prop:checked=move || state.get().prefs.android_bubble_enabled on:change=move |e| {
                                            let checked = event_target_checked(&e);
                                            let mut p = state.get().prefs;
                                            p.android_bubble_enabled = checked;
                                            save_prefs(p);
                                            wasm_bindgen_futures::spawn_local(async move {
                                                let _ = tauri_bridge::invoke::<_, ()>("set_android_overlay_bubble", &AndroidBubbleArg { enabled: checked }).await;
                                            });
                                        } />
                                        "Show Floating Flow Bubble (requires Display Over Other Apps permission)"
                                    </label>
                                    <label style="display:flex;align-items:center;gap:8px;">
                                        <input type="checkbox" prop:checked=move || state.get().prefs.android_shake_to_wake on:change=move |e| { let mut p = state.get().prefs; p.android_shake_to_wake = event_target_checked(&e); save_prefs(p); } />
                                        "Shake twice within 1.2s to wake snoozed Flow Bubble"
                                    </label>
                                    <label style="display:flex;align-items:center;gap:8px;">
                                        <input type="checkbox" prop:checked=move || state.get().prefs.android_ime_fallback_enabled on:change=move |e| { let mut p = state.get().prefs; p.android_ime_fallback_enabled = event_target_checked(&e); save_prefs(p); } />
                                        "Enable Local Flow Voice Keyboard (IME)"
                                    </label>
                                </div>
                            </div>
                        }.into_any(),

                        _ => view! { <div></div> }.into_any(),
                    }}
                </div>
            </div>
        </div>
    }
}
