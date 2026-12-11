use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{
    AsrProviderConfig, DockEdge, LlmProviderConfig, LocalDataPolicy, ModelCatalogEntry,
    SharedAppState, ThemeMode, UserPrefs,
};
use serde::Serialize;

#[derive(Serialize)]
struct UpdatePrefsArg {
    prefs: UserPrefs,
}

#[derive(Serialize)]
struct DownloadModelArg {
    model_id: String,
}

#[derive(Serialize)]
struct BackupPathArg {
    path: String,
}

#[component]
pub fn HubSettingsView(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let (tab, set_tab) = signal("general");
    let (models, set_models) = signal::<Vec<ModelCatalogEntry>>(Vec::new());
    let (download_status, set_download_status) = signal::<Option<String>>(None);
    let (backup_path, set_backup_path) = signal("local_flow_backup.zip".to_string());

    // BYOK local form state
    let (byok_asr_endpoint, set_byok_asr_endpoint) =
        signal("https://api.groq.com/openai/v1".to_string());
    let (byok_asr_model, set_byok_asr_model) = signal("whisper-large-v3-turbo".to_string());
    let (byok_asr_key, set_byok_asr_key) = signal(String::new());

    let (byok_llm_endpoint, set_byok_llm_endpoint) =
        signal("https://api.groq.com/openai/v1".to_string());
    let (byok_llm_model, set_byok_llm_model) = signal("llama-3.3-70b-versatile".to_string());
    let (byok_llm_key, set_byok_llm_key) = signal(String::new());

    let refresh_models = move || {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(list) =
                tauri_bridge::invoke_empty::<Vec<ModelCatalogEntry>>("list_models").await
            {
                set_models.set(list);
            }
        });
    };

    Effect::new(move |_| {
        refresh_models();
    });

    let save_prefs = move |prefs: UserPrefs| {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs }).await;
        });
    };

    view! {
        <div class="page-container">
            <div>
                <h1 class="display-title">"App " <em>"Settings"</em></h1>
                <p style="margin:4px 0 0;color:var(--ink-muted);font-size:0.92rem;">
                    "Configure offline AI models, optional BYOK keys, shortcuts, Flow Bar, and local backups."
                </p>
            </div>

            <div class="segmented" style="flex-wrap:wrap;">
                {[
                    ("general", "General"),
                    ("models", "AI Engines & Models"),
                    ("system", "System & Flow Bar"),
                    ("vibe", "Vibe Coding"),
                    ("notetaker", "Notetaker"),
                    ("privacy", "Data & Backup"),
                    ("android", "Android"),
                ].into_iter().map(|(id, label)| view! {
                    <button
                        class=move || if tab.get() == id { "seg-btn active" } else { "seg-btn" }
                        on:click=move |_| set_tab.set(id)
                    >
                        {label}
                    </button>
                }).collect_view()}
            </div>

            {move || match tab.get() {
                "general" => view! {
                    <div class="card" style="display:flex;flex-direction:column;gap:14px;">
                        <div class="grid-2">
                            <div>
                                <div class="stat-label">"Display Name"</div>
                                <input
                                    class="input"
                                    style="margin-top:6px;"
                                    prop:value=move || state.get().prefs.display_name
                                    on:change=move |ev| {
                                        let mut p = state.get().prefs;
                                        p.display_name = event_target_value(&ev);
                                        save_prefs(p);
                                    }
                                />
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
                        </div>

                        <div>
                            <div class="stat-label">"Primary Languages (comma-separated ISO codes, e.g. en, bn, es)"</div>
                            <input
                                class="input"
                                style="margin-top:6px;"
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
                            "Play tactile chimes on start, stop, and paste"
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

                        <div>
                            <div class="stat-label" style="margin-bottom:8px;">"Desktop Global Shortcuts"</div>
                            <div class="grid-2">
                                <For
                                    each=move || state.get().prefs.shortcuts
                                    key=|s| format!("{:?}", s.action)
                                    children=|s| view! {
                                        <div class="history-row" style="padding:10px 14px;">
                                            <span style="font-size:0.88rem;font-weight:600;">{format!("{:?}", s.action)}</span>
                                            <span class="mono-badge">{s.label}</span>
                                        </div>
                                    }
                                />
                            </div>
                        </div>
                    </div>
                }.into_any(),

                "models" => view! {
                    <div style="display:flex;flex-direction:column;gap:14px;">
                        <div class="card" style="display:flex;flex-direction:column;gap:10px;">
                            <div style="font-weight:600;">"Offline Local Models (Free, Private, Zero API Keys)"</div>
                            <Show when=move || download_status.get().is_some()>
                                <div class="mono-badge">{move || download_status.get().unwrap_or_default()}</div>
                            </Show>
                            <For
                                each=move || models.get()
                                key=|m| m.id.clone()
                                children=move |m| {
                                    let mid = m.id.clone();
                                    let mid_use = m.id.clone();
                                    view! {
                                        <div class="history-row">
                                            <div>
                                                <div style="font-weight:600;">
                                                    {m.name.clone()}
                                                    <span class="mono-badge" style="margin-left:8px;">{format!("{} MB", m.size_mb)}</span>
                                                </div>
                                                <div style="font-size:0.84rem;color:var(--ink-muted);margin-top:2px;">{m.description.clone()}</div>
                                            </div>
                                            <div style="display:flex;gap:8px;align-items:center;">
                                                {if m.installed {
                                                    view! {
                                                        <button
                                                            class="btn btn-sm btn-teal"
                                                            on:click=move |_| {
                                                                let mut p = state.get().prefs;
                                                                p.asr_provider = AsrProviderConfig::LocalWhisper {
                                                                    model_id: mid_use.clone(),
                                                                    use_gpu: true,
                                                                };
                                                                save_prefs(p);
                                                                set_download_status.set(Some("Activated local Whisper model!".into()));
                                                            }
                                                        >
                                                            "Use Model ✓"
                                                        </button>
                                                    }.into_any()
                                                } else {
                                                    view! {
                                                        <button
                                                            class="btn btn-sm btn-lilac"
                                                            on:click=move |_| {
                                                                let id = mid.clone();
                                                                set_download_status.set(Some(format!("Downloading {id}…")));
                                                                wasm_bindgen_futures::spawn_local(async move {
                                                                    match tauri_bridge::invoke::<_, String>("download_model", &DownloadModelArg { model_id: id }).await {
                                                                        Ok(msg) => {
                                                                            set_download_status.set(Some(msg));
                                                                            refresh_models();
                                                                        }
                                                                        Err(e) => set_download_status.set(Some(e)),
                                                                    }
                                                                });
                                                            }
                                                        >
                                                            "Download"
                                                        </button>
                                                    }.into_any()
                                                }}
                                            </div>
                                        </div>
                                    }
                                }
                            />
                        </div>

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
                                    set_download_status.set(Some("Saved BYOK ASR provider!".into()));
                                }
                            >
                                "Activate BYOK ASR"
                            </button>
                        </div>

                        <div class="card" style="display:flex;flex-direction:column;gap:10px;">
                            <div style="font-weight:600;">"LLM Provider for Transforms, Command Mode & Summaries"</div>
                            <div class="grid-3">
                                <input class="input" placeholder="Endpoint (or Ollama)" prop:value=byok_llm_endpoint on:input=move |e| set_byok_llm_endpoint.set(event_target_value(&e)) />
                                <input class="input" placeholder="Model" prop:value=byok_llm_model on:input=move |e| set_byok_llm_model.set(event_target_value(&e)) />
                                <input class="input" type="password" placeholder="API Key (optional for Ollama)" prop:value=byok_llm_key on:input=move |e| set_byok_llm_key.set(event_target_value(&e)) />
                            </div>
                            <div style="display:flex;gap:8px;flex-wrap:wrap;">
                                <button
                                    class="btn btn-sm"
                                    on:click=move |_| {
                                        let mut p = state.get().prefs;
                                        p.llm_provider = LlmProviderConfig::DeterministicOnly;
                                        save_prefs(p);
                                    }
                                >"Deterministic Offline Only"</button>
                                <button
                                    class="btn btn-sm"
                                    on:click=move |_| {
                                        let mut p = state.get().prefs;
                                        p.llm_provider = LlmProviderConfig::LocalOllama {
                                            endpoint: "http://localhost:11434".into(),
                                            model: "qwen2.5:3b".into(),
                                        };
                                        save_prefs(p);
                                    }
                                >"Local Ollama (qwen2.5:3b)"</button>
                                <button
                                    class="btn btn-sm btn-lilac"
                                    on:click=move |_| {
                                        let mut p = state.get().prefs;
                                        p.llm_provider = LlmProviderConfig::ByokOpenAiCompatible {
                                            provider_name: "BYOK LLM".into(),
                                            endpoint: byok_llm_endpoint.get(),
                                            model: byok_llm_model.get(),
                                            api_key: byok_llm_key.get(),
                                        };
                                        save_prefs(p);
                                    }
                                >"Activate BYOK LLM"</button>
                            </div>
                        </div>
                    </div>
                }.into_any(),

                "system" => view! {
                    <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                        <label style="display:flex;align-items:center;gap:8px;">
                            <input type="checkbox" prop:checked=move || state.get().prefs.show_flow_bar_always on:change=move |e| { let mut p = state.get().prefs; p.show_flow_bar_always = event_target_checked(&e); save_prefs(p); } />
                            "Show Flow Bar floating pill at all times"
                        </label>
                        <label style="display:flex;align-items:center;gap:8px;">
                            <input type="checkbox" prop:checked=move || state.get().prefs.hide_in_screen_capture on:change=move |e| { let mut p = state.get().prefs; p.hide_in_screen_capture = event_target_checked(&e); save_prefs(p); } />
                            "Don't show Flow Bar & Notepad in screen capture (Windows DWM)"
                        </label>
                        <label style="display:flex;align-items:center;gap:8px;">
                            <input type="checkbox" prop:checked=move || state.get().prefs.command_mode_enabled on:change=move |e| { let mut p = state.get().prefs; p.command_mode_enabled = event_target_checked(&e); save_prefs(p); } />
                            "Enable Experimental Command Mode (Ctrl+Alt+Win)"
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
                    </div>
                }.into_any(),

                "vibe" => view! {
                    <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                        <label style="display:flex;align-items:center;gap:8px;">
                            <input type="checkbox" prop:checked=move || state.get().prefs.ide_variable_recognition on:change=move |e| { let mut p = state.get().prefs; p.ide_variable_recognition = event_target_checked(&e); save_prefs(p); } />
                            "IDE Variable & Function Recognition (VS Code / Cursor / Windsurf)"
                        </label>
                        <label style="display:flex;align-items:center;gap:8px;">
                            <input type="checkbox" prop:checked=move || state.get().prefs.ide_file_tagging on:change=move |e| { let mut p = state.get().prefs; p.ide_file_tagging = event_target_checked(&e); save_prefs(p); } />
                            "Automatic Voice @File Tagging in AI Chat Panels"
                        </label>
                    </div>
                }.into_any(),

                "notetaker" => view! {
                    <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                        <label style="display:flex;align-items:center;gap:8px;">
                            <input type="checkbox" prop:checked=move || state.get().prefs.triple_tap_notetaker on:change=move |e| { let mut p = state.get().prefs; p.triple_tap_notetaker = event_target_checked(&e); save_prefs(p); } />
                            "Triple-tap dictation key to start Meeting Notetaker"
                        </label>
                        <label style="display:flex;align-items:center;gap:8px;">
                            <input type="checkbox" prop:checked=move || state.get().prefs.live_transcript_enabled on:change=move |e| { let mut p = state.get().prefs; p.live_transcript_enabled = event_target_checked(&e); save_prefs(p); } />
                            "Show live transcript during meetings"
                        </label>
                    </div>
                }.into_any(),

                "privacy" => view! {
                    <div class="card" style="display:flex;flex-direction:column;gap:14px;">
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
                        <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;">
                            <input class="input" style="max-width:340px;" prop:value=backup_path on:input=move |e| set_backup_path.set(event_target_value(&e)) />
                            <button
                                class="btn btn-teal btn-sm"
                                on:click=move |_| {
                                    let p = backup_path.get();
                                    wasm_bindgen_futures::spawn_local(async move {
                                        let _ = tauri_bridge::invoke::<_, ()>("export_backup_zip", &BackupPathArg { path: p }).await;
                                        set_download_status.set(Some("Exported ZIP backup!".into()));
                                    });
                                }
                            >"Export ZIP Backup"</button>
                            <button
                                class="btn btn-sm"
                                on:click=move |_| {
                                    let p = backup_path.get();
                                    wasm_bindgen_futures::spawn_local(async move {
                                        let _ = tauri_bridge::invoke::<_, ()>("import_backup_zip", &BackupPathArg { path: p }).await;
                                        set_download_status.set(Some("Imported ZIP backup!".into()));
                                    });
                                }
                            >"Import ZIP Backup"</button>
                        </div>
                    </div>
                }.into_any(),

                _ => view! {
                    <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                        <label style="display:flex;align-items:center;gap:8px;">
                            <input type="checkbox" prop:checked=move || state.get().prefs.android_bubble_enabled on:change=move |e| { let mut p = state.get().prefs; p.android_bubble_enabled = event_target_checked(&e); save_prefs(p); } />
                            "Enable Floating Flow Bubble (Display Over Other Apps + AccessibilityService)"
                        </label>
                        <label style="display:flex;align-items:center;gap:8px;">
                            <input type="checkbox" prop:checked=move || state.get().prefs.android_shake_to_wake on:change=move |e| { let mut p = state.get().prefs; p.android_shake_to_wake = event_target_checked(&e); save_prefs(p); } />
                            "Shake twice within 1.2s to wake snoozed Flow Bubble"
                        </label>
                        <label style="display:flex;align-items:center;gap:8px;">
                            <input type="checkbox" prop:checked=move || state.get().prefs.android_ime_fallback_enabled on:change=move |e| { let mut p = state.get().prefs; p.android_ime_fallback_enabled = event_target_checked(&e); save_prefs(p); } />
                            "Enable Local Flow Voice Keyboard (IME) fallback"
                        </label>
                    </div>
                }.into_any(),
            }}
        </div>
    }
}
