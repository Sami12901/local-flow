use crate::components::icons::{IconRecordDot, IconStop};
use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{FolderItem, MeetingItem, MeetingPhase, SharedAppState, TodoItem};
use serde::Serialize;

#[derive(Serialize)]
struct AskArg {
    meeting_id: Option<String>,
    question: String,
}

#[derive(Serialize)]
struct IdArg {
    id: String,
}

#[derive(Serialize)]
struct FolderArg {
    name: String,
    description: String,
}

#[derive(Serialize)]
struct SaveMeetingNotesArg {
    id: String,
    title: String,
    notes: String,
}

#[derive(Serialize)]
struct AddTodoArg {
    meeting_id: Option<String>,
    title: String,
}

#[component]
pub fn HubNotetakerView(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let (meetings, set_meetings) = signal::<Vec<MeetingItem>>(Vec::new());
    let (folders, set_folders) = signal::<Vec<FolderItem>>(Vec::new());
    let (todos, set_todos) = signal::<Vec<TodoItem>>(Vec::new());
    let (selected_id, set_selected_id) = signal::<Option<String>>(None);
    let (detail_tab, set_detail_tab) = signal("summary");
    let (ask_input, set_ask_input) = signal(String::new());
    let (ask_answer, set_ask_answer) = signal::<Option<String>>(None);
    let (new_folder_name, set_new_folder_name) = signal(String::new());
    let (transcript_search, set_transcript_search) = signal(String::new());
    let (new_todo, set_new_todo) = signal(String::new());

    let refresh = move || {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(ms) = tauri_bridge::invoke_empty::<Vec<MeetingItem>>("list_meetings").await {
                if selected_id.get_untracked().is_none() {
                    if let Some(first) = ms.first() {
                        set_selected_id.set(Some(first.id.clone()));
                    }
                }
                set_meetings.set(ms);
            }
            if let Ok(fs) = tauri_bridge::invoke_empty::<Vec<FolderItem>>("list_folders").await {
                set_folders.set(fs);
            }
            if let Ok(ts) = tauri_bridge::invoke_empty::<Vec<TodoItem>>("list_todos").await {
                set_todos.set(ts);
            }
        });
    };

    Effect::new(move |_| {
        let _ = state.get().meeting_phase;
        refresh();
    });

    let selected_meeting = move || {
        let sid = selected_id.get();
        meetings
            .get()
            .into_iter()
            .find(|m| Some(&m.id) == sid.as_ref())
    };

    let run_ask = move |_| {
        let q = ask_input.get();
        if q.trim().is_empty() {
            return;
        }
        let mid = selected_id.get();
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke::<_, String>(
                "ask_notetaker",
                &AskArg {
                    meeting_id: mid,
                    question: q,
                },
            )
            .await
            {
                Ok(ans) => set_ask_answer.set(Some(ans)),
                Err(err) => set_ask_answer.set(Some(err)),
            }
        });
    };

    view! {
        <div class="page-container">
            <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px;">
                <div>
                    <h1 class="display-title">"Meeting " <em>"Notetaker"</em></h1>
                    <p style="margin:4px 0 0;color:var(--ink-muted);font-size:0.92rem;">
                        "Bot-free desktop & system audio capture, speaker-diarized transcripts, and local AI summaries."
                    </p>
                </div>
                <div style="display:flex;gap:8px;">
                    {move || match state.get().meeting_phase {
                        MeetingPhase::Recording { elapsed_secs, .. } => view! {
                            <button
                                class="btn btn-danger"
                                on:click=move |_| {
                                    wasm_bindgen_futures::spawn_local(async move {
                                        let _ = tauri_bridge::invoke_empty::<()>("stop_meeting_recording").await;
                                        refresh();
                                    });
                                }
                            >
                                <span class="btn-icon"><IconStop size=12 /></span>
                                {format!("Stop ({:02}:{:02})", elapsed_secs / 60, elapsed_secs % 60)}
                            </button>
                        }.into_any(),
                        _ => view! {
                            <button
                                class="btn btn-teal"
                                on:click=move |_| {
                                    wasm_bindgen_futures::spawn_local(async move {
                                        let _ = tauri_bridge::invoke_empty::<()>("start_meeting_recording").await;
                                        refresh();
                                    });
                                }
                            >
                                <span class="btn-icon"><IconRecordDot size=12 /></span>
                                "Start Recording"
                            </button>
                        }.into_any(),
                    }}
                </div>
            </div>

            // Ask Anything Bar
            <div class="card" style="display:flex;flex-direction:column;gap:10px;">
                <div style="display:flex;gap:8px;">
                    <input
                        class="input"
                        placeholder="Ask Local Flow anything across your meetings…"
                        prop:value=ask_input
                        on:input=move |ev| set_ask_input.set(event_target_value(&ev))
                    />
                    <button class="btn btn-lilac" on:click=run_ask>"Ask"</button>
                </div>
                <Show when=move || ask_answer.get().is_some()>
                    <div class="card-stone" style="white-space:pre-wrap;font-size:0.92rem;">
                        {move || ask_answer.get().unwrap_or_default()}
                    </div>
                </Show>
            </div>

            // Folders bar
            <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;">
                <span style="font-size:0.82rem;font-weight:600;color:var(--ink-muted);">"Folders:"</span>
                <For
                    each=move || folders.get()
                    key=|f| f.id.clone()
                    children=|f| view! {
                        <span class="mono-badge">{format!("{} ({})", f.name, f.meeting_count)}</span>
                    }
                />
                <input
                    class="input"
                    style="max-width:170px;padding:5px 10px;"
                    placeholder="New folder…"
                    prop:value=new_folder_name
                    on:input=move |ev| set_new_folder_name.set(event_target_value(&ev))
                />
                <button
                    class="btn btn-sm"
                    on:click=move |_| {
                        let name = new_folder_name.get();
                        if name.trim().is_empty() { return; }
                        wasm_bindgen_futures::spawn_local(async move {
                            let _ = tauri_bridge::invoke::<_, FolderItem>(
                                "create_folder",
                                &FolderArg { name, description: String::new() },
                            ).await;
                            set_new_folder_name.set(String::new());
                            refresh();
                        });
                    }
                >
                    "+ Folder"
                </button>
            </div>

            <div class="grid-2" style="grid-template-columns: 280px 1fr; align-items:start;">
                // Left Meeting List
                <div class="card" style="padding:12px;display:flex;flex-direction:column;gap:6px;">
                    <div class="stat-label" style="padding:4px 8px;">"Recorded Meetings"</div>
                    <Show
                        when=move || !meetings.get().is_empty()
                        fallback=|| view! {
                            <div style="padding:16px 8px;color:var(--ink-muted);font-size:0.88rem;">
                                "No meetings recorded yet."
                            </div>
                        }
                    >
                        <For
                            each=move || meetings.get()
                            key=|m| m.id.clone()
                            children=move |m| {
                                let mid = m.id.clone();
                                let mid_cmp = m.id.clone();
                                let mins = m.recorded_ms / 60_000;
                                view! {
                                    <button
                                        class=move || if selected_id.get().as_deref() == Some(&mid_cmp) { "nav-item active" } else { "nav-item" }
                                        on:click=move |_| set_selected_id.set(Some(mid.clone()))
                                    >
                                        <div style="min-width:0;">
                                            <div style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">{m.title.clone()}</div>
                                            <div style="font-size:0.75rem;color:var(--ink-muted);font-weight:400;">
                                                {format!("{} · {mins} min", m.created_at.format("%b %d"))}
                                            </div>
                                        </div>
                                    </button>
                                }
                            }
                        />
                    </Show>
                </div>

                // Right Meeting Detail / Floating Notepad
                <Show
                    when=move || selected_meeting().is_some()
                    fallback=|| view! {
                        <div class="card" style="padding:36px;text-align:center;">
                            <div style="font-family:var(--font-display);font-size:1.35rem;">"Select or start a meeting"</div>
                            <p style="color:var(--ink-muted);">"Your private thoughts, AI summaries, speaker-diarized transcripts, and tasks appear here."</p>
                        </div>
                    }
                >
                    {move || {
                        let m = selected_meeting().unwrap();
                        let mid_sum = m.id.clone();
                        let mid_save = m.id.clone();
                        let mid_todo = StoredValue::new(m.id.clone());
                        let m_summary = StoredValue::new(m.summary.clone());
                        let m_transcript = StoredValue::new(m.transcript.clone());
                        let (title_val, set_title_val) = signal(m.title.clone());
                        let (notes_val, set_notes_val) = signal(m.notes.clone());

                        view! {
                            <div class="card" style="display:flex;flex-direction:column;gap:14px;">
                                <div style="display:flex;justify-content:space-between;align-items:center;gap:10px;flex-wrap:wrap;">
                                    <input
                                        class="input"
                                        style="font-family:var(--font-display);font-size:1.45rem;max-width:420px;"
                                        prop:value=title_val
                                        on:input=move |ev| set_title_val.set(event_target_value(&ev))
                                    />
                                    <div style="display:flex;gap:8px;">
                                        <button
                                            class="btn btn-sm"
                                            on:click=move |_| {
                                                let id = mid_save.clone();
                                                let title = title_val.get();
                                                let notes = notes_val.get();
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let _ = tauri_bridge::invoke::<_, ()>(
                                                        "save_meeting_notes",
                                                        &SaveMeetingNotesArg { id, title, notes },
                                                    ).await;
                                                    refresh();
                                                });
                                            }
                                        >
                                            "Save"
                                        </button>
                                        <button
                                            class="btn btn-sm btn-lilac"
                                            on:click=move |_| {
                                                let id = mid_sum.clone();
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let _ = tauri_bridge::invoke::<_, String>(
                                                        "regenerate_meeting_summary",
                                                        &IdArg { id },
                                                    ).await;
                                                    refresh();
                                                });
                                            }
                                        >
                                            "Regenerate Summary"
                                        </button>
                                    </div>
                                </div>

                                <div class="segmented">
                                    <button class=move || if detail_tab.get() == "thoughts" { "seg-btn active" } else { "seg-btn" } on:click=move |_| set_detail_tab.set("thoughts")>"My thoughts"</button>
                                    <button class=move || if detail_tab.get() == "summary" { "seg-btn active" } else { "seg-btn" } on:click=move |_| set_detail_tab.set("summary")>"Summary"</button>
                                    <button class=move || if detail_tab.get() == "transcript" { "seg-btn active" } else { "seg-btn" } on:click=move |_| set_detail_tab.set("transcript")>"Transcript"</button>
                                    <button class=move || if detail_tab.get() == "todos" { "seg-btn active" } else { "seg-btn" } on:click=move |_| set_detail_tab.set("todos")>"Action Items"</button>
                                </div>

                                {move || match detail_tab.get() {
                                    "thoughts" => view! {
                                        <textarea
                                            class="textarea"
                                            rows="10"
                                            placeholder="Jot private thoughts during the meeting…"
                                            prop:value=notes_val
                                            on:input=move |ev| set_notes_val.set(event_target_value(&ev))
                                        />
                                    }.into_any(),
                                    "summary" => {
                                        let summary_txt = m_summary.get_value();
                                        view! {
                                        <div class="card-stone" style="white-space:pre-wrap;line-height:1.55;">
                                            {if summary_txt.trim().is_empty() {
                                                "No summary generated yet. Click 'Regenerate Summary' after recording.".to_string()
                                            } else {
                                                summary_txt
                                            }}
                                        </div>
                                    }.into_any()
                                    },
                                    "transcript" => {
                                        let q = transcript_search.get().to_lowercase();
                                        let segs = m_transcript.get_value().into_iter().filter(|s| {
                                            q.is_empty() || s.text.to_lowercase().contains(&q) || s.speaker_name.to_lowercase().contains(&q)
                                        }).collect::<Vec<_>>();
                                        view! {
                                            <div style="display:flex;flex-direction:column;gap:10px;">
                                                <input
                                                    class="input"
                                                    placeholder="Search transcript (Ctrl+F)…"
                                                    prop:value=transcript_search
                                                    on:input=move |ev| set_transcript_search.set(event_target_value(&ev))
                                                />
                                                {if segs.is_empty() {
                                                    view! { <div style="color:var(--ink-muted);">"No transcript segments."</div> }.into_any()
                                                } else {
                                                    segs.into_iter().map(|seg| view! {
                                                        <div style="display:flex;gap:10px;align-items:flex-start;">
                                                            <span class="speaker-chip" style=format!("background:{};", seg.speaker_color)>
                                                                {seg.speaker_name}
                                                            </span>
                                                            <span style="line-height:1.45;">{seg.text}</span>
                                                        </div>
                                                    }).collect_view().into_any()
                                                }}
                                            </div>
                                        }.into_any()
                                    },
                                    _ => view! {
                                        <div style="display:flex;flex-direction:column;gap:8px;">
                                            <div style="display:flex;gap:8px;">
                                                <input
                                                    class="input"
                                                    placeholder="Add action item…"
                                                    prop:value=new_todo
                                                    on:input=move |ev| set_new_todo.set(event_target_value(&ev))
                                                />
                                                <button
                                                    class="btn btn-teal btn-sm"
                                                    on:click=move |_| {
                                                        let t = new_todo.get();
                                                        let mid = mid_todo.get_value();
                                                        if t.trim().is_empty() { return; }
                                                        wasm_bindgen_futures::spawn_local(async move {
                                                            let _ = tauri_bridge::invoke::<_, ()>(
                                                                "add_todo",
                                                                &AddTodoArg { meeting_id: Some(mid), title: t },
                                                            ).await;
                                                            set_new_todo.set(String::new());
                                                            refresh();
                                                        });
                                                    }
                                                >
                                                    "Add"
                                                </button>
                                            </div>
                                            <For
                                                each=move || todos.get()
                                                key=|t| t.id.clone()
                                                children=|t| view! {
                                                    <div class="history-row" style="padding:10px 14px;">
                                                        <span>{t.title}</span>
                                                        <span class="mono-badge">{t.status}</span>
                                                    </div>
                                                }
                                            />
                                        </div>
                                    }.into_any(),
                                }}
                            </div>
                        }
                    }}
                </Show>
            </div>
        </div>
    }
}
