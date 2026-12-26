use crate::components::icons::IconFolder;
use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{
    AsrProviderConfig, LlmProviderConfig, ModelCatalogEntry, ModelKind, SharedAppState, UserPrefs,
};
use serde::Serialize;

#[derive(Serialize)]
struct DownloadModelArg {
    model_id: String,
}

#[derive(Serialize)]
struct ModelIdArg {
    model_id: String,
}

#[derive(Serialize)]
struct UpdatePrefsArg {
    prefs: UserPrefs,
}

fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / (1024.0 * 1024.0))
}

fn display_size_mb(m: &ModelCatalogEntry) -> u64 {
    match m.id.as_str() {
        "bangla-whisper-small-q5" => 175,
        "bangla-whisper-medium-q5" => 539,
        "bangla-whisper-medium-q6_k" => 610,
        "bangla-whisper-medium-q8_0" => 786,
        _ => m.size_mb,
    }
}

fn is_model_row_active(
    kind: ModelKind,
    installed: bool,
    model_id: &str,
    active_asr_id: Option<&str>,
    active_llm_id: Option<&str>,
) -> bool {
    if !installed {
        return false;
    }
    match kind {
        ModelKind::AsrWhisper => active_asr_id == Some(model_id),
        ModelKind::LlmGguf => active_llm_id == Some(model_id),
        ModelKind::VadSilero | ModelKind::Embedding => true,
    }
}

/// Offline model manager: real byte-accurate progress, resume, cancel, delete.
#[component]
pub fn ModelManager(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let (models, set_models) = signal::<Vec<ModelCatalogEntry>>(Vec::new());
    let (notice, set_notice) = signal::<Option<String>>(None);
    let (folder, set_folder) = signal(String::new());
    let (last_terminal, set_last_terminal) = signal::<Option<String>>(None);

    let refresh = move || {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(list) =
                tauri_bridge::invoke_empty::<Vec<ModelCatalogEntry>>("list_models").await
            {
                set_models.set(list);
            }
        });
    };

    Effect::new(move |_| {
        refresh();
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(path) = tauri_bridge::invoke_empty::<String>("models_directory").await {
                set_folder.set(path);
            }
        });
    });

    // React cleanly to host-broadcast download status changes even across tab navigation.
    Effect::new(move |_| {
        if let Some(dl) = state.get().active_download {
            let key = format!("{}:{}", dl.model_id, dl.status);
            if matches!(dl.status.as_str(), "completed" | "cancelled" | "error")
                && last_terminal.get_untracked().as_deref() != Some(key.as_str())
            {
                set_last_terminal.set(Some(key));
                match dl.status.as_str() {
                    "completed" => {
                        set_notice.set(Some(format!("✓ {} installed and ready.", dl.model_id)))
                    }
                    "cancelled" => set_notice.set(Some(format!(
                        "Paused {} — click Resume anytime.",
                        dl.model_id
                    ))),
                    "error" => set_notice.set(Some(format!(
                        "⚠ {}",
                        dl.error.unwrap_or_else(|| "Download failed".into())
                    ))),
                    _ => {}
                }
                refresh();
            }
        }
    });

    let start_download = move |id: String| {
        set_notice.set(Some(format!("Starting download for {id}…")));
        wasm_bindgen_futures::spawn_local(async move {
            let res = tauri_bridge::invoke::<_, String>(
                "download_model",
                &DownloadModelArg {
                    model_id: id.clone(),
                },
            )
            .await;
            if let Err(e) = res {
                set_notice.set(Some(format!("⚠ {e}")));
            }
            refresh();
        });
    };

    let cancel_download = move |id: String| {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = tauri_bridge::invoke::<_, ()>(
                "cancel_model_download",
                &ModelIdArg { model_id: id },
            )
            .await;
        });
    };

    let remove = move |id: String| {
        wasm_bindgen_futures::spawn_local(async move {
            if let Err(e) =
                tauri_bridge::invoke::<_, ()>("remove_model", &ModelIdArg { model_id: id }).await
            {
                set_notice.set(Some(format!("⚠ {e}")));
            }
            refresh();
        });
    };

    let activate = move |id: String, kind: ModelKind| {
        let mut p = state.get().prefs;
        match kind {
            ModelKind::AsrWhisper => {
                p.asr_provider = AsrProviderConfig::LocalWhisper {
                    model_id: id.clone(),
                    use_gpu: true,
                };
                set_notice.set(Some(format!("Activated Voice model '{id}' ✓")));
            }
            ModelKind::LlmGguf => {
                p.llm_provider = LlmProviderConfig::LocalLlamaCpp {
                    model_id: id.clone(),
                };
                let profile_id = match id.as_str() {
                    "qwen3-1.7b-instruct-q4" => Some("local-qwen3-1.7b".to_string()),
                    "gemma-3-4b-it-q4" => Some("local-gemma3-4b".to_string()),
                    "qwen2.5-1.5b-instruct-q4" => Some("local-qwen-1.5b".to_string()),
                    "qwen2.5-3b-instruct-q4" => Some("local-qwen-3b".to_string()),
                    _ => p.ai_profiles.iter().find_map(|prof| {
                        matches!(&prof.provider, LlmProviderConfig::LocalLlamaCpp { model_id } if model_id == &id)
                            .then(|| prof.id.clone())
                    }),
                };
                if let Some(pid) = profile_id {
                    p.summarizer_ai_profile_id = Some(pid);
                }
                set_notice.set(Some(format!("Activated Offline AI model '{id}' ✓")));
            }
            ModelKind::VadSilero | ModelKind::Embedding => {
                set_notice.set(Some(
                    "Model is active automatically once downloaded ✓".into(),
                ));
                return;
            }
        }
        wasm_bindgen_futures::spawn_local(async move {
            let _ =
                tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
        });
    };

    let active_asr_id = move || match state.get().prefs.asr_provider {
        AsrProviderConfig::LocalWhisper { model_id, .. } => Some(model_id),
        _ => None,
    };

    let active_llm_id = move || match state.get().prefs.llm_provider {
        LlmProviderConfig::LocalLlamaCpp { model_id } => Some(model_id),
        _ => None,
    };

    view! {
        <div class="card model-manager">
            <div class="model-manager-head">
                <div>
                    <div class="model-manager-title">"Offline speech & AI models"</div>
                    <div class="model-manager-sub">
                        "Downloaded once, transcribed 100% on-device. Free, private, no API key."
                    </div>
                </div>
                <div class="model-manager-tools">
                    <button class="btn btn-sm btn-ghost" on:click=move |_| refresh()>"Refresh"</button>
                    <button
                        class="btn btn-sm btn-ghost"
                        title="Open the folder where models are stored"
                        on:click=move |_| {
                            wasm_bindgen_futures::spawn_local(async {
                                let _ = tauri_bridge::invoke_empty::<()>("open_models_folder").await;
                            });
                        }
                    >
                        <span class="btn-icon"><IconFolder size=14 /></span>
                        <span>"Open folder"</span>
                    </button>
                </div>
            </div>

            // Featured Apache-2.0 Bangla Whisper Medium highlight banner
            <div class="card-stone" style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;padding:12px 14px;border:1px solid rgba(44,140,127,0.35);">
                <div style="min-width:0;flex:1;">
                    <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;">
                        <span class="model-chip chip-active">"Featured · বাংলা + EN"</span>
                        <span class="model-chip">"Apache-2.0 · SayedShaun"</span>
                    </div>
                    <div style="font-weight:600;margin-top:4px;">"Bangla Whisper Medium (Q6_K · 610 MB  /  Q8_0 · 786 MB)"</div>
                    <div style="font-size:0.8rem;color:var(--ink-muted);margin-top:2px;">
                        "Best accuracy-per-byte for natural বাংলা, Banglish & English mixed speech completely offline."
                    </div>
                </div>
                <div style="display:flex;gap:6px;flex-wrap:wrap;">
                    <button
                        class="btn btn-sm btn-teal"
                        on:click=move |_| start_download("bangla-whisper-medium-q6_k".to_string())
                    >
                        "Get Q6_K (610 MB)"
                    </button>
                    <button
                        class="btn btn-sm"
                        on:click=move |_| start_download("bangla-whisper-medium-q8_0".to_string())
                    >
                        "Get Q8_0 (786 MB)"
                    </button>
                </div>
            </div>

            <Show when=move || !folder.get().is_empty()>
                <div class="model-path" title=move || folder.get()>{move || folder.get()}</div>
            </Show>

            <Show when=move || notice.get().is_some()>
                <div class="model-notice">{move || notice.get().unwrap_or_default()}</div>
            </Show>

            <div class="model-list">
                <For
                    each=move || models.get()
                    key=move |m| {
                        let asr_on = active_asr_id().as_deref() == Some(m.id.as_str());
                        let llm_on = active_llm_id().as_deref() == Some(m.id.as_str());
                        format!("{}:{}:{}:{}:{}", m.id, m.installed, m.partial_bytes, asr_on, llm_on)
                    }
                    children=move |m| {
                        let id_dl = m.id.clone();
                        let id_cancel = m.id.clone();
                        let id_use = m.id.clone();
                        let id_del = m.id.clone();
                        let model_id = m.id.clone();
                        let id_a = m.id.clone();
                        let name_a = m.name.clone();
                        let desc_a = m.description.clone();
                        let id_b = m.id.clone();
                        let kind = m.kind;
                        let installed = m.installed;
                        let reco = m.recommended || m.id == "bangla-whisper-medium-q6_k";
                        let partial = m.partial_bytes;
                        let size_mb = display_size_mb(&m);
                        let size_bytes = size_mb.max(1) * 1024 * 1024;
                        let is_sayed_bn = m.id == "bangla-whisper-medium-q6_k" || m.id == "bangla-whisper-medium-q8_0";
                        let lang_badge = match kind {
                            ModelKind::AsrWhisper => {
                                if model_id.contains("bangla") {
                                    Some(("বাংলা + EN", "chip-active"))
                                } else if model_id.ends_with(".en") || model_id.contains(".en-") {
                                    Some(("English", ""))
                                } else {
                                    Some(("বাংলা + 99 Langs", ""))
                                }
                            }
                            ModelKind::LlmGguf => {
                                if model_id.starts_with("qwen3") || model_id.starts_with("gemma-3") {
                                    Some(("বাংলা + EN AI", "chip-active"))
                                } else {
                                    Some(("Local AI", ""))
                                }
                            }
                            ModelKind::VadSilero => Some(("VAD Engine", "")),
                            ModelKind::Embedding => Some(("বাংলা + EN KB", "chip-active")),
                        };
                        let kind_label = match kind {
                            ModelKind::AsrWhisper => "Speech",
                            ModelKind::VadSilero => "VAD",
                            ModelKind::LlmGguf => "AI",
                            ModelKind::Embedding => "KB Embed",
                        };
                        view! {
                            <div class=move || {
                                let asr = active_asr_id();
                                let llm = active_llm_id();
                                let is_active = is_model_row_active(
                                    kind,
                                    installed,
                                    model_id.as_str(),
                                    asr.as_deref(),
                                    llm.as_deref(),
                                );
                                if is_active {
                                    "model-row is-active"
                                } else {
                                    "model-row"
                                }
                            }>
                                <div class="model-row-main">
                                    <div class="model-name">
                                        {name_a.clone()}
                                        <span class="model-chip">{kind_label}</span>
                                        <span class="model-chip">{format!("{} MB", size_mb)}</span>
                                        {lang_badge.map(|(txt, cls)| {
                                            let full_cls = if cls.is_empty() { "model-chip".to_string() } else { format!("model-chip {cls}") };
                                            view! { <span class=full_cls>{txt}</span> }
                                        })}
                                        {if is_sayed_bn {
                                            view! { <span class="model-chip">"Apache-2.0"</span> }.into_any()
                                        } else {
                                            view! { <span></span> }.into_any()
                                        }}
                                        {if reco {
                                            view! { <span class="model-chip chip-reco">"Recommended"</span> }.into_any()
                                        } else {
                                            view! { <span></span> }.into_any()
                                        }}
                                    </div>
                                    <div class="model-desc">{desc_a.clone()}</div>

                                    {move || {
                                        let dl = state.get().active_download.filter(|d| d.model_id == id_a && d.status == "downloading");
                                        if let Some(dl) = dl {
                                            if dl.total_bytes > 0 {
                                                let pct = (dl.downloaded_bytes as f64 / dl.total_bytes as f64 * 100.0).min(100.0);
                                                view! {
                                                    <div class="model-progress">
                                                        <div class="model-progress-track">
                                                            <div class="model-progress-fill" style=format!("width:{pct:.1}%")></div>
                                                        </div>
                                                        <span class="model-progress-label">
                                                            {format!("{} / {} MB  ·  {pct:.0}%", mb(dl.downloaded_bytes), mb(dl.total_bytes))}
                                                        </span>
                                                    </div>
                                                }.into_any()
                                            } else {
                                                view! {
                                                    <div class="model-progress">
                                                        <div class="model-progress-track">
                                                            <div class="model-progress-fill indeterminate"></div>
                                                        </div>
                                                        <span class="model-progress-label">"Connecting…"</span>
                                                    </div>
                                                }.into_any()
                                            }
                                        } else if partial > 0 && !installed {
                                            let pct = (partial as f64 / size_bytes as f64 * 100.0).min(100.0);
                                            view! {
                                                <div class="model-progress">
                                                    <div class="model-progress-track">
                                                        <div class="model-progress-fill paused" style=format!("width:{pct:.1}%")></div>
                                                    </div>
                                                    <span class="model-progress-label">
                                                        {format!("Paused at {} MB — resumes where it stopped", mb(partial))}
                                                    </span>
                                                </div>
                                            }.into_any()
                                        } else {
                                            view! { <span></span> }.into_any()
                                        }
                                    }}
                                </div>

                                <div class="model-row-actions">
                                    {move || {
                                        let is_busy = state.get().active_download.as_ref().is_some_and(|d| d.model_id == id_b && d.status == "downloading");
                                        if installed {
                                            let asr = active_asr_id();
                                            let llm = active_llm_id();
                                            let is_active = is_model_row_active(
                                                kind,
                                                installed,
                                                id_b.as_str(),
                                                asr.as_deref(),
                                                llm.as_deref(),
                                            );
                                            if is_active {
                                                let badge_text = if matches!(kind, ModelKind::VadSilero | ModelKind::Embedding) {
                                                    "Ready ✓"
                                                } else {
                                                    "Active ✓"
                                                };
                                                view! {
                                                    <span class="model-chip chip-active">{badge_text}</span>
                                                    <button class="btn btn-sm btn-ghost" on:click={
                                                        let id = id_del.clone();
                                                        move |_| remove(id.clone())
                                                    }>"Delete"</button>
                                                }.into_any()
                                            } else {
                                                let use_label = match kind {
                                                    ModelKind::LlmGguf => "Use AI Model",
                                                    _ => "Use model",
                                                };
                                                view! {
                                                    <button class="btn btn-sm btn-teal" on:click={
                                                        let id = id_use.clone();
                                                        move |_| activate(id.clone(), kind)
                                                    }>{use_label}</button>
                                                    <button class="btn btn-sm btn-ghost" on:click={
                                                        let id = id_del.clone();
                                                        move |_| remove(id.clone())
                                                    }>"Delete"</button>
                                                }.into_any()
                                            }
                                        } else if is_busy {
                                            view! {
                                                <button class="btn btn-sm btn-ghost" on:click={
                                                    let id = id_cancel.clone();
                                                    move |_| cancel_download(id.clone())
                                                }>"Cancel"</button>
                                            }.into_any()
                                        } else {
                                            let label = if partial > 0 { "Resume" } else { "Download" };
                                            view! {
                                                <button class="btn btn-sm btn-lilac" on:click={
                                                    let id = id_dl.clone();
                                                    move |_| start_download(id.clone())
                                                }>{label}</button>
                                            }.into_any()
                                        }
                                    }}
                                </div>
                            </div>
                        }
                    }
                />
            </div>
        </div>
    }
}
