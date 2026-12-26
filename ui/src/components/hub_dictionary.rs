use crate::components::icons::{
    IconClose, IconEdit, IconPlus, IconRefresh, IconSearch, IconSparkles, IconStar, IconTrash,
    IconUpload,
};
use crate::tauri_bridge;
use chrono::Utc;
use leptos::prelude::*;
use local_flow_core::{DictionaryEntry, DictionarySuggestion};
use serde::Serialize;

#[derive(Serialize)]
struct ListDictArg {
    is_snippet: Option<bool>,
}

#[derive(Serialize)]
struct UpsertDictArg {
    phrase: String,
    replacement: Option<String>,
    is_snippet: bool,
}

#[derive(Serialize)]
struct UpdateDictEntryArg {
    entry: DictionaryEntry,
}

#[derive(Serialize)]
struct StarArg {
    id: String,
    starred: bool,
}

#[derive(Serialize)]
struct BulkDeleteArg {
    ids: Vec<String>,
}

#[derive(Serialize)]
struct ImportCsvArg {
    csv_text: String,
}

#[derive(Serialize)]
struct ExportCsvArg {
    is_snippet: Option<bool>,
}

#[derive(Serialize)]
struct ListSuggestionsArg {
    status: Option<String>,
}

#[derive(Serialize)]
struct IdArg {
    id: String,
}

#[derive(Serialize)]
struct CopyArg {
    text: String,
}

fn banner_dismiss_key(is_snippet: bool) -> &'static str {
    if is_snippet {
        "lf_snippets_banner_dismissed"
    } else {
        "lf_dict_banner_dismissed"
    }
}

fn is_banner_dismissed(is_snippet: bool) -> bool {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|ls| ls.get_item(banner_dismiss_key(is_snippet)).ok().flatten())
        .is_some_and(|v| v == "1")
}

fn set_banner_dismissed(is_snippet: bool) {
    if let Some(ls) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = ls.set_item(banner_dismiss_key(is_snippet), "1");
    }
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Converts simple lightweight markdown (`**bold**`, `*italic*`, `[txt](url)`, `- item`)
/// into clean sanitized HTML for `replacement_html`.
fn snippet_text_to_safe_html(plain: &str) -> String {
    let mut lines_out = Vec::new();
    let mut in_list = false;
    for raw_line in plain.lines() {
        let trimmed = raw_line.trim_start();
        if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("• "))
        {
            if !in_list {
                lines_out.push("<ul>".to_string());
                in_list = true;
            }
            lines_out.push(format!("<li>{}</li>", format_inline_html(item)));
        } else {
            if in_list {
                lines_out.push("</ul>".to_string());
                in_list = false;
            }
            if raw_line.trim().is_empty() {
                lines_out.push("<br/>".to_string());
            } else {
                lines_out.push(format!("<p>{}</p>", format_inline_html(raw_line)));
            }
        }
    }
    if in_list {
        lines_out.push("</ul>".to_string());
    }
    lines_out.join("\n")
}

fn format_inline_html(raw: &str) -> String {
    let escaped = escape_html(raw);
    let mut s = escaped;
    // Bold **text**
    while let Some(start) = s.find("**") {
        let rest = &s[start + 2..];
        let Some(end_rel) = rest.find("**") else {
            break;
        };
        let inner = &rest[..end_rel];
        s = format!(
            "{}<strong>{}</strong>{}",
            &s[..start],
            inner,
            &rest[end_rel + 2..]
        );
    }
    // Italic *text*
    let mut out = String::with_capacity(s.len());
    let mut chars = s.as_str();
    while let Some(pos) = chars.find('*') {
        out.push_str(&chars[..pos]);
        let after = &chars[pos + 1..];
        if let Some(end) = after.find('*') {
            out.push_str("<em>");
            out.push_str(&after[..end]);
            out.push_str("</em>");
            chars = &after[end + 1..];
        } else {
            out.push('*');
            chars = after;
        }
    }
    out.push_str(chars);
    out
}

#[component]
pub fn HubDictionaryView(#[prop(default = false)] initial_snippets: bool) -> impl IntoView {
    let (tab_snippets, _set_tab_snippets) = signal(initial_snippets);
    let (sub_tab, set_sub_tab) = signal("all"); // "all" | "personal" | "suggestions"
    let (sort_mode, set_sort_mode) = signal("newest"); // "newest" | "oldest" | "az"
    let (entries, set_entries) = signal::<Vec<DictionaryEntry>>(Vec::new());
    let (suggestions, set_suggestions) = signal::<Vec<DictionarySuggestion>>(Vec::new());
    let (selected_ids, set_selected_ids) = signal::<Vec<String>>(Vec::new());
    let (search, set_search) = signal(String::new());
    let (banner_hidden, set_banner_hidden) = signal(is_banner_dismissed(initial_snippets));

    // Add / Edit modal state
    let (modal_open, set_modal_open) = signal(false);
    let (editing_entry, set_editing_entry) = signal::<Option<DictionaryEntry>>(None);
    let (phrase, set_phrase) = signal(String::new());
    let (replacement, set_replacement) = signal(String::new());
    let (correct_misspelling, set_correct_misspelling) = signal(false);
    let (case_sensitive, set_case_sensitive) = signal(false);
    let (whole_word, set_whole_word) = signal(true);
    let (is_starred, set_is_starred) = signal(false);
    let (modal_error, set_modal_error) = signal::<Option<String>>(None);

    // CSV Import modal state
    let (csv_modal, set_csv_modal) = signal(false);
    let (csv_text, set_csv_text) = signal(String::new());
    let (csv_error, set_csv_error) = signal::<Option<String>>(None);

    let (status_msg, set_status_msg) = signal::<Option<(bool, String)>>(None);

    let load = move || {
        let is_snip = tab_snippets.get_untracked();
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(list) = tauri_bridge::invoke::<_, Vec<DictionaryEntry>>(
                "list_dictionary",
                &ListDictArg {
                    is_snippet: Some(is_snip),
                },
            )
            .await
            {
                set_entries.set(list);
            }
            if !is_snip {
                if let Ok(sugs) = tauri_bridge::invoke::<_, Vec<DictionarySuggestion>>(
                    "list_dictionary_suggestions",
                    &ListSuggestionsArg {
                        status: Some("pending".into()),
                    },
                )
                .await
                {
                    set_suggestions.set(sugs);
                }
            }
        });
    };

    Effect::new(move |_| {
        let is_snip = tab_snippets.get();
        set_banner_hidden.set(is_banner_dismissed(is_snip));
        set_selected_ids.set(Vec::new());
        if is_snip && sub_tab.get_untracked() == "suggestions" {
            set_sub_tab.set("all");
        }
        load();
    });

    let open_add_modal = move |prefill_phrase: String| {
        set_editing_entry.set(None);
        set_phrase.set(prefill_phrase);
        set_replacement.set(String::new());
        set_correct_misspelling.set(tab_snippets.get_untracked());
        set_case_sensitive.set(false);
        set_whole_word.set(true);
        set_is_starred.set(false);
        set_modal_error.set(None);
        set_modal_open.set(true);
    };

    let open_edit_modal = move |e: DictionaryEntry| {
        let has_rep = e.replacement.as_deref().is_some_and(|r| !r.is_empty());
        set_phrase.set(e.phrase.clone());
        set_replacement.set(e.replacement.clone().unwrap_or_default());
        set_correct_misspelling.set(e.is_snippet || has_rep);
        set_case_sensitive.set(e.case_sensitive);
        set_whole_word.set(e.whole_word);
        set_is_starred.set(e.is_starred);
        set_editing_entry.set(Some(e));
        set_modal_error.set(None);
        set_modal_open.set(true);
    };

    let filtered_entries = move || {
        let q = search.get().to_lowercase();
        let st = sub_tab.get();
        let mut list: Vec<DictionaryEntry> = entries
            .get()
            .into_iter()
            .filter(|e| {
                if st == "personal" && !e.manual_entry {
                    return false;
                }
                q.is_empty()
                    || e.phrase.to_lowercase().contains(&q)
                    || e.replacement
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q)
            })
            .collect();
        match sort_mode.get() {
            "oldest" => list.sort_by(|a, b| a.created_at.cmp(&b.created_at)),
            "az" => list.sort_by(|a, b| a.phrase.to_lowercase().cmp(&b.phrase.to_lowercase())),
            _ => list.sort_by(|a, b| b.modified_at.cmp(&a.modified_at)),
        }
        list
    };

    let filtered_suggestions = move || {
        let q = search.get().to_lowercase();
        suggestions
            .get()
            .into_iter()
            .filter(|s| {
                q.is_empty()
                    || s.phrase.to_lowercase().contains(&q)
                    || s.suggested_replacement.to_lowercase().contains(&q)
            })
            .collect::<Vec<_>>()
    };

    let apply_format_helper = move |kind: &'static str| {
        set_replacement.update(|txt| match kind {
            "bold" => {
                if txt.is_empty() {
                    txt.push_str("**bold text**");
                } else {
                    txt.push_str(" **bold**");
                }
            }
            "italic" => {
                if txt.is_empty() {
                    txt.push_str("*italic text*");
                } else {
                    txt.push_str(" *italic*");
                }
            }
            "link" => {
                if !txt.is_empty() && !txt.ends_with(' ') && !txt.ends_with('\n') {
                    txt.push(' ');
                }
                txt.push_str("[Link text](https://example.com)");
            }
            "list" => {
                if !txt.is_empty() && !txt.ends_with('\n') {
                    txt.push('\n');
                }
                txt.push_str("• List item");
            }
            _ => {}
        });
    };

    let handle_export_csv = move |_| {
        let is_snip = tab_snippets.get_untracked();
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke::<_, String>(
                "export_dictionary_csv",
                &ExportCsvArg {
                    is_snippet: Some(is_snip),
                },
            )
            .await
            {
                Ok(csv) => {
                    let _ =
                        tauri_bridge::invoke::<_, ()>("copy_text", &CopyArg { text: csv.clone() })
                            .await;
                    let row_count = csv.lines().count().saturating_sub(1);
                    set_status_msg.set(Some((
                        false,
                        format!("Exported {row_count} entries as CSV (copied to clipboard)."),
                    )));
                }
                Err(err) => {
                    set_status_msg.set(Some((true, format!("Export failed: {err}"))));
                }
            }
        });
    };

    let submit_modal = move |_| {
        let p = phrase.get().trim().to_string();
        if p.is_empty() {
            set_modal_error.set(Some("Phrase or trigger cannot be empty.".into()));
            return;
        }
        let is_snip = tab_snippets.get_untracked();
        let raw_rep = replacement.get();
        let rep = if is_snip || correct_misspelling.get_untracked() {
            let trimmed = raw_rep.trim();
            if trimmed.is_empty() {
                set_modal_error.set(Some("Please enter a replacement / expansion text.".into()));
                return;
            }
            Some(trimmed.to_string())
        } else {
            None
        };
        let rep_html = if is_snip {
            rep.as_deref().map(snippet_text_to_safe_html)
        } else {
            None
        };
        let cs = case_sensitive.get_untracked();
        let ww = whole_word.get_untracked();
        let star = is_starred.get_untracked();
        let existing = editing_entry.get_untracked();

        set_modal_error.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let res = if let Some(mut entry) = existing {
                entry.phrase = p;
                entry.replacement = rep;
                entry.replacement_html = rep_html;
                entry.case_sensitive = cs;
                entry.whole_word = ww;
                entry.is_starred = star;
                entry.modified_at = Utc::now();
                tauri_bridge::invoke::<_, DictionaryEntry>(
                    "update_dictionary_entry",
                    &UpdateDictEntryArg { entry },
                )
                .await
            } else {
                // Upsert first, then persist extended v2 metadata (case_sensitive / whole_word / starred / html)
                let upserted = tauri_bridge::invoke::<_, DictionaryEntry>(
                    "upsert_dictionary_entry",
                    &UpsertDictArg {
                        phrase: p,
                        replacement: rep.clone(),
                        is_snippet: is_snip,
                    },
                )
                .await;
                match upserted {
                    Ok(mut created) => {
                        if cs || !ww || star || rep_html.is_some() {
                            created.case_sensitive = cs;
                            created.whole_word = ww;
                            created.is_starred = star;
                            created.replacement_html = rep_html;
                            created.modified_at = Utc::now();
                            let _ = tauri_bridge::invoke::<_, DictionaryEntry>(
                                "update_dictionary_entry",
                                &UpdateDictEntryArg {
                                    entry: created.clone(),
                                },
                            )
                            .await;
                        }
                        Ok(created)
                    }
                    Err(e) => Err(e),
                }
            };

            match res {
                Ok(_) => {
                    set_modal_open.set(false);
                    set_status_msg.set(Some((false, "Saved ✓".into())));
                    load();
                }
                Err(e) => set_modal_error.set(Some(e)),
            }
        });
    };

    view! {
        <div class="page-container">
            // Top Title + Import / Export CSV / Add new buttons
            <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px;">
                <div>
                    <h1 class="display-title">
                        {move || if tab_snippets.get() { "Voice " } else { "Personal " }}
                        <em>{move || if tab_snippets.get() { "Snippets" } else { "Dictionary" }}</em>
                    </h1>
                    <p style="margin:4px 0 0;color:var(--ink-muted);font-size:0.9rem;">
                        {move || if tab_snippets.get() {
                            "Speak a short trigger (≤60 chars) to expand formatted blocks up to 4,000 chars."
                        } else {
                            "Teach Local Flow names, বাংলা terms, jargon, or misspelling fixes."
                        }}
                    </p>
                </div>
                <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;">
                    <Show when=move || !tab_snippets.get()>
                        <button
                            class="btn btn-sm"
                            on:click=move |_| {
                                set_csv_error.set(None);
                                set_csv_modal.set(true);
                            }
                        >
                            <IconUpload size=13 /> " Import"
                        </button>
                    </Show>
                    <button class="btn btn-sm" on:click=handle_export_csv>
                        "Export CSV"
                    </button>
                    <button class="btn btn-sm btn-lilac" on:click=move |_| open_add_modal(String::new())>
                        <IconPlus size=13 /> " Add new"
                    </button>
                </div>
            </div>

            // Dismissible Warm Serif Hero Banner
            <Show when=move || !banner_hidden.get()>
                <div
                    class="card-stone dict-hero-banner"
                    style="position:relative;padding:20px 22px;border-radius:16px;background:linear-gradient(135deg, rgba(44,140,127,0.12), rgba(209,192,255,0.08));border:1px solid var(--border-subtle);display:flex;flex-direction:column;gap:10px;"
                >
                    <button
                        class="btn btn-sm btn-ghost"
                        style="position:absolute;top:10px;right:10px;padding:3px 6px;"
                        aria-label="Dismiss banner"
                        on:click=move |_| {
                            set_banner_dismissed(tab_snippets.get_untracked());
                            set_banner_hidden.set(true);
                        }
                    >
                        <IconClose size=13 />
                    </button>
                    <div style="font-family:var(--font-display);font-size:1.55rem;line-height:1.2;padding-right:28px;">
                        {move || if tab_snippets.get() {
                            view! { <span>"The stuff you " <em>"shouldn't have to re-type."</em></span> }.into_any()
                        } else {
                            view! { <span>"Flow spells " <em>"the way you do."</em></span> }.into_any()
                        }}
                    </div>
                    <div style="font-size:0.85rem;color:var(--ink-muted);max-width:640px;">
                        {move || if tab_snippets.get() {
                            "Save email signatures, meeting links, code templates, or বাংলা greetings and trigger them by voice."
                        } else {
                            "Add proper nouns, team acronyms, or Bengali-English spellings once — auto-learned entries show a ✨ sparkle badge."
                        }}
                    </div>
                    <div style="display:flex;gap:6px;flex-wrap:wrap;align-items:center;">
                        <span style="font-size:0.74rem;color:var(--ink-muted);margin-right:2px;">"Quick add:"</span>
                        {move || {
                            let chips = if tab_snippets.get() {
                                vec!["my email", "meeting link", "bn greeting"]
                            } else {
                                vec!["Local Flow", "বাংলাদেশ", "Kubernetes", "PostgreSQL"]
                            };
                            chips.into_iter().map(|c| {
                                view! {
                                    <button
                                        class="mono-badge"
                                        style="cursor:pointer;border:1px solid var(--border-subtle);"
                                        on:click=move |_| open_add_modal(c.to_string())
                                    >
                                        {format!("+ {c}")}
                                    </button>
                                }
                            }).collect_view()
                        }}
                    </div>
                </div>
            </Show>

            // Underline tabs + Search + Sort + Refresh
            <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:10px;border-bottom:1px solid var(--border-subtle);padding-bottom:8px;">
                <div style="display:flex;gap:16px;align-items:center;" role="tablist">
                    <button
                        role="tab"
                        aria-selected=move || if sub_tab.get() == "all" { "true" } else { "false" }
                        style=move || if sub_tab.get() == "all" {
                            "background:none;border:none;border-bottom:2px solid var(--accent-teal);padding:6px 2px;font-weight:600;color:var(--ink-primary);cursor:pointer;font-size:0.88rem;"
                        } else {
                            "background:none;border:none;border-bottom:2px solid transparent;padding:6px 2px;font-weight:500;color:var(--ink-muted);cursor:pointer;font-size:0.88rem;"
                        }
                        on:click=move |_| set_sub_tab.set("all")
                    >
                        "All"
                    </button>
                    <button
                        role="tab"
                        aria-selected=move || if sub_tab.get() == "personal" { "true" } else { "false" }
                        style=move || if sub_tab.get() == "personal" {
                            "background:none;border:none;border-bottom:2px solid var(--accent-teal);padding:6px 2px;font-weight:600;color:var(--ink-primary);cursor:pointer;font-size:0.88rem;"
                        } else {
                            "background:none;border:none;border-bottom:2px solid transparent;padding:6px 2px;font-weight:500;color:var(--ink-muted);cursor:pointer;font-size:0.88rem;"
                        }
                        on:click=move |_| set_sub_tab.set("personal")
                    >
                        "Personal"
                    </button>
                    <Show when=move || !tab_snippets.get()>
                        <button
                            role="tab"
                            aria-selected=move || if sub_tab.get() == "suggestions" { "true" } else { "false" }
                            style=move || if sub_tab.get() == "suggestions" {
                                "background:none;border:none;border-bottom:2px solid var(--accent-teal);padding:6px 2px;font-weight:600;color:var(--ink-primary);cursor:pointer;font-size:0.88rem;display:inline-flex;align-items:center;gap:5px;"
                            } else {
                                "background:none;border:none;border-bottom:2px solid transparent;padding:6px 2px;font-weight:500;color:var(--ink-muted);cursor:pointer;font-size:0.88rem;display:inline-flex;align-items:center;gap:5px;"
                            }
                            on:click=move |_| set_sub_tab.set("suggestions")
                        >
                            <span>"Suggestions"</span>
                            {move || {
                                let n = suggestions.get().len();
                                if n > 0 {
                                    view! { <span class="mono-badge" style="font-size:0.68rem;padding:1px 5px;">{n}</span> }.into_any()
                                } else {
                                    view! { <span></span> }.into_any()
                                }
                            }}
                        </button>
                    </Show>
                </div>

                <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;">
                    <div style="position:relative;">
                        <span style="position:absolute;left:9px;top:50%;transform:translateY(-50%);color:var(--ink-muted);display:inline-flex;pointer-events:none;">
                            <IconSearch size=12 />
                        </span>
                        <input
                            class="input"
                            style="width:190px;padding:5px 10px 5px 28px;font-size:0.82rem;"
                            placeholder="Search entries…"
                            aria-label="Search dictionary entries"
                            prop:value=search
                            on:input=move |ev| set_search.set(event_target_value(&ev))
                        />
                    </div>
                    <select
                        class="select"
                        style="padding:5px 8px;font-size:0.82rem;min-width:105px;"
                        aria-label="Sort entries"
                        prop:value=sort_mode
                        on:change=move |ev| {
                            let val = event_target_value(&ev);
                            let next = match val.as_str() {
                                "oldest" => "oldest",
                                "az" => "az",
                                _ => "newest",
                            };
                            set_sort_mode.set(next);
                        }
                    >
                        <option value="newest">"Newest"</option>
                        <option value="oldest">"Oldest"</option>
                        <option value="az">"A–Z"</option>
                    </select>
                    <button
                        class="btn btn-sm btn-ghost"
                        aria-label="Refresh list"
                        title="Refresh"
                        on:click=move |_| load()
                    >
                        <IconRefresh size=13 />
                    </button>
                </div>
            </div>

            // Status Banner (success or real error!)
            <Show when=move || status_msg.get().is_some()>
                {move || status_msg.get().map(|(is_err, msg)| view! {
                    <div
                        class="card-stone"
                        role="status"
                        style=if is_err {
                            "display:flex;justify-content:space-between;align-items:center;padding:8px 12px;font-size:0.84rem;color:var(--danger);border:1px solid var(--danger);"
                        } else {
                            "display:flex;justify-content:space-between;align-items:center;padding:8px 12px;font-size:0.84rem;color:var(--accent-teal);"
                        }
                    >
                        <span>{msg}</span>
                        <button class="btn btn-sm btn-ghost" on:click=move |_| set_status_msg.set(None)><IconClose size=12 /></button>
                    </div>
                })}
            </Show>

            // Bulk Selection Bar
            <Show when=move || sub_tab.get() != "suggestions" && !selected_ids.get().is_empty()>
                <div
                    class="card-stone"
                    style="display:flex;justify-content:space-between;align-items:center;gap:10px;padding:8px 12px;flex-wrap:wrap;"
                >
                    <span style="font-size:0.84rem;font-weight:600;">
                        {move || format!("{} selected", selected_ids.get().len())}
                    </span>
                    <div style="display:flex;gap:8px;">
                        <button class="btn btn-sm btn-ghost" on:click=move |_| set_selected_ids.set(Vec::new())>
                            "Clear"
                        </button>
                        <button
                            class="btn btn-sm btn-danger"
                            on:click=move |_| {
                                let ids = selected_ids.get_untracked();
                                wasm_bindgen_futures::spawn_local(async move {
                                    match tauri_bridge::invoke::<_, ()>(
                                        "bulk_delete_dictionary",
                                        &BulkDeleteArg { ids },
                                    ).await {
                                        Ok(_) => {
                                            set_selected_ids.set(Vec::new());
                                            set_status_msg.set(Some((false, "Deleted selected entries.".into())));
                                            load();
                                        }
                                        Err(e) => {
                                            set_status_msg.set(Some((true, format!("Bulk delete failed: {e}"))));
                                        }
                                    }
                                });
                            }
                        >
                            <IconTrash size=12 /> " Delete Selected"
                        </button>
                    </div>
                </div>
            </Show>

            // Suggestions Tab
            <Show when=move || sub_tab.get() == "suggestions" && !tab_snippets.get()>
                <Show
                    when=move || !filtered_suggestions().is_empty()
                    fallback=|| view! {
                        <div class="card" style="text-align:center;padding:30px;color:var(--ink-muted);">
                            <div style="font-weight:600;color:var(--ink-primary);margin-bottom:4px;">"No pending suggestions"</div>
                            <span style="font-size:0.84rem;">"Enable opt-in correction learning in Settings → Data & Privacy to see smart suggestions here."</span>
                        </div>
                    }
                >
                    <div style="display:flex;flex-direction:column;gap:8px;">
                        <For
                            each=filtered_suggestions
                            key=|s| format!("{}:{}:{}", s.id, s.status, s.occurrences)
                            children=move |s: DictionarySuggestion| {
                                let acc_id = s.id.clone();
                                let dis_id = s.id.clone();
                                view! {
                                    <div class="history-row" style="justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;">
                                        <div>
                                            <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;">
                                                <span style="color:var(--accent-teal);display:inline-flex;"><IconSparkles size=13 /></span>
                                                <span style="font-weight:600;">{format!("{}  →  {}", s.phrase, s.suggested_replacement)}</span>
                                                <span class="mono-badge">{format!("{}× seen", s.occurrences)}</span>
                                            </div>
                                            <div style="font-size:0.78rem;color:var(--ink-muted);margin-top:2px;">
                                                "Suggested from repeated dictation edits"
                                            </div>
                                        </div>
                                        <div style="display:flex;gap:6px;">
                                            <button
                                                class="btn btn-sm btn-teal"
                                                on:click=move |_| {
                                                    let id = acc_id.clone();
                                                    wasm_bindgen_futures::spawn_local(async move {
                                                        match tauri_bridge::invoke::<_, ()>("accept_dictionary_suggestion", &IdArg { id }).await {
                                                            Ok(_) => {
                                                                set_status_msg.set(Some((false, "Accepted into Dictionary ✓".into())));
                                                                load();
                                                            }
                                                            Err(e) => set_status_msg.set(Some((true, format!("Accept failed: {e}")))),
                                                        }
                                                    });
                                                }
                                            >"Accept"</button>
                                            <button
                                                class="btn btn-sm btn-ghost"
                                                on:click=move |_| {
                                                    let id = dis_id.clone();
                                                    wasm_bindgen_futures::spawn_local(async move {
                                                        match tauri_bridge::invoke::<_, ()>("dismiss_dictionary_suggestion", &IdArg { id }).await {
                                                            Ok(_) => load(),
                                                            Err(e) => set_status_msg.set(Some((true, format!("Dismiss failed: {e}")))),
                                                        }
                                                    });
                                                }
                                            >"Dismiss"</button>
                                        </div>
                                    </div>
                                }
                            }
                        />
                    </div>
                </Show>
            </Show>

            // Entries List (All / Personal)
            <Show when=move || sub_tab.get() != "suggestions">
                <div style="display:flex;flex-direction:column;gap:8px;">
                    <Show
                        when=move || !filtered_entries().is_empty()
                        fallback=move || view! {
                            <div class="card" style="text-align:center;padding:30px;color:var(--ink-muted);">
                                <div style="font-weight:600;color:var(--ink-primary);margin-bottom:4px;">
                                    {if tab_snippets.get() { "No snippets yet" } else { "No dictionary entries yet" }}
                                </div>
                                <span style="font-size:0.84rem;">"Click \"Add new\" above to create your first entry."</span>
                            </div>
                        }
                    >
                        <For
                            each=filtered_entries
                            key=|e| {
                                format!(
                                    "{}:{}:{}:{}:{}:{}:{}",
                                    e.id,
                                    e.phrase,
                                    e.replacement.as_deref().unwrap_or(""),
                                    e.is_starred,
                                    e.case_sensitive,
                                    e.whole_word,
                                    e.frequency_used
                                )
                            }
                            children=move |e: DictionaryEntry| {
                                let entry_edit = e.clone();
                                let row_id = e.id.clone();
                                let chk_id = e.id.clone();
                                let chk_val_id = e.id.clone();
                                let star_id = e.id.clone();
                                let del_id = e.id.clone();
                                let is_auto = !e.manual_entry;
                                let starred = e.is_starred;
                                view! {
                                    <div class="history-row" style="align-items:center;gap:12px;">
                                        <input
                                            type="checkbox"
                                            aria-label=format!("Select {}", e.phrase)
                                            prop:checked=move || selected_ids.get().iter().any(|x| x == &chk_val_id)
                                            on:change=move |ev| {
                                                let checked = event_target_checked(&ev);
                                                let id = chk_id.clone();
                                                set_selected_ids.update(|ids| {
                                                    if checked {
                                                        if !ids.contains(&id) {
                                                            ids.push(id);
                                                        }
                                                    } else {
                                                        ids.retain(|x| x != &id);
                                                    }
                                                });
                                            }
                                        />
                                        <div style="min-width:0;flex:1;">
                                            <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap;font-weight:600;">
                                                <span>{e.phrase.clone()}</span>
                                                {e.replacement.as_ref().map(|r| view! {
                                                    <span style="font-weight:400;color:var(--ink-muted);white-space:pre-wrap;word-break:break-word;">
                                                        {format!("  →  {r}")}
                                                    </span>
                                                })}
                                                {if is_auto {
                                                    view! {
                                                        <span class="mono-badge" title="Auto-learned entry" style="background:rgba(209,192,255,0.18);display:inline-flex;align-items:center;gap:3px;">
                                                            <IconSparkles size=11 /> " Auto"
                                                        </span>
                                                    }.into_any()
                                                } else {
                                                    view! { <span></span> }.into_any()
                                                }}
                                                {if e.case_sensitive {
                                                    view! { <span class="mono-badge">"Aa"</span> }.into_any()
                                                } else {
                                                    view! { <span></span> }.into_any()
                                                }}
                                                {if !e.whole_word {
                                                    view! { <span class="mono-badge">"Partial"</span> }.into_any()
                                                } else {
                                                    view! { <span></span> }.into_any()
                                                }}
                                                {if e.replacement_html.is_some() {
                                                    view! { <span class="mono-badge">"Rich"</span> }.into_any()
                                                } else {
                                                    view! { <span></span> }.into_any()
                                                }}
                                            </div>
                                            <div style="font-size:0.76rem;color:var(--ink-muted);margin-top:2px;">
                                                {format!("Source: {} · Used {}×", e.source, e.frequency_used)}
                                            </div>
                                        </div>
                                        <div style="display:flex;align-items:center;gap:4px;flex-shrink:0;">
                                            <button
                                                class="btn btn-sm btn-ghost"
                                                style=if starred { "color:#f59e0b;" } else { "" }
                                                aria-label=if starred { "Unstar entry" } else { "Star entry" }
                                                on:click=move |_| {
                                                    let id = star_id.clone();
                                                    let next_star = !starred;
                                                    set_entries.update(|list| {
                                                        if let Some(item) = list.iter_mut().find(|x| x.id == id) {
                                                            item.is_starred = next_star;
                                                        }
                                                    });
                                                    wasm_bindgen_futures::spawn_local(async move {
                                                        let _ = tauri_bridge::invoke::<_, ()>(
                                                            "toggle_star_dictionary",
                                                            &StarArg { id, starred: next_star },
                                                        ).await;
                                                        load();
                                                    });
                                                }
                                            >
                                                <IconStar size=13 filled=starred />
                                            </button>
                                            <button
                                                class="btn btn-sm btn-ghost"
                                                aria-label=format!("Edit {}", row_id)
                                                on:click=move |_| open_edit_modal(entry_edit.clone())
                                            >
                                                <IconEdit size=13 />
                                            </button>
                                            <button
                                                class="btn btn-sm btn-danger"
                                                aria-label="Delete entry"
                                                on:click=move |_| {
                                                    let id = del_id.clone();
                                                    wasm_bindgen_futures::spawn_local(async move {
                                                        match tauri_bridge::invoke::<_, ()>("delete_dictionary_entry", &IdArg { id }).await {
                                                            Ok(_) => load(),
                                                            Err(err) => set_status_msg.set(Some((true, format!("Delete failed: {err}")))),
                                                        }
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
                    </Show>
                </div>
            </Show>

            // CSV Import Modal (shows real errors!)
            <Show when=move || csv_modal.get()>
                <div
                    role="dialog"
                    aria-modal="true"
                    aria-label="Import Dictionary CSV"
                    style="position:fixed;inset:0;z-index:80;background:rgba(0,0,0,0.6);backdrop-filter:blur(4px);display:flex;align-items:center;justify-content:center;padding:16px;"
                    on:click=move |_| set_csv_modal.set(false)
                >
                    <div
                        class="card"
                        style="width:100%;max-width:520px;display:flex;flex-direction:column;gap:10px;padding:20px;"
                        on:click=move |ev: web_sys::MouseEvent| ev.stop_propagation()
                    >
                        <div style="display:flex;justify-content:space-between;align-items:center;">
                            <span style="font-weight:600;font-size:1rem;">"Import Dictionary CSV"</span>
                            <button class="btn btn-sm btn-ghost" on:click=move |_| set_csv_modal.set(false)><IconClose size=14 /></button>
                        </div>
                        <div style="font-size:0.83rem;color:var(--ink-muted);">
                            "Paste 1- or 2-column CSV (up to 1,000 rows). Example: misspelling,Correct Spelling"
                        </div>
                        <textarea
                            class="textarea"
                            rows="6"
                            placeholder="wispr,Wispr&#10;localflow,Local Flow&#10;Kubernetes"
                            prop:value=csv_text
                            on:input=move |ev| set_csv_text.set(event_target_value(&ev))
                        />
                        <Show when=move || csv_error.get().is_some()>
                            <div style="font-size:0.82rem;color:var(--danger);padding:6px 10px;border-radius:8px;border:1px solid var(--danger);">
                                {move || csv_error.get().unwrap_or_default()}
                            </div>
                        </Show>
                        <div style="display:flex;gap:8px;justify-content:flex-end;">
                            <button class="btn btn-sm" on:click=move |_| set_csv_modal.set(false)>"Cancel"</button>
                            <button
                                class="btn btn-teal btn-sm"
                                on:click=move |_| {
                                    let txt = csv_text.get();
                                    if txt.trim().is_empty() {
                                        set_csv_error.set(Some("Please paste at least one CSV line.".into()));
                                        return;
                                    }
                                    set_csv_error.set(None);
                                    wasm_bindgen_futures::spawn_local(async move {
                                        match tauri_bridge::invoke::<_, usize>(
                                            "import_dictionary_csv",
                                            &ImportCsvArg { csv_text: txt },
                                        ).await {
                                            Ok(count) => {
                                                set_status_msg.set(Some((false, format!("Imported {count} entries ✓"))));
                                                set_csv_modal.set(false);
                                                set_csv_text.set(String::new());
                                                load();
                                            }
                                            Err(err) => {
                                                set_csv_error.set(Some(format!("Import failed: {err}")));
                                            }
                                        }
                                    });
                                }
                            >
                                "Run Import"
                            </button>
                        </div>
                    </div>
                </div>
            </Show>

            // Add / Edit Entry Modal (with rich-text toolbar for Snippets!)
            <Show when=move || modal_open.get()>
                <div
                    role="dialog"
                    aria-modal="true"
                    aria-label=move || if editing_entry.get().is_some() { "Edit entry" } else { "Add entry" }
                    style="position:fixed;inset:0;z-index:80;background:rgba(0,0,0,0.6);backdrop-filter:blur(4px);display:flex;align-items:center;justify-content:center;padding:16px;"
                    on:click=move |_| set_modal_open.set(false)
                >
                    <div
                        class="card"
                        style="width:100%;max-width:560px;display:flex;flex-direction:column;gap:12px;padding:20px;"
                        on:click=move |ev: web_sys::MouseEvent| ev.stop_propagation()
                    >
                        <div style="display:flex;justify-content:space-between;align-items:center;">
                            <span style="font-weight:600;font-size:1.05rem;">
                                {move || {
                                    let action = if editing_entry.get().is_some() { "Edit" } else { "Add" };
                                    let noun = if tab_snippets.get() { "Snippet" } else { "Dictionary Entry" };
                                    format!("{action} {noun}")
                                }}
                            </span>
                            <button class="btn btn-sm btn-ghost" on:click=move |_| set_modal_open.set(false)><IconClose size=14 /></button>
                        </div>

                        <div>
                            <div class="stat-label" style="margin-bottom:5px;">
                                {move || if tab_snippets.get() { "Spoken trigger (≤60 chars)" } else { "Word, name, or misspelling (≤60 chars)" }}
                            </div>
                            <input
                                class="input"
                                style="width:100%;"
                                maxlength="60"
                                placeholder=move || if tab_snippets.get() { "e.g. my email" } else { "e.g. Local Flow or বাংলা শব্দ" }
                                prop:value=phrase
                                on:input=move |ev| set_phrase.set(event_target_value(&ev))
                            />
                        </div>

                        <Show when=move || !tab_snippets.get()>
                            <label style="display:flex;align-items:center;gap:8px;font-size:0.86rem;cursor:pointer;">
                                <input
                                    type="checkbox"
                                    prop:checked=correct_misspelling
                                    on:change=move |ev| set_correct_misspelling.set(event_target_checked(&ev))
                                />
                                "Correct a misspelling (phrase → replacement)"
                            </label>
                        </Show>

                        <Show when=move || tab_snippets.get() || correct_misspelling.get()>
                            <div>
                                <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:5px;">
                                    <span class="stat-label">
                                        {move || if tab_snippets.get() { "Expansion text (supports formatting)" } else { "Correct spelling" }}
                                    </span>
                                    <Show when=move || tab_snippets.get()>
                                        <div style="display:flex;gap:4px;">
                                            <button class="btn btn-sm btn-ghost" title="Bold" on:click=move |_| apply_format_helper("bold")><strong>"B"</strong></button>
                                            <button class="btn btn-sm btn-ghost" title="Italic" on:click=move |_| apply_format_helper("italic")><em>"I"</em></button>
                                            <button class="btn btn-sm btn-ghost" title="Insert link" on:click=move |_| apply_format_helper("link")>"Link"</button>
                                            <button class="btn btn-sm btn-ghost" title="Insert bullet item" on:click=move |_| apply_format_helper("list")>"• List"</button>
                                        </div>
                                    </Show>
                                </div>
                                <Show
                                    when=move || tab_snippets.get()
                                    fallback=move || view! {
                                        <input
                                            class="input"
                                            style="width:100%;"
                                            placeholder="Correct spelling…"
                                            prop:value=replacement
                                            on:input=move |ev| set_replacement.set(event_target_value(&ev))
                                        />
                                    }
                                >
                                    <textarea
                                        class="textarea"
                                        rows="5"
                                        maxlength="4000"
                                        placeholder="Enter multiline snippet text (supports **bold**, *italic*, [Link](url), and • bullets)…"
                                        prop:value=replacement
                                        on:input=move |ev| set_replacement.set(event_target_value(&ev))
                                    />
                                    <div style="font-size:0.74rem;color:var(--ink-muted);text-align:right;margin-top:2px;">
                                        {move || format!("{} / 4,000 chars · Saves plain + rich HTML", replacement.get().chars().count())}
                                    </div>
                                </Show>
                            </div>
                        </Show>

                        <div style="display:flex;gap:14px;flex-wrap:wrap;font-size:0.84rem;">
                            <label style="display:flex;align-items:center;gap:6px;cursor:pointer;">
                                <input type="checkbox" prop:checked=case_sensitive on:change=move |ev| set_case_sensitive.set(event_target_checked(&ev)) />
                                "Case sensitive"
                            </label>
                            <label style="display:flex;align-items:center;gap:6px;cursor:pointer;">
                                <input type="checkbox" prop:checked=whole_word on:change=move |ev| set_whole_word.set(event_target_checked(&ev)) />
                                "Whole word match"
                            </label>
                            <label style="display:flex;align-items:center;gap:6px;cursor:pointer;">
                                <input type="checkbox" prop:checked=is_starred on:change=move |ev| set_is_starred.set(event_target_checked(&ev)) />
                                "Starred"
                            </label>
                        </div>

                        <Show when=move || modal_error.get().is_some()>
                            <div style="font-size:0.82rem;color:var(--danger);padding:6px 10px;border-radius:8px;border:1px solid var(--danger);">
                                {move || modal_error.get().unwrap_or_default()}
                            </div>
                        </Show>

                        <div style="display:flex;gap:8px;justify-content:flex-end;">
                            <button class="btn btn-sm" on:click=move |_| set_modal_open.set(false)>"Cancel"</button>
                            <button class="btn btn-teal btn-sm" on:click=submit_modal>
                                {move || if editing_entry.get().is_some() { "Save Changes" } else { "Add Entry" }}
                            </button>
                        </div>
                    </div>
                </div>
            </Show>
        </div>
    }
}
