use crate::components::icons::{IconRecordDot, IconStop};
use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{
    FolderItem, MeetingItem, MeetingPhase, NotetakerCaptureSource, SharedAppState, TodoItem,
    UserPrefs,
};
use serde::Serialize;
use wasm_bindgen::JsCast;

#[derive(Serialize)]
struct AskArg {
    meeting_id: Option<String>,
    question: String,
}

#[derive(Serialize)]
struct IdArg {
    id: String,
    profile_id: Option<String>,
}

#[derive(Serialize)]
struct StartMeetingArg {
    source: Option<NotetakerCaptureSource>,
    folder_id: Option<String>,
    title: Option<String>,
}

#[derive(Serialize)]
struct ImportMediaPathArg {
    path: String,
    title: Option<String>,
    folder_id: Option<String>,
}

#[derive(Serialize)]
struct ImportMediaBytesArg {
    file_name: String,
    bytes: Vec<u8>,
    title: Option<String>,
    folder_id: Option<String>,
}

#[derive(Serialize)]
struct UpdatePrefsArg {
    prefs: UserPrefs,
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
    let (media_path, set_media_path) = signal(String::new());
    let (import_status, set_import_status) = signal::<Option<String>>(None);
    let (is_importing, set_is_importing) = signal(false);
    let (sum_profile_id, set_sum_profile_id) = signal::<String>("default".to_string());
    let (title_val, set_title_val) = signal(String::new());
    let (notes_val, set_notes_val) = signal(String::new());
    let (last_synced_id, set_last_synced_id) = signal::<Option<String>>(None);

    let capture_source = move || state.get().prefs.notetaker_capture_source;
    let set_capture_source = move |src: NotetakerCaptureSource| {
        let mut p = state.get().prefs;
        p.notetaker_capture_source = src;
        wasm_bindgen_futures::spawn_local(async move {
            let _ =
                tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
        });
    };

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

    Effect::new(move |_| {
        if let Some(m) = selected_meeting() {
            if last_synced_id.get_untracked().as_deref() != Some(&m.id) {
                set_last_synced_id.set(Some(m.id.clone()));
                set_title_val.set(m.title.clone());
                set_notes_val.set(m.notes.clone());
            }
        }
    });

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
                <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;">
                    <div class="segmented" title="Audio source for recording">
                        {[
                            (NotetakerCaptureSource::MicAndSystem, "Mic + Video Sound"),
                            (NotetakerCaptureSource::SystemOnly, "Video / System Sound"),
                            (NotetakerCaptureSource::MicOnly, "Mic Only"),
                        ]
                        .into_iter()
                        .map(|(src, lbl)| {
                            view! {
                                <button
                                    class=move || if capture_source() == src { "seg-btn active" } else { "seg-btn" }
                                    on:click=move |_| set_capture_source(src)
                                >
                                    {lbl}
                                </button>
                            }
                        })
                        .collect_view()}
                    </div>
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
                        MeetingPhase::Summarizing { .. } => view! {
                            <button class="btn btn-lilac" disabled=true>
                                "Transcribing & Summarizing…"
                            </button>
                        }.into_any(),
                        _ => view! {
                            <button
                                class="btn btn-teal"
                                on:click=move |_| {
                                    let src = capture_source();
                                    wasm_bindgen_futures::spawn_local(async move {
                                        let _ = tauri_bridge::invoke::<_, ()>(
                                            "start_meeting_recording",
                                            &StartMeetingArg {
                                                source: Some(src),
                                                folder_id: None,
                                                title: None,
                                            },
                                        )
                                        .await;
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

            // Video / Audio File -> Auto-Notes Importer
            <div class="card" style="display:flex;flex-direction:column;gap:10px;">
                <div style="display:flex;justify-content:space-between;align-items:center;gap:10px;flex-wrap:wrap;">
                    <div>
                        <div style="font-weight:600;font-size:0.95rem;">"Video & Audio File to Notes"</div>
                        <div style="font-size:0.82rem;color:var(--ink-muted);">
                            "Pick any video (MP4, MKV, WebM, MOV) or audio file to extract sound, transcribe, and generate AI notes automatically."
                        </div>
                    </div>
                    <label class="btn btn-teal btn-sm" style="cursor:pointer;">
                        "Choose Video / Audio File"
                        <input
                            type="file"
                            accept="video/*,audio/*,.mp4,.mkv,.webm,.mov,.mp3,.m4a,.wav,.ogg,.flac"
                            style="display:none;"
                            on:change=move |ev| {
                                let Some(target) = ev.target() else { return; };
                                let Ok(input) = target.dyn_into::<web_sys::HtmlInputElement>() else { return; };
                                let Some(files) = input.files() else { return; };
                                let Some(file) = files.get(0) else { return; };
                                let fname = file.name();
                                let blob: web_sys::Blob = file.into();
                                set_is_importing.set(true);
                                set_import_status.set(Some(format!("Decoding & transcribing '{fname}'…")));
                                wasm_bindgen_futures::spawn_local(async move {
                                    let buf_res = wasm_bindgen_futures::JsFuture::from(blob.array_buffer()).await;
                                    match buf_res {
                                        Ok(js_buf) => {
                                            let bytes = js_sys::Uint8Array::new(&js_buf).to_vec();
                                            match tauri_bridge::invoke::<_, MeetingItem>(
                                                "import_media_bytes_for_notetaker",
                                                &ImportMediaBytesArg {
                                                    file_name: fname.clone(),
                                                    bytes,
                                                    title: None,
                                                    folder_id: None,
                                                },
                                            )
                                            .await
                                            {
                                                Ok(item) => {
                                                    set_import_status.set(Some(format!("Created notes & summary for '{}'", item.title)));
                                                    set_selected_id.set(Some(item.id.clone()));
                                                    set_last_synced_id.set(None);
                                                    refresh();
                                                }
                                                Err(err) => set_import_status.set(Some(format!("Error: {err}"))),
                                            }
                                        }
                                        Err(_) => set_import_status.set(Some("Could not read selected file bytes.".into())),
                                    }
                                    set_is_importing.set(false);
                                });
                            }
                        />
                    </label>
                </div>
                <div style="display:flex;gap:8px;flex-wrap:wrap;">
                    <input
                        class="input"
                        style="flex:1;min-width:220px;"
                        placeholder="Or paste full local file path (e.g. C:\\Videos\\lecture.mp4)…"
                        prop:value=media_path
                        on:input=move |ev| set_media_path.set(event_target_value(&ev))
                    />
                    <button
                        class="btn btn-lilac btn-sm"
                        disabled=is_importing
                        on:click=move |_| {
                            let path = media_path.get();
                            if path.trim().is_empty() { return; }
                            set_is_importing.set(true);
                            set_import_status.set(Some("Extracting video sound, transcribing & summarizing…".into()));
                            wasm_bindgen_futures::spawn_local(async move {
                                match tauri_bridge::invoke::<_, MeetingItem>(
                                    "import_media_file_for_notetaker",
                                    &ImportMediaPathArg {
                                        path,
                                        title: None,
                                        folder_id: None,
                                    },
                                )
                                .await
                                {
                                    Ok(item) => {
                                        set_import_status.set(Some(format!("Created video notes for '{}'", item.title)));
                                        set_selected_id.set(Some(item.id.clone()));
                                        set_last_synced_id.set(None);
                                        set_media_path.set(String::new());
                                        refresh();
                                    }
                                    Err(err) => set_import_status.set(Some(format!("Error: {err}"))),
                                }
                                set_is_importing.set(false);
                            });
                        }
                    >
                        {move || if is_importing.get() { "Processing…" } else { "Transcribe Path" }}
                    </button>
                </div>
                <Show when=move || import_status.get().is_some()>
                    <div class="card-stone" style="font-size:0.84rem;padding:8px 12px;">
                        {move || import_status.get().unwrap_or_default()}
                    </div>
                </Show>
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

            <div class="notetaker-layout">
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
                        let Some(m) = selected_meeting() else {
                            return view! { <div/> }.into_any();
                        };
                        let mid_sum = m.id.clone();
                        let mid_save = m.id.clone();
                        let mid_todo = m.id.clone();

                        view! {
                            <div class="card" style="display:flex;flex-direction:column;gap:14px;">
                                <div style="display:flex;justify-content:space-between;align-items:center;gap:10px;flex-wrap:wrap;">
                                    <input
                                        class="input"
                                        style="font-family:var(--font-display);font-size:1.45rem;flex:1;min-width:210px;"
                                        prop:value=title_val
                                        on:input=move |ev| set_title_val.set(event_target_value(&ev))
                                    />
                                    <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;">
                                        <select
                                            class="select"
                                            style="max-width:210px;"
                                            prop:value=sum_profile_id
                                            on:change=move |ev| set_sum_profile_id.set(event_target_value(&ev))
                                        >
                                            <option value="default">"Default Summarizer AI"</option>
                                            {move || {
                                                state
                                                    .get()
                                                    .prefs
                                                    .ai_profiles
                                                    .into_iter()
                                                    .map(|p| {
                                                        let pid = p.id.clone();
                                                        view! { <option value=pid>{p.name}</option> }
                                                    })
                                                    .collect_view()
                                            }}
                                        </select>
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
                                                let pid = sum_profile_id.get();
                                                let profile_id = if pid == "default" { None } else { Some(pid) };
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let _ = tauri_bridge::invoke::<_, String>(
                                                        "regenerate_meeting_summary",
                                                        &IdArg { id, profile_id },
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
                                            placeholder="Jot private thoughts during the meeting or video…"
                                            prop:value=notes_val
                                            on:input=move |ev| set_notes_val.set(event_target_value(&ev))
                                        />
                                    }.into_any(),
                                    "summary" => {
                                        let summary_txt = selected_meeting().map(|item| item.summary).unwrap_or_default();
                                        view! {
                                        <div class="card-stone" style="white-space:pre-wrap;line-height:1.58;">
                                            {if summary_txt.trim().is_empty() {
                                                "No summary generated yet. Click 'Regenerate Summary' after recording or importing video.".to_string()
                                            } else {
                                                summary_txt
                                            }}
                                        </div>
                                    }.into_any()
                                    },
                                    "transcript" => {
                                        let q = transcript_search.get().to_lowercase();
                                        let segs = selected_meeting()
                                            .map(|item| item.transcript)
                                            .unwrap_or_default()
                                            .into_iter()
                                            .filter(|s| {
                                                q.is_empty() || s.text.to_lowercase().contains(&q) || s.speaker_name.to_lowercase().contains(&q)
                                            })
                                            .collect::<Vec<_>>();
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
                                                    segs.into_iter().map(|seg| {
                                                        let mins = seg.start_ms / 60_000;
                                                        let secs = (seg.start_ms % 60_000) / 1000;
                                                        view! {
                                                        <div style="display:flex;gap:10px;align-items:flex-start;">
                                                            <span class="speaker-chip" style=format!("background:{};", seg.speaker_color)>
                                                                {format!("{} · {:02}:{:02}", seg.speaker_name, mins, secs)}
                                                            </span>
                                                            <span style="line-height:1.45;">{seg.text}</span>
                                                        </div>
                                                    }}).collect_view().into_any()
                                                }}
                                            </div>
                                        }.into_any()
                                    },
                                    _ => {
                                        let mid_add = mid_todo.clone();
                                        view! {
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
                                                        let mid = mid_add.clone();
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
                                    }.into_any()
                                    },
                                }}
                            </div>
                        }.into_any()
                    }}
                </Show>
            </div>
        </div>
    }
}
