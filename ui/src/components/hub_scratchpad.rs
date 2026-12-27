use crate::components::brand::SparkleMark;
use crate::components::icons::{
    IconCheck, IconClock, IconClose, IconCopy, IconPanelLeft, IconPin, IconPlus, IconRefresh,
    IconSearch, IconTrash,
};
use crate::{tauri_bridge, KbDeepLinkCtx};
use chrono::Utc;
use leptos::html;
use leptos::prelude::*;
use local_flow_core::{NoteItem, NoteVersion, SharedAppState};
use serde::Serialize;

#[derive(Serialize)]
struct UpsertNoteArg {
    note: NoteItem,
    save_version_source: Option<String>,
}

#[derive(Serialize)]
struct DeleteNoteArg {
    id: String,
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

#[derive(Serialize)]
struct CustomPromptArg {
    instruction: String,
    input_text: String,
}

#[derive(Clone, PartialEq, Eq)]
struct PendingAiDiff {
    label: String,
    original: String,
    suggested: String,
}

/// Convert a DOM UTF-16 code-unit offset (from `HTMLTextAreaElement.selectionStart/End`)
/// into a valid UTF-8 byte index into `s`. Safe for Bengali (3-byte UTF-8 / 1 UTF-16) and emoji.
fn utf16_offset_to_byte_idx(s: &str, utf16_pos: usize) -> usize {
    let mut u16_acc = 0usize;
    for (byte_idx, ch) in s.char_indices() {
        if u16_acc >= utf16_pos {
            return byte_idx;
        }
        u16_acc += ch.len_utf16();
    }
    s.len()
}

fn byte_idx_to_utf16_offset(s: &str, target_byte: usize) -> usize {
    let clamped = target_byte.min(s.len());
    s[..clamped].encode_utf16().count()
}

fn is_safe_link_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

/// XSS-free inline Markdown renderer producing Leptos DOM nodes (no `inner_html`).
/// Supports `**bold**`, `*italic*`, `~~strike~~`, `` `code` ``, and `[label](https://...)`.
fn render_md_inline(line: &str) -> AnyView {
    let mut nodes: Vec<AnyView> = Vec::new();
    let mut rest = line;
    while !rest.is_empty() {
        let next_bold = rest.find("**");
        let next_strike = rest.find("~~");
        let next_code = rest.find('`');
        let next_italic = rest.find('*').filter(|&i| !rest[i..].starts_with("**"));
        let next_link = rest.find('[').filter(|&i| {
            let sub = &rest[i + 1..];
            sub.find("](")
                .is_some_and(|mid| sub[mid + 2..].contains(')'))
        });

        let earliest = [
            next_bold.map(|i| (i, 0u8)),
            next_strike.map(|i| (i, 1u8)),
            next_code.map(|i| (i, 2u8)),
            next_italic.map(|i| (i, 3u8)),
            next_link.map(|i| (i, 4u8)),
        ]
        .into_iter()
        .flatten()
        .min_by_key(|x| (x.0, x.1));

        let Some((idx, kind)) = earliest else {
            nodes.push(view! { <span>{rest.to_string()}</span> }.into_any());
            break;
        };

        if idx > 0 {
            nodes.push(view! { <span>{rest[..idx].to_string()}</span> }.into_any());
        }

        match kind {
            0 => {
                let after = &rest[idx + 2..];
                if let Some(close) = after.find("**") {
                    let inner = after[..close].to_string();
                    nodes.push(view! { <strong>{inner}</strong> }.into_any());
                    rest = &after[close + 2..];
                } else {
                    nodes.push(view! { <span>{rest[idx..].to_string()}</span> }.into_any());
                    break;
                }
            }
            1 => {
                let after = &rest[idx + 2..];
                if let Some(close) = after.find("~~") {
                    let inner = after[..close].to_string();
                    nodes.push(view! { <del>{inner}</del> }.into_any());
                    rest = &after[close + 2..];
                } else {
                    nodes.push(view! { <span>{rest[idx..].to_string()}</span> }.into_any());
                    break;
                }
            }
            2 => {
                let after = &rest[idx + 1..];
                if let Some(close) = after.find('`') {
                    let inner = after[..close].to_string();
                    nodes.push(view! { <code class="sum-tag">{inner}</code> }.into_any());
                    rest = &after[close + 1..];
                } else {
                    nodes.push(view! { <span>{rest[idx..].to_string()}</span> }.into_any());
                    break;
                }
            }
            3 => {
                let after = &rest[idx + 1..];
                if let Some(close) = after.find('*') {
                    if close > 0 {
                        let inner = after[..close].to_string();
                        nodes.push(view! { <em>{inner}</em> }.into_any());
                        rest = &after[close + 1..];
                    } else {
                        nodes.push(view! { <span>{"*"}</span> }.into_any());
                        rest = after;
                    }
                } else {
                    nodes.push(view! { <span>{rest[idx..].to_string()}</span> }.into_any());
                    break;
                }
            }
            _ => {
                let after = &rest[idx + 1..];
                if let Some(mid) = after.find("](") {
                    let label = after[..mid].to_string();
                    let url_part = &after[mid + 2..];
                    if let Some(end) = url_part.find(')') {
                        let url = url_part[..end].trim().to_string();
                        if is_safe_link_url(&url) {
                            nodes.push(
                                view! {
                                    <a
                                        href=url
                                        target="_blank"
                                        rel="noopener noreferrer"
                                        style="color:var(--accent-teal-glow);text-decoration:underline;"
                                    >
                                        {label}
                                    </a>
                                }
                                .into_any(),
                            );
                        } else {
                            nodes.push(view! { <span>{label}</span> }.into_any());
                        }
                        rest = &url_part[end + 1..];
                    } else {
                        nodes.push(view! { <span>{rest[idx..].to_string()}</span> }.into_any());
                        break;
                    }
                } else {
                    nodes.push(view! { <span>{rest[idx..].to_string()}</span> }.into_any());
                    break;
                }
            }
        }
    }
    view! { <>{nodes}</> }.into_any()
}

/// Safe, XSS-free Markdown block renderer (supports headings, quotes, lists, checklists,
/// fenced code blocks, and `::: Toggle` collapsible sections).
fn render_markdown_safe(md: &str) -> AnyView {
    let lines: Vec<&str> = md.lines().collect();
    let mut blocks: Vec<AnyView> = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let raw = lines[i];
        let trimmed = raw.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block ``` ... ```
        if trimmed.starts_with("```") {
            let mut code_lines = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            let code = code_lines.join("\n");
            blocks.push(
                view! {
                    <pre style="margin:6px 0;padding:10px 12px;border-radius:10px;background:var(--bg-card);border:1px solid var(--border-subtle);overflow-x:auto;font-family:var(--font-mono);font-size:0.82rem;line-height:1.5;">
                        <code>{code}</code>
                    </pre>
                }
                .into_any(),
            );
            continue;
        }

        // Collapsible ::: Toggle ... :::
        if let Some(title) = trimmed.strip_prefix(":::") {
            let summary_txt = title.trim();
            let summary_lbl = if summary_txt.is_empty() {
                "Toggle".to_string()
            } else {
                summary_txt.to_string()
            };
            let mut inner_lines = Vec::new();
            i += 1;
            while i < lines.len() && lines[i].trim() != ":::" {
                inner_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            let inner_md = inner_lines.join("\n");
            blocks.push(
                view! {
                    <details style="margin:6px 0;padding:8px 12px;border-radius:10px;border:1px solid var(--border-subtle);background:var(--bg-card-soft);">
                        <summary style="cursor:pointer;font-weight:600;font-size:0.9rem;">{summary_lbl}</summary>
                        <div style="margin-top:6px;">{render_markdown_safe(&inner_md)}</div>
                    </details>
                }
                .into_any(),
            );
            continue;
        }

        if let Some(h1) = trimmed.strip_prefix("# ") {
            let t = h1.to_string();
            blocks.push(
                view! {
                    <h1 style="font-family:var(--font-display);font-size:1.7rem;font-weight:400;margin:8px 0 4px;">
                        {render_md_inline(&t)}
                    </h1>
                }
                .into_any(),
            );
        } else if let Some(h2) = trimmed.strip_prefix("## ") {
            let t = h2.to_string();
            blocks.push(view! { <h2 class="sum-h2">{render_md_inline(&t)}</h2> }.into_any());
        } else if let Some(h3) = trimmed.strip_prefix("### ") {
            let t = h3.to_string();
            blocks.push(view! { <h3 class="sum-h3">{render_md_inline(&t)}</h3> }.into_any());
        } else if let Some(q) = trimmed.strip_prefix("> ") {
            let t = q.to_string();
            blocks.push(view! { <div class="sum-callout">{render_md_inline(&t)}</div> }.into_any());
        } else if let Some(chk) = trimmed
            .strip_prefix("- [ ] ")
            .or_else(|| trimmed.strip_prefix("* [ ] "))
        {
            let t = chk.to_string();
            blocks.push(
                view! {
                    <div class="sum-check">
                        <span class="sum-box"></span>
                        <span>{render_md_inline(&t)}</span>
                    </div>
                }
                .into_any(),
            );
        } else if let Some(chk) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
            .or_else(|| trimmed.strip_prefix("* [x] "))
        {
            let t = chk.to_string();
            blocks.push(
                view! {
                    <div class="sum-check done">
                        <span class="sum-box checked"><IconCheck size=11 /></span>
                        <span style="text-decoration:line-through;opacity:0.75;">{render_md_inline(&t)}</span>
                    </div>
                }
                .into_any(),
            );
        } else if let Some(b) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let t = b.to_string();
            blocks.push(
                view! {
                    <div class="sum-bullet">
                        <span class="sum-dot"></span>
                        <span>{render_md_inline(&t)}</span>
                    </div>
                }
                .into_any(),
            );
        } else if trimmed == "---" || trimmed == "***" {
            blocks.push(
                view! { <hr style="border:none;border-top:1px solid var(--border-subtle);margin:10px 0;" /> }
                    .into_any(),
            );
        } else {
            let t = trimmed.to_string();
            blocks.push(view! { <p class="sum-p">{render_md_inline(&t)}</p> }.into_any());
        }

        i += 1;
    }

    view! { <div class="summary-prose">{blocks}</div> }.into_any()
}

fn word_count(s: &str) -> usize {
    s.split_whitespace().count()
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

    // Hoisted editor signals — NEVER recreated inside reactive `{move || ...}` closures!
    let (title_v, set_title_v) = signal(String::new());
    let (body_v, set_body_v) = signal(String::new());
    let (is_pinned_v, set_is_pinned_v) = signal(false);
    let (last_synced_id, set_last_synced_id) = signal::<Option<String>>(None);
    let (dirty_rev, set_dirty_rev) = signal(0u64);
    let (saved_rev, set_saved_rev) = signal(0u64);
    let (save_status, set_save_status) = signal::<&'static str>("saved"); // saved | dirty | saving | error
    let (status_error, set_status_error) = signal::<Option<String>>(None);

    // Editor view mode & actions
    let (view_mode, set_view_mode) = signal::<&'static str>("write"); // write | split | preview
    let (confirm_delete, set_confirm_delete) = signal(false);
    let (copied_note, set_copied_note) = signal(false);
    let (ai_busy, set_ai_busy) = signal(false);
    let (pending_diff, set_pending_diff) = signal::<Option<PendingAiDiff>>(None);
    let (undo_stack, set_undo_stack) = signal::<Vec<String>>(Vec::new());

    let textarea_ref: NodeRef<html::Textarea> = NodeRef::new();
    let kb_deeplink = use_context::<KbDeepLinkCtx>();

    let refresh = move || {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(list) = tauri_bridge::invoke_empty::<Vec<NoteItem>>("list_notes").await {
                if active_id.get_untracked().is_none()
                    || !list
                        .iter()
                        .any(|n| Some(&n.id) == active_id.get_untracked().as_ref())
                {
                    if open_tabs.get_untracked().is_empty() {
                        if let Some(first) = list.first() {
                            set_open_tabs.set(vec![first.id.clone()]);
                            set_active_id.set(Some(first.id.clone()));
                        }
                    }
                }
                set_notes.set(list);
            }
        });
    };

    Effect::new(move |_| {
        refresh();
    });

    // Handle deep-link from header KB search or Notetaker citations (`source_type == "note"`)
    Effect::new(move |_| {
        if let Some(ctx) = kb_deeplink {
            if let Some(dl) = ctx.0.get() {
                if dl.source_type == "note" {
                    let target_id = dl.source_id.clone();
                    if !target_id.trim().is_empty() {
                        set_open_tabs.update(|tabs| {
                            if !tabs.contains(&target_id) {
                                if tabs.len() >= 5 {
                                    tabs.remove(0);
                                }
                                tabs.push(target_id.clone());
                            }
                        });
                        set_active_id.set(Some(target_id));
                    }
                    ctx.0.set(None);
                }
            }
        }
    });

    let active_note = move || {
        let aid = active_id.get();
        notes
            .get()
            .into_iter()
            .find(|n| Some(&n.id) == aid.as_ref())
    };

    // Sync editor buffers ONLY when `active_id` actually changes (never wipe unsaved typing on refresh!)
    Effect::new(move |_| {
        let aid = active_id.get();
        let list = notes.get();
        let Some(ref target_id) = aid else {
            if last_synced_id.get_untracked().is_some() {
                set_last_synced_id.set(None);
                set_title_v.set(String::new());
                set_body_v.set(String::new());
                set_is_pinned_v.set(false);
                set_pending_diff.set(None);
                set_undo_stack.set(Vec::new());
                set_confirm_delete.set(false);
                set_show_versions.set(false);
                set_save_status.set("saved");
                set_status_error.set(None);
            }
            return;
        };
        if last_synced_id.get_untracked().as_deref() != Some(target_id.as_str()) {
            if let Some(n) = list.into_iter().find(|item| &item.id == target_id) {
                set_last_synced_id.set(Some(n.id.clone()));
                set_title_v.set(n.title);
                set_body_v.set(n.content);
                set_is_pinned_v.set(n.pinned);
                set_pending_diff.set(None);
                set_undo_stack.set(Vec::new());
                set_confirm_delete.set(false);
                set_show_versions.set(false);
                set_versions.set(Vec::new());
                set_dirty_rev.set(0);
                set_saved_rev.set(0);
                set_save_status.set("saved");
                set_status_error.set(None);
            }
        }
    });

    let save_current_note = move |version_source: Option<&'static str>| {
        let Some(aid) = active_id.get_untracked() else {
            return;
        };
        let existing = notes.get_untracked().into_iter().find(|n| n.id == aid);
        let now = Utc::now();
        let title_now = title_v.get_untracked();
        let body_now = body_v.get_untracked();
        let pinned_now = is_pinned_v.get_untracked();
        let rev_snapshot = dirty_rev.get_untracked();

        let note = match existing {
            Some(mut n) => {
                n.title = title_now.clone();
                n.content = body_now.clone();
                n.content_preview = body_now.chars().take(120).collect();
                n.pinned = pinned_now;
                n.modified_at = now;
                n
            }
            None => NoteItem {
                id: aid.clone(),
                title: title_now.clone(),
                content_preview: body_now.chars().take(120).collect(),
                content: body_now.clone(),
                pinned: pinned_now,
                finalized: false,
                created_at: now,
                modified_at: now,
                is_deleted: false,
            },
        };

        set_save_status.set("saving");
        set_status_error.set(None);
        let note_for_list = note.clone();
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke::<_, ()>(
                "upsert_note",
                &UpsertNoteArg {
                    note,
                    save_version_source: version_source.map(str::to_string),
                },
            )
            .await
            {
                Ok(()) => {
                    // Update local notes slice in-place without clobbering active typing
                    set_notes.update(|list| {
                        if let Some(pos) = list.iter().position(|x| x.id == note_for_list.id) {
                            list[pos] = note_for_list.clone();
                        } else {
                            list.insert(0, note_for_list.clone());
                        }
                    });
                    if rev_snapshot >= saved_rev.get_untracked() {
                        set_saved_rev.set(rev_snapshot);
                    }
                    if dirty_rev.get_untracked() <= rev_snapshot {
                        set_save_status.set("saved");
                    } else {
                        set_save_status.set("dirty");
                    }
                }
                Err(err) => {
                    set_save_status.set("error");
                    set_status_error.set(Some(format!("Save failed: {err}")));
                }
            }
        });
    };

    let mark_dirty = move || {
        set_dirty_rev.update(|r| *r = r.wrapping_add(1));
        set_save_status.set("dirty");
        let target_rev = dirty_rev.get_untracked();
        let aid_snap = active_id.get_untracked();
        tauri_bridge::set_timeout_ms(2000, move || {
            if active_id.get_untracked() == aid_snap
                && dirty_rev.get_untracked() == target_rev
                && target_rev > saved_rev.get_untracked()
            {
                save_current_note(None);
            }
        });
    };

    let create_new_note = move |init_title: String, init_body: String| {
        let now = Utc::now();
        let note = NoteItem {
            id: uuid::Uuid::new_v4().to_string(),
            title: init_title,
            content_preview: init_body.chars().take(120).collect(),
            content: init_body,
            pinned: false,
            finalized: false,
            created_at: now,
            modified_at: now,
            is_deleted: false,
        };
        let id = note.id.clone();
        let note_copy = note.clone();
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke::<_, ()>(
                "upsert_note",
                &UpsertNoteArg {
                    note,
                    save_version_source: Some("created".into()),
                },
            )
            .await
            {
                Ok(()) => {
                    set_notes.update(|list| list.insert(0, note_copy));
                    set_open_tabs.update(|tabs| {
                        if !tabs.contains(&id) {
                            if tabs.len() >= 5 {
                                tabs.remove(0);
                            }
                            tabs.push(id.clone());
                        }
                    });
                    set_last_synced_id.set(None);
                    set_active_id.set(Some(id));
                    set_view_mode.set("write");
                }
                Err(err) => {
                    set_status_error.set(Some(format!("Could not create note: {err}")));
                }
            }
        });
    };

    let delete_active_note = move || {
        let Some(aid) = active_id.get_untracked() else {
            return;
        };
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke::<_, bool>("delete_note", &DeleteNoteArg { id: aid.clone() })
                .await
            {
                Ok(_) => {
                    set_confirm_delete.set(false);
                    set_notes.update(|list| list.retain(|n| n.id != aid));
                    set_open_tabs.update(|tabs| tabs.retain(|t| t != &aid));
                    let next = open_tabs
                        .get_untracked()
                        .first()
                        .cloned()
                        .or_else(|| notes.get_untracked().first().map(|n| n.id.clone()));
                    set_last_synced_id.set(None);
                    set_active_id.set(next);
                }
                Err(err) => {
                    set_status_error.set(Some(format!("Delete failed: {err}")));
                }
            }
        });
    };

    // Wrap the real `<textarea>` selection inside `body_v` without touching DB or calling `refresh()`.
    let wrap_selection = move |prefix: &'static str,
                               suffix: &'static str,
                               placeholder: &'static str| {
        let cur = body_v.get_untracked();
        let (next_body, new_sel_start_u16, new_sel_end_u16) = if let Some(el) = textarea_ref.get() {
            let ta: &web_sys::HtmlTextAreaElement = &el;
            let raw_start = ta.selection_start().ok().flatten().unwrap_or(0) as usize;
            let raw_end = ta
                .selection_end()
                .ok()
                .flatten()
                .unwrap_or(raw_start as u32) as usize;
            let b_start = utf16_offset_to_byte_idx(&cur, raw_start);
            let b_end = utf16_offset_to_byte_idx(&cur, raw_end).max(b_start);
            let selected = &cur[b_start..b_end];
            let inner = if selected.is_empty() {
                placeholder
            } else {
                selected
            };
            let mut updated =
                String::with_capacity(cur.len() + prefix.len() + inner.len() + suffix.len());
            updated.push_str(&cur[..b_start]);
            updated.push_str(prefix);
            updated.push_str(inner);
            updated.push_str(suffix);
            updated.push_str(&cur[b_end..]);
            let inner_start_u16 = byte_idx_to_utf16_offset(&updated, b_start + prefix.len());
            let inner_end_u16 =
                byte_idx_to_utf16_offset(&updated, b_start + prefix.len() + inner.len());
            (updated, Some(inner_start_u16), Some(inner_end_u16))
        } else {
            let mut updated = cur;
            updated.push_str(prefix);
            updated.push_str(placeholder);
            updated.push_str(suffix);
            (updated, None, None)
        };

        set_body_v.set(next_body);
        mark_dirty();

        if let (Some(el), Some(s_u16), Some(e_u16)) =
            (textarea_ref.get(), new_sel_start_u16, new_sel_end_u16)
        {
            let _ = el.focus();
            let _ = el.set_selection_range(s_u16 as u32, e_u16 as u32);
        }
    };

    let run_ai_transform = move |card_id: String, card_name: String| {
        let txt = body_v.get_untracked();
        if txt.trim().is_empty() || ai_busy.get_untracked() {
            return;
        }
        set_ai_busy.set(true);
        set_status_error.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke::<_, String>(
                "run_transform_card",
                &TransformNoteArg {
                    card_id,
                    input_text: txt.clone(),
                },
            )
            .await
            {
                Ok(out) => {
                    set_pending_diff.set(Some(PendingAiDiff {
                        label: card_name,
                        original: txt,
                        suggested: out,
                    }));
                }
                Err(err) => {
                    set_status_error.set(Some(format!("Transform failed: {err}")));
                }
            }
            set_ai_busy.set(false);
        });
    };

    let run_custom_prompt = move || {
        let instr = custom_ai_prompt.get_untracked();
        let txt = body_v.get_untracked();
        if instr.trim().is_empty() || txt.trim().is_empty() || ai_busy.get_untracked() {
            return;
        }
        set_ai_busy.set(true);
        set_status_error.set(None);
        let label = format!("Prompt: {}", instr.chars().take(28).collect::<String>());
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke::<_, String>(
                "run_custom_prompt_on_text",
                &CustomPromptArg {
                    instruction: instr,
                    input_text: txt.clone(),
                },
            )
            .await
            {
                Ok(out) => {
                    set_pending_diff.set(Some(PendingAiDiff {
                        label,
                        original: txt,
                        suggested: out,
                    }));
                    set_custom_ai_prompt.set(String::new());
                }
                Err(err) => {
                    set_status_error.set(Some(format!("Prompt failed: {err}")));
                }
            }
            set_ai_busy.set(false);
        });
    };

    let switch_to_note = move |id: String| {
        if dirty_rev.get_untracked() > saved_rev.get_untracked() {
            save_current_note(None);
        }
        set_open_tabs.update(|tabs| {
            if !tabs.contains(&id) {
                if tabs.len() >= 5 {
                    tabs.remove(0);
                }
                tabs.push(id.clone());
            }
        });
        set_active_id.set(Some(id));
    };

    view! {
        <div style=if standalone_window {
            "display:flex;flex-direction:column;height:100vh;background:var(--bg-ivory);"
        } else {
            "display:flex;flex-direction:column;height:calc(100vh - 96px);"
        }>
            // Tab strip (up to 5 tabs like Wispr Flow Scratchpad)
            <div class="tab-strip">
                <button
                    class="btn btn-sm btn-ghost"
                    title="Toggle Notes Sidebar"
                    aria-label="Toggle Notes Sidebar"
                    on:click=move |_| set_sidebar_open.update(|v| *v = !*v)
                >
                    <IconPanelLeft size=15 />
                </button>
                <For
                    each=move || open_tabs.get()
                    key=|id| id.clone()
                    children=move |tab_id| {
                        let tid = tab_id.clone();
                        let tid_click = tab_id.clone();
                        let tid_close = tab_id.clone();
                        let tid_cmp = tab_id.clone();
                        let title = move || {
                            if active_id.get().as_deref() == Some(tid.as_str()) {
                                let cur = title_v.get();
                                if cur.trim().is_empty() {
                                    "Untitled".into()
                                } else {
                                    cur
                                }
                            } else {
                                notes
                                    .get()
                                    .into_iter()
                                    .find(|n| n.id == tid)
                                    .map(|n| {
                                        if n.title.trim().is_empty() {
                                            "Untitled".into()
                                        } else {
                                            n.title
                                        }
                                    })
                                    .unwrap_or_else(|| "Note".into())
                            }
                        };
                        view! {
                            <div
                                class=move || {
                                    if active_id.get().as_deref() == Some(tid_cmp.as_str()) {
                                        "note-tab active"
                                    } else {
                                        "note-tab"
                                    }
                                }
                                on:click=move |_| switch_to_note(tid_click.clone())
                            >
                                <span style="max-width:130px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">
                                    {title}
                                </span>
                                <span
                                    style="opacity:0.65;display:inline-flex;align-items:center;"
                                    title="Close tab"
                                    on:click=move |ev: web_sys::MouseEvent| {
                                        ev.stop_propagation();
                                        let was_active =
                                            active_id.get_untracked().as_deref() == Some(tid_close.as_str());
                                        if was_active && dirty_rev.get_untracked() > saved_rev.get_untracked() {
                                            save_current_note(None);
                                        }
                                        set_open_tabs.update(|t| t.retain(|x| x != &tid_close));
                                        if was_active {
                                            set_active_id.set(open_tabs.get_untracked().first().cloned());
                                        }
                                    }
                                >
                                    <IconClose size=11 />
                                </span>
                            </div>
                        }
                    }
                />
                <button
                    class="btn btn-sm btn-ghost"
                    title="New Note Tab (max 5)"
                    on:click=move |_| create_new_note("Untitled Note".into(), String::new())
                >
                    <IconPlus size=13 /> "New"
                </button>
                <div style="margin-left:auto;display:flex;align-items:center;gap:6px;">
                    <Show when=move || !standalone_window>
                        <button
                            class="btn btn-sm btn-ghost"
                            title="Open Scratchpad in floating window"
                            on:click=move |_| {
                                wasm_bindgen_futures::spawn_local(async move {
                                    let _ = tauri_bridge::invoke_empty::<()>("open_scratchpad_window").await;
                                });
                            }
                        >
                            "Pop out ↗"
                        </button>
                    </Show>
                </div>
            </div>

            <div style="flex:1;display:flex;min-height:0;">
                // Left Recents Sidebar
                <Show when=move || sidebar_open.get()>
                    <div style="width:246px;flex-shrink:0;border-right:1px solid var(--border-subtle);padding:12px;display:flex;flex-direction:column;gap:8px;overflow-y:auto;background:var(--bg-sidebar);">
                        <div style="display:flex;align-items:center;justify-content:space-between;gap:6px;padding:0 2px;">
                            <span class="section-eyebrow">"Recents"</span>
                            <div style="display:flex;align-items:center;gap:2px;">
                                <button
                                    class="btn btn-sm btn-ghost"
                                    style="padding:4px 6px;"
                                    title="Refresh notes"
                                    aria-label="Refresh notes"
                                    on:click=move |_| refresh()
                                >
                                    <IconRefresh size=13 />
                                </button>
                                <button
                                    class="btn btn-sm btn-ghost"
                                    style="padding:4px 6px;"
                                    title="New note"
                                    aria-label="New note"
                                    on:click=move |_| create_new_note("Untitled Note".into(), String::new())
                                >
                                    <IconPlus size=14 />
                                </button>
                            </div>
                        </div>
                        <div style="position:relative;">
                            <span style="position:absolute;left:9px;top:50%;transform:translateY(-50%);color:var(--ink-muted);display:inline-flex;pointer-events:none;">
                                <IconSearch size=12 />
                            </span>
                            <input
                                class="input"
                                style="padding:6px 10px 6px 28px;font-size:0.82rem;width:100%;"
                                placeholder="Search notes…"
                                prop:value=search
                                on:input=move |ev| set_search.set(event_target_value(&ev))
                            />
                        </div>
                        <Show
                            when=move || {
                                let q = search.get().to_lowercase();
                                notes.get().iter().any(|n| {
                                    q.is_empty()
                                        || n.title.to_lowercase().contains(&q)
                                        || n.content.to_lowercase().contains(&q)
                                })
                            }
                            fallback=|| view! {
                                <div style="padding:18px 8px;text-align:center;font-size:0.82rem;color:var(--ink-muted);">
                                    "No matching notes."
                                </div>
                            }
                        >
                            <For
                                each=move || {
                                    let q = search.get().to_lowercase();
                                    notes
                                        .get()
                                        .into_iter()
                                        .filter(|n| {
                                            q.is_empty()
                                                || n.title.to_lowercase().contains(&q)
                                                || n.content.to_lowercase().contains(&q)
                                        })
                                        .collect::<Vec<_>>()
                                }
                                key=|n| format!(
                                    "{}:{}:{}:{}:{}",
                                    n.id,
                                    n.pinned,
                                    n.title,
                                    n.content_preview,
                                    n.modified_at.timestamp_millis()
                                )
                                children=move |n| {
                                    let nid = n.id.clone();
                                    let nid_cmp = n.id.clone();
                                    let disp_title = if n.title.trim().is_empty() {
                                        "Untitled Note".to_string()
                                    } else {
                                        n.title.clone()
                                    };
                                    let preview = if n.content_preview.trim().is_empty() {
                                        "Empty note…".to_string()
                                    } else {
                                        n.content_preview.clone()
                                    };
                                    let date_lbl = n
                                        .modified_at
                                        .with_timezone(&chrono::Local)
                                        .format("%b %d · %H:%M")
                                        .to_string();
                                    view! {
                                        <button
                                            class=move || {
                                                if active_id.get().as_deref() == Some(nid_cmp.as_str()) {
                                                    "nav-item active"
                                                } else {
                                                    "nav-item"
                                                }
                                            }
                                            style="text-align:left;padding:8px 10px;"
                                            on:click=move |_| switch_to_note(nid.clone())
                                        >
                                            <div style="min-width:0;width:100%;">
                                                <div style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;display:flex;align-items:center;gap:5px;font-weight:600;font-size:0.84rem;">
                                                    {if n.pinned {
                                                        view! {
                                                            <span style="display:inline-flex;color:var(--accent-teal-glow);flex-shrink:0;">
                                                                <IconPin size=12 />
                                                            </span>
                                                        }
                                                        .into_any()
                                                    } else {
                                                        view! { <span></span> }.into_any()
                                                    }}
                                                    <span style="overflow:hidden;text-overflow:ellipsis;">{disp_title}</span>
                                                </div>
                                                <div style="font-size:0.74rem;color:var(--ink-muted);font-weight:400;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;margin-top:2px;">
                                                    {preview}
                                                </div>
                                                <div style="font-size:0.68rem;color:var(--ink-subtle);margin-top:2px;">
                                                    {date_lbl}
                                                </div>
                                            </div>
                                        </button>
                                    }
                                }
                            />
                        </Show>
                    </div>
                </Show>

                // Main Editor + Right AI Transforms Panel
                <Show
                    when=move || active_note().is_some()
                    fallback=move || view! {
                        <div style="flex:1;display:flex;align-items:center;justify-content:center;padding:28px;overflow-y:auto;">
                            <div class="hero-banner hero-banner-warm" style="max-width:600px;width:100%;align-items:flex-start;padding:34px 32px;">
                                <span class="mono-badge">"Scratchpad · Markdown + Local AI"</span>
                                <h1 class="hero-banner-title">"Start " <em>"new note"</em></h1>
                                <p class="hero-banner-sub">
                                    "Dictate, draft, format with live Markdown preview, and refine with AI Transforms in up to 5 tabs — with automatic 2-second saving."
                                </p>
                                <div style="display:flex;gap:8px;flex-wrap:wrap;margin-top:6px;">
                                    <button
                                        class="btn btn-teal"
                                        on:click=move |_| create_new_note("Untitled Note".into(), String::new())
                                    >
                                        <IconPlus size=14 /> "Start new note"
                                    </button>
                                    <button
                                        class="btn"
                                        on:click=move |_| create_new_note(
                                            "Meeting Prep".into(),
                                            "## Agenda\n- [ ] Key goals\n- [ ] Open questions\n\n## Notes\n".into(),
                                        )
                                    >
                                        "Meeting prep"
                                    </button>
                                    <button
                                        class="btn"
                                        on:click=move |_| create_new_note(
                                            "Quick Draft".into(),
                                            "Hi,\n\n\n\nBest,\n".into(),
                                        )
                                    >
                                        "Email draft"
                                    </button>
                                    <button
                                        class="btn"
                                        on:click=move |_| create_new_note(
                                            "Daily Brain Dump".into(),
                                            "## Top 3 Today\n- [ ] \n- [ ] \n- [ ] \n\n## Ideas\n- ".into(),
                                        )
                                    >
                                        "Brain dump"
                                    </button>
                                </div>
                            </div>
                        </div>
                    }
                >
                    <div style="flex:1;display:flex;min-width:0;min-height:0;">
                        <div style="flex:1;display:flex;flex-direction:column;padding:16px 22px;gap:10px;overflow-y:auto;min-width:0;">
                            // Title + Actions + Autosave indicator
                            <div style="display:flex;justify-content:space-between;align-items:center;gap:10px;flex-wrap:wrap;">
                                <input
                                    class="input"
                                    style="font-family:var(--font-display);font-size:1.65rem;border:none;background:transparent;padding:0;flex:1;min-width:180px;box-shadow:none;"
                                    placeholder="Untitled Note"
                                    prop:value=title_v
                                    on:input=move |ev| {
                                        set_title_v.set(event_target_value(&ev));
                                        mark_dirty();
                                    }
                                />
                                <div style="display:flex;gap:6px;align-items:center;flex-wrap:wrap;">
                                    <span
                                        class="mono-badge"
                                        style=move || match save_status.get() {
                                            "saving" => "font-size:0.72rem;color:var(--accent-teal-glow);",
                                            "dirty" => "font-size:0.72rem;color:var(--accent-amber);",
                                            "error" => "font-size:0.72rem;color:var(--danger);",
                                            _ => "font-size:0.72rem;color:var(--success);",
                                        }
                                    >
                                        {move || match save_status.get() {
                                            "saving" => "Saving…",
                                            "dirty" => "Unsaved changes",
                                            "error" => "Save error",
                                            _ => "Saved",
                                        }}
                                    </span>
                                    <button
                                        class="btn btn-sm"
                                        title="Copy note Markdown"
                                        on:click=move |_| {
                                            let txt = body_v.get_untracked();
                                            set_copied_note.set(true);
                                            wasm_bindgen_futures::spawn_local(async move {
                                                let _ = tauri_bridge::invoke::<_, ()>(
                                                    "copy_text",
                                                    &serde_json::json!({ "text": txt }),
                                                )
                                                .await;
                                            });
                                            tauri_bridge::set_timeout_ms(1600, move || {
                                                set_copied_note.set(false);
                                            });
                                        }
                                    >
                                        <IconCopy size=13 />
                                        {move || if copied_note.get() { "Copied" } else { "Copy" }}
                                    </button>
                                    <button
                                        class=move || if is_pinned_v.get() { "btn btn-sm btn-lilac" } else { "btn btn-sm" }
                                        on:click=move |_| {
                                            set_is_pinned_v.update(|v| *v = !*v);
                                            save_current_note(None);
                                        }
                                    >
                                        <IconPin size=12 />
                                        {move || if is_pinned_v.get() { "Pinned" } else { "Pin" }}
                                    </button>
                                    <button
                                        class="btn btn-sm"
                                        on:click=move |_| {
                                            let Some(id) = active_id.get_untracked() else { return; };
                                            let next_open = !show_versions.get_untracked();
                                            set_show_versions.set(next_open);
                                            if next_open {
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    if let Ok(vs) = tauri_bridge::invoke::<_, Vec<NoteVersion>>(
                                                        "list_note_versions",
                                                        &NoteIdArg { note_id: id },
                                                    )
                                                    .await
                                                    {
                                                        set_versions.set(vs);
                                                    }
                                                });
                                            }
                                        }
                                    >
                                        <IconClock size=13 /> "Versions"
                                    </button>
                                    <button
                                        class="btn btn-sm btn-teal"
                                        on:click=move |_| save_current_note(Some("manual_save"))
                                    >
                                        "Save"
                                    </button>
                                    <Show
                                        when=move || confirm_delete.get()
                                        fallback=move || view! {
                                            <button
                                                class="btn btn-sm btn-ghost"
                                                title="Delete note"
                                                aria-label="Delete note"
                                                style="color:var(--danger);"
                                                on:click=move |_| set_confirm_delete.set(true)
                                            >
                                                <IconTrash size=14 />
                                            </button>
                                        }
                                    >
                                        <div style="display:inline-flex;align-items:center;gap:4px;padding:2px 6px;border-radius:999px;background:var(--danger-soft);border:1px solid var(--danger);">
                                            <span style="font-size:0.74rem;color:var(--danger);font-weight:600;">"Delete?"</span>
                                            <button
                                                class="btn btn-sm btn-danger"
                                                style="padding:2px 8px;font-size:0.72rem;"
                                                on:click=move |_| delete_active_note()
                                            >
                                                "Yes"
                                            </button>
                                            <button
                                                class="btn btn-sm btn-ghost"
                                                style="padding:2px 6px;font-size:0.72rem;"
                                                on:click=move |_| set_confirm_delete.set(false)
                                            >
                                                "No"
                                            </button>
                                        </div>
                                    </Show>
                                </div>
                            </div>

                            <Show when=move || status_error.get().is_some()>
                                <div style="padding:8px 12px;border-radius:10px;background:var(--danger-soft);color:var(--danger);font-size:0.82rem;display:flex;justify-content:space-between;align-items:center;">
                                    <span>{move || status_error.get().unwrap_or_default()}</span>
                                    <button class="btn btn-sm btn-ghost" on:click=move |_| set_status_error.set(None)><IconClose size=12 /></button>
                                </div>
                            </Show>

                            // Formatting toolbar + Write / Split / Preview toggle
                            <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;padding-bottom:8px;border-bottom:1px solid var(--border-subtle);">
                                <div style="display:flex;gap:4px;flex-wrap:wrap;align-items:center;">
                                    <button class="btn btn-sm" title="Bold" on:click=move |_| wrap_selection("**", "**", "bold")><strong>"B"</strong></button>
                                    <button class="btn btn-sm" title="Italic" on:click=move |_| wrap_selection("*", "*", "italic")><em>"I"</em></button>
                                    <button class="btn btn-sm" title="Strikethrough" on:click=move |_| wrap_selection("~~", "~~", "strike")><del>"S"</del></button>
                                    <button class="btn btn-sm" title="Inline code" on:click=move |_| wrap_selection("`", "`", "code")>"</>"</button>
                                    <button class="btn btn-sm" title="Heading" on:click=move |_| wrap_selection("\n## ", "\n", "Heading")>"H2"</button>
                                    <button class="btn btn-sm" title="Bullet list" on:click=move |_| wrap_selection("\n- ", "", "List item")>"• List"</button>
                                    <button class="btn btn-sm" title="Checklist" on:click=move |_| wrap_selection("\n- [ ] ", "", "Task")>"☑ Task"</button>
                                    <button class="btn btn-sm" title="Quote" on:click=move |_| wrap_selection("\n> ", "", "Quote")>"Quote"</button>
                                    <button class="btn btn-sm" title="Link" on:click=move |_| wrap_selection("[", "](https://)", "link")>"Link"</button>
                                    <button class="btn btn-sm" title="Collapsible toggle block" on:click=move |_| wrap_selection("\n::: Toggle title\n", "\n:::\n", "Details…")>"::: Toggle"</button>
                                </div>
                                <div style="display:flex;align-items:center;gap:8px;">
                                    <Show when=move || !undo_stack.get().is_empty()>
                                        <button
                                            class="btn btn-sm"
                                            title="Undo last AI or version restore"
                                            on:click=move |_| {
                                                let mut st = undo_stack.get_untracked();
                                                if let Some(prev) = st.pop() {
                                                    set_undo_stack.set(st);
                                                    set_body_v.set(prev);
                                                    mark_dirty();
                                                }
                                            }
                                        >
                                            "↶ Undo"
                                        </button>
                                    </Show>
                                    <div class="segmented" aria-label="Editor view mode">
                                        <button
                                            class=move || if view_mode.get() == "write" { "seg-btn active" } else { "seg-btn" }
                                            on:click=move |_| set_view_mode.set("write")
                                        >"Write"</button>
                                        <button
                                            class=move || if view_mode.get() == "split" { "seg-btn active" } else { "seg-btn" }
                                            on:click=move |_| set_view_mode.set("split")
                                        >"Split"</button>
                                        <button
                                            class=move || if view_mode.get() == "preview" { "seg-btn active" } else { "seg-btn" }
                                            on:click=move |_| set_view_mode.set("preview")
                                        >"Preview"</button>
                                    </div>
                                </div>
                            </div>

                            // Inline AI Diff Preview Card (never silently overwrite!)
                            <Show when=move || pending_diff.get().is_some()>
                                {move || {
                                    let Some(diff) = pending_diff.get() else {
                                        return view! { <div/> }.into_any();
                                    };
                                    let lbl = diff.label.clone();
                                    let orig = diff.original.clone();
                                    let sug = diff.suggested.clone();
                                    let orig_push = diff.original.clone();
                                    let sug_apply = diff.suggested.clone();
                                    view! {
                                        <div class="card" style="padding:12px 14px;border-color:color-mix(in srgb, var(--accent-teal-glow) 45%, transparent);display:flex;flex-direction:column;gap:10px;">
                                            <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;">
                                                <div style="display:flex;align-items:center;gap:6px;font-weight:600;font-size:0.86rem;">
                                                    <SparkleMark size=13 />
                                                    <span>{format!("Review AI edit · {lbl}")}</span>
                                                </div>
                                                <div style="display:flex;gap:6px;">
                                                    <button
                                                        class="btn btn-sm btn-teal"
                                                        on:click=move |_| {
                                                            set_undo_stack.update(|s| s.push(orig_push.clone()));
                                                            set_body_v.set(sug_apply.clone());
                                                            set_pending_diff.set(None);
                                                            mark_dirty();
                                                            save_current_note(Some("ai_transform"));
                                                        }
                                                    >
                                                        <IconCheck size=12 /> "Accept"
                                                    </button>
                                                    <button
                                                        class="btn btn-sm"
                                                        on:click=move |_| set_pending_diff.set(None)
                                                    >
                                                        "Discard"
                                                    </button>
                                                </div>
                                            </div>
                                            <div class="diff-grid">
                                                <div class="diff-pane diff-pane-orig">
                                                    <div class="section-eyebrow" style="margin-bottom:4px;">"Original"</div>
                                                    {orig}
                                                </div>
                                                <div class="diff-pane diff-pane-out">
                                                    <div class="section-eyebrow" style="margin-bottom:4px;color:var(--accent-teal-glow);">"Suggested"</div>
                                                    {sug}
                                                </div>
                                            </div>
                                        </div>
                                    }
                                    .into_any()
                                }}
                            </Show>

                            // Write / Split / Preview Canvas
                            <div style=move || {
                                if view_mode.get() == "split" {
                                    "flex:1;min-height:280px;display:grid;grid-template-columns:repeat(2, minmax(0, 1fr));gap:14px;"
                                } else {
                                    "flex:1;min-height:280px;display:flex;flex-direction:column;"
                                }
                            }>
                                <Show when=move || view_mode.get() != "preview">
                                    <textarea
                                        node_ref=textarea_ref
                                        class="textarea"
                                        style="flex:1;width:100%;min-height:280px;line-height:1.65;resize:none;border:none;background:transparent;padding:4px 0;font-size:0.96rem;"
                                        placeholder="Speak or type Markdown here… Select text and use the toolbar to format."
                                        prop:value=body_v
                                        on:input=move |ev| {
                                            set_body_v.set(event_target_value(&ev));
                                            mark_dirty();
                                        }
                                    />
                                </Show>
                                <Show when=move || view_mode.get() != "write">
                                    <div
                                        class="card-stone"
                                        style=move || {
                                            if view_mode.get() == "split" {
                                                "flex:1;min-height:280px;overflow-y:auto;padding:14px 16px;"
                                            } else {
                                                "flex:1;min-height:280px;overflow-y:auto;padding:18px 22px;"
                                            }
                                        }
                                    >
                                        {move || {
                                            let txt = body_v.get();
                                            if txt.trim().is_empty() {
                                                view! {
                                                    <div style="color:var(--ink-muted);font-size:0.9rem;">
                                                        "Markdown preview appears here as you write."
                                                    </div>
                                                }
                                                .into_any()
                                            } else {
                                                render_markdown_safe(&txt)
                                            }
                                        }}
                                    </div>
                                </Show>
                            </div>

                            // Footer word count
                            <div style="display:flex;justify-content:space-between;align-items:center;font-size:0.74rem;color:var(--ink-subtle);padding-top:4px;border-top:1px solid var(--border-subtle);">
                                <span>{move || format!("{} words · {} chars", word_count(&body_v.get()), body_v.get().chars().count())}</span>
                                <span>"Autosaves after 2s pause · Markdown supported"</span>
                            </div>

                            <Show when=move || show_versions.get()>
                                <div class="card-stone" style="max-height:175px;overflow-y:auto;display:flex;flex-direction:column;gap:4px;">
                                    <div style="display:flex;justify-content:space-between;align-items:center;">
                                        <span class="section-eyebrow">"Version History"</span>
                                        <button class="btn btn-sm btn-ghost" on:click=move |_| set_show_versions.set(false)><IconClose size=12 /></button>
                                    </div>
                                    <Show
                                        when=move || !versions.get().is_empty()
                                        fallback=|| view! {
                                            <div style="font-size:0.8rem;color:var(--ink-muted);padding:4px 0;">
                                                "No saved versions yet. Click Save to snapshot a version."
                                            </div>
                                        }
                                    >
                                        <For
                                            each=move || versions.get()
                                            key=|v| format!("{}:{}", v.id, v.created_at.timestamp_millis())
                                            children=move |v| {
                                                let c = v.content.clone();
                                                let ts = v
                                                    .created_at
                                                    .with_timezone(&chrono::Local)
                                                    .format("%b %d · %H:%M:%S")
                                                    .to_string();
                                                view! {
                                                    <div style="display:flex;justify-content:space-between;align-items:center;padding:5px 0;border-bottom:1px solid var(--border-subtle);">
                                                        <span style="font-size:0.8rem;">{format!("{ts} · {}", v.source)}</span>
                                                        <button
                                                            class="btn btn-sm"
                                                            on:click=move |_| {
                                                                let prev = body_v.get_untracked();
                                                                set_undo_stack.update(|s| s.push(prev));
                                                                set_body_v.set(c.clone());
                                                                mark_dirty();
                                                            }
                                                        >
                                                            "Restore"
                                                        </button>
                                                    </div>
                                                }
                                            }
                                        />
                                    </Show>
                                </div>
                            </Show>
                        </div>

                        // Right AI Transforms Panel
                        <div style="width:248px;flex-shrink:0;border-left:1px solid var(--border-subtle);padding:16px;display:flex;flex-direction:column;gap:10px;background:var(--bg-card-soft);overflow-y:auto;">
                            <div style="display:flex;align-items:center;justify-content:space-between;gap:6px;">
                                <div style="display:flex;align-items:center;gap:6px;font-weight:600;font-size:0.9rem;">
                                    <SparkleMark size=14 /> "AI Transforms"
                                </div>
                                <Show when=move || ai_busy.get()>
                                    <span class="spin-ring"></span>
                                </Show>
                            </div>
                            <div style="font-size:0.75rem;color:var(--ink-muted);line-height:1.4;">
                                "Every AI edit opens a review diff with Undo before replacing your note."
                            </div>
                            <For
                                each=move || state.get().prefs.transform_cards
                                key=|c| format!("{}:{}:{}", c.id, c.name, c.enabled)
                                children=move |c| {
                                    let cid = c.id.clone();
                                    let cname = c.name.clone();
                                    let cname_btn = c.name.clone();
                                    view! {
                                        <button
                                            class="btn btn-sm"
                                            style="justify-content:flex-start;text-align:left;"
                                            disabled=ai_busy
                                            on:click=move |_| run_ai_transform(cid.clone(), cname.clone())
                                        >
                                            {cname_btn}
                                        </button>
                                    }
                                }
                            />
                            <div style="margin-top:auto;display:flex;flex-direction:column;gap:6px;padding-top:10px;border-top:1px solid var(--border-subtle);">
                                <span class="section-eyebrow">"Custom Prompt"</span>
                                <input
                                    class="input"
                                    placeholder="e.g. Make concise in বাংলা…"
                                    prop:value=custom_ai_prompt
                                    on:input=move |ev| set_custom_ai_prompt.set(event_target_value(&ev))
                                    on:keydown=move |ev: web_sys::KeyboardEvent| {
                                        if ev.key() == "Enter" {
                                            run_custom_prompt();
                                        }
                                    }
                                />
                                <button
                                    class="btn btn-sm btn-lilac"
                                    disabled=ai_busy
                                    on:click=move |_| run_custom_prompt()
                                >
                                    {move || if ai_busy.get() { "Running…" } else { "Apply Prompt" }}
                                </button>
                            </div>
                        </div>
                    </div>
                </Show>
            </div>
        </div>
    }
}
