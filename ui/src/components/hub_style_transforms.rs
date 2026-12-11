use crate::components::brand::SparkleMark;
use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{
    CleanupLevel, FlowStyle, SharedAppState, StyleTab, TransformCard, UserPrefs,
};
use serde::Serialize;

#[derive(Serialize)]
struct UpdatePrefsArg {
    prefs: UserPrefs,
}

#[derive(Serialize)]
struct RunTransformArg {
    card_id: String,
    input_text: String,
}

#[component]
pub fn HubStyleView(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let (active_tab, set_active_tab) = signal(StyleTab::Personal);

    let save_prefs = move |mut next: UserPrefs| {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = tauri_bridge::invoke::<_, ()>(
                "update_prefs",
                &UpdatePrefsArg {
                    prefs: next.clone(),
                },
            )
            .await;
            let _ = &mut next;
        });
    };

    let tabs = [
        (StyleTab::Personal, "Personal"),
        (StyleTab::Work, "Work"),
        (StyleTab::Email, "Email"),
        (StyleTab::Other, "Other"),
    ];

    let tones = [
        (
            FlowStyle::Formal,
            "Formal.",
            "Hey team, I finished reviewing the release notes and pushed the fix.",
        ),
        (
            FlowStyle::Casual,
            "Casual",
            "Hey team, I finished reviewing the release notes and pushed the fix",
        ),
        (
            FlowStyle::VeryCasual,
            "very casual",
            "hey team i finished reviewing the release notes and pushed the fix",
        ),
        (
            FlowStyle::Excited,
            "Excited!",
            "Hey team, I finished reviewing the release notes and pushed the fix!",
        ),
    ];

    view! {
        <div class="page-container">
            <div>
                <h1 class="display-title">"Writing " <em>"Style"</em></h1>
                <p style="margin:4px 0 0;color:var(--ink-muted);font-size:0.92rem;">
                    "Local Flow adapts punctuation, capitalization, and tone based on the active app category."
                </p>
            </div>

            <div class="segmented">
                {tabs.into_iter().map(|(tab, label)| {
                    view! {
                        <button
                            class=move || if active_tab.get() == tab { "seg-btn active" } else { "seg-btn" }
                            on:click=move |_| set_active_tab.set(tab)
                        >
                            {label}
                        </button>
                    }
                }).collect_view()}
            </div>

            <div class="grid-2">
                {tones.into_iter().map(|(tone, title, preview)| {
                    view! {
                        <button
                            class=move || {
                                let p = state.get().prefs;
                                let cur = p.category_styles.get(&active_tab.get()).copied().unwrap_or(FlowStyle::Formal);
                                if cur == tone { "tone-card selected" } else { "tone-card" }
                            }
                            on:click=move |_| {
                                let mut p = state.get().prefs;
                                p.category_styles.insert(active_tab.get(), tone);
                                save_prefs(p);
                            }
                        >
                            <div style="font-family:var(--font-display);font-size:1.35rem;">{title}</div>
                            <div style="font-size:0.86rem;color:var(--ink-muted);line-height:1.4;">{preview}</div>
                        </button>
                    }
                }).collect_view()}
            </div>

            <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                <div style="font-weight:600;font-size:1rem;">"Auto Cleanup (Beta)"</div>
                <div class="grid-3">
                    {[
                        (CleanupLevel::None, "None", "Raw transcript including fillers and false starts."),
                        (CleanupLevel::Light, "Light (Default)", "Removes filler words and fixes grammar & punctuation."),
                        (CleanupLevel::Medium, "Medium", "Light cleanup + concise rewording via AI when enabled."),
                    ].into_iter().map(|(lvl, name, desc)| {
                        view! {
                            <button
                                class=move || if state.get().prefs.cleanup_level == lvl { "tone-card selected" } else { "tone-card" }
                                on:click=move |_| {
                                    let mut p = state.get().prefs;
                                    p.cleanup_level = lvl;
                                    save_prefs(p);
                                }
                            >
                                <div style="font-weight:600;">{name}</div>
                                <div style="font-size:0.83rem;color:var(--ink-muted);">{desc}</div>
                            </button>
                        }
                    }).collect_view()}
                </div>
            </div>
        </div>
    }
}

#[component]
pub fn HubTransformsView(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let (test_input, set_test_input) = signal(String::new());
    let (test_output, set_test_output) = signal::<Option<String>>(None);
    let (new_name, set_new_name) = signal(String::new());
    let (new_prompt, set_new_prompt) = signal(String::new());

    let save_prefs = move |prefs: UserPrefs| {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs }).await;
        });
    };

    view! {
        <div class="page-container">
            <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px;">
                <div>
                    <h1 class="display-title">"AI " <em>"Transforms"</em></h1>
                    <p style="margin:4px 0 0;color:var(--ink-muted);font-size:0.92rem;">
                        "Run instant shortcuts (Alt+1 Polish, Alt+2 Prompt Engineer) or up to 8 custom prompt cards."
                    </p>
                </div>
                <label style="display:flex;align-items:center;gap:8px;font-weight:600;cursor:pointer;">
                    <input
                        type="checkbox"
                        prop:checked=move || state.get().prefs.transforms_opted_in
                        on:change=move |ev| {
                            let mut p = state.get().prefs;
                            p.transforms_opted_in = event_target_checked(&ev);
                            save_prefs(p);
                        }
                    />
                    "Enable Transforms"
                </label>
            </div>

            <div class="grid-2">
                <For
                    each=move || state.get().prefs.transform_cards
                    key=|c| c.id.clone()
                    children=move |card: TransformCard| {
                        let cid = card.id.clone();
                        view! {
                            <div class="card" style="display:flex;flex-direction:column;gap:8px;">
                                <div style="display:flex;justify-content:space-between;align-items:center;">
                                    <div style="display:flex;align-items:center;gap:6px;font-weight:600;">
                                        <SparkleMark size=14 />
                                        {card.name.clone()}
                                    </div>
                                    {card.shortcut.clone().map(|s| view! { <span class="mono-badge">{s}</span> })}
                                </div>
                                <div style="font-size:0.85rem;color:var(--ink-muted);line-height:1.4;">
                                    {card.prompt.clone()}
                                </div>
                                <div style="display:flex;gap:8px;margin-top:auto;">
                                    <button
                                        class="btn btn-sm btn-lilac"
                                        on:click=move |_| {
                                            let id = cid.clone();
                                            let txt = test_input.get();
                                            if txt.trim().is_empty() { return; }
                                            wasm_bindgen_futures::spawn_local(async move {
                                                match tauri_bridge::invoke::<_, String>(
                                                    "run_transform_card",
                                                    &RunTransformArg { card_id: id, input_text: txt },
                                                ).await {
                                                    Ok(res) => set_test_output.set(Some(res)),
                                                    Err(err) => set_test_output.set(Some(err)),
                                                }
                                            });
                                        }
                                    >
                                        "Apply to Playground"
                                    </button>
                                </div>
                            </div>
                        }
                    }
                />
            </div>

            <div class="card-stone" style="display:flex;flex-direction:column;gap:10px;">
                <div style="font-weight:600;">"Try Transforms Playground"</div>
                <textarea
                    class="textarea"
                    rows="3"
                    placeholder="Paste or dictate text here, then click 'Apply to Playground' on any Transform card…"
                    prop:value=test_input
                    on:input=move |ev| set_test_input.set(event_target_value(&ev))
                />
                <Show when=move || test_output.get().is_some()>
                    <div class="card" style="background:var(--bg-elevated);white-space:pre-wrap;">
                        {move || test_output.get().unwrap_or_default()}
                    </div>
                </Show>
            </div>

            <div class="card" style="display:flex;flex-direction:column;gap:10px;">
                <div style="font-weight:600;">"Create Custom Transform (max 8)"</div>
                <div style="display:flex;gap:8px;flex-wrap:wrap;">
                    <input
                        class="input"
                        style="max-width:220px;"
                        placeholder="Card name (e.g. Slack Summary)"
                        prop:value=new_name
                        on:input=move |ev| set_new_name.set(event_target_value(&ev))
                    />
                    <input
                        class="input"
                        style="flex:1;"
                        placeholder="Instruction prompt…"
                        prop:value=new_prompt
                        on:input=move |ev| set_new_prompt.set(event_target_value(&ev))
                    />
                    <button
                        class="btn btn-teal"
                        on:click=move |_| {
                            let mut p = state.get().prefs;
                            let custom_count = p.transform_cards.iter().filter(|c| !c.is_builtin).count();
                            if custom_count >= 8 || new_name.get().trim().is_empty() || new_prompt.get().trim().is_empty() {
                                return;
                            }
                            let idx = custom_count + 3;
                            p.transform_cards.push(TransformCard {
                                id: uuid::Uuid::new_v4().to_string(),
                                name: new_name.get().trim().to_string(),
                                prompt: new_prompt.get().trim().to_string(),
                                shortcut: Some(format!("Alt+{idx}")),
                                writing_samples: Vec::new(),
                                is_builtin: false,
                                enabled: true,
                            });
                            set_new_name.set(String::new());
                            set_new_prompt.set(String::new());
                            save_prefs(p);
                        }
                    >
                        "Create Card"
                    </button>
                </div>
            </div>
        </div>
    }
}
