use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{AsrProviderConfig, ModelCatalogEntry, SharedAppState, UserPrefs};
use serde::Serialize;
use std::collections::HashMap;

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

/// Offline model manager: real byte-accurate progress, resume, cancel, delete.
#[component]
pub fn ModelManager(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let (models, set_models) = signal::<Vec<ModelCatalogEntry>>(Vec::new());
    let (progress, set_progress) = signal::<HashMap<String, (u64, u64)>>(HashMap::new());
    let (busy, set_busy) = signal::<Vec<String>>(Vec::new());
    let (notice, set_notice) = signal::<Option<String>>(None);
    let (folder, set_folder) = signal(String::new());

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

    // Live progress events from the Rust downloader.
    tauri_bridge::listen_event("local-flow://model-progress", move |val| {
        let Some(id) = val
            .get("model_id")
            .and_then(|v| v.as_str())
            .map(str::to_string)
        else {
            return;
        };
        let done = val.get("downloaded").and_then(|v| v.as_u64()).unwrap_or(0);
        let total = val.get("total").and_then(|v| v.as_u64()).unwrap_or(0);
        let finished = val.get("done").and_then(|v| v.as_bool()).unwrap_or(false)
            || (total > 0 && done >= total);
        set_progress.update(|map| {
            if finished {
                map.remove(&id);
            } else {
                map.insert(id.clone(), (done, total));
            }
        });
        if finished {
            set_busy.update(|b| b.retain(|x| x != &id));
            refresh();
        }
    });

    let start_download = move |id: String| {
        set_busy.update(|b| {
            if !b.contains(&id) {
                b.push(id.clone());
            }
        });
        set_notice.set(Some(format!("Downloading {id}…")));
        wasm_bindgen_futures::spawn_local(async move {
            let res = tauri_bridge::invoke::<_, String>(
                "download_model",
                &DownloadModelArg {
                    model_id: id.clone(),
                },
            )
            .await;
            set_busy.update(|b| b.retain(|x| x != &id));
            set_progress.update(|m| {
                m.remove(&id);
            });
            match res {
                Ok(msg) => set_notice.set(Some(msg)),
                Err(e) => set_notice.set(Some(format!("⚠ {e}"))),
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
            let _ =
                tauri_bridge::invoke::<_, ()>("remove_model", &ModelIdArg { model_id: id }).await;
            refresh();
        });
    };

    let activate = move |id: String| {
        let mut p = state.get().prefs;
        p.asr_provider = AsrProviderConfig::LocalWhisper {
            model_id: id,
            use_gpu: true,
        };
        wasm_bindgen_futures::spawn_local(async move {
            let _ =
                tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
        });
        set_notice.set(Some("Activated local Whisper model ✓".into()));
    };

    let active_id = move || match state.get().prefs.asr_provider {
        AsrProviderConfig::LocalWhisper { model_id, .. } => Some(model_id),
        _ => None,
    };

    view! {
        <div class="card model-manager">
            <div class="model-manager-head">
                <div>
                    <div class="model-manager-title">"Offline speech models"</div>
                    <div class="model-manager-sub">
                        "Fetched once, then transcribed on-device. Free, private, no API key."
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
                        "Open folder"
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
                    key=|m| m.id.clone()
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
                        let installed = m.installed;
                        let reco = m.recommended;
                        let partial = m.partial_bytes;
                        let size_mb = m.size_mb;
                        let size_bytes = m.size_mb * 1024 * 1024;
                        view! {
                            <div class=move || {
                                if active_id().as_deref() == Some(model_id.as_str()) {
                                    "model-row is-active"
                                } else {
                                    "model-row"
                                }
                            }>
                                <div class="model-row-main">
                                    <div class="model-name">
                                        {name_a.clone()}
                                        <span class="model-chip">{format!("{} MB", size_mb)}</span>
                                        {if reco {
                                            view! { <span class="model-chip chip-reco">"Recommended"</span> }.into_any()
                                        } else {
                                            view! { <span></span> }.into_any()
                                        }}
                                    </div>
                                    <div class="model-desc">{desc_a.clone()}</div>

                                    {move || {
                                        let is_busy = busy.get().contains(&id_a);
                                        let p = progress.get().get(&id_a).copied();
                                        if let Some((done, total)) = p {
                                            let pct = if total > 0 {
                                                (done as f64 / total as f64 * 100.0).min(100.0)
                                            } else {
                                                0.0
                                            };
                                            view! {
                                                <div class="model-progress">
                                                    <div class="model-progress-track">
                                                        <div class="model-progress-fill" style=format!("width:{pct:.1}%")></div>
                                                    </div>
                                                    <span class="model-progress-label">
                                                        {format!("{} / {} MB  ·  {pct:.0}%", mb(done), mb(total))}
                                                    </span>
                                                </div>
                                            }.into_any()
                                        } else if is_busy {
                                            view! {
                                                <div class="model-progress">
                                                    <div class="model-progress-track">
                                                        <div class="model-progress-fill indeterminate"></div>
                                                    </div>
                                                    <span class="model-progress-label">"Connecting…"</span>
                                                </div>
                                            }.into_any()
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
                                        let is_busy = busy.get().contains(&id_b);
                                        if installed {
                                            if active_id().as_deref() == Some(id_b.as_str()) {
                                                view! {
                                                    <span class="model-chip chip-active">"Active ✓"</span>
                                                    <button class="btn btn-sm btn-ghost" on:click={
                                                        let id = id_del.clone();
                                                        move |_| remove(id.clone())
                                                    }>"Delete"</button>
                                                }.into_any()
                                            } else {
                                                view! {
                                                    <button class="btn btn-sm btn-teal" on:click={
                                                        let id = id_use.clone();
                                                        move |_| activate(id.clone())
                                                    }>"Use model"</button>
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
