use crate::components::icons::{
    IconCheck, IconCopy, IconDownload, IconFolder, IconRecordDot, IconSparkles, IconStop,
    IconTrash, IconVideo,
};
use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{
    AskNotetakerResponse, FolderItem, KbSearchResult, MeetingItem, MeetingPhase,
    NotetakerCaptureSource, SharedAppState, TodoItem, UserPrefs,
};
use serde::Serialize;
use wasm_bindgen::JsCast;

#[derive(Serialize)]
struct AskArg {
    meeting_id: Option<String>,
    question: String,
    scope: Option<String>,
}

#[derive(Serialize)]
struct RegenArg {
    id: String,
    profile_id: Option<String>,
    summary_style: Option<String>,
    summary_language: Option<String>,
}

#[derive(Serialize)]
struct MeetingIdOnlyArg {
    id: String,
}

#[derive(Serialize)]
struct AssignFolderArg {
    id: String,
    folder_id: Option<String>,
}

#[derive(Serialize)]
struct ToggleTodoArg {
    id: String,
    done: bool,
}

#[derive(Serialize)]
struct CopyArg {
    text: String,
}

#[derive(Serialize)]
struct StartMeetingArg {
    source: Option<NotetakerCaptureSource>,
    folder_id: Option<String>,
    title: Option<String>,
    audio_language: Option<String>,
    summary_language: Option<String>,
}

#[derive(Serialize)]
struct ImportMediaPathArg {
    path: String,
    title: Option<String>,
    folder_id: Option<String>,
    audio_language: Option<String>,
    summary_language: Option<String>,
}

#[derive(Serialize)]
struct ImportMediaBytesArg {
    file_name: String,
    bytes: Vec<u8>,
    title: Option<String>,
    folder_id: Option<String>,
    audio_language: Option<String>,
    summary_language: Option<String>,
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
    due_at: Option<String>,
    remind_at: Option<String>,
}

#[derive(Serialize)]
struct UpdateTodoScheduleArg {
    id: String,
    due_at: Option<String>,
    remind_at: Option<String>,
}

#[derive(Serialize)]
struct ExportIcsArg {
    meeting_id: String,
}

fn is_timestamp_token(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() >= 6
        && b[0] == b'['
        && b[b.len() - 1] == b']'
        && b.contains(&b':')
        && b[1..b.len() - 1]
            .iter()
            .all(|c| c.is_ascii_digit() || *c == b':')
    {
        return true;
    }
    false
}

/// Safely tokenize inline `**bold**`, `` `code` ``, and `[MM:SS]` timestamps into Leptos nodes (XSS-free).
fn render_inline_prose(line: &str) -> AnyView {
    let mut nodes: Vec<AnyView> = Vec::new();
    let mut rest = line;
    while !rest.is_empty() {
        let next_bold = rest.find("**");
        let next_code = rest.find('`');
        let next_ts = rest.find('[').filter(|&i| {
            rest[i..]
                .find(']')
                .is_some_and(|end| is_timestamp_token(&rest[i..=i + end]))
        });

        let earliest = [
            next_bold.map(|i| (i, 0u8)),
            next_code.map(|i| (i, 1u8)),
            next_ts.map(|i| (i, 2u8)),
        ]
        .into_iter()
        .flatten()
        .min_by_key(|x| x.0);

        match earliest {
            None => {
                nodes.push(view! { <span>{rest.to_string()}</span> }.into_any());
                break;
            }
            Some((idx, kind)) => {
                if idx > 0 {
                    nodes.push(view! { <span>{rest[..idx].to_string()}</span> }.into_any());
                }
                if kind == 0 {
                    let after = &rest[idx + 2..];
                    if let Some(close) = after.find("**") {
                        let inner = after[..close].to_string();
                        nodes.push(view! { <strong>{inner}</strong> }.into_any());
                        rest = &after[close + 2..];
                    } else {
                        nodes.push(view! { <span>{rest[idx..].to_string()}</span> }.into_any());
                        break;
                    }
                } else if kind == 1 {
                    let after = &rest[idx + 1..];
                    if let Some(close) = after.find('`') {
                        let inner = after[..close].to_string();
                        let cls = if is_timestamp_token(&inner) {
                            "sum-ts"
                        } else {
                            "sum-tag"
                        };
                        nodes.push(view! { <code class=cls>{inner}</code> }.into_any());
                        rest = &after[close + 1..];
                    } else {
                        nodes.push(view! { <span>{rest[idx..].to_string()}</span> }.into_any());
                        break;
                    }
                } else {
                    let after = &rest[idx..];
                    if let Some(close) = after.find(']') {
                        let tok = after[..=close].to_string();
                        nodes.push(view! { <span class="sum-ts">{tok}</span> }.into_any());
                        rest = &after[close + 1..];
                    } else {
                        nodes.push(view! { <span>{rest[idx..].to_string()}</span> }.into_any());
                        break;
                    }
                }
            }
        }
    }
    view! { <>{nodes}</> }.into_any()
}

fn render_summary_markdown(md: &str) -> AnyView {
    let lines: Vec<String> = md.lines().map(str::to_string).collect();
    let views: Vec<AnyView> = lines
        .into_iter()
        .filter_map(|line| {
            let t = line.trim();
            if t.is_empty() {
                return None;
            }
            if let Some(h2) = t.strip_prefix("## ") {
                let txt = h2.to_string();
                Some(view! { <h2 class="sum-h2">{render_inline_prose(&txt)}</h2> }.into_any())
            } else if let Some(h3) = t.strip_prefix("### ") {
                let txt = h3.to_string();
                Some(view! { <h3 class="sum-h3">{render_inline_prose(&txt)}</h3> }.into_any())
            } else if let Some(q) = t.strip_prefix("> ") {
                let txt = q.to_string();
                Some(
                    view! { <div class="sum-callout">{render_inline_prose(&txt)}</div> }.into_any(),
                )
            } else if let Some(chk) = t
                .strip_prefix("- [ ] ")
                .or_else(|| t.strip_prefix("* [ ] "))
            {
                let txt = chk.to_string();
                Some(
                    view! {
                        <div class="sum-check">
                            <span class="sum-box"></span>
                            <span>{render_inline_prose(&txt)}</span>
                        </div>
                    }
                    .into_any(),
                )
            } else if let Some(chk) = t
                .strip_prefix("- [x] ")
                .or_else(|| t.strip_prefix("- [X] "))
                .or_else(|| t.strip_prefix("* [x] "))
            {
                let txt = chk.to_string();
                Some(
                    view! {
                        <div class="sum-check done">
                            <span class="sum-box checked"><IconCheck size=11 /></span>
                            <span>{render_inline_prose(&txt)}</span>
                        </div>
                    }
                    .into_any(),
                )
            } else if let Some(b) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
                let txt = b.to_string();
                Some(
                    view! {
                        <div class="sum-bullet">
                            <span class="sum-dot"></span>
                            <span>{render_inline_prose(&txt)}</span>
                        </div>
                    }
                    .into_any(),
                )
            } else {
                let txt = t.to_string();
                Some(view! { <p class="sum-p">{render_inline_prose(&txt)}</p> }.into_any())
            }
        })
        .collect();
    view! { <div class="summary-prose">{views}</div> }.into_any()
}

fn export_markdown_file(title: &str, summary: &str, notes: &str, transcript_txt: &str) {
    let mut doc = format!("# {title}\n\n{summary}");
    if !notes.trim().is_empty() {
        doc.push_str(&format!("\n\n## My Notes\n{}\n", notes.trim()));
    }
    if !transcript_txt.trim().is_empty() {
        doc.push_str(&format!("\n\n## Transcript\n{}\n", transcript_txt.trim()));
    }
    let Some(win) = web_sys::window() else {
        return;
    };
    let Some(document) = win.document() else {
        return;
    };
    let Ok(el) = document.create_element("a") else {
        return;
    };
    let encoded = js_sys::encode_uri_component(&doc);
    let safe_name: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    let _ = el.set_attribute(
        "href",
        &format!("data:text/markdown;charset=utf-8,{encoded}"),
    );
    let _ = el.set_attribute("download", &format!("{safe_name}_notes.md"));
    if let Ok(html) = el.dyn_into::<web_sys::HtmlElement>() {
        html.click();
    }
}

#[component]
pub fn HubNotetakerView(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let (meetings, set_meetings) = signal::<Vec<MeetingItem>>(Vec::new());
    let (folders, set_folders) = signal::<Vec<FolderItem>>(Vec::new());
    let (todos, set_todos) = signal::<Vec<TodoItem>>(Vec::new());
    let (selected_id, set_selected_id) = signal::<Option<String>>(None);
    let (folder_filter, set_folder_filter) = signal::<Option<String>>(None);
    let (detail_tab, set_detail_tab) = signal("summary");
    let (ask_input, set_ask_input) = signal(String::new());
    let (ask_scope, set_ask_scope) = signal("meeting");
    let (ask_answer, set_ask_answer) = signal::<Option<String>>(None);
    let (ask_citations, set_ask_citations) = signal::<Vec<KbSearchResult>>(Vec::new());
    let (is_asking, set_is_asking) = signal(false);
    let (ics_notice, set_ics_notice) = signal::<Option<String>>(None);
    let (new_folder_name, set_new_folder_name) = signal(String::new());
    let (transcript_search, set_transcript_search) = signal(String::new());
    let (new_todo, set_new_todo) = signal(String::new());
    let (todo_scope_all, set_todo_scope_all) = signal(false);
    let (media_path, set_media_path) = signal(String::new());
    let (import_status, set_import_status) = signal::<Option<String>>(None);
    let (is_importing, set_is_importing) = signal(false);
    let (is_drag_over, set_is_drag_over) = signal(false);
    let (is_regenerating, set_is_regenerating) = signal(false);
    let (copied_summary, set_copied_summary) = signal(false);
    let (sum_profile_id, set_sum_profile_id) = signal::<String>("default".to_string());
    let (sum_style, set_sum_style) = signal::<String>("balanced".to_string());
    let (audio_lang, set_audio_lang) = signal::<String>("auto".to_string());
    let (sum_lang, set_sum_lang) = signal::<String>("auto".to_string());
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
                if selected_id.get_untracked().is_none()
                    || !ms
                        .iter()
                        .any(|m| Some(&m.id) == selected_id.get_untracked().as_ref())
                {
                    set_selected_id.set(ms.first().map(|f| f.id.clone()));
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

    let filtered_meetings = move || {
        let ff = folder_filter.get();
        meetings
            .get()
            .into_iter()
            .filter(|m| ff.as_ref().is_none_or(|f| m.folder_id.as_ref() == Some(f)))
            .collect::<Vec<_>>()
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

    let process_uploaded_file = move |file: web_sys::File| {
        let fname = file.name();
        let blob: web_sys::Blob = file.into();
        let cur_folder = folder_filter.get_untracked();
        set_is_importing.set(true);
        set_import_status.set(Some(format!(
            "Extracting sound, transcribing & summarizing '{fname}'…"
        )));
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
                            folder_id: cur_folder,
                            audio_language: Some(audio_lang.get_untracked()),
                            summary_language: Some(sum_lang.get_untracked()),
                        },
                    )
                    .await
                    {
                        Ok(item) => {
                            set_import_status.set(Some(format!(
                                "Ready: Structured notes & summary created for '{}'",
                                item.title
                            )));
                            set_selected_id.set(Some(item.id.clone()));
                            set_last_synced_id.set(None);
                            set_detail_tab.set("summary");
                            refresh();
                        }
                        Err(err) => set_import_status.set(Some(format!("Error: {err}"))),
                    }
                }
                Err(_) => set_import_status.set(Some("Could not read selected file bytes.".into())),
            }
            set_is_importing.set(false);
        });
    };

    let run_ask = move |_| {
        let q = ask_input.get();
        if q.trim().is_empty() || is_asking.get() {
            return;
        }
        let mid = selected_id.get();
        let scope = Some(ask_scope.get().to_string());
        set_is_asking.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke::<_, AskNotetakerResponse>(
                "ask_notetaker",
                &AskArg {
                    meeting_id: mid,
                    question: q,
                    scope,
                },
            )
            .await
            {
                Ok(resp) => {
                    set_ask_answer.set(Some(resp.answer));
                    set_ask_citations.set(resp.citations);
                }
                Err(err) => {
                    set_ask_answer.set(Some(err));
                    set_ask_citations.set(Vec::new());
                }
            }
            set_is_asking.set(false);
        });
    };

    view! {
        <div class="page-container">
            <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px;">
                <div>
                    <h1 class="display-title">"Meeting & Video " <em>"Notetaker"</em></h1>
                    <p style="margin:4px 0 0;color:var(--ink-muted);font-size:0.92rem;">
                        "Bot-free call capture, drag-and-drop Video-to-Notes, English & বাংলা AI summaries."
                    </p>
                </div>
                <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;">
                    <select
                        class="select"
                        style="max-width:165px;"
                        title="Spoken audio language for recording & imported videos"
                        prop:value=audio_lang
                        on:change=move |ev| set_audio_lang.set(event_target_value(&ev))
                    >
                        <option value="auto">"Audio: Auto / বাংলা+EN"</option>
                        <option value="bn">"Audio: বাংলা (Bengali)"</option>
                        <option value="en">"Audio: English"</option>
                    </select>
                    <div class="segmented" title="Audio source for recording">
                        {[
                            (NotetakerCaptureSource::MicAndSystem, "Mic + Video"),
                            (NotetakerCaptureSource::SystemOnly, "System Audio"),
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
                                <span class="spin-ring"></span>
                                "Transcribing & Summarizing…"
                            </button>
                        }.into_any(),
                        _ => view! {
                            <button
                                class="btn btn-teal"
                                on:click=move |_| {
                                    let src = capture_source();
                                    let cur_folder = folder_filter.get_untracked();
                                    wasm_bindgen_futures::spawn_local(async move {
                                        let _ = tauri_bridge::invoke::<_, ()>(
                                            "start_meeting_recording",
                                            &StartMeetingArg {
                                                source: Some(src),
                                                folder_id: cur_folder,
                                                title: None,
                                                audio_language: Some(audio_lang.get_untracked()),
                                                summary_language: Some(sum_lang.get_untracked()),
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

            // Tactile Video / Audio File -> Auto-Notes Dropzone
            <div
                class=move || if is_drag_over.get() { "card video-dropzone drag-over" } else { "card video-dropzone" }
                on:dragover=move |ev: web_sys::DragEvent| {
                    ev.prevent_default();
                    set_is_drag_over.set(true);
                }
                on:dragleave=move |_| set_is_drag_over.set(false)
                on:drop=move |ev: web_sys::DragEvent| {
                    ev.prevent_default();
                    set_is_drag_over.set(false);
                    if let Some(dt) = ev.data_transfer() {
                        if let Some(files) = dt.files() {
                            if let Some(file) = files.get(0) {
                                process_uploaded_file(file);
                            }
                        }
                    }
                }
            >
                <div style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;">
                    <div style="display:flex;align-items:center;gap:12px;">
                        <div class="drop-icon-badge">
                            <IconVideo size=20 />
                        </div>
                        <div>
                            <div style="font-weight:600;font-size:0.96rem;">"Drag & Drop Video or Audio → Instant AI Summary"</div>
                            <div style="font-size:0.82rem;color:var(--ink-muted);">
                                "Drop MP4, MKV, WebM, MOV, MP3, M4A, or WAV here (or pick a file) for chapters, takeaways & tasks."
                            </div>
                        </div>
                    </div>
                    <label class="btn btn-teal btn-sm" style="cursor:pointer;">
                        "Choose Video / Audio"
                        <input
                            type="file"
                            accept="video/*,audio/*,.mp4,.mkv,.webm,.mov,.mp3,.m4a,.wav,.ogg,.flac"
                            style="display:none;"
                            on:change=move |ev| {
                                let Some(target) = ev.target() else { return; };
                                let Ok(input) = target.dyn_into::<web_sys::HtmlInputElement>() else { return; };
                                let Some(files) = input.files() else { return; };
                                let Some(file) = files.get(0) else { return; };
                                process_uploaded_file(file);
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
                            let cur_folder = folder_filter.get_untracked();
                            set_is_importing.set(true);
                            set_import_status.set(Some("Extracting video sound, transcribing & summarizing…".into()));
                            wasm_bindgen_futures::spawn_local(async move {
                                match tauri_bridge::invoke::<_, MeetingItem>(
                                    "import_media_file_for_notetaker",
                                    &ImportMediaPathArg {
                                        path,
                                        title: None,
                                        folder_id: cur_folder,
                                        audio_language: Some(audio_lang.get_untracked()),
                                        summary_language: Some(sum_lang.get_untracked()),
                                    },
                                )
                                .await
                                {
                                    Ok(item) => {
                                        set_import_status.set(Some(format!("Ready: Video notes created for '{}'", item.title)));
                                        set_selected_id.set(Some(item.id.clone()));
                                        set_last_synced_id.set(None);
                                        set_media_path.set(String::new());
                                        set_detail_tab.set("summary");
                                        refresh();
                                    }
                                    Err(err) => set_import_status.set(Some(format!("Error: {err}"))),
                                }
                                set_is_importing.set(false);
                            });
                        }
                    >
                        <Show when=move || is_importing.get()>
                            <span class="spin-ring"></span>
                        </Show>
                        {move || if is_importing.get() { "Processing…" } else { "Transcribe Path" }}
                    </button>
                </div>
                <Show when=move || import_status.get().is_some()>
                    <div class="card-stone" style="font-size:0.84rem;padding:8px 12px;display:flex;align-items:center;gap:8px;">
                        <Show when=move || is_importing.get()>
                            <span class="spin-ring"></span>
                        </Show>
                        <span>{move || import_status.get().unwrap_or_default()}</span>
                    </div>
                </Show>
            </div>

            // Ask Anything Bar (Scoped: This Meeting or Everything Knowledge Base)
            <div class="card" style="display:flex;flex-direction:column;gap:10px;">
                <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;">
                    <span class="stat-label">"Ask Anything (Local RAG + AI)"</span>
                    <div class="segmented">
                        <button
                            class=move || if ask_scope.get() == "meeting" { "seg-btn active" } else { "seg-btn" }
                            on:click=move |_| set_ask_scope.set("meeting")
                        >"This Note / Meeting"</button>
                        <button
                            class=move || if ask_scope.get() == "everything" { "seg-btn active" } else { "seg-btn" }
                            on:click=move |_| set_ask_scope.set("everything")
                        >"Everything (KB)"</button>
                    </div>
                </div>
                <div style="display:flex;gap:8px;">
                    <input
                        class="input"
                        placeholder="Ask anything about your videos, notes & history (English বা বাংলা)…"
                        prop:value=ask_input
                        on:input=move |ev| set_ask_input.set(event_target_value(&ev))
                        on:keydown=move |ev: web_sys::KeyboardEvent| {
                            if ev.key() == "Enter" {
                                let q = ask_input.get();
                                if !q.trim().is_empty() && !is_asking.get() {
                                    let mid = selected_id.get();
                                    let scope = Some(ask_scope.get().to_string());
                                    set_is_asking.set(true);
                                    wasm_bindgen_futures::spawn_local(async move {
                                        match tauri_bridge::invoke::<_, AskNotetakerResponse>(
                                            "ask_notetaker",
                                            &AskArg { meeting_id: mid, question: q, scope },
                                        ).await {
                                            Ok(resp) => {
                                                set_ask_answer.set(Some(resp.answer));
                                                set_ask_citations.set(resp.citations);
                                            }
                                            Err(err) => {
                                                set_ask_answer.set(Some(err));
                                                set_ask_citations.set(Vec::new());
                                            }
                                        }
                                        set_is_asking.set(false);
                                    });
                                }
                            }
                        }
                    />
                    <button class="btn btn-lilac" disabled=is_asking on:click=run_ask>
                        <Show when=move || is_asking.get() fallback=|| view! { <IconSparkles size=14 /> }>
                            <span class="spin-ring"></span>
                        </Show>
                        {move || if is_asking.get() { "Thinking…" } else { "Ask AI" }}
                    </button>
                </div>
                <Show when=move || ask_answer.get().is_some()>
                    <div class="card-stone" style="font-size:0.92rem;">
                        {move || render_summary_markdown(&ask_answer.get().unwrap_or_default())}
                        <Show when=move || !ask_citations.get().is_empty()>
                            <div style="margin-top:10px;padding-top:8px;border-top:1px solid var(--border-subtle);display:flex;gap:6px;flex-wrap:wrap;align-items:center;">
                                <span style="font-size:0.75rem;color:var(--ink-muted);font-weight:600;">"Sources:"</span>
                                {move || ask_citations.get().into_iter().map(|cit| {
                                    let ts: String = cit.created_at.chars().take(10).collect();
                                    let lbl = format!("[{} · {} · {}]", cit.source_type, cit.source_title, ts);
                                    let sid = cit.source_id.clone();
                                    let stype = cit.source_type.clone();
                                    view! {
                                        <button
                                            class="btn btn-sm btn-ghost"
                                            style="font-size:0.74rem;padding:2px 8px;"
                                            on:click=move |_| {
                                                if stype == "meeting" {
                                                    set_selected_id.set(Some(sid.clone()));
                                                    set_detail_tab.set("summary");
                                                }
                                            }
                                        >
                                            {lbl}
                                        </button>
                                    }
                                }).collect_view()}
                            </div>
                        </Show>
                    </div>
                </Show>
            </div>

            // Interactive Folders bar
            <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;">
                <span style="font-size:0.82rem;font-weight:600;color:var(--ink-muted);display:inline-flex;align-items:center;gap:5px;">
                    <IconFolder size=14 />
                    "Folders:"
                </span>
                <button
                    class=move || if folder_filter.get().is_none() { "btn btn-sm btn-teal" } else { "btn btn-sm" }
                    on:click=move |_| set_folder_filter.set(None)
                >
                    {move || format!("All ({})", meetings.get().len())}
                </button>
                <For
                    each=move || folders.get()
                    key=|f| f.id.clone()
                    children=move |f| {
                        let fid = f.id.clone();
                        let fid_cmp = f.id.clone();
                        view! {
                            <button
                                class=move || if folder_filter.get().as_deref() == Some(&fid_cmp) { "btn btn-sm btn-teal" } else { "btn btn-sm" }
                                on:click=move |_| set_folder_filter.set(Some(fid.clone()))
                            >
                                {format!("{} ({})", f.name, f.meeting_count)}
                            </button>
                        }
                    }
                />
                <input
                    class="input"
                    style="max-width:165px;padding:5px 10px;"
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
                    <div class="stat-label" style="padding:4px 8px;">"Recorded Meetings & Videos"</div>
                    <Show
                        when=move || !filtered_meetings().is_empty()
                        fallback=|| view! {
                            <div style="padding:18px 10px;color:var(--ink-muted);font-size:0.86rem;text-align:center;">
                                "No meetings or video notes in this view yet."
                            </div>
                        }
                    >
                        <For
                            each=filtered_meetings
                            key=|m| m.id.clone()
                            children=move |m| {
                                let mid = m.id.clone();
                                let mid_cmp = m.id.clone();
                                let mins = m.recorded_ms / 60_000;
                                let secs = (m.recorded_ms % 60_000) / 1000;
                                let words: usize = m.transcript.iter().map(|s| s.text.split_whitespace().count()).sum();
                                view! {
                                    <button
                                        class=move || if selected_id.get().as_deref() == Some(&mid_cmp) { "nav-item active" } else { "nav-item" }
                                        on:click=move |_| set_selected_id.set(Some(mid.clone()))
                                    >
                                        <div style="min-width:0;width:100%;">
                                            <div style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">{m.title.clone()}</div>
                                            <div style="font-size:0.74rem;color:var(--ink-muted);font-weight:400;margin-top:2px;">
                                                {format!("{} · {:02}:{:02} · {} words", m.created_at.format("%b %d"), mins, secs, words)}
                                            </div>
                                        </div>
                                    </button>
                                }
                            }
                        />
                    </Show>
                </div>

                // Right Meeting Detail / Editorial Summary & Notepad
                <Show
                    when=move || selected_meeting().is_some()
                    fallback=|| view! {
                        <div class="card" style="padding:40px 24px;text-align:center;display:flex;flex-direction:column;align-items:center;gap:10px;">
                            <div class="drop-icon-badge" style="width:48px;height:48px;">
                                <IconVideo size=22 />
                            </div>
                            <div style="font-family:var(--font-display);font-size:1.45rem;">"Drop a Video or Start Recording"</div>
                            <p style="color:var(--ink-muted);max-width:440px;margin:0;line-height:1.5;">
                                "Your AI executive summary, chronological video chapters, bilingual transcripts, and actionable checklists appear right here."
                            </p>
                        </div>
                    }
                >
                    {move || {
                        let Some(m) = selected_meeting() else {
                            return view! { <div/> }.into_any();
                        };
                        let mid_sum = m.id.clone();
                        let mid_save = m.id.clone();
                        let mid_del = m.id.clone();
                        let mid_folder = m.id.clone();
                        let mid_todo = m.id.clone();
                        let current_folder = m.folder_id.clone().unwrap_or_default();

                        view! {
                            <div class="card" style="display:flex;flex-direction:column;gap:14px;">
                                <div style="display:flex;justify-content:space-between;align-items:center;gap:10px;flex-wrap:wrap;">
                                    <input
                                        class="input"
                                        style="font-family:var(--font-display);font-size:1.4rem;flex:1;min-width:210px;"
                                        prop:value=title_val
                                        on:input=move |ev| set_title_val.set(event_target_value(&ev))
                                    />
                                    <div style="display:flex;gap:6px;flex-wrap:wrap;align-items:center;">
                                        <select
                                            class="select"
                                            style="max-width:135px;"
                                            prop:value=current_folder
                                            title="Assign Folder"
                                            on:change=move |ev| {
                                                let v = event_target_value(&ev);
                                                let folder_id = if v.is_empty() { None } else { Some(v) };
                                                let id = mid_folder.clone();
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let _ = tauri_bridge::invoke::<_, ()>(
                                                        "assign_meeting_folder",
                                                        &AssignFolderArg { id, folder_id },
                                                    ).await;
                                                    refresh();
                                                });
                                            }
                                        >
                                            <option value="">"No Folder"</option>
                                            {move || {
                                                folders.get().into_iter().map(|f| {
                                                    view! { <option value=f.id>{f.name}</option> }
                                                }).collect_view()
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
                                            class="btn btn-sm btn-danger"
                                            title="Delete Note"
                                            on:click=move |_| {
                                                let id = mid_del.clone();
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let _ = tauri_bridge::invoke::<_, ()>(
                                                        "delete_meeting",
                                                        &MeetingIdOnlyArg { id },
                                                    ).await;
                                                    refresh();
                                                });
                                            }
                                        >
                                            <IconTrash size=13 />
                                        </button>
                                    </div>
                                </div>

                                // AI Summary Controls Toolbar
                                <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;padding:10px 12px;border-radius:12px;background:var(--bg-elevated);border:1px solid var(--border-subtle);">
                                    <select
                                        class="select"
                                        style="max-width:170px;"
                                        prop:value=sum_style
                                        on:change=move |ev| set_sum_style.set(event_target_value(&ev))
                                    >
                                        <option value="balanced">"Style: Balanced"</option>
                                        <option value="chapters">"Style: Video Chapters"</option>
                                        <option value="actions">"Style: Action Items"</option>
                                        <option value="concise">"Style: Quick TL;DR"</option>
                                    </select>
                                    <select
                                        class="select"
                                        style="max-width:175px;"
                                        title="Language of the generated summary"
                                        prop:value=sum_lang
                                        on:change=move |ev| set_sum_lang.set(event_target_value(&ev))
                                    >
                                        <option value="auto">"Output: Match Audio"</option>
                                        <option value="bn">"Output: বাংলা (Bengali)"</option>
                                        <option value="en">"Output: English"</option>
                                    </select>
                                    <select
                                        class="select"
                                        style="max-width:210px;"
                                        prop:value=sum_profile_id
                                        on:change=move |ev| set_sum_profile_id.set(event_target_value(&ev))
                                    >
                                        <option value="default">"AI: Default Summarizer"</option>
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
                                        class="btn btn-sm btn-lilac"
                                        disabled=is_regenerating
                                        on:click=move |_| {
                                            let id = mid_sum.clone();
                                            let pid = sum_profile_id.get();
                                            let profile_id = if pid == "default" { None } else { Some(pid) };
                                            let style = Some(sum_style.get());
                                            let out_lang = Some(sum_lang.get());
                                            set_is_regenerating.set(true);
                                            wasm_bindgen_futures::spawn_local(async move {
                                                let _ = tauri_bridge::invoke::<_, String>(
                                                    "regenerate_meeting_summary",
                                                    &RegenArg {
                                                        id,
                                                        profile_id,
                                                        summary_style: style,
                                                        summary_language: out_lang,
                                                    },
                                                ).await;
                                                set_is_regenerating.set(false);
                                                refresh();
                                            });
                                        }
                                    >
                                        <Show when=move || is_regenerating.get() fallback=|| view! { <IconSparkles size=13 /> }>
                                            <span class="spin-ring"></span>
                                        </Show>
                                        {move || if is_regenerating.get() { "Summarizing…" } else { "Generate Summary" }}
                                    </button>
                                </div>

                                <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;">
                                    <div class="segmented">
                                        <button class=move || if detail_tab.get() == "summary" { "seg-btn active" } else { "seg-btn" } on:click=move |_| set_detail_tab.set("summary")>"AI Summary"</button>
                                        <button class=move || if detail_tab.get() == "transcript" { "seg-btn active" } else { "seg-btn" } on:click=move |_| set_detail_tab.set("transcript")>"Transcript"</button>
                                        <button class=move || if detail_tab.get() == "todos" { "seg-btn active" } else { "seg-btn" } on:click=move |_| set_detail_tab.set("todos")>"Action Items"</button>
                                        <button class=move || if detail_tab.get() == "thoughts" { "seg-btn active" } else { "seg-btn" } on:click=move |_| set_detail_tab.set("thoughts")>"My Notes"</button>
                                    </div>

                                    <div style="display:flex;gap:6px;">
                                        <button
                                            class="btn btn-sm"
                                            on:click=move |_| {
                                                let txt = selected_meeting().map(|item| item.summary).unwrap_or_default();
                                                if !txt.trim().is_empty() {
                                                    set_copied_summary.set(true);
                                                    wasm_bindgen_futures::spawn_local(async move {
                                                        let _ = tauri_bridge::invoke::<_, ()>("copy_text", &CopyArg { text: txt }).await;
                                                    });
                                                }
                                            }
                                        >
                                            <IconCopy size=13 />
                                            {move || if copied_summary.get() { "Copied ✓" } else { "Copy MD" }}
                                        </button>
                                        <button
                                            class="btn btn-sm"
                                            on:click=move |_| {
                                                if let Some(item) = selected_meeting() {
                                                    let t_txt = item.transcript.iter().map(|s| {
                                                        format!("[{:02}:{:02}] {}: {}", s.start_ms / 60_000, (s.start_ms % 60_000) / 1000, s.speaker_name, s.text)
                                                    }).collect::<Vec<_>>().join("\n");
                                                    export_markdown_file(&item.title, &item.summary, &item.notes, &t_txt);
                                                }
                                            }
                                        >
                                            <IconDownload size=13 />
                                            "Export .md"
                                        </button>
                                    </div>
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
                                            <div class="card-stone">
                                                {if summary_txt.trim().is_empty() {
                                                    view! {
                                                        <div style="color:var(--ink-muted);line-height:1.55;">
                                                            "No summary generated yet. Pick a style above and click 'Generate Summary' after recording or importing video."
                                                        </div>
                                                    }.into_any()
                                                } else {
                                                    render_summary_markdown(&summary_txt)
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
                                                    placeholder="Search transcript (English / বাংলা)…"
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
                                                        <div style="display:flex;gap:10px;align-items:flex-start;padding:6px 0;border-bottom:1px solid var(--border-subtle);">
                                                            <span class="speaker-chip" style=format!("background:{};flex-shrink:0;", seg.speaker_color)>
                                                                {format!("{} · {:02}:{:02}", seg.speaker_name, mins, secs)}
                                                            </span>
                                                            <span style="line-height:1.55;">{seg.text}</span>
                                                        </div>
                                                    }}).collect_view().into_any()
                                                }}
                                            </div>
                                        }.into_any()
                                    },
                                    _ => {
                                        let mid_add = mid_todo.clone();
                                        let mid_ics = mid_todo.clone();
                                        let visible_todos = move || {
                                            let all = todo_scope_all.get();
                                            let sid = selected_id.get();
                                            todos.get().into_iter().filter(|t| {
                                                all || sid.as_ref().is_some_and(|s| t.meeting_id.as_ref() == Some(s))
                                            }).collect::<Vec<_>>()
                                        };
                                        view! {
                                        <div style="display:flex;flex-direction:column;gap:10px;">
                                            <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;">
                                                <input
                                                    class="input"
                                                    style="flex:1;min-width:180px;"
                                                    placeholder="Add action item (e.g. Review PR tomorrow 3pm)…"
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
                                                                &AddTodoArg {
                                                                    meeting_id: Some(mid),
                                                                    title: t,
                                                                    due_at: None,
                                                                    remind_at: None,
                                                                },
                                                            ).await;
                                                            set_new_todo.set(String::new());
                                                            refresh();
                                                        });
                                                    }
                                                >
                                                    "+ Add Task"
                                                </button>
                                                <button
                                                    class="btn btn-sm"
                                                    on:click=move |_| set_todo_scope_all.update(|v| *v = !*v)
                                                >
                                                    {move || if todo_scope_all.get() { "Showing: All Tasks" } else { "Showing: This Note" }}
                                                </button>
                                                <button
                                                    class="btn btn-sm btn-lilac"
                                                    title="Export Action Items as RFC 5545 .ics calendar file"
                                                    on:click=move |_| {
                                                        let mid = mid_ics.clone();
                                                        wasm_bindgen_futures::spawn_local(async move {
                                                            match tauri_bridge::invoke::<_, (String, String)>(
                                                                "export_meeting_ics",
                                                                &ExportIcsArg { meeting_id: mid },
                                                            ).await {
                                                                Ok((path, ics_text)) => {
                                                                    set_ics_notice.set(Some(format!("Exported .ics calendar file to {path}")));
                                                                    if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
                                                                        if let Ok(el) = doc.create_element("a") {
                                                                            if let Ok(a) = el.dyn_into::<web_sys::HtmlAnchorElement>() {
                                                                                let encoded = js_sys::encode_uri_component(&ics_text);
                                                                                a.set_href(&format!("data:text/calendar;charset=utf-8,{encoded}"));
                                                                                a.set_download("local-flow-todos.ics");
                                                                                a.click();
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                Err(e) => set_ics_notice.set(Some(format!("Export failed: {e}"))),
                                                            }
                                                        });
                                                    }
                                                >
                                                    <IconDownload size=13 /> "Export .ics"
                                                </button>
                                            </div>
                                            <Show when=move || ics_notice.get().is_some()>
                                                <div class="card-stone" style="font-size:0.82rem;padding:7px 10px;">
                                                    {move || ics_notice.get().unwrap_or_default()}
                                                </div>
                                            </Show>
                                            <For
                                                each=visible_todos
                                                key=|t| format!("{}:{}:{:?}:{:?}", t.id, t.status, t.due_at, t.remind_at)
                                                children=move |t| {
                                                    let is_done = t.status == "done";
                                                    let tid_tog = t.id.clone();
                                                    let tid_del = t.id.clone();
                                                    let tid_due = t.id.clone();
                                                    let tid_rem = t.id.clone();
                                                    let due_input_val = t
                                                        .due_at
                                                        .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%dT%H:%M").to_string())
                                                        .unwrap_or_default();
                                                    let rem_cur = t.remind_at.map(|r| r.to_rfc3339());
                                                    let due_cur_for_rem = t.due_at.map(|d| d.to_rfc3339());
                                                    let has_remind = t.remind_at.is_some();
                                                    let min_remind = (chrono::Utc::now() + chrono::Duration::minutes(1))
                                                        .with_timezone(&chrono::Local)
                                                        .format("%Y-%m-%dT%H:%M")
                                                        .to_string();
                                                    view! {
                                                        <div class="history-row" style="padding:10px 14px;align-items:center;flex-wrap:wrap;gap:8px;">
                                                            <label style="display:flex;align-items:center;gap:10px;cursor:pointer;flex:1;min-width:190px;">
                                                                <input
                                                                    type="checkbox"
                                                                    prop:checked=is_done
                                                                    on:change=move |_| {
                                                                        let id = tid_tog.clone();
                                                                        wasm_bindgen_futures::spawn_local(async move {
                                                                            let _ = tauri_bridge::invoke::<_, ()>(
                                                                                "toggle_todo",
                                                                                &ToggleTodoArg { id, done: !is_done },
                                                                            ).await;
                                                                            refresh();
                                                                        });
                                                                    }
                                                                />
                                                                <span style=if is_done { "text-decoration:line-through;color:var(--ink-muted);" } else { "" }>
                                                                    {t.title.clone()}
                                                                </span>
                                                            </label>
                                                            <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;">
                                                                {t.due_at.map(|d| view! {
                                                                    <span class="mono-badge" title="Due Date">
                                                                        {d.with_timezone(&chrono::Local).format("%b %d · %H:%M").to_string()}
                                                                    </span>
                                                                })}
                                                                <input
                                                                    type="datetime-local"
                                                                    class="input"
                                                                    style="padding:3px 7px;font-size:0.76rem;width:auto;"
                                                                    title="Set due date & time"
                                                                    min=min_remind
                                                                    prop:value=due_input_val.clone()
                                                                    on:change=move |ev| {
                                                                        let v = event_target_value(&ev);
                                                                        let id = tid_due.clone();
                                                                        let rem = if has_remind { rem_cur.clone() } else { None };
                                                                        wasm_bindgen_futures::spawn_local(async move {
                                                                            let _ = tauri_bridge::invoke::<_, ()>(
                                                                                "update_todo_schedule",
                                                                                &UpdateTodoScheduleArg {
                                                                                    id,
                                                                                    due_at: if v.is_empty() { None } else { Some(v) },
                                                                                    remind_at: rem,
                                                                                },
                                                                            ).await;
                                                                            refresh();
                                                                        });
                                                                    }
                                                                />
                                                                <button
                                                                    class=if has_remind { "btn btn-sm btn-teal" } else { "btn btn-sm" }
                                                                    title=if has_remind { "Reminder scheduled (click to clear)" } else { "Schedule desktop reminder" }
                                                                    on:click=move |_| {
                                                                        let id = tid_rem.clone();
                                                                        let due_s = due_cur_for_rem.clone();
                                                                        let next_rem = if has_remind {
                                                                            None
                                                                        } else {
                                                                            Some(
                                                                                due_s.clone().unwrap_or_else(|| {
                                                                                    (chrono::Utc::now() + chrono::Duration::minutes(1)).to_rfc3339()
                                                                                }),
                                                                            )
                                                                        };
                                                                        wasm_bindgen_futures::spawn_local(async move {
                                                                            let _ = tauri_bridge::invoke::<_, ()>(
                                                                                "update_todo_schedule",
                                                                                &UpdateTodoScheduleArg {
                                                                                    id,
                                                                                    due_at: due_s,
                                                                                    remind_at: next_rem,
                                                                                },
                                                                            ).await;
                                                                            refresh();
                                                                        });
                                                                    }
                                                                >
                                                                    {if has_remind { "🔔 On" } else { "🔔 Remind" }}
                                                                </button>
                                                                <button
                                                                    class="btn btn-sm btn-ghost"
                                                                    title="Delete action item"
                                                                    on:click=move |_| {
                                                                        let id = tid_del.clone();
                                                                        wasm_bindgen_futures::spawn_local(async move {
                                                                            let _ = tauri_bridge::invoke::<_, ()>(
                                                                                "delete_todo",
                                                                                &MeetingIdOnlyArg { id },
                                                                            ).await;
                                                                            refresh();
                                                                        });
                                                                    }
                                                                >
                                                                    <IconTrash size=13 />
                                                                </button>
                                                            </div>
                                                        </div>
                                                    }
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
