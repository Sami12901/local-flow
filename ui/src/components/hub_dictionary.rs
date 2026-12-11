use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::DictionaryEntry;
use serde::Serialize;

#[derive(Serialize)]
struct UpsertDictArg {
    phrase: String,
    replacement: Option<String>,
    is_snippet: bool,
}

#[derive(Serialize)]
struct ImportCsvArg {
    csv_text: String,
}

#[derive(Serialize)]
struct IdArg {
    id: String,
}

#[component]
pub fn HubDictionaryView(#[prop(default = false)] initial_snippets: bool) -> impl IntoView {
    let (tab_snippets, set_tab_snippets) = signal(initial_snippets);
    let (entries, set_entries) = signal::<Vec<DictionaryEntry>>(Vec::new());
    let (search, set_search) = signal(String::new());
    let (phrase, set_phrase) = signal(String::new());
    let (replacement, set_replacement) = signal(String::new());
    let (correct_misspelling, set_correct_misspelling) = signal(false);
    let (csv_modal, set_csv_modal) = signal(false);
    let (csv_text, set_csv_text) = signal(String::new());
    let (status_msg, set_status_msg) = signal::<Option<String>>(None);

    let load = move || {
        let is_snip = tab_snippets.get_untracked();
        wasm_bindgen_futures::spawn_local(async move {
            #[derive(Serialize)]
            struct ListArg {
                is_snippet: Option<bool>,
            }
            if let Ok(list) = tauri_bridge::invoke::<_, Vec<DictionaryEntry>>(
                "list_dictionary",
                &ListArg {
                    is_snippet: Some(is_snip),
                },
            )
            .await
            {
                set_entries.set(list);
            }
        });
    };

    Effect::new(move |_| {
        let _ = tab_snippets.get();
        load();
    });

    let filtered = move || {
        let q = search.get().to_lowercase();
        entries
            .get()
            .into_iter()
            .filter(|e| {
                q.is_empty()
                    || e.phrase.to_lowercase().contains(&q)
                    || e.replacement
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q)
            })
            .collect::<Vec<_>>()
    };

    view! {
        <div class="page-container">
            <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px;">
                <div>
                    <h1 class="display-title">
                        {move || if tab_snippets.get() { "Voice " } else { "Personal " }}
                        <em>{move || if tab_snippets.get() { "Snippets" } else { "Dictionary" }}</em>
                    </h1>
                    <p style="margin:4px 0 0;color:var(--ink-muted);font-size:0.92rem;">
                        {move || if tab_snippets.get() {
                            "Speak a short trigger (up to 60 chars) to expand rich blocks of text up to 4,000 chars."
                        } else {
                            "Teach Local Flow names, technical jargon, or automatic misspelling corrections."
                        }}
                    </p>
                </div>
                <div class="segmented">
                    <button
                        class=move || if !tab_snippets.get() { "seg-btn active" } else { "seg-btn" }
                        on:click=move |_| set_tab_snippets.set(false)
                    >
                        "Dictionary"
                    </button>
                    <button
                        class=move || if tab_snippets.get() { "seg-btn active" } else { "seg-btn" }
                        on:click=move |_| set_tab_snippets.set(true)
                    >
                        "Snippets"
                    </button>
                </div>
            </div>

            <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                <div style="display:flex;gap:10px;flex-wrap:wrap;">
                    <input
                        class="input"
                        style="flex:1;min-width:200px;"
                        placeholder=move || if tab_snippets.get() { "Snippet spoken trigger (≤60 chars)…" } else { "Word, name, or misspelling (≤60 chars)…" }
                        prop:value=phrase
                        on:input=move |ev| set_phrase.set(event_target_value(&ev))
                    />
                    <Show when=move || tab_snippets.get() || correct_misspelling.get()>
                        <input
                            class="input"
                            style="flex:2;min-width:240px;"
                            placeholder=move || if tab_snippets.get() { "Expansion text (≤4,000 chars)…" } else { "Correct spelling…" }
                            prop:value=replacement
                            on:input=move |ev| set_replacement.set(event_target_value(&ev))
                        />
                    </Show>
                    <button
                        class="btn btn-lilac"
                        on:click=move |_| {
                            let p = phrase.get();
                            let is_snip = tab_snippets.get();
                            let rep = if is_snip || correct_misspelling.get() {
                                Some(replacement.get())
                            } else {
                                None
                            };
                            wasm_bindgen_futures::spawn_local(async move {
                                match tauri_bridge::invoke::<_, DictionaryEntry>(
                                    "upsert_dictionary_entry",
                                    &UpsertDictArg {
                                        phrase: p,
                                        replacement: rep,
                                        is_snippet: is_snip,
                                    },
                                ).await {
                                    Ok(_) => {
                                        set_phrase.set(String::new());
                                        set_replacement.set(String::new());
                                        set_status_msg.set(Some("Saved!".into()));
                                        load();
                                    }
                                    Err(e) => set_status_msg.set(Some(e)),
                                }
                            });
                        }
                    >
                        "Add New"
                    </button>
                </div>

                <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:10px;">
                    <Show when=move || !tab_snippets.get()>
                        <label style="display:flex;align-items:center;gap:8px;font-size:0.88rem;cursor:pointer;">
                            <input
                                type="checkbox"
                                prop:checked=correct_misspelling
                                on:change=move |ev| set_correct_misspelling.set(event_target_checked(&ev))
                            />
                            "Correct a misspelling (phrase → replacement)"
                        </label>
                    </Show>
                    <div style="display:flex;gap:8px;align-items:center;">
                        <Show when=move || !tab_snippets.get()>
                            <button class="btn btn-sm" on:click=move |_| set_csv_modal.update(|v| *v = !*v)>
                                "Import CSV"
                            </button>
                        </Show>
                        <input
                            class="input"
                            style="max-width:220px;padding:6px 10px;"
                            placeholder="Filter entries…"
                            prop:value=search
                            on:input=move |ev| set_search.set(event_target_value(&ev))
                        />
                    </div>
                </div>

                <Show when=move || status_msg.get().is_some()>
                    <div style="font-size:0.84rem;color:var(--accent-teal);">
                        {move || status_msg.get().unwrap_or_default()}
                    </div>
                </Show>

                <Show when=move || csv_modal.get()>
                    <div class="card-stone" style="display:flex;flex-direction:column;gap:8px;">
                        <div style="font-size:0.85rem;font-weight:600;">"Paste 1- or 2-column CSV (up to 1,000 rows)"</div>
                        <textarea
                            class="textarea"
                            rows="4"
                            placeholder="wispr,Wispr&#10;localflow,Local Flow&#10;Kubernetes"
                            prop:value=csv_text
                            on:input=move |ev| set_csv_text.set(event_target_value(&ev))
                        />
                        <div style="display:flex;gap:8px;">
                            <button
                                class="btn btn-teal btn-sm"
                                on:click=move |_| {
                                    let txt = csv_text.get();
                                    wasm_bindgen_futures::spawn_local(async move {
                                        if let Ok(count) = tauri_bridge::invoke::<_, usize>(
                                            "import_dictionary_csv",
                                            &ImportCsvArg { csv_text: txt },
                                        ).await {
                                            set_status_msg.set(Some(format!("Imported {count} entries.")));
                                            set_csv_modal.set(false);
                                            set_csv_text.set(String::new());
                                            load();
                                        }
                                    });
                                }
                            >
                                "Run Import"
                            </button>
                            <button class="btn btn-sm" on:click=move |_| set_csv_modal.set(false)>"Cancel"</button>
                        </div>
                    </div>
                </Show>
            </div>

            <div style="display:flex;flex-direction:column;gap:8px;">
                <For
                    each=filtered
                    key=|e| e.id.clone()
                    children=move |e| {
                        let del_id = e.id.clone();
                        view! {
                            <div class="history-row">
                                <div>
                                    <div style="font-weight:600;">
                                        {e.phrase.clone()}
                                        {e.replacement.as_ref().map(|r| format!("  →  {r}")).unwrap_or_default()}
                                    </div>
                                    <div style="font-size:0.78rem;color:var(--ink-muted);margin-top:2px;">
                                        {format!("Source: {} · Used {}×", e.source, e.frequency_used)}
                                    </div>
                                </div>
                                <button
                                    class="btn btn-sm btn-danger"
                                    on:click=move |_| {
                                        let id = del_id.clone();
                                        wasm_bindgen_futures::spawn_local(async move {
                                            let _ = tauri_bridge::invoke::<_, ()>("delete_dictionary_entry", &IdArg { id }).await;
                                            load();
                                        });
                                    }
                                >
                                    "Delete"
                                </button>
                            </div>
                        }
                    }
                />
            </div>
        </div>
    }
}
