use crate::components::brand::SparkleMark;
use crate::components::icons::{IconClock, IconClose, IconPanelLeft, IconPin};
use crate::tauri_bridge;
use chrono::Utc;
use leptos::prelude::*;
use local_flow_core::{NoteItem, NoteVersion, SharedAppState};
use serde::Serialize;

#[derive(Serialize)]
struct UpsertNoteArg {
    note: NoteItem,
    save_version_source: Option<String>,
}

#[derive(Serialize)]
struct NoteIdArg {
    note_id: String,
}

#[derive(Serialize)]
struct TransformNoteArg {
    card_id: String,
    input_text: String,
}

#[component]
pub fn HubScratchpadView(
    state: ReadSignal<SharedAppState>,
    #[prop(default = false)] standalone_window: bool,
) -> impl IntoView {
    let (notes, set_notes) = signal::<Vec<NoteItem>>(Vec::new());
    let (open_tabs, set_open_tabs) = signal::<Vec<String>>(Vec::new());
    let (active_id, set_active_id) = signal::<Option<String>>(None);
    let (sidebar_open, set_sidebar_open) = signal(true);
    let (versions, set_versions) = signal::<Vec<NoteVersion>>(Vec::new());
    let (show_versions, set_show_versions) = signal(false);
    let (custom_ai_prompt, set_custom_ai_prompt) = signal(String::new());
    let (search, set_search) = signal(String::new());

    let refresh = move || {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(list) = tauri_bridge::invoke_empty::<Vec<NoteItem>>("list_notes").await {
                if open_tabs.get_untracked().is_empty() {
                    if let Some(first) = list.first() {
                        set_open_tabs.set(vec![first.id.clone()]);
                        set_active_id.set(Some(first.id.clone()));
                    }
                }
                set_notes.set(list);
            }
        });
    };

    Effect::new(move |_| {
        refresh();
    });

    let create_new_note = move || {
        let now = Utc::now();
        let note = NoteItem {
            id: uuid::Uuid::new_v4().to_string(),
            title: "Untitled Note".into(),
            content_preview: String::new(),
            content: String::new(),
            pinned: false,
            finalized: false,
            created_at: now,
            modified_at: now,
            is_deleted: false,
        };
        let id = note.id.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let _ = tauri_bridge::invoke::<_, ()>(
                "upsert_note",
                &UpsertNoteArg {
                    note,
                    save_version_source: Some("created".into()),
                },
            )
            .await;
            set_open_tabs.update(|tabs| {
                if tabs.len() >= 5 {
                    tabs.remove(0);
                }
                tabs.push(id.clone());
            });
            set_active_id.set(Some(id));
            refresh();
        });
    };

    let active_note = move || {
        let aid = active_id.get();
        notes
            .get()
            .into_iter()
            .find(|n| Some(&n.id) == aid.as_ref())
    };

    let wrap_selection_snippet = move |snippet: &'static str| {
        if let Some(mut note) = active_note() {
            note.content.push_str(snippet);
            note.content_preview = note.content.chars().take(120).collect();
            note.modified_at = Utc::now();
            wasm_bindgen_futures::spawn_local(async move {
                let _ = tauri_bridge::invoke::<_, ()>(
                    "upsert_note",
                    &UpsertNoteArg {
                        note,
                        save_version_source: None,
                    },
                )
                .await;
                refresh();
            });
        }
    };

    view! {
        <div style=if standalone_window { "display:flex;flex-direction:column;height:100vh;background:var(--bg-ivory);" } else { "display:flex;flex-direction:column;height:calc(100vh - 96px);" }>
            // Tab strip (up to 5 tabs like Wispr Flow Scratchpad)
            <div class="tab-strip">
                <button class="btn btn-sm btn-ghost" title="Toggle Notes Sidebar" on:click=move |_| set_sidebar_open.update(|v| *v = !*v)>
                    <IconPanelLeft size=15 />
                </button>
                <For
                    each=move || open_tabs.get()
                    key=|id| id.clone()
                    children=move |tab_id| {
                        let tid = tab_id.clone();
                        let tid_close = tab_id.clone();
                        let tid_cmp = tab_id.clone();
                        let title = move || {
                            notes.get()
                                .into_iter()
                                .find(|n| n.id == tid)
                                .map(|n| if n.title.is_empty() { "Untitled".into() } else { n.title })
                                .unwrap_or_else(|| "Note".into())
                        };
                        view! {
                            <div
                                class=move || if active_id.get().as_deref() == Some(&tid_cmp) { "note-tab active" } else { "note-tab" }
                                on:click=move |_| set_active_id.set(Some(tab_id.clone()))
                            >
                                <span style="max-width:130px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">{title}</span>
                                <span
                                    style="opacity:0.65;display:inline-flex;align-items:center;"
                                    on:click=move |ev: web_sys::MouseEvent| {
                                        ev.stop_propagation();
                                        set_open_tabs.update(|t| t.retain(|x| x != &tid_close));
                                        if active_id.get().as_deref() == Some(&tid_close) {
                                            set_active_id.set(open_tabs.get().first().cloned());
                                        }
                                    }
                                >
                                    <IconClose size=11 />
                                </span>
                            </div>
                        }
                    }
                />
                <button class="btn btn-sm btn-ghost" title="New Tab (max 5)" on:click=move |_| create_new_note()>
                    "+ New"
                </button>
            </div>

            <div style="flex:1;display:flex;min-height:0;">
                // Left Note List Sidebar
                <Show when=move || sidebar_open.get()>
                    <div style="width:230px;border-right:1px solid var(--border-subtle);padding:12px;display:flex;flex-direction:column;gap:8px;overflow-y:auto;background:var(--bg-sidebar);">
                        <input
                            class="input"
                            style="padding:6px 10px;"
                            placeholder="Search notes…"
                            prop:value=search
                            on:input=move |ev| set_search.set(event_target_value(&ev))
                        />
                        <For
                            each=move || {
                                let q = search.get().to_lowercase();
                                notes.get().into_iter().filter(|n| q.is_empty() || n.title.to_lowercase().contains(&q) || n.content.to_lowercase().contains(&q)).collect::<Vec<_>>()
                            }
                            key=|n| n.id.clone()
                            children=move |n| {
                                let nid = n.id.clone();
                                let nid_cmp = n.id.clone();
                                view! {
                                    <button
                                        class=move || if active_id.get().as_deref() == Some(&nid_cmp) { "nav-item active" } else { "nav-item" }
                                        on:click=move |_| {
                                            let id = nid.clone();
                                            set_open_tabs.update(|tabs| {
                                                if !tabs.contains(&id) {
                                                    if tabs.len() >= 5 { tabs.remove(0); }
                                                    tabs.push(id.clone());
                                                }
                                            });
                                            set_active_id.set(Some(nid.clone()));
                                        }
                                    >
                                        <div style="min-width:0;">
                                            <div style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;display:flex;align-items:center;gap:5px;">
                                                {if n.pinned { view! { <span style="display:inline-flex;opacity:0.8;"><IconPin size=12 /></span> }.into_any() } else { view! { <span></span> }.into_any() }}
                                                <span>{n.title.clone()}</span>
                                            </div>
                                            <div style="font-size:0.75rem;color:var(--ink-muted);font-weight:400;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">
                                                {n.content_preview.clone()}
                                            </div>
                                        </div>
                                    </button>
                                }
                            }
                        />
                    </div>
                </Show>

                // Main Editor + Right AI Transforms Panel
                <Show
                    when=move || active_note().is_some()
                    fallback=move || view! {
                        <div style="flex:1;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:12px;">
                            <div style="font-family:var(--font-display);font-size:1.6rem;">"Scratchpad"</div>
                            <p style="color:var(--ink-muted);">"Dictate, write, format, and apply AI Transforms in up to 5 tabs."</p>
                            <button class="btn btn-lilac" on:click=move |_| create_new_note()>"Create First Note"</button>
                        </div>
                    }
                >
                    {move || {
                        let note = active_note().unwrap();
                        let (title_v, set_title_v) = signal(note.title.clone());
                        let (body_v, set_body_v) = signal(note.content.clone());
                        let note_for_save = note.clone();
                        let note_for_pin = note.clone();
                        let note_for_ver = note.id.clone();

                        view! {
                            <div style="flex:1;display:flex;min-width:0;">
                                <div style="flex:1;display:flex;flex-direction:column;padding:18px 24px;gap:12px;overflow-y:auto;">
                                    <div style="display:flex;justify-content:space-between;align-items:center;gap:10px;flex-wrap:wrap;">
                                        <input
                                            class="input"
                                            style="font-family:var(--font-display);font-size:1.65rem;border:none;background:transparent;padding:0;max-width:460px;"
                                            prop:value=title_v
                                            on:input=move |ev| set_title_v.set(event_target_value(&ev))
                                        />
                                        <div style="display:flex;gap:6px;">
                                            <button
                                                class="btn btn-sm"
                                                on:click=move |_| {
                                                    let mut n = note_for_pin.clone();
                                                    n.pinned = !n.pinned;
                                                    n.modified_at = Utc::now();
                                                    wasm_bindgen_futures::spawn_local(async move {
                                                        let _ = tauri_bridge::invoke::<_, ()>("upsert_note", &UpsertNoteArg { note: n, save_version_source: None }).await;
                                                        refresh();
                                                    });
                                                }
                                            >
                                                {if note.pinned { "Unpin" } else { "Pin" }}
                                            </button>
                                            <button
                                                class="btn btn-sm"
                                                on:click=move |_| {
                                                    let id = note_for_ver.clone();
                                                    set_show_versions.update(|v| *v = !*v);
                                                    wasm_bindgen_futures::spawn_local(async move {
                                                        if let Ok(vs) = tauri_bridge::invoke::<_, Vec<NoteVersion>>("list_note_versions", &NoteIdArg { note_id: id }).await {
                                                            set_versions.set(vs);
                                                        }
                                                    });
                                                }
                                            >
                                                <span class="btn-icon"><IconClock size=13 /></span>
                                                "Versions"
                                            </button>
                                            <button
                                                class="btn btn-sm btn-teal"
                                                on:click=move |_| {
                                                    let mut n = note_for_save.clone();
                                                    n.title = title_v.get();
                                                    n.content = body_v.get();
                                                    n.content_preview = n.content.chars().take(120).collect();
                                                    n.modified_at = Utc::now();
                                                    wasm_bindgen_futures::spawn_local(async move {
                                                        let _ = tauri_bridge::invoke::<_, ()>("upsert_note", &UpsertNoteArg { note: n, save_version_source: Some("manual_save".into()) }).await;
                                                        refresh();
                                                    });
                                                }
                                            >
                                                "Save"
                                            </button>
                                        </div>
                                    </div>

                                    // Rich formatting toolbar
                                    <div style="display:flex;gap:6px;flex-wrap:wrap;padding-bottom:8px;border-bottom:1px solid var(--border-subtle);">
                                        <button class="btn btn-sm" on:click=move |_| wrap_selection_snippet("**bold** ")>"B"</button>
                                        <button class="btn btn-sm" on:click=move |_| wrap_selection_snippet("*italic* ")>"I"</button>
                                        <button class="btn btn-sm" on:click=move |_| wrap_selection_snippet("~~strike~~ ")>"S"</button>
                                        <button class="btn btn-sm" on:click=move |_| wrap_selection_snippet("`code` ")>"</>"</button>
                                        <button class="btn btn-sm" on:click=move |_| wrap_selection_snippet("\n- ")>"List"</button>
                                        <button class="btn btn-sm" on:click=move |_| wrap_selection_snippet("\n> ")>"Quote"</button>
                                        <button class="btn btn-sm" on:click=move |_| wrap_selection_snippet("\n::: Toggle\n\n:::\n")>"::: Toggle"</button>
                                    </div>

                                    <textarea
                                        class="textarea"
                                        style="flex:1;min-height:280px;line-height:1.6;resize:none;border:none;background:transparent;padding:0;"
                                        placeholder="Speak or type here… Hold Ctrl+Win to dictate directly into Scratchpad."
                                        prop:value=body_v
                                        on:input=move |ev| set_body_v.set(event_target_value(&ev))
                                    />

                                    <Show when=move || show_versions.get()>
                                        <div class="card-stone" style="max-height:160px;overflow-y:auto;">
                                            <div class="stat-label">"Version History"</div>
                                            <For
                                                each=move || versions.get()
                                                key=|v| v.id.clone()
                                                children=move |v| {
                                                    let c = v.content.clone();
                                                    view! {
                                                        <div style="display:flex;justify-content:space-between;align-items:center;padding:6px 0;border-bottom:1px solid var(--border-subtle);">
                                                            <span style="font-size:0.82rem;">{format!("{} · {}", v.created_at.format("%H:%M:%S"), v.source)}</span>
                                                            <button class="btn btn-sm" on:click=move |_| set_body_v.set(c.clone())>"Restore"</button>
                                                        </div>
                                                    }
                                                }
                                            />
                                        </div>
                                    </Show>
                                </div>

                                // Right AI Transforms Panel
                                <div style="width:240px;border-left:1px solid var(--border-subtle);padding:16px;display:flex;flex-direction:column;gap:10px;background:var(--bg-card-soft);">
                                    <div style="display:flex;align-items:center;gap:6px;font-weight:600;font-size:0.9rem;">
                                        <SparkleMark size=14 /> "AI Transforms"
                                    </div>
                                    <For
                                        each=move || state.get().prefs.transform_cards
                                        key=|c| c.id.clone()
                                        children=move |c| {
                                            let cid = c.id.clone();
                                            view! {
                                                <button
                                                    class="btn btn-sm"
                                                    style="justify-content:flex-start;"
                                                    on:click=move |_| {
                                                        let id = cid.clone();
                                                        let txt = body_v.get();
                                                        if txt.trim().is_empty() { return; }
                                                        wasm_bindgen_futures::spawn_local(async move {
                                                            if let Ok(out) = tauri_bridge::invoke::<_, String>("run_transform_card", &TransformNoteArg { card_id: id, input_text: txt }).await {
                                                                set_body_v.set(out);
                                                            }
                                                        });
                                                    }
                                                >
                                                    {c.name.clone()}
                                                </button>
                                            }
                                        }
                                    />
                                    <div style="margin-top:auto;display:flex;flex-direction:column;gap:6px;">
                                        <input
                                            class="input"
                                            placeholder="Follow up or ask…"
                                            prop:value=custom_ai_prompt
                                            on:input=move |ev| set_custom_ai_prompt.set(event_target_value(&ev))
                                        />
                                        <button
                                            class="btn btn-sm btn-lilac"
                                            on:click=move |_| {
                                                let instr = custom_ai_prompt.get();
                                                let txt = body_v.get();
                                                if instr.trim().is_empty() || txt.trim().is_empty() { return; }
                                                #[derive(Serialize)]
                                                struct CustomArg { instruction: String, input_text: String }
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    if let Ok(out) = tauri_bridge::invoke::<_, String>("run_custom_prompt_on_text", &CustomArg { instruction: instr, input_text: txt }).await {
                                                        set_body_v.set(out);
                                                        set_custom_ai_prompt.set(String::new());
                                                    }
                                                });
                                            }
                                        >
                                            "Apply Prompt"
                                        </button>
                                    </div>
                                </div>
                            </div>
                        }
                    }}
                </Show>
            </div>
        </div>
    }
}
