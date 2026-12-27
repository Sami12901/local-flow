use crate::components::icons::{
    IconCheck, IconClose, IconCopy, IconDownload, IconEdit, IconFolder, IconPlus, IconRecordDot,
    IconSearch, IconSparkles, IconStop, IconTrash, IconUpload, IconVideo,
};
use crate::{tauri_bridge, KbDeepLink, KbDeepLinkCtx};
use chrono::{DateTime, Local, Utc};
use leptos::prelude::*;
use local_flow_core::{
    AskSkill, ContactItem, FolderItem, KbSearchResult, MeetingItem, MeetingMention, MeetingPhase,
    NotetakerCaptureSource, NotetakerChatMessage, NotetakerChatThread, SharedAppState, TodoItem,
    TranscriptSegment, UserPrefs,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use wasm_bindgen::JsCast;

#[derive(Serialize)]
struct AskArg {
    meeting_id: Option<String>,
    question: String,
    scope: Option<String>,
    chat_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PendingFolderAction {
    kind: String,
    #[serde(default)]
    folder_name: Option<String>,
    #[serde(default)]
    folder_id: Option<String>,
    #[serde(default)]
    meeting_id: Option<String>,
    #[serde(default)]
    meeting_title: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
struct AskNotetakerReply {
    answer: String,
    #[serde(default)]
    citations: Vec<KbSearchResult>,
    #[serde(default)]
    chat_id: Option<String>,
    #[serde(default)]
    pending_action: Option<PendingFolderAction>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct LiveTranscriptPayload {
    meeting_id: String,
    #[serde(default)]
    segments: Vec<TranscriptSegment>,
}

#[derive(Serialize)]
struct RegenArg {
    id: String,
    profile_id: Option<String>,
    summary_style: Option<String>,
    summary_language: Option<String>,
}

#[derive(Serialize)]
struct IdArg {
    id: String,
}

#[derive(Serialize)]
struct MeetingIdArg {
    meeting_id: String,
}

#[derive(Serialize)]
struct OptMeetingIdArg {
    meeting_id: Option<String>,
}

#[derive(Serialize)]
struct ChatIdArg {
    chat_id: String,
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
struct ImportTranscriptArg {
    title: String,
    content: String,
    format: Option<String>,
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
struct RenameFolderArg {
    id: String,
    name: String,
    description: Option<String>,
}

#[derive(Serialize)]
struct SaveMeetingNotesArg {
    id: String,
    title: String,
    notes: String,
}

#[derive(Serialize)]
struct UpdateSpeakersArg {
    meeting_id: String,
    rename_map: HashMap<String, String>,
}

#[derive(Serialize)]
struct ContactArg {
    contact: ContactItem,
}

#[derive(Serialize)]
struct MentionArg {
    mention: MeetingMention,
}

#[derive(Serialize)]
struct AskSkillArg {
    skill: AskSkill,
}

#[derive(Serialize)]
struct RunSkillArg {
    skill_id: String,
    meeting_id: Option<String>,
    profile_id: Option<String>,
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

const IMPORT_BANNER_KEY: &str = "lf_nt_import_banner_dismissed";

fn is_import_banner_dismissed() -> bool {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item(IMPORT_BANNER_KEY).ok().flatten())
        .is_some_and(|v| v == "1")
}

fn set_import_banner_dismissed(val: bool) {
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        if val {
            let _ = storage.set_item(IMPORT_BANNER_KEY, "1");
        } else {
            let _ = storage.remove_item(IMPORT_BANNER_KEY);
        }
    }
}

fn media_path_placeholder() -> &'static str {
    match tauri_bridge::detect_os_kind() {
        "windows" => "Or paste local file path (e.g. C:\\Videos\\lecture.mp4)…",
        "macos" => "Or paste local file path (e.g. ~/Movies/lecture.mp4)…",
        _ => "Or paste local file path (e.g. ~/Videos/lecture.mp4)…",
    }
}

fn spa_navigate_hash(target: &str) {
    if let Some(win) = web_sys::window() {
        if let Ok(hist) = win.history() {
            let _ = hist.push_state_with_url(
                &wasm_bindgen::JsValue::from_str(target),
                "",
                Some(&format!("#/{target}")),
            );
        }
        if let Ok(ev) = web_sys::Event::new("popstate") {
            let _ = win.dispatch_event(&ev);
        }
    }
}

fn is_timestamp_token(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 6
        && b[0] == b'['
        && b[b.len() - 1] == b']'
        && b.contains(&b':')
        && b[1..b.len() - 1]
            .iter()
            .all(|c| c.is_ascii_digit() || *c == b':')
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

fn date_group_label(dt: DateTime<Utc>) -> (String, String) {
    let local_dt = dt.with_timezone(&Local);
    let today = Local::now().date_naive();
    let d = local_dt.date_naive();
    let sort_key = local_dt.format("%Y-%m-%d").to_string();
    let label = if d == today {
        "TODAY".to_string()
    } else if d == today.pred_opt().unwrap_or(today) {
        "YESTERDAY".to_string()
    } else {
        local_dt.format("%a, %b %d").to_string().to_uppercase()
    };
    (sort_key, label)
}

fn group_meetings_by_date(items: Vec<MeetingItem>) -> Vec<(String, String, Vec<MeetingItem>)> {
    let mut map: BTreeMap<String, (String, Vec<MeetingItem>)> = BTreeMap::new();
    for m in items {
        let (k, lbl) = date_group_label(m.created_at);
        map.entry(k).or_insert_with(|| (lbl, Vec::new())).1.push(m);
    }
    let mut groups: Vec<(String, String, Vec<MeetingItem>)> = map
        .into_iter()
        .rev()
        .map(|(k, (lbl, list))| (k, lbl, list))
        .collect();
    for g in &mut groups {
        g.2.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    }
    groups
}

fn meeting_word_count(m: &MeetingItem) -> usize {
    m.transcript
        .iter()
        .map(|s| s.text.split_whitespace().count())
        .sum()
}

fn is_todo_overdue(t: &TodoItem) -> bool {
    t.status != "done" && t.due_at.is_some_and(|d| d < Utc::now())
}

fn trailing_mention_query(text: &str) -> Option<String> {
    let at_idx = text.rfind('@')?;
    if at_idx > 0 {
        let prev = text[..at_idx].chars().next_back()?;
        if !prev.is_whitespace() && prev != '(' && prev != '[' {
            return None;
        }
    }
    let after = &text[at_idx + 1..];
    if after.contains('\n') || after.len() > 28 {
        return None;
    }
    Some(after.to_string())
}

#[component]
pub fn HubNotetakerView(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let kb_deeplink = use_context::<KbDeepLinkCtx>();

    // Core data
    let (meetings, set_meetings) = signal::<Vec<MeetingItem>>(Vec::new());
    let (folders, set_folders) = signal::<Vec<FolderItem>>(Vec::new());
    let (todos, set_todos) = signal::<Vec<TodoItem>>(Vec::new());
    let (contacts, set_contacts) = signal::<Vec<ContactItem>>(Vec::new());
    let (mentions, set_mentions) = signal::<Vec<MeetingMention>>(Vec::new());
    let (skills, set_skills) = signal::<Vec<AskSkill>>(Vec::new());
    let (chat_threads, set_chat_threads) = signal::<Vec<NotetakerChatThread>>(Vec::new());
    let (chat_messages, set_chat_messages) = signal::<Vec<NotetakerChatMessage>>(Vec::new());
    let (active_chat_id, set_active_chat_id) = signal::<Option<String>>(None);

    // Navigation & view state (Wispr Flow Windows layout)
    let (list_tab, set_list_tab) = signal::<&'static str>("past"); // past | all | folders
    let (view_detail, set_view_detail) = signal(false); // false = browse + OVERVIEW pane, true = full Meeting Detail
    let (selected_id, set_selected_id) = signal::<Option<String>>(None);
    let (folder_filter, set_folder_filter) = signal::<Option<String>>(None);
    let (search_query, set_search_query) = signal(String::new());
    let (detail_tab, set_detail_tab) = signal::<&'static str>("summary"); // summary | transcript | todos | thoughts
    let (import_banner_hidden, set_import_banner_hidden) = signal(is_import_banner_dismissed());
    let (show_import_modal, set_show_import_modal) = signal(false);
    let (import_modal_tab, set_import_modal_tab) = signal::<&'static str>("media"); // media | transcript
    let (show_tutorial, set_show_tutorial) = signal(false);
    let (show_contacts_drawer, set_show_contacts_drawer) = signal(false);
    let (show_skill_modal, set_show_skill_modal) = signal(false);
    let (show_mention_picker, set_show_mention_picker) = signal(false);
    let (hovered_contact_id, set_hovered_contact_id) = signal::<Option<String>>(None);

    // Live streaming transcript state
    let (live_meeting_id, set_live_meeting_id) = signal::<Option<String>>(None);
    let (live_segments, set_live_segments) = signal::<Vec<TranscriptSegment>>(Vec::new());

    // Ask Anything state
    let (ask_input, set_ask_input) = signal(String::new());
    let (ask_scope, set_ask_scope) = signal::<&'static str>("meeting");
    let (ask_answer, set_ask_answer) = signal::<Option<String>>(None);
    let (ask_citations, set_ask_citations) = signal::<Vec<KbSearchResult>>(Vec::new());
    let (pending_action, set_pending_action) = signal::<Option<PendingFolderAction>>(None);
    let (is_asking, set_is_asking) = signal(false);
    let (skill_output, set_skill_output) = signal::<Option<(String, String)>>(None);
    let (running_skill_id, set_running_skill_id) = signal::<Option<String>>(None);

    // Meeting edit buffers (hoisted!)
    let (title_val, set_title_val) = signal(String::new());
    let (notes_val, set_notes_val) = signal(String::new());
    let (last_synced_id, set_last_synced_id) = signal::<Option<String>>(None);
    let (confirm_delete_meeting, set_confirm_delete_meeting) = signal(false);

    // Folder CRUD state
    let (new_folder_name, set_new_folder_name) = signal(String::new());
    let (renaming_folder_id, set_renaming_folder_id) = signal::<Option<String>>(None);
    let (rename_folder_val, set_rename_folder_val) = signal(String::new());
    let (confirm_del_folder_id, set_confirm_del_folder_id) = signal::<Option<String>>(None);

    // Transcript & speaker rename
    let (transcript_search, set_transcript_search) = signal(String::new());
    let (editing_speaker, set_editing_speaker) = signal::<Option<String>>(None);
    let (speaker_rename_val, set_speaker_rename_val) = signal(String::new());

    // Todos
    let (new_todo, set_new_todo) = signal(String::new());
    let (todo_scope_all, set_todo_scope_all) = signal(false);
    let (ics_notice, set_ics_notice) = signal::<Option<String>>(None);

    // Media & Transcript Import
    let (media_path, set_media_path) = signal(String::new());
    let (tr_import_title, set_tr_import_title) = signal(String::new());
    let (tr_import_format, set_tr_import_format) = signal::<String>("auto".to_string());
    let (tr_import_content, set_tr_import_content) = signal(String::new());
    let (import_status, set_import_status) = signal::<Option<String>>(None);
    let (is_importing, set_is_importing) = signal(false);
    let (is_drag_over, set_is_drag_over) = signal(false);

    // Summary generation controls
    let (is_regenerating, set_is_regenerating) = signal(false);
    let (copied_summary, set_copied_summary) = signal(false);
    let (sum_profile_id, set_sum_profile_id) = signal::<String>("default".to_string());
    let (sum_style, set_sum_style) = signal::<String>("balanced".to_string());
    let (audio_lang, set_audio_lang) = signal::<String>("auto".to_string());
    let (sum_lang, set_sum_lang) = signal::<String>("auto".to_string());

    // Contact form state
    let (contact_edit_id, set_contact_edit_id) = signal::<Option<String>>(None);
    let (contact_name, set_contact_name) = signal(String::new());
    let (contact_email, set_contact_email) = signal(String::new());
    let (contact_role, set_contact_role) = signal(String::new());
    let (contact_company, set_contact_company) = signal(String::new());
    let (contact_notes, set_contact_notes) = signal(String::new());

    // Skill form state
    let (skill_edit_id, set_skill_edit_id) = signal::<Option<String>>(None);
    let (skill_name, set_skill_name) = signal(String::new());
    let (skill_desc, set_skill_desc) = signal(String::new());
    let (skill_prompt, set_skill_prompt) = signal(String::new());
    let (skill_lang, set_skill_lang) = signal::<String>("auto".to_string());
    let (action_error, set_action_error) = signal::<Option<String>>(None);

    let capture_source = move || state.get().prefs.notetaker_capture_source;
    let set_capture_source = move |src: NotetakerCaptureSource| {
        let mut p = state.get().prefs;
        p.notetaker_capture_source = src;
        wasm_bindgen_futures::spawn_local(async move {
            let _ =
                tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
        });
    };

    let load_mentions = move |mid: String| {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(list) = tauri_bridge::invoke::<_, Vec<MeetingMention>>(
                "list_meeting_mentions",
                &MeetingIdArg { meeting_id: mid },
            )
            .await
            {
                set_mentions.set(list);
            }
        });
    };

    let load_chats_for = move |mid: Option<String>| {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(threads) = tauri_bridge::invoke::<_, Vec<NotetakerChatThread>>(
                "list_notetaker_chats",
                &OptMeetingIdArg { meeting_id: mid },
            )
            .await
            {
                let first_id = threads.first().map(|t| t.id.clone());
                set_chat_threads.set(threads);
                if let Some(cid) = first_id {
                    set_active_chat_id.set(Some(cid.clone()));
                    if let Ok(msgs) = tauri_bridge::invoke::<_, Vec<NotetakerChatMessage>>(
                        "list_notetaker_chat_messages",
                        &ChatIdArg { chat_id: cid },
                    )
                    .await
                    {
                        set_chat_messages.set(msgs);
                    }
                } else {
                    set_active_chat_id.set(None);
                    set_chat_messages.set(Vec::new());
                }
            }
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
            if let Ok(cs) = tauri_bridge::invoke_empty::<Vec<ContactItem>>("list_contacts").await {
                set_contacts.set(cs);
            }
            if let Ok(sks) = tauri_bridge::invoke_empty::<Vec<AskSkill>>("list_ask_skills").await {
                set_skills.set(sks);
            }
        });
    };

    Effect::new(move |_| {
        let phase = state.get().meeting_phase;
        if let MeetingPhase::Idle = phase {
            set_live_meeting_id.set(None);
            set_live_segments.set(Vec::new());
        }
        refresh();
    });

    // Cleanly subscribe to live streaming transcript events using listen_event_managed + on_cleanup
    Effect::new(move |_| {
        let guard = tauri_bridge::listen_event_managed(
            "local-flow://meeting-live-transcript",
            move |payload| {
                if let Ok(ev) = serde_json::from_value::<LiveTranscriptPayload>(payload) {
                    set_live_meeting_id.set(Some(ev.meeting_id));
                    set_live_segments.set(ev.segments);
                }
            },
        );
        let holder = StoredValue::new_local(guard);
        on_cleanup(move || {
            holder.with_value(|g| g.unlisten());
        });
    });

    // Deep-link from global KB Search (`source_type == "meeting"`)
    Effect::new(move |_| {
        if let Some(ctx) = kb_deeplink {
            if let Some(dl) = ctx.0.get() {
                if dl.source_type == "meeting" {
                    if !dl.source_id.trim().is_empty() {
                        set_selected_id.set(Some(dl.source_id));
                        set_view_detail.set(true);
                        set_detail_tab.set("summary");
                    }
                    ctx.0.set(None);
                }
            }
        }
    });

    let selected_meeting = move || {
        let sid = selected_id.get();
        meetings
            .get()
            .into_iter()
            .find(|m| Some(&m.id) == sid.as_ref())
    };

    // Reset transient UI state & sync title/notes ONLY when `selected_id` actually changes
    Effect::new(move |_| {
        let sid = selected_id.get();
        let ms = meetings.get();
        if last_synced_id.get_untracked() != sid {
            set_last_synced_id.set(sid.clone());
            set_ask_answer.set(None);
            set_ask_citations.set(Vec::new());
            set_pending_action.set(None);
            set_ics_notice.set(None);
            set_copied_summary.set(false);
            set_editing_speaker.set(None);
            set_speaker_rename_val.set(String::new());
            set_skill_output.set(None);
            set_confirm_delete_meeting.set(false);
            set_show_mention_picker.set(false);
            if let Some(ref id) = sid {
                if let Some(m) = ms.into_iter().find(|x| &x.id == id) {
                    set_title_val.set(m.title);
                    set_notes_val.set(m.notes);
                }
                load_mentions(id.clone());
                load_chats_for(Some(id.clone()));
            } else {
                set_title_val.set(String::new());
                set_notes_val.set(String::new());
                set_mentions.set(Vec::new());
                load_chats_for(None);
            }
        }
    });

    let filtered_meetings = move || {
        let ff = folder_filter.get();
        let q = search_query.get().to_lowercase();
        meetings
            .get()
            .into_iter()
            .filter(|m| ff.as_ref().is_none_or(|f| m.folder_id.as_ref() == Some(f)))
            .filter(|m| {
                q.is_empty()
                    || m.title.to_lowercase().contains(&q)
                    || m.summary.to_lowercase().contains(&q)
                    || m.notes.to_lowercase().contains(&q)
                    || m.participant_names
                        .iter()
                        .any(|p| p.to_lowercase().contains(&q))
            })
            .collect::<Vec<_>>()
    };

    let today_todos = move || {
        let mut list: Vec<TodoItem> = todos
            .get()
            .into_iter()
            .filter(|t| t.status != "done")
            .collect();
        list.sort_by(|a, b| a.due_at.cmp(&b.due_at));
        list.truncate(5);
        list
    };

    let process_uploaded_media = move |file: web_sys::File| {
        let fname = file.name();
        let lower = fname.to_ascii_lowercase();
        // Route transcript files directly to import_transcript_file
        if lower.ends_with(".srt")
            || lower.ends_with(".vtt")
            || lower.ends_with(".txt")
            || lower.ends_with(".md")
            || lower.ends_with(".json")
        {
            let blob: web_sys::Blob = file.into();
            set_is_importing.set(true);
            set_import_status.set(Some(format!("Reading transcript '{fname}'…")));
            wasm_bindgen_futures::spawn_local(async move {
                match wasm_bindgen_futures::JsFuture::from(blob.array_buffer()).await {
                    Ok(js_buf) => {
                        let bytes = js_sys::Uint8Array::new(&js_buf).to_vec();
                        let text = String::from_utf8_lossy(&bytes).to_string();
                        let title = fname
                            .rsplit_once('.')
                            .map(|(stem, _)| stem.to_string())
                            .unwrap_or_else(|| fname.clone());
                        let fmt = if lower.ends_with(".srt") {
                            Some("srt".to_string())
                        } else if lower.ends_with(".vtt") {
                            Some("vtt".to_string())
                        } else {
                            Some("auto".to_string())
                        };
                        match tauri_bridge::invoke::<_, MeetingItem>(
                            "import_transcript_file",
                            &ImportTranscriptArg {
                                title,
                                content: text,
                                format: fmt,
                            },
                        )
                        .await
                        {
                            Ok(item) => {
                                set_import_status.set(Some(format!(
                                    "Imported transcript notes for '{}'",
                                    item.title
                                )));
                                set_selected_id.set(Some(item.id));
                                set_last_synced_id.set(None);
                                set_view_detail.set(true);
                                set_detail_tab.set("summary");
                                set_show_import_modal.set(false);
                                refresh();
                            }
                            Err(err) => set_import_status.set(Some(format!("Error: {err}"))),
                        }
                    }
                    Err(_) => {
                        set_import_status.set(Some("Could not read transcript file bytes.".into()))
                    }
                }
                set_is_importing.set(false);
            });
            return;
        }

        let blob: web_sys::Blob = file.into();
        let cur_folder = folder_filter.get_untracked();
        set_is_importing.set(true);
        set_import_status.set(Some(format!(
            "Extracting sound, transcribing & summarizing '{fname}'…"
        )));
        wasm_bindgen_futures::spawn_local(async move {
            match wasm_bindgen_futures::JsFuture::from(blob.array_buffer()).await {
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
                                "Ready: Structured notes created for '{}'",
                                item.title
                            )));
                            set_selected_id.set(Some(item.id));
                            set_last_synced_id.set(None);
                            set_view_detail.set(true);
                            set_detail_tab.set("summary");
                            set_show_import_modal.set(false);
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

    // Single deduplicated Ask Anything runner (shared by button click & Enter key)
    let submit_ask = move || {
        let q = ask_input.get_untracked();
        if q.trim().is_empty() || is_asking.get_untracked() {
            return;
        }
        let mid = if ask_scope.get_untracked() == "meeting" {
            selected_id.get_untracked()
        } else {
            selected_id.get_untracked()
        };
        let scope = Some(ask_scope.get_untracked().to_string());
        let chat_id = active_chat_id.get_untracked();
        set_is_asking.set(true);
        set_pending_action.set(None);
        let q_sent = q.clone();
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke::<_, AskNotetakerReply>(
                "ask_notetaker",
                &AskArg {
                    meeting_id: mid,
                    question: q_sent,
                    scope,
                    chat_id,
                },
            )
            .await
            {
                Ok(resp) => {
                    set_ask_input.set(String::new());
                    set_ask_answer.set(Some(resp.answer));
                    set_ask_citations.set(resp.citations);
                    set_pending_action.set(resp.pending_action);
                    if let Some(cid) = resp.chat_id {
                        set_active_chat_id.set(Some(cid.clone()));
                        if let Ok(msgs) = tauri_bridge::invoke::<_, Vec<NotetakerChatMessage>>(
                            "list_notetaker_chat_messages",
                            &ChatIdArg { chat_id: cid },
                        )
                        .await
                        {
                            set_chat_messages.set(msgs);
                        }
                    }
                }
                Err(err) => {
                    set_ask_answer.set(Some(err));
                    set_ask_citations.set(Vec::new());
                }
            }
            set_is_asking.set(false);
        });
    };

    let handle_citation_click = move |stype: String, sid: String, title: String| {
        if stype == "meeting" {
            set_selected_id.set(Some(sid));
            set_view_detail.set(true);
            set_detail_tab.set("summary");
        } else if stype == "note" {
            if let Some(ctx) = kb_deeplink {
                ctx.0.set(Some(KbDeepLink {
                    source_type: "note".into(),
                    source_id: sid,
                    query: title,
                }));
            }
            spa_navigate_hash("scratchpad");
        } else if stype == "history" {
            if let Some(ctx) = kb_deeplink {
                ctx.0.set(Some(KbDeepLink {
                    source_type: "history".into(),
                    source_id: sid,
                    query: title,
                }));
            }
            spa_navigate_hash("home");
        }
    };

    let link_contact_mention = move |mid: String, contact: ContactItem, insert_into_notes: bool| {
        if insert_into_notes {
            let mut cur = notes_val.get_untracked();
            if let Some(at_idx) = cur.rfind('@') {
                if trailing_mention_query(&cur).is_some() {
                    cur.truncate(at_idx);
                }
            } else if !cur.is_empty() && !cur.ends_with(' ') && !cur.ends_with('\n') {
                cur.push(' ');
            }
            cur.push('@');
            cur.push_str(&contact.name);
            cur.push(' ');
            set_notes_val.set(cur);
        }
        let mention = MeetingMention {
            id: uuid::Uuid::new_v4().to_string(),
            meeting_id: mid.clone(),
            contact_id: contact.id,
            context_snippet: None,
            created_at: Utc::now(),
        };
        set_show_mention_picker.set(false);
        wasm_bindgen_futures::spawn_local(async move {
            let _ = tauri_bridge::invoke::<_, MeetingMention>(
                "add_meeting_mention",
                &MentionArg { mention },
            )
            .await;
            load_mentions(mid);
        });
    };

    let submit_speaker_rename = move |mid: String, old_name: String| {
        let new_name = speaker_rename_val.get_untracked().trim().to_string();
        if new_name.is_empty() || new_name == old_name {
            set_editing_speaker.set(None);
            return;
        }
        let mut map = HashMap::new();
        map.insert(old_name, new_name);
        set_editing_speaker.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke::<_, MeetingItem>(
                "update_meeting_speakers",
                &UpdateSpeakersArg {
                    meeting_id: mid,
                    rename_map: map,
                },
            )
            .await
            {
                Ok(updated) => {
                    set_meetings.update(|ms| {
                        if let Some(pos) = ms.iter().position(|x| x.id == updated.id) {
                            ms[pos] = updated;
                        }
                    });
                }
                Err(err) => set_action_error.set(Some(format!("Speaker rename failed: {err}"))),
            }
        });
    };

    let run_skill = move |skill: AskSkill| {
        let mid = selected_id.get_untracked();
        let pid = sum_profile_id.get_untracked();
        let profile_id = if pid == "default" { None } else { Some(pid) };
        let skill_id = skill.id.clone();
        let skill_name_lbl = skill.name.clone();
        set_running_skill_id.set(Some(skill_id.clone()));
        set_skill_output.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke::<_, AskNotetakerReply>(
                "run_ask_skill_on_meeting",
                &RunSkillArg {
                    skill_id,
                    meeting_id: mid,
                    profile_id,
                },
            )
            .await
            {
                Ok(resp) => {
                    set_skill_output.set(Some((skill_name_lbl, resp.answer)));
                    if !resp.citations.is_empty() {
                        set_ask_citations.set(resp.citations);
                    }
                }
                Err(err) => {
                    set_skill_output.set(Some((skill_name_lbl, format!("Error: {err}"))));
                }
            }
            set_running_skill_id.set(None);
        });
    };

    let folder_name_for = move |fid: &Option<String>| -> Option<String> {
        let id = fid.as_ref()?;
        folders
            .get()
            .into_iter()
            .find(|f| &f.id == id)
            .map(|f| f.name)
    };

    view! {
        <div class="page-container">
            // Top Header (Wispr Flow Windows Notetaker style)
            <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px;">
                <div>
                    <h1 class="display-title">"Notetaker"</h1>
                    <p style="margin:3px 0 0;color:var(--ink-muted);font-size:0.88rem;">
                        "Live bot-free calls, Video-to-Notes, Otter/Granola/SRT/VTT import, bilingual AI summaries."
                    </p>
                </div>
                <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;">
                    <button class="btn btn-sm btn-ghost" on:click=move |_| set_show_tutorial.set(true)>
                        "Start tutorial"
                    </button>
                    <button class="btn btn-sm" on:click=move |_| set_show_contacts_drawer.set(true)>
                        {move || format!("Contacts ({})", contacts.get().len())}
                    </button>
                    <button
                        class="btn btn-sm"
                        on:click=move |_| {
                            set_import_status.set(None);
                            set_show_import_modal.set(true);
                        }
                    >
                        <IconUpload size=13 /> "Import"
                    </button>
                    <div style="position:relative;">
                        <span style="position:absolute;left:9px;top:50%;transform:translateY(-50%);color:var(--ink-muted);display:inline-flex;pointer-events:none;">
                            <IconSearch size=12 />
                        </span>
                        <input
                            class="input"
                            style="padding:5px 10px 5px 28px;font-size:0.82rem;width:165px;"
                            placeholder="Search notes…"
                            prop:value=search_query
                            on:input=move |ev| set_search_query.set(event_target_value(&ev))
                        />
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
                                {format!("Stop & Summarize ({:02}:{:02})", elapsed_secs / 60, elapsed_secs % 60)}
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
                                "Start Notetaker"
                            </button>
                        }.into_any(),
                    }}
                </div>
            </div>

            // Capture controls strip
            <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;">
                <select
                    class="select"
                    style="max-width:175px;"
                    title="Spoken audio language for recording & imported media"
                    prop:value=audio_lang
                    on:change=move |ev| set_audio_lang.set(event_target_value(&ev))
                >
                    <option value="auto">"Audio: Auto / বাংলা+EN"</option>
                    <option value="bn">"Audio: বাংলা (Bengali)"</option>
                    <option value="en">"Audio: English"</option>
                </select>
                <div class="segmented" title="Audio source for recording">
                    {[
                        (NotetakerCaptureSource::MicAndSystem, "Mic + System"),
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
                <Show when=move || action_error.get().is_some()>
                    <div style="padding:4px 10px;border-radius:8px;background:var(--danger-soft);color:var(--danger);font-size:0.8rem;display:inline-flex;align-items:center;gap:6px;">
                        <span>{move || action_error.get().unwrap_or_default()}</span>
                        <button class="btn btn-sm btn-ghost" style="padding:0 4px;" on:click=move |_| set_action_error.set(None)><IconClose size=11 /></button>
                    </div>
                </Show>
            </div>

            // Dismissible "Import your meeting notes" banner (Wispr Flow Windows style)
            <Show when=move || !import_banner_hidden.get() && !view_detail.get()>
                <div class="hero-banner hero-banner-sage" style="flex-direction:row;align-items:center;justify-content:space-between;gap:14px;flex-wrap:wrap;padding:18px 22px;">
                    <div style="display:flex;align-items:center;gap:14px;min-width:220px;flex:1;">
                        <div class="drop-icon-badge" style="width:42px;height:42px;">
                            <IconVideo size=20 />
                        </div>
                        <div>
                            <div style="font-family:var(--font-display);font-size:1.35rem;line-height:1.2;">"Import your meeting notes"</div>
                            <div style="font-size:0.84rem;color:var(--ink-muted);margin-top:2px;">
                                "Bring in recordings (MP4, MKV, WebM, MP3, WAV) or transcripts from Otter, Granola, SRT, and VTT."
                            </div>
                        </div>
                    </div>
                    <div style="display:flex;gap:8px;align-items:center;">
                        <button
                            class="btn btn-sm btn-ghost"
                            on:click=move |_| {
                                set_import_banner_hidden.set(true);
                                set_import_banner_dismissed(true);
                            }
                        >
                            "Skip"
                        </button>
                        <button
                            class="btn btn-sm btn-teal"
                            on:click=move |_| {
                                set_import_status.set(None);
                                set_show_import_modal.set(true);
                            }
                        >
                            "Import"
                        </button>
                    </div>
                </div>
            </Show>

            // Live Streaming Transcript Banner (shown whenever recording is active)
            <Show when=move || matches!(state.get().meeting_phase, MeetingPhase::Recording { .. })>
                <div class="card" style="border-color:color-mix(in srgb, var(--danger) 45%, transparent);display:flex;flex-direction:column;gap:8px;">
                    <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;">
                        <div style="display:flex;align-items:center;gap:8px;">
                            <span class="motion-rec-dot"></span>
                            <span style="font-weight:600;font-size:0.9rem;">"Live Recording · Streaming Transcript"</span>
                        </div>
                        <span class="mono-badge" style="font-size:0.72rem;">
                            {move || format!("{} segments", live_segments.get().len())}
                        </span>
                    </div>
                    <Show
                        when=move || !live_segments.get().is_empty()
                        fallback=|| view! {
                            <div style="font-size:0.84rem;color:var(--ink-muted);">
                                "Listening… live transcript chunks appear here every ~12 seconds during speech."
                            </div>
                        }
                    >
                        <div style="max-height:145px;overflow-y:auto;display:flex;flex-direction:column;gap:5px;">
                            <For
                                each=move || live_segments.get()
                                key=|s| format!("{}:{}:{}", s.entry_id, s.start_ms, s.text.len())
                                children=move |seg| {
                                    let mins = seg.start_ms / 60_000;
                                    let secs = (seg.start_ms % 60_000) / 1000;
                                    view! {
                                        <div style="display:flex;gap:8px;align-items:flex-start;font-size:0.84rem;">
                                            <span class="sum-ts" style="flex-shrink:0;">{format!("{:02}:{:02}", mins, secs)}</span>
                                            <span><strong>{format!("{}: ", seg.speaker_name)}</strong>{seg.text}</span>
                                        </div>
                                    }
                                }
                            />
                        </div>
                    </Show>
                    {move || live_meeting_id.get().map(|_| view! {
                        <span style="font-size:0.72rem;color:var(--ink-subtle);">"Stop recording above to generate final structured summary & extract action items."</span>
                    })}
                </div>
            </Show>

            // Full Meeting Detail OR Browse + OVERVIEW Preview
            <Show
                when=move || view_detail.get() && selected_meeting().is_some()
                fallback=move || view! {
                    // TODAY card (active upcoming/overdue action items)
                    <Show when=move || !today_todos().is_empty()>
                        <div class="card" style="padding:14px 16px;display:flex;flex-direction:column;gap:8px;">
                            <div style="display:flex;justify-content:space-between;align-items:center;">
                                <span class="section-eyebrow">"TODAY · Action Items"</span>
                                <span style="font-size:0.74rem;color:var(--ink-muted);">
                                    {move || format!("{} open", todos.get().iter().filter(|t| t.status != "done").count())}
                                </span>
                            </div>
                            <For
                                each=today_todos
                                key=|t| format!("{}:{}:{:?}", t.id, t.status, t.due_at)
                                children=move |t| {
                                    let tid = t.id.clone();
                                    let overdue = is_todo_overdue(&t);
                                    let mid_opt = t.meeting_id.clone();
                                    view! {
                                        <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;padding:4px 0;border-bottom:1px solid var(--border-subtle);">
                                            <label style="display:flex;align-items:center;gap:8px;cursor:pointer;font-size:0.86rem;flex:1;min-width:0;">
                                                <input
                                                    type="checkbox"
                                                    prop:checked=false
                                                    on:change=move |_| {
                                                        let id = tid.clone();
                                                        wasm_bindgen_futures::spawn_local(async move {
                                                            let _ = tauri_bridge::invoke::<_, ()>(
                                                                "toggle_todo",
                                                                &ToggleTodoArg { id, done: true },
                                                            )
                                                            .await;
                                                            refresh();
                                                        });
                                                    }
                                                />
                                                <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">{t.title.clone()}</span>
                                            </label>
                                            <div style="display:flex;align-items:center;gap:6px;flex-shrink:0;">
                                                {if overdue {
                                                    view! { <span class="mono-badge" style="color:var(--danger);border-color:var(--danger);background:var(--danger-soft);font-size:0.68rem;">"Overdue"</span> }.into_any()
                                                } else {
                                                    view! { <span></span> }.into_any()
                                                }}
                                                {t.due_at.map(|d| view! {
                                                    <span class="mono-badge" style="font-size:0.7rem;">
                                                        {d.with_timezone(&Local).format("%b %d · %H:%M").to_string()}
                                                    </span>
                                                })}
                                                {mid_opt.map(|mid| view! {
                                                    <button
                                                        class="btn btn-sm btn-ghost"
                                                        style="padding:2px 6px;font-size:0.72rem;"
                                                        on:click=move |_| {
                                                            set_selected_id.set(Some(mid.clone()));
                                                            set_view_detail.set(true);
                                                        }
                                                    >
                                                        "Open"
                                                    </button>
                                                })}
                                            </div>
                                        </div>
                                    }
                                }
                            />
                        </div>
                    </Show>

                    // Underline tabs: Past notes / All / Folders + Create Folder
                    <div style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;border-bottom:1px solid var(--border-subtle);">
                        <div class="underline-tabs" style="border-bottom:none;">
                            <button
                                class=move || if list_tab.get() == "past" { "underline-tab active" } else { "underline-tab" }
                                on:click=move |_| {
                                    set_list_tab.set("past");
                                    set_folder_filter.set(None);
                                }
                            >
                                {move || format!("Past notes ({})", meetings.get().len())}
                            </button>
                            <button
                                class=move || if list_tab.get() == "all" { "underline-tab active" } else { "underline-tab" }
                                on:click=move |_| set_list_tab.set("all")
                            >
                                "All"
                            </button>
                            <button
                                class=move || if list_tab.get() == "folders" { "underline-tab active" } else { "underline-tab" }
                                on:click=move |_| set_list_tab.set("folders")
                            >
                                {move || format!("Folders ({})", folders.get().len())}
                            </button>
                        </div>
                        <div style="display:flex;gap:6px;align-items:center;padding-bottom:6px;">
                            <input
                                class="input"
                                style="width:145px;padding:4px 9px;font-size:0.8rem;"
                                placeholder="Create folder…"
                                prop:value=new_folder_name
                                on:input=move |ev| set_new_folder_name.set(event_target_value(&ev))
                            />
                            <button
                                class="btn btn-sm"
                                on:click=move |_| {
                                    let name = new_folder_name.get_untracked();
                                    if name.trim().is_empty() { return; }
                                    wasm_bindgen_futures::spawn_local(async move {
                                        let _ = tauri_bridge::invoke::<_, FolderItem>(
                                            "create_folder",
                                            &FolderArg { name, description: String::new() },
                                        )
                                        .await;
                                        set_new_folder_name.set(String::new());
                                        refresh();
                                    });
                                }
                            >
                                <IconPlus size=12 /> "Folder"
                            </button>
                        </div>
                    </div>

                    // Folder filter chips when browsing Past/All
                    <Show when=move || list_tab.get() != "folders" && !folders.get().is_empty()>
                        <div style="display:flex;gap:6px;align-items:center;flex-wrap:wrap;">
                            <button
                                class=move || if folder_filter.get().is_none() { "btn btn-sm btn-teal" } else { "btn btn-sm" }
                                on:click=move |_| set_folder_filter.set(None)
                            >
                                "All folders"
                            </button>
                            <For
                                each=move || folders.get()
                                key=|f| format!("{}:{}:{}", f.id, f.name, f.meeting_count)
                                children=move |f| {
                                    let fid = f.id.clone();
                                    let fid_cmp = f.id.clone();
                                    view! {
                                        <button
                                            class=move || if folder_filter.get().as_deref() == Some(fid_cmp.as_str()) { "btn btn-sm btn-teal" } else { "btn btn-sm" }
                                            on:click=move |_| set_folder_filter.set(Some(fid.clone()))
                                        >
                                            <IconFolder size=12 />
                                            {format!("{} ({})", f.name, f.meeting_count)}
                                        </button>
                                    }
                                }
                            />
                        </div>
                    </Show>

                    <Show
                        when=move || list_tab.get() != "folders"
                        fallback=move || view! {
                            // Folders Management Grid (Create / Rename / Delete)
                            <div class="grid-3">
                                <Show
                                    when=move || !folders.get().is_empty()
                                    fallback=|| view! {
                                        <div class="card" style="grid-column:1 / -1;text-align:center;color:var(--ink-muted);padding:28px;">
                                            "No folders yet. Create one above to organize meetings and video notes."
                                        </div>
                                    }
                                >
                                    <For
                                        each=move || folders.get()
                                        key=|f| format!("{}:{}:{}:{}", f.id, f.name, f.meeting_count, f.modified_at.timestamp_millis())
                                        children=move |f| {
                                            let fid_sv = StoredValue::new(f.id.clone());
                                            let fname_sv = StoredValue::new(f.name.clone());
                                            view! {
                                                <div class="card" style="display:flex;flex-direction:column;gap:10px;">
                                                    <div style="display:flex;justify-content:space-between;align-items:center;gap:6px;">
                                                        <div style="display:flex;align-items:center;gap:7px;font-weight:600;min-width:0;">
                                                            <IconFolder size=15 />
                                                            <Show
                                                                when=move || renaming_folder_id.get().as_deref() == Some(fid_sv.get_value().as_str())
                                                                fallback=move || view! { <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">{fname_sv.get_value()}</span> }
                                                            >
                                                                <input
                                                                    class="input"
                                                                    style="padding:3px 7px;font-size:0.84rem;width:130px;"
                                                                    prop:value=rename_folder_val
                                                                    on:input=move |ev| set_rename_folder_val.set(event_target_value(&ev))
                                                                />
                                                                <button
                                                                    class="btn btn-sm btn-teal"
                                                                    style="padding:2px 8px;"
                                                                    on:click=move |_| {
                                                                        let id = fid_sv.get_value();
                                                                        let name = rename_folder_val.get_untracked();
                                                                        if name.trim().is_empty() { return; }
                                                                        wasm_bindgen_futures::spawn_local(async move {
                                                                            let _ = tauri_bridge::invoke::<_, Option<FolderItem>>(
                                                                                "rename_folder",
                                                                                &RenameFolderArg { id, name, description: None },
                                                                            )
                                                                            .await;
                                                                            set_renaming_folder_id.set(None);
                                                                            refresh();
                                                                        });
                                                                    }
                                                                >
                                                                    "Save"
                                                                </button>
                                                            </Show>
                                                        </div>
                                                        <span class="mono-badge">{format!("{}", f.meeting_count)}</span>
                                                    </div>
                                                    <div style="display:flex;gap:6px;align-items:center;flex-wrap:wrap;margin-top:auto;">
                                                        <button
                                                            class="btn btn-sm btn-teal"
                                                            on:click=move |_| {
                                                                set_folder_filter.set(Some(fid_sv.get_value()));
                                                                set_list_tab.set("past");
                                                            }
                                                        >
                                                            "Open"
                                                        </button>
                                                        <button
                                                            class="btn btn-sm"
                                                            on:click=move |_| {
                                                                set_rename_folder_val.set(fname_sv.get_value());
                                                                set_renaming_folder_id.set(Some(fid_sv.get_value()));
                                                            }
                                                        >
                                                            <IconEdit size=12 /> "Rename"
                                                        </button>
                                                        <Show
                                                            when=move || confirm_del_folder_id.get().as_deref() == Some(fid_sv.get_value().as_str())
                                                            fallback=move || view! {
                                                                <button
                                                                    class="btn btn-sm btn-ghost"
                                                                    style="color:var(--danger);"
                                                                    on:click=move |_| set_confirm_del_folder_id.set(Some(fid_sv.get_value()))
                                                                >
                                                                    <IconTrash size=12 />
                                                                </button>
                                                            }
                                                        >
                                                            <button
                                                                class="btn btn-sm btn-danger"
                                                                style="padding:2px 8px;font-size:0.72rem;"
                                                                on:click=move |_| {
                                                                    let id = fid_sv.get_value();
                                                                    wasm_bindgen_futures::spawn_local(async move {
                                                                        let _ = tauri_bridge::invoke::<_, bool>("delete_folder", &IdArg { id: id.clone() }).await;
                                                                        if folder_filter.get_untracked().as_deref() == Some(id.as_str()) {
                                                                            set_folder_filter.set(None);
                                                                        }
                                                                        set_confirm_del_folder_id.set(None);
                                                                        refresh();
                                                                    });
                                                                }
                                                            >
                                                                "Confirm"
                                                            </button>
                                                            <button
                                                                class="btn btn-sm btn-ghost"
                                                                style="padding:2px 6px;font-size:0.72rem;"
                                                                on:click=move |_| set_confirm_del_folder_id.set(None)
                                                            >
                                                                "No"
                                                            </button>
                                                        </Show>
                                                    </div>
                                                </div>
                                            }
                                        }
                                    />
                                </Show>
                            </div>
                        }
                    >
                        // Date-grouped meeting list + Right-hand OVERVIEW preview pane
                        <div class="notetaker-layout" style="grid-template-columns:minmax(0, 1.15fr) minmax(290px, 0.85fr);">
                            <div style="display:flex;flex-direction:column;gap:12px;min-width:0;">
                                <Show
                                    when=move || !filtered_meetings().is_empty()
                                    fallback=|| view! {
                                        <div class="card" style="padding:36px 22px;text-align:center;display:flex;flex-direction:column;align-items:center;gap:10px;">
                                            <div class="drop-icon-badge" style="width:46px;height:46px;">
                                                <IconVideo size=20 />
                                            </div>
                                            <div style="font-family:var(--font-display);font-size:1.35rem;">"No meeting notes yet"</div>
                                            <p style="margin:0;color:var(--ink-muted);font-size:0.86rem;max-width:340px;">
                                                "Click Start Notetaker to record live audio or Import a video, audio, Otter, Granola, SRT, or VTT file."
                                            </p>
                                        </div>
                                    }
                                >
                                    <For
                                        each=move || group_meetings_by_date(filtered_meetings())
                                        key=|(k, _, list)| {
                                            let sig: String = list.iter().map(|m| format!("{}:{}", m.id, m.modified_at.timestamp_millis())).collect::<Vec<_>>().join(",");
                                            format!("{k}|{sig}")
                                        }
                                        children=move |(_, label, group_items)| {
                                            view! {
                                                <div style="display:flex;flex-direction:column;gap:6px;">
                                                    <span class="section-eyebrow" style="padding:0 4px;">{label}</span>
                                                    <For
                                                        each=move || group_items.clone()
                                                        key=|m| format!("{}:{}:{}:{:?}:{}", m.id, m.title, m.transcript.len(), m.folder_id, m.modified_at.timestamp_millis())
                                                        children=move |m| {
                                                            let mid = m.id.clone();
                                                            let mid_open = m.id.clone();
                                                            let mid_cmp = m.id.clone();
                                                            let mins = m.recorded_ms / 60_000;
                                                            let secs = (m.recorded_ms % 60_000) / 1000;
                                                            let words = meeting_word_count(&m);
                                                            let time_lbl = m.created_at.with_timezone(&Local).format("%H:%M").to_string();
                                                            let fname = folder_name_for(&m.folder_id);
                                                            let src_badge = m.import_source.clone();
                                                            view! {
                                                                <button
                                                                    class=move || {
                                                                        if selected_id.get().as_deref() == Some(mid_cmp.as_str()) {
                                                                            "history-row active"
                                                                        } else {
                                                                            "history-row"
                                                                        }
                                                                    }
                                                                    style="width:100%;text-align:left;cursor:pointer;padding:12px 14px;display:flex;justify-content:space-between;align-items:center;gap:10px;"
                                                                    on:click=move |_| set_selected_id.set(Some(mid.clone()))
                                                                    on:dblclick=move |_| {
                                                                        set_selected_id.set(Some(mid_open.clone()));
                                                                        set_view_detail.set(true);
                                                                    }
                                                                >
                                                                    <div style="min-width:0;flex:1;">
                                                                        <div style="font-weight:600;font-size:0.92rem;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">
                                                                            {m.title.clone()}
                                                                        </div>
                                                                        <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;font-size:0.75rem;color:var(--ink-muted);margin-top:3px;">
                                                                            <span>{format!("{time_lbl} · {:02}:{:02} · {words} words", mins, secs)}</span>
                                                                            {fname.map(|fnm| view! { <span class="mono-badge" style="font-size:0.68rem;padding:1px 6px;">{fnm}</span> })}
                                                                            {src_badge.map(|sb| view! { <span class="mono-badge" style="font-size:0.68rem;padding:1px 6px;">{sb}</span> })}
                                                                        </div>
                                                                    </div>
                                                                    <span style="color:var(--ink-subtle);font-size:0.78rem;flex-shrink:0;">"→"</span>
                                                                </button>
                                                            }
                                                        }
                                                    />
                                                </div>
                                            }
                                        }
                                    />
                                </Show>
                            </div>

                            // Right-hand OVERVIEW preview pane (Wispr Flow Windows style)
                            <Show
                                when=move || selected_meeting().is_some()
                                fallback=|| view! {
                                    <div class="card" style="padding:28px 20px;text-align:center;color:var(--ink-muted);font-size:0.86rem;">
                                        <span class="section-eyebrow">"OVERVIEW"</span>
                                        <p style="margin:10px 0 0;">"Select any meeting or imported recording to preview its summary before opening."</p>
                                    </div>
                                }
                            >
                                {move || {
                                    let Some(m) = selected_meeting() else {
                                        return view! { <div/> }.into_any();
                                    };
                                    let mins = m.recorded_ms / 60_000;
                                    let secs = (m.recorded_ms % 60_000) / 1000;
                                    let words = meeting_word_count(&m);
                                    let task_count = todos.get().iter().filter(|t| t.meeting_id.as_deref() == Some(m.id.as_str())).count();
                                    let preview_md = if let Some(ref dec) = m.decisions_md {
                                        if !dec.trim().is_empty() {
                                            format!("### Decisions Made\n{}", dec.chars().take(420).collect::<String>())
                                        } else {
                                            m.summary.chars().take(520).collect()
                                        }
                                    } else {
                                        m.summary.chars().take(520).collect()
                                    };
                                    let has_parts = !m.participant_names.is_empty();
                                    let parts_sv = StoredValue::new(m.participant_names.clone());
                                    view! {
                                        <div class="card" style="padding:18px;display:flex;flex-direction:column;gap:12px;position:sticky;top:12px;">
                                            <div style="display:flex;justify-content:space-between;align-items:center;">
                                                <span class="section-eyebrow">"OVERVIEW"</span>
                                                <span class="mono-badge" style="font-size:0.7rem;">
                                                    {format!("{:02}:{:02} · {}w", mins, secs, words)}
                                                </span>
                                            </div>
                                            <div>
                                                <div style="font-family:var(--font-display);font-size:1.45rem;line-height:1.2;">{m.title.clone()}</div>
                                                <div style="font-size:0.78rem;color:var(--ink-muted);margin-top:4px;">
                                                    {m.created_at.with_timezone(&Local).format("%A, %b %d, %Y · %H:%M").to_string()}
                                                </div>
                                            </div>
                                            <Show when=move || has_parts>
                                                <div style="display:flex;gap:5px;flex-wrap:wrap;">
                                                    {parts_sv.get_value().into_iter().take(6).map(|p| view! {
                                                        <span class="mono-badge" style="font-size:0.7rem;padding:2px 7px;">{p}</span>
                                                    }).collect_view()}
                                                </div>
                                            </Show>
                                            <div class="card-stone" style="max-height:220px;overflow-y:auto;padding:12px;">
                                                {if preview_md.trim().is_empty() {
                                                    view! { <div style="color:var(--ink-muted);font-size:0.84rem;">"No summary generated yet. Open notes to generate one."</div> }.into_any()
                                                } else {
                                                    render_summary_markdown(&preview_md)
                                                }}
                                            </div>
                                            <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;padding-top:4px;">
                                                <span style="font-size:0.76rem;color:var(--ink-muted);">
                                                    {format!("{task_count} action items")}
                                                </span>
                                                <button
                                                    class="btn btn-teal btn-sm"
                                                    on:click=move |_| set_view_detail.set(true)
                                                >
                                                    "Open full notes →"
                                                </button>
                                            </div>
                                        </div>
                                    }
                                    .into_any()
                                }}
                            </Show>
                        </div>
                    </Show>
                }
            >
                // Full Meeting Detail Workspace
                {move || {
                    let Some(m) = selected_meeting() else {
                        return view! { <div/> }.into_any();
                    };
                    let mid_sum = m.id.clone();
                    let mid_save = m.id.clone();
                    let _mid_del = m.id.clone();
                    let mid_folder = m.id.clone();
                    let mid_todo = m.id.clone();
                    let mid_mention_sv = StoredValue::new(m.id.clone());
                    let _mid_mention_ta = m.id.clone();
                    let current_folder = m.folder_id.clone().unwrap_or_default();

                    view! {
                        <div class="card" style="display:flex;flex-direction:column;gap:14px;">
                            // Detail Breadcrumb & Title Bar
                            <div style="display:flex;justify-content:space-between;align-items:center;gap:10px;flex-wrap:wrap;">
                                <div style="display:flex;align-items:center;gap:10px;flex:1;min-width:220px;">
                                    <button
                                        class="btn btn-sm btn-ghost"
                                        on:click=move |_| set_view_detail.set(false)
                                    >
                                        "← All notes"
                                    </button>
                                    <input
                                        class="input"
                                        style="font-family:var(--font-display);font-size:1.4rem;flex:1;min-width:180px;border:none;background:transparent;padding:2px 4px;"
                                        prop:value=title_val
                                        on:input=move |ev| set_title_val.set(event_target_value(&ev))
                                    />
                                </div>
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
                                                )
                                                .await;
                                                refresh();
                                            });
                                        }
                                    >
                                        <option value="">"No Folder"</option>
                                        {move || {
                                            folders
                                                .get()
                                                .into_iter()
                                                .map(|f| view! { <option value=f.id>{f.name}</option> })
                                                .collect_view()
                                        }}
                                    </select>
                                    <button
                                        class="btn btn-sm btn-teal"
                                        on:click=move |_| {
                                            let id = mid_save.clone();
                                            let title = title_val.get_untracked();
                                            let notes = notes_val.get_untracked();
                                            wasm_bindgen_futures::spawn_local(async move {
                                                let _ = tauri_bridge::invoke::<_, ()>(
                                                    "save_meeting_notes",
                                                    &SaveMeetingNotesArg { id, title, notes },
                                                )
                                                .await;
                                                refresh();
                                            });
                                        }
                                    >
                                        "Save"
                                    </button>
                                    <Show
                                        when=move || confirm_delete_meeting.get()
                                        fallback=move || view! {
                                            <button
                                                class="btn btn-sm btn-ghost"
                                                style="color:var(--danger);"
                                                title="Delete Meeting"
                                                on:click=move |_| set_confirm_delete_meeting.set(true)
                                            >
                                                <IconTrash size=13 />
                                            </button>
                                        }
                                    >
                                        <button
                                            class="btn btn-sm btn-danger"
                                            style="padding:2px 8px;font-size:0.72rem;"
                                            on:click=move |_| {
                                                let Some(id) = selected_id.get_untracked() else { return; };
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let _ = tauri_bridge::invoke::<_, ()>("delete_meeting", &IdArg { id }).await;
                                                    set_confirm_delete_meeting.set(false);
                                                    set_view_detail.set(false);
                                                    set_selected_id.set(None);
                                                    refresh();
                                                });
                                            }
                                        >
                                            "Delete?"
                                        </button>
                                        <button
                                            class="btn btn-sm btn-ghost"
                                            style="padding:2px 6px;font-size:0.72rem;"
                                            on:click=move |_| set_confirm_delete_meeting.set(false)
                                        >
                                            "No"
                                        </button>
                                    </Show>
                                </div>
                            </div>

                            // Linked @mentions + hover contact cards bar
                            <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;position:relative;">
                                <span class="section-eyebrow" style="margin-right:4px;">"People:"</span>
                                <For
                                    each=move || mentions.get()
                                    key=|mt| format!("{}:{}", mt.id, mt.contact_id)
                                    children=move |mt| {
                                        let cid = mt.contact_id.clone();
                                        let cid_hover = mt.contact_id.clone();
                                        let cid_leave = mt.contact_id.clone();
                                        let mt_id = mt.id.clone();
                                        let mid_rel = mt.meeting_id.clone();
                                        let contact_opt = contacts.get().into_iter().find(|c| c.id == cid);
                                        let cname = contact_opt.as_ref().map(|c| c.name.clone()).unwrap_or_else(|| "Contact".into());
                                        view! {
                                            <div
                                                style="position:relative;display:inline-flex;"
                                                on:mouseenter=move |_| set_hovered_contact_id.set(Some(cid_hover.clone()))
                                                on:mouseleave=move |_| {
                                                    if hovered_contact_id.get_untracked().as_deref() == Some(cid_leave.as_str()) {
                                                        set_hovered_contact_id.set(None);
                                                    }
                                                }
                                            >
                                                <span class="mono-badge" style="gap:5px;padding:3px 8px;">
                                                    <span>{format!("@{cname}")}</span>
                                                    <button
                                                        style="border:none;background:none;padding:0;color:inherit;cursor:pointer;opacity:0.65;display:inline-flex;"
                                                        title="Remove mention"
                                                        on:click=move |_| {
                                                            let id = mt_id.clone();
                                                            let mid = mid_rel.clone();
                                                            wasm_bindgen_futures::spawn_local(async move {
                                                                let _ = tauri_bridge::invoke::<_, bool>("delete_meeting_mention", &IdArg { id }).await;
                                                                load_mentions(mid);
                                                            });
                                                        }
                                                    >
                                                        <IconClose size=10 />
                                                    </button>
                                                </span>
                                                <Show when={
                                                    let cid_chk = cid.clone();
                                                    move || hovered_contact_id.get().as_deref() == Some(cid_chk.as_str())
                                                }>
                                                    {contact_opt.clone().map(|c| view! {
                                                        <div
                                                            class="card"
                                                            style="position:absolute;top:calc(100% + 6px);left:0;z-index:50;min-width:220px;padding:10px 12px;box-shadow:var(--shadow-modal);font-size:0.78rem;display:flex;flex-direction:column;gap:3px;"
                                                        >
                                                            <div style="font-weight:600;font-size:0.86rem;">{c.name}</div>
                                                            {c.role.map(|r| view! { <div style="color:var(--ink-secondary);">{r}</div> })}
                                                            {c.company.map(|co| view! { <div style="color:var(--ink-muted);">{co}</div> })}
                                                            {c.email.map(|em| view! { <div style="font-family:var(--font-mono);font-size:0.72rem;color:var(--accent-teal-glow);">{em}</div> })}
                                                            {if !c.notes.trim().is_empty() {
                                                                view! { <div style="margin-top:4px;color:var(--ink-muted);">{c.notes}</div> }.into_any()
                                                            } else {
                                                                view! { <span></span> }.into_any()
                                                            }}
                                                        </div>
                                                    })}
                                                </Show>
                                            </div>
                                        }
                                    }
                                />
                                <button
                                    class="btn btn-sm btn-ghost"
                                    style="font-size:0.76rem;padding:2px 8px;"
                                    on:click=move |_| set_show_mention_picker.update(|v| *v = !*v)
                                >
                                    "+ @ Mention"
                                </button>
                                <Show when=move || show_mention_picker.get()>
                                    <div class="card" style="position:absolute;top:calc(100% + 4px);left:0;z-index:55;min-width:210px;max-height:190px;overflow-y:auto;padding:8px;display:flex;flex-direction:column;gap:4px;box-shadow:var(--shadow-modal);">
                                        <Show
                                            when=move || !contacts.get().is_empty()
                                            fallback=move || view! {
                                                <button
                                                    class="btn btn-sm"
                                                    on:click=move |_| {
                                                        set_show_mention_picker.set(false);
                                                        set_show_contacts_drawer.set(true);
                                                    }
                                                >
                                                    "Add first contact →"
                                                </button>
                                            }
                                        >
                                            {move || {
                                                let mid_l = mid_mention_sv.get_value();
                                                contacts.get().into_iter().map(move |c| {
                                                    let mid_btn = mid_l.clone();
                                                    let label = c.name.clone();
                                                    view! {
                                                        <button
                                                            class="nav-item"
                                                            style="padding:5px 8px;font-size:0.8rem;"
                                                            on:click=move |_| link_contact_mention(mid_btn.clone(), c.clone(), false)
                                                        >
                                                            {format!("@{label}")}
                                                        </button>
                                                    }
                                                }).collect_view()
                                            }}
                                        </Show>
                                    </div>
                                </Show>
                            </div>

                            // Reusable Markdown Skills Bar
                            <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;padding:8px 10px;border-radius:12px;background:var(--bg-card-soft);border:1px solid var(--border-subtle);">
                                <span class="section-eyebrow" style="margin-right:4px;">"Skills:"</span>
                                <For
                                    each=move || skills.get()
                                    key=|s| format!("{}:{}:{}", s.id, s.name, s.modified_at.timestamp_millis())
                                    children=move |sk| {
                                        let sk_run = sk.clone();
                                        let sk_id_busy = sk.id.clone();
                                        let sk_edit = sk.clone();
                                        view! {
                                            <div style="display:inline-flex;align-items:center;gap:2px;">
                                                <button
                                                    class="btn btn-sm"
                                                    style="font-size:0.76rem;padding:4px 10px;"
                                                    disabled=move || running_skill_id.get().is_some()
                                                    on:click=move |_| run_skill(sk_run.clone())
                                                >
                                                    <Show when=move || running_skill_id.get().as_deref() == Some(sk_id_busy.as_str()) fallback=|| view! { <IconSparkles size=11 /> }>
                                                        <span class="spin-ring"></span>
                                                    </Show>
                                                    {sk.name.clone()}
                                                </button>
                                                <Show when=move || !sk_edit.is_builtin>
                                                    <button
                                                        class="btn btn-sm btn-ghost"
                                                        style="padding:2px 4px;"
                                                        title="Edit skill"
                                                        on:click={
                                                            let s_e = sk_edit.clone();
                                                            move |_| {
                                                                set_skill_edit_id.set(Some(s_e.id.clone()));
                                                                set_skill_name.set(s_e.name.clone());
                                                                set_skill_desc.set(s_e.description.clone());
                                                                set_skill_prompt.set(s_e.prompt_template.clone());
                                                                set_skill_lang.set(s_e.output_language.clone().unwrap_or_else(|| "auto".into()));
                                                                set_show_skill_modal.set(true);
                                                            }
                                                        }
                                                    >
                                                        <IconEdit size=11 />
                                                    </button>
                                                </Show>
                                            </div>
                                        }
                                    }
                                />
                                <button
                                    class="btn btn-sm btn-lilac"
                                    style="font-size:0.75rem;padding:4px 10px;"
                                    on:click=move |_| {
                                        set_skill_edit_id.set(None);
                                        set_skill_name.set(String::new());
                                        set_skill_desc.set(String::new());
                                        set_skill_prompt.set(String::new());
                                        set_skill_lang.set("auto".into());
                                        set_show_skill_modal.set(true);
                                    }
                                >
                                    <IconPlus size=11 /> "New Skill"
                                </button>
                            </div>

                            // Skill output card
                            <Show when=move || skill_output.get().is_some()>
                                {move || {
                                    let Some((sname, out)) = skill_output.get() else {
                                        return view! { <div/> }.into_any();
                                    };
                                    view! {
                                        <div class="card-stone" style="border-color:color-mix(in srgb, var(--accent-lilac) 45%, transparent);">
                                            <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:6px;">
                                                <span class="section-eyebrow" style="color:var(--accent-lilac-ink);">{format!("Skill · {sname}")}</span>
                                                <button class="btn btn-sm btn-ghost" on:click=move |_| set_skill_output.set(None)><IconClose size=12 /></button>
                                            </div>
                                            {render_summary_markdown(&out)}
                                        </div>
                                    }
                                    .into_any()
                                }}
                            </Show>

                            // AI Summary Controls Toolbar
                            <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;padding:10px 12px;border-radius:12px;background:var(--bg-elevated);border:1px solid var(--border-subtle);">
                                <select
                                    class="select"
                                    style="max-width:165px;"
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
                                    style="max-width:170px;"
                                    prop:value=sum_lang
                                    on:change=move |ev| set_sum_lang.set(event_target_value(&ev))
                                >
                                    <option value="auto">"Output: Match Audio"</option>
                                    <option value="bn">"Output: বাংলা (Bengali)"</option>
                                    <option value="en">"Output: English"</option>
                                </select>
                                <select
                                    class="select"
                                    style="max-width:205px;"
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
                                            .map(|p| view! { <option value=p.id>{p.name}</option> })
                                            .collect_view()
                                    }}
                                </select>
                                <button
                                    class="btn btn-sm btn-lilac"
                                    disabled=is_regenerating
                                    on:click=move |_| {
                                        let id = mid_sum.clone();
                                        let pid = sum_profile_id.get_untracked();
                                        let profile_id = if pid == "default" { None } else { Some(pid) };
                                        let style = Some(sum_style.get_untracked());
                                        let out_lang = Some(sum_lang.get_untracked());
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
                                            )
                                            .await;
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

                            // Detail Sub-Tabs + Export
                            <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;">
                                <div class="underline-tabs">
                                    <button class=move || if detail_tab.get() == "summary" { "underline-tab active" } else { "underline-tab" } on:click=move |_| set_detail_tab.set("summary")>"Summary"</button>
                                    <button class=move || if detail_tab.get() == "transcript" { "underline-tab active" } else { "underline-tab" } on:click=move |_| set_detail_tab.set("transcript")>"Transcript"</button>
                                    <button class=move || if detail_tab.get() == "todos" { "underline-tab active" } else { "underline-tab" } on:click=move |_| set_detail_tab.set("todos")>"Action Items"</button>
                                    <button class=move || if detail_tab.get() == "thoughts" { "underline-tab active" } else { "underline-tab" } on:click=move |_| set_detail_tab.set("thoughts")>"My Notes"</button>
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
                                                tauri_bridge::set_timeout_ms(1600, move || set_copied_summary.set(false));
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
                                                let t_txt = item
                                                    .transcript
                                                    .iter()
                                                    .map(|s| format!("[{:02}:{:02}] {}: {}", s.start_ms / 60_000, (s.start_ms % 60_000) / 1000, s.speaker_name, s.text))
                                                    .collect::<Vec<_>>()
                                                    .join("\n");
                                                export_markdown_file(&item.title, &item.summary, &item.notes, &t_txt);
                                            }
                                        }
                                    >
                                        <IconDownload size=13 /> "Export .md"
                                    </button>
                                </div>
                            </div>

                            {move || match detail_tab.get() {
                                "summary" => {
                                    let item = selected_meeting();
                                    let dec = item.as_ref().and_then(|x| x.decisions_md.clone()).unwrap_or_default();
                                    let disc = item.as_ref().and_then(|x| x.discussed_md.clone()).unwrap_or_default();
                                    let sum = item.as_ref().map(|x| x.summary.clone()).unwrap_or_default();
                                    let mid_cur = item.as_ref().map(|x| x.id.clone()).unwrap_or_default();
                                    let linked_todos: Vec<TodoItem> = todos.get().into_iter().filter(|t| t.meeting_id.as_deref() == Some(mid_cur.as_str())).collect();
                                    let has_structured = !dec.trim().is_empty() || !disc.trim().is_empty();
                                    view! {
                                        <div style="display:flex;flex-direction:column;gap:12px;">
                                            {if has_structured {
                                                view! {
                                                    <div style="display:grid;grid-template-columns:repeat(auto-fit, minmax(260px, 1fr));gap:12px;">
                                                        <div class="card-stone" style="padding:14px;">
                                                            <div class="section-eyebrow" style="color:var(--accent-teal-glow);margin-bottom:6px;">"Decisions Made"</div>
                                                            {if dec.trim().is_empty() {
                                                                view! { <div style="font-size:0.84rem;color:var(--ink-muted);">"No explicit decisions captured."</div> }.into_any()
                                                            } else {
                                                                render_summary_markdown(&dec)
                                                            }}
                                                        </div>
                                                        <div class="card-stone" style="padding:14px;">
                                                            <div class="section-eyebrow" style="margin-bottom:6px;">"Discussion & Ideas"</div>
                                                            {if disc.trim().is_empty() {
                                                                view! { <div style="font-size:0.84rem;color:var(--ink-muted);">"No separate discussion notes captured."</div> }.into_any()
                                                            } else {
                                                                render_summary_markdown(&disc)
                                                            }}
                                                        </div>
                                                    </div>
                                                }.into_any()
                                            } else {
                                                view! {
                                                    <div class="card-stone" style="padding:14px;">
                                                        {if sum.trim().is_empty() {
                                                            view! { <div style="color:var(--ink-muted);line-height:1.55;">"No summary generated yet. Pick a style above and click Generate Summary."</div> }.into_any()
                                                        } else {
                                                            render_summary_markdown(&sum)
                                                        }}
                                                    </div>
                                                }.into_any()
                                            }}
                                            <div class="card-stone" style="padding:14px;">
                                                <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:6px;">
                                                    <span class="section-eyebrow">"Next Steps / Action Items"</span>
                                                    <button class="btn btn-sm btn-ghost" style="font-size:0.74rem;" on:click=move |_| set_detail_tab.set("todos")>"Manage →"</button>
                                                </div>
                                                {if linked_todos.is_empty() {
                                                    view! { <div style="font-size:0.84rem;color:var(--ink-muted);">"No extracted action items yet."</div> }.into_any()
                                                } else {
                                                    linked_todos.into_iter().map(|t| {
                                                        let done = t.status == "done";
                                                        let overdue = is_todo_overdue(&t);
                                                        view! {
                                                            <div style="display:flex;align-items:center;gap:8px;padding:3px 0;font-size:0.86rem;">
                                                                <span class=if done { "sum-box checked" } else { "sum-box" }>
                                                                    {if done { view! { <IconCheck size=10 /> }.into_any() } else { view! { <span></span> }.into_any() }}
                                                                </span>
                                                                <span style=if done { "text-decoration:line-through;color:var(--ink-muted);flex:1;" } else { "flex:1;" }>{t.title}</span>
                                                                {if overdue {
                                                                    view! { <span class="mono-badge" style="color:var(--danger);border-color:var(--danger);font-size:0.68rem;">"Overdue"</span> }.into_any()
                                                                } else {
                                                                    view! { <span></span> }.into_any()
                                                                }}
                                                            </div>
                                                        }
                                                    }).collect_view().into_any()
                                                }}
                                            </div>
                                        </div>
                                    }.into_any()
                                },
                                "transcript" => {
                                    let segs_fn = move || {
                                        let q = transcript_search.get().to_lowercase();
                                        selected_meeting()
                                            .map(|item| item.transcript)
                                            .unwrap_or_default()
                                            .into_iter()
                                            .filter(|s| q.is_empty() || s.text.to_lowercase().contains(&q) || s.speaker_name.to_lowercase().contains(&q))
                                            .collect::<Vec<_>>()
                                    };
                                    view! {
                                        <div style="display:flex;flex-direction:column;gap:10px;">
                                            <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;">
                                                <input
                                                    class="input"
                                                    style="flex:1;min-width:200px;"
                                                    placeholder="Search transcript (English / বাংলা)…"
                                                    prop:value=transcript_search
                                                    on:input=move |ev| set_transcript_search.set(event_target_value(&ev))
                                                />
                                                <span style="font-size:0.74rem;color:var(--ink-muted);">"Click any speaker chip to rename"</span>
                                            </div>
                                            <Show
                                                when=move || !segs_fn().is_empty()
                                                fallback=|| view! { <div style="color:var(--ink-muted);">"No transcript segments."</div> }
                                            >
                                                <For
                                                    each=segs_fn
                                                    key=|s| format!("{}:{}:{}:{}", s.entry_id, s.speaker_name, s.start_ms, s.text.len())
                                                    children=move |seg| {
                                                        let mins = seg.start_ms / 60_000;
                                                        let secs = (seg.start_ms % 60_000) / 1000;
                                                        let sp_sv = StoredValue::new(seg.speaker_name.clone());
                                                        let chip_bg = seg.speaker_color.clone();
                                                        let lbl = format!("{} · {:02}:{:02}", seg.speaker_name, mins, secs);
                                                        view! {
                                                            <div style="display:flex;gap:10px;align-items:flex-start;padding:7px 0;border-bottom:1px solid var(--border-subtle);">
                                                                <Show
                                                                    when=move || editing_speaker.get().as_deref() == Some(sp_sv.get_value().as_str())
                                                                    fallback=move || {
                                                                        let bg = chip_bg.clone();
                                                                        let lbl_c = lbl.clone();
                                                                        view! {
                                                                            <button
                                                                                class="speaker-chip"
                                                                                style=format!("background:{bg};flex-shrink:0;border:none;cursor:pointer;")
                                                                                title="Click to rename speaker"
                                                                                on:click=move |_| {
                                                                                    let cn = sp_sv.get_value();
                                                                                    set_speaker_rename_val.set(cn.clone());
                                                                                    set_editing_speaker.set(Some(cn));
                                                                                }
                                                                            >
                                                                                {lbl_c}
                                                                            </button>
                                                                        }
                                                                    }
                                                                >
                                                                    <div style="display:inline-flex;align-items:center;gap:4px;flex-shrink:0;">
                                                                        <input
                                                                            class="input"
                                                                            style="padding:2px 7px;font-size:0.76rem;width:120px;"
                                                                            prop:value=speaker_rename_val
                                                                            on:input=move |ev| set_speaker_rename_val.set(event_target_value(&ev))
                                                                            on:keydown=move |ev: web_sys::KeyboardEvent| {
                                                                                if ev.key() == "Enter" {
                                                                                    if let Some(mid_e) = selected_id.get_untracked() {
                                                                                        submit_speaker_rename(mid_e, sp_sv.get_value());
                                                                                    }
                                                                                } else if ev.key() == "Escape" {
                                                                                    set_editing_speaker.set(None);
                                                                                }
                                                                            }
                                                                        />
                                                                        <button
                                                                            class="btn btn-sm btn-teal"
                                                                            style="padding:2px 7px;font-size:0.72rem;"
                                                                            on:click=move |_| {
                                                                                if let Some(mid_s) = selected_id.get_untracked() {
                                                                                    submit_speaker_rename(mid_s, sp_sv.get_value());
                                                                                }
                                                                            }
                                                                        >
                                                                            "OK"
                                                                        </button>
                                                                    </div>
                                                                </Show>
                                                                <span style="line-height:1.55;flex:1;">{seg.text}</span>
                                                            </div>
                                                        }
                                                    }
                                                />
                                            </Show>
                                        </div>
                                    }.into_any()
                                },
                                "thoughts" => view! {
                                    <div style="display:flex;flex-direction:column;gap:8px;position:relative;">
                                        <textarea
                                            class="textarea"
                                            rows="10"
                                            placeholder="Jot notes during the meeting… Type @ to mention a contact."
                                            prop:value=notes_val
                                            on:input=move |ev| set_notes_val.set(event_target_value(&ev))
                                        />
                                        <Show when=move || trailing_mention_query(&notes_val.get()).is_some() && !contacts.get().is_empty()>
                                            <div class="card" style="padding:8px;display:flex;gap:6px;flex-wrap:wrap;align-items:center;">
                                                <span class="section-eyebrow">"@ Mention:"</span>
                                                {move || {
                                                    let mq = trailing_mention_query(&notes_val.get()).unwrap_or_default().to_lowercase();
                                                    contacts
                                                        .get()
                                                        .into_iter()
                                                        .filter(|c| mq.is_empty() || c.name.to_lowercase().contains(&mq))
                                                        .take(6)
                                                        .map(move |c| {
                                                            let cname = c.name.clone();
                                                            view! {
                                                                <button
                                                                    class="btn btn-sm btn-lilac"
                                                                    style="padding:3px 9px;font-size:0.76rem;"
                                                                    on:click=move |_| {
                                                                        if let Some(mid_btn) = selected_id.get_untracked() {
                                                                            link_contact_mention(mid_btn, c.clone(), true);
                                                                        }
                                                                    }
                                                                >
                                                                    {format!("@{cname}")}
                                                                </button>
                                                            }
                                                        })
                                                        .collect_view()
                                                }}
                                            </div>
                                        </Show>
                                    </div>
                                }.into_any(),
                                _ => {
                                    let mid_add = mid_todo.clone();
                                    let mid_ics = mid_todo.clone();
                                    let visible_todos = move || {
                                        let all = todo_scope_all.get();
                                        let sid = selected_id.get();
                                        todos
                                            .get()
                                            .into_iter()
                                            .filter(|t| all || sid.as_ref().is_some_and(|s| t.meeting_id.as_ref() == Some(s)))
                                            .collect::<Vec<_>>()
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
                                                        let t = new_todo.get_untracked();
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
                                                            )
                                                            .await;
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
                                                    on:click=move |_| {
                                                        let mid = mid_ics.clone();
                                                        wasm_bindgen_futures::spawn_local(async move {
                                                            match tauri_bridge::invoke::<_, (String, String)>(
                                                                "export_meeting_ics",
                                                                &ExportIcsArg { meeting_id: mid },
                                                            )
                                                            .await
                                                            {
                                                                Ok((path, ics_text)) => {
                                                                    set_ics_notice.set(Some(format!("Exported .ics calendar file to {path}")));
                                                                    if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
                                                                        if let Ok(el) = doc.create_element("a") {
                                                                            let encoded = js_sys::encode_uri_component(&ics_text);
                                                                            let _ = el.set_attribute("href", &format!("data:text/calendar;charset=utf-8,{encoded}"));
                                                                            let _ = el.set_attribute("download", "local-flow-todos.ics");
                                                                            if let Ok(html) = el.dyn_into::<web_sys::HtmlElement>() {
                                                                                html.click();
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
                                                key=|t| format!("{}:{}:{}:{:?}:{:?}", t.id, t.title, t.status, t.due_at, t.remind_at)
                                                children=move |t| {
                                                    let is_done = t.status == "done";
                                                    let overdue = is_todo_overdue(&t);
                                                    let tid_tog = t.id.clone();
                                                    let tid_del = t.id.clone();
                                                    let tid_due = t.id.clone();
                                                    let tid_rem = t.id.clone();
                                                    let due_input_val = t
                                                        .due_at
                                                        .map(|d| d.with_timezone(&Local).format("%Y-%m-%dT%H:%M").to_string())
                                                        .unwrap_or_default();
                                                    let rem_cur = t.remind_at.map(|r| r.to_rfc3339());
                                                    let due_cur_for_rem = t.due_at.map(|d| d.to_rfc3339());
                                                    let has_remind = t.remind_at.is_some();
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
                                                                            )
                                                                            .await;
                                                                            refresh();
                                                                        });
                                                                    }
                                                                />
                                                                <span style=if is_done { "text-decoration:line-through;color:var(--ink-muted);" } else { "" }>
                                                                    {t.title.clone()}
                                                                </span>
                                                            </label>
                                                            <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;">
                                                                {if overdue {
                                                                    view! { <span class="mono-badge" style="color:var(--danger);border-color:var(--danger);background:var(--danger-soft);font-size:0.7rem;">"Overdue"</span> }.into_any()
                                                                } else {
                                                                    view! { <span></span> }.into_any()
                                                                }}
                                                                <input
                                                                    type="datetime-local"
                                                                    class="input"
                                                                    style="padding:3px 7px;font-size:0.76rem;width:auto;"
                                                                    title="Set due date & time (past dates allowed)"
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
                                                                            )
                                                                            .await;
                                                                            refresh();
                                                                        });
                                                                    }
                                                                />
                                                                <button
                                                                    class=if has_remind { "btn btn-sm btn-teal" } else { "btn btn-sm" }
                                                                    on:click=move |_| {
                                                                        let id = tid_rem.clone();
                                                                        let due_s = due_cur_for_rem.clone();
                                                                        let next_rem = if has_remind {
                                                                            None
                                                                        } else {
                                                                            Some(due_s.clone().unwrap_or_else(|| (Utc::now() + chrono::Duration::minutes(1)).to_rfc3339()))
                                                                        };
                                                                        wasm_bindgen_futures::spawn_local(async move {
                                                                            let _ = tauri_bridge::invoke::<_, ()>(
                                                                                "update_todo_schedule",
                                                                                &UpdateTodoScheduleArg { id, due_at: due_s, remind_at: next_rem },
                                                                            )
                                                                            .await;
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
                                                                            let _ = tauri_bridge::invoke::<_, ()>("delete_todo", &IdArg { id }).await;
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

            // Multi-turn Ask Anything Bar (persisted chat history + ALL citation jumps + pending folder action confirm!)
            <div class="card" style="display:flex;flex-direction:column;gap:10px;">
                <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;">
                    <div style="display:flex;align-items:center;gap:8px;">
                        <span class="section-eyebrow">"Ask Anything (Local RAG + Multi-turn AI)"</span>
                        <Show when=move || !chat_threads.get().is_empty()>
                            <span class="mono-badge" style="font-size:0.68rem;">
                                {move || format!("{} msgs", chat_messages.get().len())}
                            </span>
                        </Show>
                    </div>
                    <div style="display:flex;gap:6px;align-items:center;flex-wrap:wrap;">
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
                        <Show when=move || active_chat_id.get().is_some() && !chat_messages.get().is_empty()>
                            <button
                                class="btn btn-sm btn-ghost"
                                on:click=move |_| {
                                    if let Some(cid) = active_chat_id.get_untracked() {
                                        wasm_bindgen_futures::spawn_local(async move {
                                            let _ = tauri_bridge::invoke::<_, usize>("clear_notetaker_chat", &ChatIdArg { chat_id: cid }).await;
                                            set_chat_messages.set(Vec::new());
                                            set_ask_answer.set(None);
                                            set_ask_citations.set(Vec::new());
                                        });
                                    }
                                }
                            >
                                "Clear chat"
                            </button>
                        </Show>
                    </div>
                </div>

                // Persisted conversation history
                <Show when=move || !chat_messages.get().is_empty()>
                    <div style="max-height:240px;overflow-y:auto;display:flex;flex-direction:column;gap:8px;padding:6px 2px;">
                        <For
                            each=move || chat_messages.get()
                            key=|m| format!("{}:{}", m.id, m.created_at.timestamp_millis())
                            children=move |msg| {
                                let is_user = msg.role == "user";
                                let has_cits = !msg.citations.is_empty();
                                let cits_sv = StoredValue::new(msg.citations.clone());
                                view! {
                                    <div
                                        class=if is_user { "card" } else { "card-stone" }
                                        style=if is_user {
                                            "padding:8px 12px;align-self:flex-end;max-width:85%;font-size:0.88rem;"
                                        } else {
                                            "padding:10px 12px;align-self:flex-start;max-width:95%;font-size:0.88rem;"
                                        }
                                    >
                                        {if is_user {
                                            view! { <div>{msg.content}</div> }.into_any()
                                        } else {
                                            render_summary_markdown(&msg.content)
                                        }}
                                        <Show when=move || has_cits>
                                            <div style="margin-top:8px;padding-top:6px;border-top:1px solid var(--border-subtle);display:flex;gap:5px;flex-wrap:wrap;align-items:center;">
                                                <span style="font-size:0.72rem;color:var(--ink-muted);font-weight:600;">"Sources:"</span>
                                                {cits_sv.get_value().into_iter().map(|cit| {
                                                    let ts: String = cit.created_at.chars().take(10).collect();
                                                    let lbl = format!("[{} · {} · {}]", cit.source_type, cit.source_title, ts);
                                                    let sid = cit.source_id.clone();
                                                    let stype = cit.source_type.clone();
                                                    let stitle = cit.source_title.clone();
                                                    view! {
                                                        <button
                                                            class="btn btn-sm btn-ghost"
                                                            style="font-size:0.72rem;padding:2px 7px;"
                                                            on:click=move |_| handle_citation_click(stype.clone(), sid.clone(), stitle.clone())
                                                        >
                                                            {lbl}
                                                        </button>
                                                    }
                                                }).collect_view()}
                                            </div>
                                        </Show>
                                    </div>
                                }
                            }
                        />
                    </div>
                </Show>

                // Natural-language folder action confirmation card
                <Show when=move || pending_action.get().is_some()>
                    {move || {
                        let Some(pa) = pending_action.get() else {
                            return view! { <div/> }.into_any();
                        };
                        let pa_exec = pa.clone();
                        let summary_line = if pa.kind == "create_folder" {
                            format!("Create folder '{}'?", pa.folder_name.clone().unwrap_or_default())
                        } else {
                            format!(
                                "Move '{}' to folder '{}'?",
                                pa.meeting_title.clone().unwrap_or_else(|| "meeting".into()),
                                pa.folder_name.clone().unwrap_or_else(|| "No folder".into()),
                            )
                        };
                        view! {
                            <div class="card" style="padding:10px 14px;border-color:var(--accent-teal-glow);display:flex;justify-content:space-between;align-items:center;gap:10px;flex-wrap:wrap;">
                                <div style="display:flex;align-items:center;gap:8px;font-size:0.86rem;font-weight:600;">
                                    <IconFolder size=14 />
                                    <span>{summary_line}</span>
                                </div>
                                <div style="display:flex;gap:6px;">
                                    <button
                                        class="btn btn-sm btn-teal"
                                        on:click=move |_| {
                                            let act = pa_exec.clone();
                                            set_pending_action.set(None);
                                            wasm_bindgen_futures::spawn_local(async move {
                                                if act.kind == "create_folder" {
                                                    if let Some(name) = act.folder_name {
                                                        let _ = tauri_bridge::invoke::<_, FolderItem>(
                                                            "create_folder",
                                                            &FolderArg {
                                                                name,
                                                                description: act.description.unwrap_or_default(),
                                                            },
                                                        )
                                                        .await;
                                                    }
                                                } else if act.kind == "move_meeting" {
                                                    if let Some(mid) = act.meeting_id {
                                                        let _ = tauri_bridge::invoke::<_, ()>(
                                                            "assign_meeting_folder",
                                                            &AssignFolderArg {
                                                                id: mid,
                                                                folder_id: act.folder_id,
                                                            },
                                                        )
                                                        .await;
                                                    }
                                                }
                                                refresh();
                                            });
                                        }
                                    >
                                        <IconCheck size=12 /> "Confirm"
                                    </button>
                                    <button class="btn btn-sm" on:click=move |_| set_pending_action.set(None)>
                                        "Cancel"
                                    </button>
                                </div>
                            </div>
                        }
                        .into_any()
                    }}
                </Show>

                // Fallback single-turn answer when no persisted chat messages exist yet
                <Show when=move || chat_messages.get().is_empty() && ask_answer.get().is_some()>
                    <div class="card-stone" style="font-size:0.9rem;">
                        {move || render_summary_markdown(&ask_answer.get().unwrap_or_default())}
                        <Show when=move || !ask_citations.get().is_empty()>
                            <div style="margin-top:8px;padding-top:6px;border-top:1px solid var(--border-subtle);display:flex;gap:5px;flex-wrap:wrap;align-items:center;">
                                <span style="font-size:0.72rem;color:var(--ink-muted);font-weight:600;">"Sources:"</span>
                                {move || ask_citations.get().into_iter().map(|cit| {
                                    let ts: String = cit.created_at.chars().take(10).collect();
                                    let lbl = format!("[{} · {} · {}]", cit.source_type, cit.source_title, ts);
                                    let sid = cit.source_id.clone();
                                    let stype = cit.source_type.clone();
                                    let stitle = cit.source_title.clone();
                                    view! {
                                        <button
                                            class="btn btn-sm btn-ghost"
                                            style="font-size:0.72rem;padding:2px 7px;"
                                            on:click=move |_| handle_citation_click(stype.clone(), sid.clone(), stitle.clone())
                                        >
                                            {lbl}
                                        </button>
                                    }
                                }).collect_view()}
                            </div>
                        </Show>
                    </div>
                </Show>

                <div style="display:flex;gap:8px;">
                    <input
                        class="input"
                        placeholder="Ask anything or say 'create folder Q1 Planning' (English বা বাংলা)…"
                        prop:value=ask_input
                        on:input=move |ev| set_ask_input.set(event_target_value(&ev))
                        on:keydown=move |ev: web_sys::KeyboardEvent| {
                            if ev.key() == "Enter" {
                                submit_ask();
                            }
                        }
                    />
                    <button class="btn btn-lilac" disabled=is_asking on:click=move |_| submit_ask()>
                        <Show when=move || is_asking.get() fallback=|| view! { <IconSparkles size=14 /> }>
                            <span class="spin-ring"></span>
                        </Show>
                        {move || if is_asking.get() { "Thinking…" } else { "Ask AI" }}
                    </button>
                </div>
            </div>

            // Import Modal (Video/Audio + Otter/Granola/SRT/VTT Transcripts)
            <Show when=move || show_import_modal.get()>
                <div class="modal-backdrop" on:click=move |_| set_show_import_modal.set(false)>
                    <div class="modal-card wide" role="dialog" aria-label="Import media or transcript" on:click=move |ev: web_sys::MouseEvent| ev.stop_propagation()>
                        <div class="modal-head">
                            <span style="font-weight:600;font-size:1.05rem;">"Import Meeting / Video Notes"</span>
                            <button class="btn btn-sm btn-ghost" on:click=move |_| set_show_import_modal.set(false)><IconClose size=15 /></button>
                        </div>
                        <div class="modal-body">
                            <div class="underline-tabs">
                                <button
                                    class=move || if import_modal_tab.get() == "media" { "underline-tab active" } else { "underline-tab" }
                                    on:click=move |_| set_import_modal_tab.set("media")
                                >
                                    "Video / Audio"
                                </button>
                                <button
                                    class=move || if import_modal_tab.get() == "transcript" { "underline-tab active" } else { "underline-tab" }
                                    on:click=move |_| set_import_modal_tab.set("transcript")
                                >
                                    "Transcript (Otter / Granola / SRT / VTT)"
                                </button>
                            </div>

                            <Show
                                when=move || import_modal_tab.get() == "media"
                                fallback=move || view! {
                                    <div style="display:flex;flex-direction:column;gap:10px;">
                                        <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;">
                                            <input
                                                class="input"
                                                style="flex:1;min-width:180px;"
                                                placeholder="Meeting title…"
                                                prop:value=tr_import_title
                                                on:input=move |ev| set_tr_import_title.set(event_target_value(&ev))
                                            />
                                            <select
                                                class="select"
                                                style="max-width:165px;"
                                                prop:value=tr_import_format
                                                on:change=move |ev| set_tr_import_format.set(event_target_value(&ev))
                                            >
                                                <option value="auto">"Format: Auto-detect"</option>
                                                <option value="otter">"Otter.ai (.txt / .json)"</option>
                                                <option value="granola">"Granola (.md / .json)"</option>
                                                <option value="srt">"Subtitles (.srt)"</option>
                                                <option value="vtt">"WebVTT (.vtt)"</option>
                                                <option value="plain">"Plain text"</option>
                                            </select>
                                            <label class="btn btn-sm" style="cursor:pointer;">
                                                "Load File"
                                                <input
                                                    type="file"
                                                    accept=".txt,.md,.json,.srt,.vtt"
                                                    style="display:none;"
                                                    on:change=move |ev| {
                                                        let Some(target) = ev.target() else { return; };
                                                        let Ok(input) = target.dyn_into::<web_sys::HtmlInputElement>() else { return; };
                                                        let Some(files) = input.files() else { return; };
                                                        let Some(file) = files.get(0) else { return; };
                                                        let fname = file.name();
                                                        let blob: web_sys::Blob = file.into();
                                                        wasm_bindgen_futures::spawn_local(async move {
                                                            if let Ok(buf) = wasm_bindgen_futures::JsFuture::from(blob.array_buffer()).await {
                                                                let bytes = js_sys::Uint8Array::new(&buf).to_vec();
                                                                set_tr_import_content.set(String::from_utf8_lossy(&bytes).to_string());
                                                                if tr_import_title.get_untracked().trim().is_empty() {
                                                                    let stem = fname.rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or(fname);
                                                                    set_tr_import_title.set(stem);
                                                                }
                                                            }
                                                        });
                                                    }
                                                />
                                            </label>
                                        </div>
                                        <textarea
                                            class="textarea"
                                            rows="9"
                                            placeholder="Paste Otter, Granola, SRT, VTT, or plain speaker-prefixed transcript here…"
                                            prop:value=tr_import_content
                                            on:input=move |ev| set_tr_import_content.set(event_target_value(&ev))
                                        />
                                        <div style="display:flex;justify-content:flex-end;">
                                            <button
                                                class="btn btn-teal"
                                                disabled=is_importing
                                                on:click=move |_| {
                                                    let content = tr_import_content.get_untracked();
                                                    if content.trim().is_empty() { return; }
                                                    let title = {
                                                        let t = tr_import_title.get_untracked();
                                                        if t.trim().is_empty() { "Imported Transcript".to_string() } else { t }
                                                    };
                                                    let fmt = tr_import_format.get_untracked();
                                                    set_is_importing.set(true);
                                                    set_import_status.set(Some("Parsing transcript & generating AI summary…".into()));
                                                    wasm_bindgen_futures::spawn_local(async move {
                                                        match tauri_bridge::invoke::<_, MeetingItem>(
                                                            "import_transcript_file",
                                                            &ImportTranscriptArg {
                                                                title,
                                                                content,
                                                                format: Some(fmt),
                                                            },
                                                        )
                                                        .await
                                                        {
                                                            Ok(item) => {
                                                                set_tr_import_title.set(String::new());
                                                                set_tr_import_content.set(String::new());
                                                                set_selected_id.set(Some(item.id));
                                                                set_last_synced_id.set(None);
                                                                set_view_detail.set(true);
                                                                set_detail_tab.set("summary");
                                                                set_show_import_modal.set(false);
                                                                refresh();
                                                            }
                                                            Err(err) => set_import_status.set(Some(format!("Error: {err}"))),
                                                        }
                                                        set_is_importing.set(false);
                                                    });
                                                }
                                            >
                                                <Show when=move || is_importing.get()><span class="spin-ring"></span></Show>
                                                {move || if is_importing.get() { "Importing…" } else { "Import Transcript" }}
                                            </button>
                                        </div>
                                    </div>
                                }
                            >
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
                                        if let Some(file) = ev.data_transfer().and_then(|dt| dt.files()).and_then(|fs| fs.get(0)) {
                                            process_uploaded_media(file);
                                        }
                                    }
                                >
                                    <div style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;">
                                        <div style="display:flex;align-items:center;gap:12px;">
                                            <div class="drop-icon-badge"><IconVideo size=20 /></div>
                                            <div>
                                                <div style="font-weight:600;font-size:0.94rem;">"Drop Video, Audio, or Transcript File"</div>
                                                <div style="font-size:0.8rem;color:var(--ink-muted);">"MP4, MKV, WebM, MOV, MP3, M4A, WAV, SRT, VTT, Otter, Granola"</div>
                                            </div>
                                        </div>
                                        <label class="btn btn-teal btn-sm" style="cursor:pointer;">
                                            "Choose File"
                                            <input
                                                type="file"
                                                accept="video/*,audio/*,.mp4,.mkv,.webm,.mov,.mp3,.m4a,.wav,.ogg,.flac,.srt,.vtt,.txt,.md,.json"
                                                style="display:none;"
                                                on:change=move |ev| {
                                                    let Some(target) = ev.target() else { return; };
                                                    let Ok(input) = target.dyn_into::<web_sys::HtmlInputElement>() else { return; };
                                                    let Some(file) = input.files().and_then(|fs| fs.get(0)) else { return; };
                                                    process_uploaded_media(file);
                                                }
                                            />
                                        </label>
                                    </div>
                                    <div style="display:flex;gap:8px;flex-wrap:wrap;">
                                        <input
                                            class="input"
                                            style="flex:1;min-width:220px;"
                                            placeholder=media_path_placeholder()
                                            prop:value=media_path
                                            on:input=move |ev| set_media_path.set(event_target_value(&ev))
                                        />
                                        <button
                                            class="btn btn-lilac btn-sm"
                                            disabled=is_importing
                                            on:click=move |_| {
                                                let path = media_path.get_untracked();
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
                                                            set_media_path.set(String::new());
                                                            set_selected_id.set(Some(item.id));
                                                            set_last_synced_id.set(None);
                                                            set_view_detail.set(true);
                                                            set_detail_tab.set("summary");
                                                            set_show_import_modal.set(false);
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
                                </div>
                            </Show>

                            <Show when=move || import_status.get().is_some()>
                                <div class="card-stone" style="font-size:0.84rem;padding:8px 12px;display:flex;align-items:center;gap:8px;">
                                    <Show when=move || is_importing.get()><span class="spin-ring"></span></Show>
                                    <span>{move || import_status.get().unwrap_or_default()}</span>
                                </div>
                            </Show>
                        </div>
                    </div>
                </div>
            </Show>

            // Contacts Slide-Over Drawer
            <Show when=move || show_contacts_drawer.get()>
                <div class="drawer-backdrop" on:click=move |_| set_show_contacts_drawer.set(false)>
                    <div class="drawer-panel" role="dialog" aria-label="Contacts directory" on:click=move |ev: web_sys::MouseEvent| ev.stop_propagation()>
                        <div class="modal-head">
                            <span style="font-weight:600;font-size:1.02rem;">"Contacts & @Mentions"</span>
                            <button class="btn btn-sm btn-ghost" on:click=move |_| set_show_contacts_drawer.set(false)><IconClose size=15 /></button>
                        </div>
                        <div class="modal-body" style="flex:1;">
                            <div class="card-stone" style="display:flex;flex-direction:column;gap:8px;padding:12px;">
                                <span class="section-eyebrow">
                                    {move || if contact_edit_id.get().is_some() { "Edit Contact" } else { "Add Contact" }}
                                </span>
                                <input class="input" placeholder="Full name *" prop:value=contact_name on:input=move |ev| set_contact_name.set(event_target_value(&ev)) />
                                <div style="display:grid;grid-template-columns:1fr 1fr;gap:8px;">
                                    <input class="input" placeholder="Email" prop:value=contact_email on:input=move |ev| set_contact_email.set(event_target_value(&ev)) />
                                    <input class="input" placeholder="Role" prop:value=contact_role on:input=move |ev| set_contact_role.set(event_target_value(&ev)) />
                                </div>
                                <input class="input" placeholder="Company" prop:value=contact_company on:input=move |ev| set_contact_company.set(event_target_value(&ev)) />
                                <textarea class="textarea" rows="2" placeholder="Notes…" prop:value=contact_notes on:input=move |ev| set_contact_notes.set(event_target_value(&ev)) />
                                <div style="display:flex;gap:6px;justify-content:flex-end;">
                                    <button
                                        class="btn btn-sm btn-teal"
                                        on:click=move |_| {
                                            let name = contact_name.get_untracked().trim().to_string();
                                            if name.is_empty() { return; }
                                            let now = Utc::now();
                                            let contact = ContactItem {
                                                id: contact_edit_id.get_untracked().unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                                                name,
                                                email: Some(contact_email.get_untracked()).filter(|s| !s.trim().is_empty()),
                                                role: Some(contact_role.get_untracked()).filter(|s| !s.trim().is_empty()),
                                                company: Some(contact_company.get_untracked()).filter(|s| !s.trim().is_empty()),
                                                notes: contact_notes.get_untracked(),
                                                created_at: now,
                                                modified_at: now,
                                            };
                                            wasm_bindgen_futures::spawn_local(async move {
                                                let _ = tauri_bridge::invoke::<_, ContactItem>("upsert_contact", &ContactArg { contact }).await;
                                                set_contact_edit_id.set(None);
                                                set_contact_name.set(String::new());
                                                set_contact_email.set(String::new());
                                                set_contact_role.set(String::new());
                                                set_contact_company.set(String::new());
                                                set_contact_notes.set(String::new());
                                                refresh();
                                            });
                                        }
                                    >
                                        "Save Contact"
                                    </button>
                                </div>
                            </div>
                            <For
                                each=move || contacts.get()
                                key=|c| format!("{}:{}:{}", c.id, c.name, c.modified_at.timestamp_millis())
                                children=move |c| {
                                    let c_edit = c.clone();
                                    let cid_del = c.id.clone();
                                    view! {
                                        <div class="history-row" style="padding:10px 12px;align-items:center;justify-content:space-between;gap:8px;">
                                            <div style="min-width:0;">
                                                <div style="font-weight:600;font-size:0.88rem;">{c.name.clone()}</div>
                                                <div style="font-size:0.75rem;color:var(--ink-muted);">
                                                    {format!(
                                                        "{}{}{}",
                                                        c.role.clone().unwrap_or_default(),
                                                        if c.role.is_some() && c.company.is_some() { " · " } else { "" },
                                                        c.company.clone().unwrap_or_default()
                                                    )}
                                                </div>
                                                {c.email.clone().map(|e| view! { <div style="font-family:var(--font-mono);font-size:0.72rem;color:var(--accent-teal-glow);">{e}</div> })}
                                            </div>
                                            <div style="display:flex;gap:4px;">
                                                <button
                                                    class="btn btn-sm btn-ghost"
                                                    on:click=move |_| {
                                                        set_contact_edit_id.set(Some(c_edit.id.clone()));
                                                        set_contact_name.set(c_edit.name.clone());
                                                        set_contact_email.set(c_edit.email.clone().unwrap_or_default());
                                                        set_contact_role.set(c_edit.role.clone().unwrap_or_default());
                                                        set_contact_company.set(c_edit.company.clone().unwrap_or_default());
                                                        set_contact_notes.set(c_edit.notes.clone());
                                                    }
                                                >
                                                    <IconEdit size=12 />
                                                </button>
                                                <button
                                                    class="btn btn-sm btn-ghost"
                                                    style="color:var(--danger);"
                                                    on:click=move |_| {
                                                        let id = cid_del.clone();
                                                        wasm_bindgen_futures::spawn_local(async move {
                                                            let _ = tauri_bridge::invoke::<_, bool>("delete_contact", &IdArg { id }).await;
                                                            refresh();
                                                        });
                                                    }
                                                >
                                                    <IconTrash size=12 />
                                                </button>
                                            </div>
                                        </div>
                                    }
                                }
                            />
                        </div>
                    </div>
                </div>
            </Show>

            // Reusable Markdown Ask Skill Modal
            <Show when=move || show_skill_modal.get()>
                <div class="modal-backdrop" on:click=move |_| set_show_skill_modal.set(false)>
                    <div class="modal-card" role="dialog" aria-label="Create or edit Ask skill" on:click=move |ev: web_sys::MouseEvent| ev.stop_propagation()>
                        <div class="modal-head">
                            <span style="font-weight:600;">
                                {move || if skill_edit_id.get().is_some() { "Edit Markdown Skill" } else { "New Markdown Skill" }}
                            </span>
                            <button class="btn btn-sm btn-ghost" on:click=move |_| set_show_skill_modal.set(false)><IconClose size=14 /></button>
                        </div>
                        <div class="modal-body">
                            <input class="input" placeholder="Skill name (e.g. Executive Brief)" prop:value=skill_name on:input=move |ev| set_skill_name.set(event_target_value(&ev)) />
                            <input class="input" placeholder="Short description" prop:value=skill_desc on:input=move |ev| set_skill_desc.set(event_target_value(&ev)) />
                            <select class="select" prop:value=skill_lang on:change=move |ev| set_skill_lang.set(event_target_value(&ev))>
                                <option value="auto">"Output Language: Auto"</option>
                                <option value="en">"English"</option>
                                <option value="bn">"বাংলা (Bengali)"</option>
                            </select>
                            <textarea
                                class="textarea"
                                rows="6"
                                placeholder="Markdown prompt template… e.g. Summarize decisions, risks, and owner deadlines as bullet points."
                                prop:value=skill_prompt
                                on:input=move |ev| set_skill_prompt.set(event_target_value(&ev))
                            />
                        </div>
                        <div class="modal-foot">
                            <div>
                                <Show when=move || skill_edit_id.get().is_some()>
                                    <button
                                        class="btn btn-sm btn-danger"
                                        on:click=move |_| {
                                            if let Some(id) = skill_edit_id.get_untracked() {
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let _ = tauri_bridge::invoke::<_, bool>("delete_ask_skill", &IdArg { id }).await;
                                                    set_show_skill_modal.set(false);
                                                    refresh();
                                                });
                                            }
                                        }
                                    >
                                        <IconTrash size=12 /> "Delete"
                                    </button>
                                </Show>
                            </div>
                            <div style="display:flex;gap:8px;">
                                <button class="btn btn-sm" on:click=move |_| set_show_skill_modal.set(false)>"Cancel"</button>
                                <button
                                    class="btn btn-sm btn-teal"
                                    on:click=move |_| {
                                        let name = skill_name.get_untracked().trim().to_string();
                                        let prompt = skill_prompt.get_untracked().trim().to_string();
                                        if name.is_empty() || prompt.is_empty() { return; }
                                        let now = Utc::now();
                                        let lang = skill_lang.get_untracked();
                                        let skill = AskSkill {
                                            id: skill_edit_id.get_untracked().unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                                            name,
                                            description: skill_desc.get_untracked(),
                                            prompt_template: prompt,
                                            output_language: if lang == "auto" { None } else { Some(lang) },
                                            is_builtin: false,
                                            sort_order: 100,
                                            created_at: now,
                                            modified_at: now,
                                        };
                                        wasm_bindgen_futures::spawn_local(async move {
                                            let _ = tauri_bridge::invoke::<_, AskSkill>("upsert_ask_skill", &AskSkillArg { skill }).await;
                                            set_show_skill_modal.set(false);
                                            refresh();
                                        });
                                    }
                                >
                                    "Save Skill"
                                </button>
                            </div>
                        </div>
                    </div>
                </div>
            </Show>

            // Compact Tutorial Modal
            <Show when=move || show_tutorial.get()>
                <div class="modal-backdrop" on:click=move |_| set_show_tutorial.set(false)>
                    <div class="modal-card" role="dialog" aria-label="Notetaker quick tutorial" on:click=move |ev: web_sys::MouseEvent| ev.stop_propagation()>
                        <div class="modal-head">
                            <span style="font-family:var(--font-display);font-size:1.35rem;">"Notetaker Quick Guide"</span>
                            <button class="btn btn-sm btn-ghost" on:click=move |_| set_show_tutorial.set(false)><IconClose size=14 /></button>
                        </div>
                        <div class="modal-body" style="font-size:0.88rem;line-height:1.55;">
                            <div class="card-stone" style="padding:10px 12px;">
                                <strong>"1. Record Live or Import"</strong>
                                <div style="color:var(--ink-muted);">"Click Start Notetaker for bot-free Mic + System Audio with live streaming transcript, or Import MP4/MP3/Otter/Granola/SRT/VTT files."</div>
                            </div>
                            <div class="card-stone" style="padding:10px 12px;">
                                <strong>"2. Rename Speakers & @Mention People"</strong>
                                <div style="color:var(--ink-muted);">"In any Transcript, click a speaker chip to rename them across the whole meeting. Type @ in My Notes to tag contacts with hover cards."</div>
                            </div>
                            <div class="card-stone" style="padding:10px 12px;">
                                <strong>"3. Reusable Skills & Multi-turn Ask AI"</strong>
                                <div style="color:var(--ink-muted);">"Run custom Markdown Skills in one click, ask follow-up questions across your Knowledge Base with clickable citations, or say 'create folder Q1 Planning'."</div>
                            </div>
                        </div>
                        <div class="modal-foot" style="justify-content:flex-end;">
                            <button class="btn btn-sm btn-teal" on:click=move |_| set_show_tutorial.set(false)>"Got it"</button>
                        </div>
                    </div>
                </div>
            </Show>
        </div>
    }
}
