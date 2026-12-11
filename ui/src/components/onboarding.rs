use crate::components::brand::FlowLogoMark;
use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{AsrProviderConfig, ModelCatalogEntry, SharedAppState, UserPrefs};
use serde::Serialize;

#[derive(Serialize)]
struct UpdatePrefsArg {
    prefs: UserPrefs,
}

#[derive(Serialize)]
struct DownloadModelArg {
    model_id: String,
}

#[component]
pub fn OnboardingView(state: ReadSignal<SharedAppState>, on_finish: Callback<()>) -> impl IntoView {
    let (step, set_step) = signal(0u8);
    let (models, set_models) = signal::<Vec<ModelCatalogEntry>>(Vec::new());
    let (msg, set_msg) = signal::<Option<String>>(None);
    let (demo_text, set_demo_text) = signal(String::new());

    Effect::new(move |_| {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(list) =
                tauri_bridge::invoke_empty::<Vec<ModelCatalogEntry>>("list_models").await
            {
                set_models.set(list);
            }
        });
    });

    let finish = move |_| {
        let mut p = state.get().prefs;
        p.onboarding_completed = true;
        wasm_bindgen_futures::spawn_local(async move {
            let _ =
                tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
        });
        on_finish.run(());
    };

    view! {
        <div class="page-container" style="max-width:740px;padding:36px 20px;">
            <div style="display:flex;align-items:center;gap:12px;">
                <FlowLogoMark size=28 />
                <span class="brand-name">"Local Flow"</span>
                <span class="mono-badge" style="margin-left:auto;">{move || format!("Step {} of 4", step.get() + 1)}</span>
            </div>

            {move || match step.get() {
                0 => view! {
                    <div class="card" style="display:flex;flex-direction:column;gap:14px;">
                        <h1 class="display-title">"Speak 4× faster, " <em>"100% locally"</em></h1>
                        <p style="color:var(--ink-muted);line-height:1.5;">
                            "Welcome to Local Flow — the free, open-source Rust voice-to-text & meeting notetaker built for Windows, Linux, and Android."
                        </p>
                        <div style="display:flex;gap:10px;">
                            <button class="btn btn-lilac" on:click=move |_| set_step.set(1)>"Get Started →"</button>
                            <button class="btn btn-ghost" on:click=finish>"Skip Setup"</button>
                        </div>
                    </div>
                }.into_any(),
                1 => {
                    let top_models = move || models.get().into_iter().take(3).collect::<Vec<_>>();
                    view! {
                    <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                        <h2 class="display-title" style="font-size:1.7rem;">"Choose your free " <em>"Speech Model"</em></h2>
                        <p style="color:var(--ink-muted);">"Download an offline Whisper model once, or skip to enter a free Groq/OpenAI BYOK key in Settings."</p>
                        <Show when=move || msg.get().is_some()>
                            <div class="mono-badge">{move || msg.get().unwrap_or_default()}</div>
                        </Show>
                        <For
                            each=top_models
                            key=|m| m.id.clone()
                            children=move |m| {
                                let mid = m.id.clone();
                                view! {
                                    <div class="history-row">
                                        <div>
                                            <div style="font-weight:600;">{m.name.clone()} " (" {m.size_mb} " MB)"</div>
                                            <div style="font-size:0.83rem;color:var(--ink-muted);">{m.description.clone()}</div>
                                        </div>
                                        {if m.installed {
                                            view! { <span class="mono-badge">"Installed ✓"</span> }.into_any()
                                        } else {
                                            view! {
                                                <button
                                                    class="btn btn-sm btn-lilac"
                                                    on:click=move |_| {
                                                        let id = mid.clone();
                                                        set_msg.set(Some(format!("Downloading {id}…")));
                                                        wasm_bindgen_futures::spawn_local(async move {
                                                            match tauri_bridge::invoke::<_, String>("download_model", &DownloadModelArg { model_id: id.clone() }).await {
                                                                Ok(ok) => {
                                                                    set_msg.set(Some(ok));
                                                                    let mut p = state.get().prefs;
                                                                    p.asr_provider = AsrProviderConfig::LocalWhisper { model_id: id, use_gpu: true };
                                                                    let _ = tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
                                                                }
                                                                Err(err) => set_msg.set(Some(err)),
                                                            }
                                                        });
                                                    }
                                                >"Download"</button>
                                            }.into_any()
                                        }}
                                    </div>
                                }
                            }
                        />
                        <div style="display:flex;justify-content:space-between;margin-top:6px;">
                            <button class="btn" on:click=move |_| set_step.set(0)>"← Back"</button>
                            <button class="btn btn-teal" on:click=move |_| set_step.set(2)>"Next: Shortcuts →"</button>
                        </div>
                    </div>
                }.into_any()
                },
                2 => view! {
                    <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                        <h2 class="display-title" style="font-size:1.7rem;">"Your Flow " <em>"Shortcuts"</em></h2>
                        <div class="history-row"><span>"Push-to-Talk"</span><span class="mono-badge">"Hold Ctrl + Win"</span></div>
                        <div class="history-row"><span>"Hands-Free Mode"</span><span class="mono-badge">"Double-tap Ctrl+Win (or +Space)"</span></div>
                        <div class="history-row"><span>"Command Mode"</span><span class="mono-badge">"Ctrl + Alt + Win"</span></div>
                        <div class="history-row"><span>"Start Meeting Notetaker"</span><span class="mono-badge">"Alt + Win + M (or Triple-tap)"</span></div>
                        <div style="display:flex;justify-content:space-between;">
                            <button class="btn" on:click=move |_| set_step.set(1)>"← Back"</button>
                            <button class="btn btn-teal" on:click=move |_| set_step.set(3)>"Next: Try It Out →"</button>
                        </div>
                    </div>
                }.into_any(),
                _ => view! {
                    <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                        <h2 class="display-title" style="font-size:1.7rem;">"Try it out " <em>"right here"</em></h2>
                        <p style="color:var(--ink-muted);">"Click inside the box below, hold Ctrl+Win, speak a sentence, and release."</p>
                        <textarea
                            class="textarea"
                            rows="4"
                            placeholder="Hold Ctrl+Win and speak…"
                            prop:value=demo_text
                            on:input=move |ev| set_demo_text.set(event_target_value(&ev))
                        />
                        <div style="display:flex;justify-content:space-between;">
                            <button class="btn" on:click=move |_| set_step.set(2)>"← Back"</button>
                            <button class="btn btn-lilac" on:click=finish>"Enter Local Flow Hub ✓"</button>
                        </div>
                    </div>
                }.into_any(),
            }}
        </div>
    }
}
