use crate::components::brand::SparkleMark;
use crate::components::icons::{IconCheck, IconClose, IconCopy, IconTrash};
use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{
    builtin_polish_rules, default_transform_cards, AppCategory, CleanupLevel, FlowStyle,
    SharedAppState, StyleTab, TransformCard, TransformRule, UserPrefs, MAX_CUSTOM_TRANSFORMS,
};
use serde::Serialize;

const MAX_WRITING_SAMPLES: usize = 5;

#[derive(Serialize)]
struct UpdatePrefsArg {
    prefs: UserPrefs,
}

#[derive(Serialize)]
struct RunTransformArg {
    card_id: String,
    input_text: String,
}

#[derive(Serialize)]
struct CopyTextArg {
    text: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StyleSubTab {
    Category(StyleTab),
    Cleanup,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewLang {
    En,
    Bn,
    Both,
}

fn is_macos_browser() -> bool {
    let Some(win) = web_sys::window() else {
        return false;
    };
    let nav = js_sys::Reflect::get(&win, &wasm_bindgen::JsValue::from_str("navigator")).ok();
    let ua = nav
        .and_then(|n| js_sys::Reflect::get(&n, &wasm_bindgen::JsValue::from_str("userAgent")).ok())
        .and_then(|v| v.as_string())
        .unwrap_or_default()
        .to_ascii_lowercase();
    ua.contains("mac os") || ua.contains("macintosh")
}

fn os_alt_label() -> &'static str {
    if is_macos_browser() {
        "Option"
    } else {
        "Alt"
    }
}

fn split_keycaps(shortcut: &str) -> Vec<String> {
    let is_mac = is_macos_browser();
    shortcut
        .split('+')
        .map(|part| {
            let t = part.trim();
            if is_mac && t.eq_ignore_ascii_case("alt") {
                "Option".to_string()
            } else if is_mac && t.eq_ignore_ascii_case("super") {
                "Cmd".to_string()
            } else if !is_mac && t.eq_ignore_ascii_case("super") {
                "Win".to_string()
            } else {
                t.to_string()
            }
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn category_label(cat: AppCategory) -> &'static str {
    match cat {
        AppCategory::Ai => "AI Assistants",
        AppCategory::Email => "Email",
        AppCategory::WorkMessaging => "Work Messaging",
        AppCategory::PersonalMessaging => "Personal Messaging",
        AppCategory::Document => "Documents & Notes",
        AppCategory::Other => "Other Apps",
    }
}

fn all_app_categories() -> [AppCategory; 6] {
    [
        AppCategory::PersonalMessaging,
        AppCategory::WorkMessaging,
        AppCategory::Email,
        AppCategory::Ai,
        AppCategory::Document,
        AppCategory::Other,
    ]
}

fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}

fn card_render_key(c: &TransformCard) -> String {
    let enabled_rules = c.rules.iter().filter(|r| r.enabled).count();
    let cats: usize = c.auto_apply_categories.len();
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}",
        c.id,
        c.name,
        c.prompt.len(),
        c.shortcut.as_deref().unwrap_or(""),
        c.enabled,
        c.rules.len(),
        enabled_rules,
        c.writing_samples.len(),
        cats
    )
}

/// Simple word-level LCS diff returning `(orig_tokens_marked, new_tokens_marked)`.
/// Each entry is `(word, changed)` so Original highlights removed tokens and
/// Rewritten highlights inserted tokens.
fn compute_word_diff(orig: &str, rewritten: &str) -> (Vec<(String, bool)>, Vec<(String, bool)>) {
    let a: Vec<&str> = orig.split_whitespace().collect();
    let b: Vec<&str> = rewritten.split_whitespace().collect();
    if a.len() > 220 || b.len() > 220 {
        return (
            vec![(orig.to_string(), false)],
            vec![(rewritten.to_string(), orig.trim() != rewritten.trim())],
        );
    }
    let n = a.len();
    let m = b.len();
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            if a[i] == b[j] {
                dp[i][j] = dp[i + 1][j + 1] + 1;
            } else {
                dp[i][j] = dp[i + 1][j].max(dp[i][j + 1]);
            }
        }
    }
    let mut orig_out = Vec::new();
    let mut new_out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            orig_out.push((a[i].to_string(), false));
            new_out.push((b[j].to_string(), false));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            orig_out.push((a[i].to_string(), true));
            i += 1;
        } else {
            new_out.push((b[j].to_string(), true));
            j += 1;
        }
    }
    while i < n {
        orig_out.push((a[i].to_string(), true));
        i += 1;
    }
    while j < m {
        new_out.push((b[j].to_string(), true));
        j += 1;
    }
    (orig_out, new_out)
}

fn app_icon_svg(kind: &'static str) -> impl IntoView {
    match kind {
        "chat" => view! {
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
            </svg>
        }.into_any(),
        "send" => view! {
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <line x1="22" y1="2" x2="11" y2="13" />
                <polygon points="22 2 15 22 11 13 2 9 22 2" />
            </svg>
        }.into_any(),
        "hash" => view! {
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <line x1="4" y1="9" x2="20" y2="9" />
                <line x1="4" y1="15" x2="20" y2="15" />
                <line x1="10" y1="3" x2="8" y2="21" />
                <line x1="16" y1="3" x2="14" y2="21" />
            </svg>
        }.into_any(),
        "mail" => view! {
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <rect x="2" y="4" width="20" height="16" rx="2" />
                <path d="m22 7-10 6L2 7" />
            </svg>
        }.into_any(),
        "doc" => view! {
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
                <polyline points="14 2 14 8 20 8" />
            </svg>
        }.into_any(),
        _ => view! {
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <circle cx="12" cy="12" r="9" />
                <path d="M3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18" />
            </svg>
        }.into_any(),
    }
}

fn category_apps(tab: StyleTab) -> Vec<(&'static str, &'static str)> {
    match tab {
        StyleTab::Personal => vec![
            ("chat", "WhatsApp"),
            ("send", "Telegram"),
            ("chat", "Messenger"),
            ("hash", "Discord"),
        ],
        StyleTab::Work => vec![
            ("hash", "Slack"),
            ("chat", "Teams"),
            ("hash", "Linear"),
            ("globe", "GitHub"),
        ],
        StyleTab::Email => vec![
            ("mail", "Gmail"),
            ("mail", "Outlook"),
            ("mail", "Thunderbird"),
            ("mail", "Apple Mail"),
        ],
        StyleTab::Other => vec![
            ("doc", "Docs"),
            ("doc", "Notion"),
            ("doc", "Obsidian"),
            ("globe", "Browser"),
        ],
    }
}

fn style_samples(tab: StyleTab, tone: FlowStyle) -> (&'static str, &'static str) {
    match (tab, tone) {
        (StyleTab::Personal, FlowStyle::Formal) => (
            "I am on my way now and should arrive around 7:30 PM.",
            "আমি এখন রওনা দিয়েছি, সন্ধ্যা ৭:৩০ নাগাদ পৌঁছে যাব।",
        ),
        (StyleTab::Personal, FlowStyle::Casual) => (
            "On my way now, should be there around 7:30",
            "আমি বের হয়েছি, ৭:৩০ এর দিকে পৌঁছাব",
        ),
        (StyleTab::Personal, FlowStyle::VeryCasual) => (
            "omw now, should be there around 7:30",
            "বের হচ্ছি এখন, ৭:৩০ নাগাদ থাকব",
        ),
        (StyleTab::Personal, FlowStyle::Excited) => (
            "On my way now! Can't wait to catch up at 7:30!",
            "এখনই রওনা দিচ্ছি! ৭:৩০ এ দেখা হচ্ছে!",
        ),
        (StyleTab::Email, FlowStyle::Formal) => (
            "Thank you for sharing the proposal. I have reviewed the timeline and added my notes.",
            "প্রস্তাবনাটি পাঠানোর জন্য ধন্যবাদ। আমি সময়সূচি দেখে আমার মন্তব্য যোগ করেছি।",
        ),
        (StyleTab::Email, FlowStyle::Casual) => (
            "Thanks for sending the proposal over. I looked through the timeline and left a few notes",
            "প্রস্তাবনাটা পাঠানোর জন্য ধন্যবাদ। সময়সূচিটা দেখে কিছু নোট লিখে দিয়েছি",
        ),
        (StyleTab::Email, FlowStyle::VeryCasual) => (
            "thanks for the proposal, checked the timeline and dropped a couple notes",
            "ধন্যবাদ, টাইমলাইন দেখে কয়েকটা নোট রেখেছি",
        ),
        (StyleTab::Email, FlowStyle::Excited) => (
            "Thanks so much for sending the proposal! The timeline looks great and I added notes!",
            "প্রস্তাবনাটি পাঠানোর জন্য অনেক ধন্যবাদ! সময়সূচিটা দারুণ হয়েছে!",
        ),
        (StyleTab::Work, FlowStyle::Formal) => (
            "Hey team, I finished reviewing the release notes and pushed the fix.",
            "হ্যালো টিম, আমি রিলিজ নোট পর্যালোচনা শেষ করে ফিক্সটি পুশ করেছি।",
        ),
        (StyleTab::Work, FlowStyle::Casual) => (
            "Hey team, finished reviewing the release notes and pushed the fix",
            "হ্যালো টিম, রিলিজ নোট দেখা শেষ, ফিক্স পুশ করে দিয়েছি",
        ),
        (StyleTab::Work, FlowStyle::VeryCasual) => (
            "hey team, reviewed release notes and pushed the fix",
            "রিলিজ নোট দেখে ফিক্স পুশ করে দিলাম",
        ),
        (StyleTab::Work, FlowStyle::Excited) => (
            "Hey team! Finished the release notes and pushed the fix — ready to ship!",
            "হ্যালো টিম! রিলিজ নোট শেষ আর ফিক্সও পুশ করা হয়ে গেছে!",
        ),
        (StyleTab::Other, FlowStyle::Formal) => (
            "Key takeaway: keep the onboarding checklist concise and highlight বাংলা support.",
            "মূল বিষয়: অনবোর্ডিং চেকলিস্ট সংক্ষিপ্ত রাখুন এবং বাংলা সাপোর্ট স্পষ্টভাবে তুলে ধরুন।",
        ),
        (StyleTab::Other, FlowStyle::Casual) => (
            "Key takeaway: keep onboarding concise and highlight বাংলা support",
            "মূল কথা: অনবোর্ডিং ছোট রাখো আর বাংলা সাপোর্টটা হাইলাইট করো",
        ),
        (StyleTab::Other, FlowStyle::VeryCasual) => (
            "takeaway: short onboarding, clear বাংলা support",
            "অনবোর্ডিং শর্ট, বাংলা সাপোর্ট ক্লিয়ার",
        ),
        (StyleTab::Other, FlowStyle::Excited) => (
            "Key takeaway: make onboarding super crisp and celebrate বাংলা support!",
            "মূল বিষয়: অনবোর্ডিং হবে দারুণ ঝকঝকে আর বাংলা সাপোর্ট একদম সামনে!",
        ),
    }
}

#[component]
pub fn HubStyleView(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let (active_tab, set_active_tab) = signal(StyleSubTab::Category(StyleTab::Personal));
    let (preview_lang, set_preview_lang) = signal(PreviewLang::Both);

    let save_prefs = move |next: UserPrefs| {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: next })
                .await;
        });
    };

    let tabs = [
        (
            StyleSubTab::Category(StyleTab::Personal),
            "Personal messages",
        ),
        (StyleSubTab::Category(StyleTab::Work), "Work messages"),
        (StyleSubTab::Category(StyleTab::Email), "Email"),
        (StyleSubTab::Category(StyleTab::Other), "Other"),
        (StyleSubTab::Cleanup, "Auto cleanup"),
    ];

    let tones = [
        (
            FlowStyle::Formal,
            "Formal.",
            "Full punctuation and balanced phrasing.",
        ),
        (
            FlowStyle::Casual,
            "Casual",
            "Natural tone without trailing period.",
        ),
        (
            FlowStyle::VeryCasual,
            "very casual",
            "Lowercase relaxed style; preserves AI & names.",
        ),
        (
            FlowStyle::Excited,
            "Excited!",
            "Upbeat punctuation without double marks.",
        ),
    ];

    view! {
        <div class="page-container">
            <div>
                <h1 class="display-title">"Writing " <em>"Style"</em></h1>
                <p class="page-subtitle">
                    "Adapt punctuation, casing, and tone per app category — with live English and বাংলা previews."
                </p>
            </div>

            <div class="underline-tabs" role="tablist" aria-label="Writing style categories">
                {tabs.into_iter().map(|(tab, label)| {
                    view! {
                        <button
                            role="tab"
                            class=move || if active_tab.get() == tab { "underline-tab active" } else { "underline-tab" }
                            aria-selected=move || if active_tab.get() == tab { "true" } else { "false" }
                            on:click=move |_| set_active_tab.set(tab)
                        >
                            {label}
                        </button>
                    }
                }).collect_view()}
            </div>

            {move || match active_tab.get() {
                StyleSubTab::Category(cat) => {
                    let apps = category_apps(cat);
                    view! {
                        <div class="hero-banner hero-banner-warm">
                            <div style="display:flex;justify-content:space-between;align-items:flex-start;gap:14px;flex-wrap:wrap;">
                                <div style="display:flex;flex-direction:column;gap:8px;min-width:0;">
                                    <h2 class="hero-banner-title">
                                        "Write naturally in " <em>"every app"</em>
                                    </h2>
                                    <p class="hero-banner-sub">
                                        "Local Flow detects the active window locally and applies your chosen punctuation preset for both English and বাংলা."
                                    </p>
                                    <div class="style-app-row">
                                        {apps.into_iter().map(|(icon, name)| view! {
                                            <span class="style-app-chip">
                                                {app_icon_svg(icon)}
                                                <span>{name}</span>
                                            </span>
                                        }).collect_view()}
                                    </div>
                                </div>
                                <div class="style-lang-toggle" role="group" aria-label="Preview language">
                                    <button
                                        class=move || if preview_lang.get() == PreviewLang::En { "seg-btn active" } else { "seg-btn" }
                                        on:click=move |_| set_preview_lang.set(PreviewLang::En)
                                    >"EN"</button>
                                    <button
                                        class=move || if preview_lang.get() == PreviewLang::Bn { "seg-btn active" } else { "seg-btn" }
                                        on:click=move |_| set_preview_lang.set(PreviewLang::Bn)
                                    >"বাংলা"</button>
                                    <button
                                        class=move || if preview_lang.get() == PreviewLang::Both { "seg-btn active" } else { "seg-btn" }
                                        on:click=move |_| set_preview_lang.set(PreviewLang::Both)
                                    >"EN + বাংলা"</button>
                                </div>
                            </div>
                        </div>

                        <div class="grid-2">
                            {tones.into_iter().map(|(tone, title, desc)| {
                                let (en_sample, bn_sample) = style_samples(cat, tone);
                                view! {
                                    <button
                                        class=move || {
                                            let p = state.get().prefs;
                                            let cur = p.category_styles.get(&cat).copied().unwrap_or(FlowStyle::Formal);
                                            if cur == tone { "style-card-v2 selected" } else { "style-card-v2" }
                                        }
                                        on:click=move |_| {
                                            let mut p = state.get().prefs;
                                            p.category_styles.insert(cat, tone);
                                            save_prefs(p);
                                        }
                                    >
                                        <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;width:100%;">
                                            <div style="font-family:var(--font-display);font-size:1.45rem;">{title}</div>
                                            <Show when=move || {
                                                state.get().prefs.category_styles.get(&cat).copied().unwrap_or(FlowStyle::Formal) == tone
                                            }>
                                                <span class="mono-badge" style="border-color:var(--accent-teal-glow);color:var(--accent-teal-glow);">
                                                    <IconCheck size=12 />
                                                    "Active"
                                                </span>
                                            </Show>
                                        </div>
                                        <div style="font-size:0.8rem;color:var(--ink-muted);">{desc}</div>
                                        <Show when=move || matches!(preview_lang.get(), PreviewLang::En | PreviewLang::Both)>
                                            <div class="style-preview-bubble">{en_sample}</div>
                                        </Show>
                                        <Show when=move || matches!(preview_lang.get(), PreviewLang::Bn | PreviewLang::Both)>
                                            <div class="style-preview-bubble">{bn_sample}</div>
                                        </Show>
                                    </button>
                                }
                            }).collect_view()}
                        </div>
                    }.into_any()
                }
                StyleSubTab::Cleanup => view! {
                    <div class="hero-banner hero-banner-sage">
                        <h2 class="hero-banner-title">"Automatic " <em>"cleanup"</em> " before pasting"</h2>
                        <p class="hero-banner-sub">
                            "Strip filler words (um, uh, মানে, ইয়ে), collapse Whisper repetition loops, and normalize Bengali দাঁড়ি spacing locally."
                        </p>
                    </div>

                    <div class="grid-3">
                        {[
                            (
                                CleanupLevel::None,
                                "None",
                                "Keep raw ASR words including fillers and false starts.",
                                "Um, I think, uh, we should ship tomorrow.",
                                "মানে, ইয়ে, আমার মনে হয় কালকে রিলিজ করা উচিত।",
                            ),
                            (
                                CleanupLevel::Light,
                                "Light (Default)",
                                "Deterministic filler removal, backtrack repair & Bengali normalization.",
                                "I think we should ship tomorrow.",
                                "আমার মনে হয় কালকে রিলিজ করা উচিত।",
                            ),
                            (
                                CleanupLevel::Medium,
                                "Medium",
                                "Light cleanup plus concise AI rewording when a local/BYOK LLM is enabled.",
                                "Let's ship tomorrow.",
                                "কালকে রিলিজ করি।",
                            ),
                        ].into_iter().map(|(lvl, name, desc, en_ex, bn_ex)| {
                            view! {
                                <button
                                    class=move || if state.get().prefs.cleanup_level == lvl { "style-card-v2 selected" } else { "style-card-v2" }
                                    on:click=move |_| {
                                        let mut p = state.get().prefs;
                                        p.cleanup_level = lvl;
                                        save_prefs(p);
                                    }
                                >
                                    <div style="display:flex;justify-content:space-between;align-items:center;width:100%;">
                                        <span style="font-weight:600;font-size:0.98rem;">{name}</span>
                                        <Show when=move || state.get().prefs.cleanup_level == lvl>
                                            <span class="sparkle-badge">"Active"</span>
                                        </Show>
                                    </div>
                                    <div style="font-size:0.81rem;color:var(--ink-muted);line-height:1.4;">{desc}</div>
                                    <div class="style-preview-bubble">{en_ex}</div>
                                    <div class="style-preview-bubble">{bn_ex}</div>
                                </button>
                            }
                        }).collect_view()}
                    </div>

                    <div class="settings-row">
                        <div class="settings-row-info">
                            <span style="font-weight:600;font-size:0.92rem;">"বাংলা শুদ্ধি Auto-Proofread"</span>
                            <span style="font-size:0.82rem;color:var(--ink-muted);">
                                "Automatically refine Bengali spelling, কার, and যুক্তাক্ষর in the background after dictation when an LLM is configured."
                            </span>
                        </div>
                        <label class="toggle-switch">
                            <input
                                type="checkbox"
                                prop:checked=move || state.get().prefs.proofread_bn_auto
                                on:change=move |ev| {
                                    let mut p = state.get().prefs;
                                    p.proofread_bn_auto = event_target_checked(&ev);
                                    save_prefs(p);
                                }
                            />
                            <span class="toggle-track"></span>
                        </label>
                    </div>
                }.into_any(),
            }}
        </div>
    }
}

#[component]
pub fn HubTransformsView(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let (show_how_it_works, set_show_how_it_works) = signal(false);
    let (selected_card_id, set_selected_card_id) = signal::<String>("polish".to_string());
    let (test_input, set_test_input) = signal(String::new());
    let (test_output, set_test_output) = signal::<Option<String>>(None);
    let (prev_output, set_prev_output) = signal::<Option<String>>(None);
    let (is_running, set_is_running) = signal(false);
    let (run_error, set_run_error) = signal::<Option<String>>(None);
    let (copied_notice, set_copied_notice) = signal(false);
    let (feedback_choice, set_feedback_choice) = signal::<Option<&'static str>>(None);

    // Edit/Create Drawer state
    let (drawer_open, set_drawer_open) = signal(false);
    let (editing_is_new, set_editing_is_new) = signal(false);
    let (editing_is_builtin, set_editing_is_builtin) = signal(false);
    let (edit_id, set_edit_id) = signal(String::new());
    let (edit_name, set_edit_name) = signal(String::new());
    let (edit_prompt, set_edit_prompt) = signal(String::new());
    let (edit_shortcut, set_edit_shortcut) = signal(String::new());
    let (edit_enabled, set_edit_enabled) = signal(true);
    let (edit_rules, set_edit_rules) = signal::<Vec<TransformRule>>(Vec::new());
    let (new_rule_text, set_new_rule_text) = signal(String::new());
    let (edit_samples, set_edit_samples) = signal::<Vec<String>>(Vec::new());
    let (new_sample_text, set_new_sample_text) = signal(String::new());
    let (edit_categories, set_edit_categories) = signal::<Vec<AppCategory>>(Vec::new());
    let (drawer_error, set_drawer_error) = signal::<Option<String>>(None);

    let playground_ref = NodeRef::<leptos::html::Textarea>::new();

    let save_prefs = move |prefs: UserPrefs| {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs }).await;
        });
    };

    let open_edit_drawer = move |card: TransformCard| {
        let rules = if card.id == "polish" && card.rules.is_empty() {
            builtin_polish_rules()
        } else {
            card.rules.clone()
        };
        set_editing_is_new.set(false);
        set_editing_is_builtin.set(card.is_builtin);
        set_edit_id.set(card.id);
        set_edit_name.set(card.name);
        set_edit_prompt.set(card.prompt);
        set_edit_shortcut.set(card.shortcut.unwrap_or_default());
        set_edit_enabled.set(card.enabled);
        set_edit_rules.set(rules);
        set_new_rule_text.set(String::new());
        set_edit_samples.set(card.writing_samples);
        set_new_sample_text.set(String::new());
        set_edit_categories.set(card.auto_apply_categories);
        set_drawer_error.set(None);
        set_drawer_open.set(true);
    };

    let open_create_drawer = move |_| {
        let p = state.get().prefs;
        let custom_count = p.transform_cards.iter().filter(|c| !c.is_builtin).count();
        if custom_count >= MAX_CUSTOM_TRANSFORMS {
            set_run_error.set(Some(format!(
                "Maximum of {MAX_CUSTOM_TRANSFORMS} custom transform cards reached. Delete one to add another."
            )));
            return;
        }
        let next_idx = custom_count + 3;
        set_editing_is_new.set(true);
        set_editing_is_builtin.set(false);
        set_edit_id.set(uuid::Uuid::new_v4().to_string());
        set_edit_name.set(String::new());
        set_edit_prompt.set(String::new());
        set_edit_shortcut.set(format!("Alt+{next_idx}"));
        set_edit_enabled.set(true);
        set_edit_rules.set(Vec::new());
        set_new_rule_text.set(String::new());
        set_edit_samples.set(Vec::new());
        set_new_sample_text.set(String::new());
        set_edit_categories.set(Vec::new());
        set_drawer_error.set(None);
        set_drawer_open.set(true);
    };

    let run_playground = move |card_id: String| {
        let txt = test_input.get();
        if txt.trim().is_empty() {
            set_run_error.set(Some(
                "Enter or paste some text in the Playground first.".to_string(),
            ));
            return;
        }
        set_run_error.set(None);
        set_feedback_choice.set(None);
        set_is_running.set(true);
        let prior = test_output.get_untracked();
        wasm_bindgen_futures::spawn_local(async move {
            match tauri_bridge::invoke::<_, String>(
                "run_transform_card",
                &RunTransformArg {
                    card_id,
                    input_text: txt,
                },
            )
            .await
            {
                Ok(res) => {
                    if prior.is_some() {
                        set_prev_output.set(prior);
                    }
                    set_test_output.set(Some(res));
                }
                Err(err) => {
                    set_run_error.set(Some(err));
                }
            }
            set_is_running.set(false);
        });
    };

    let reset_defaults = move |_| {
        let mut p = state.get().prefs;
        let custom: Vec<TransformCard> = p
            .transform_cards
            .into_iter()
            .filter(|c| !c.is_builtin)
            .collect();
        let mut next = default_transform_cards();
        next.extend(custom);
        p.transform_cards = next;
        save_prefs(p);
    };

    let alt_lbl = os_alt_label();

    view! {
        <div class="page-container">
            // Top Header
            <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px;">
                <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap;">
                    <h1 class="display-title">"Transforms"</h1>
                    <span class="beta-pill">"Beta"</span>
                    <span class="keycap-group" style="margin-left:4px;font-size:0.78rem;color:var(--ink-muted);">
                        <span class="keycap">{alt_lbl}</span>
                        <span class="keycap">"O"</span>
                        <span>"to view changes"</span>
                    </span>
                </div>
                <label class="toggle-switch">
                    <input
                        type="checkbox"
                        prop:checked=move || state.get().prefs.transforms_opted_in
                        on:change=move |ev| {
                            let mut p = state.get().prefs;
                            p.transforms_opted_in = event_target_checked(&ev);
                            save_prefs(p);
                        }
                    />
                    <span class="toggle-track"></span>
                    <span>"Opt in"</span>
                </label>
            </div>

            // Warm Serif Hero Banner
            <div class="hero-banner hero-banner-lilac">
                <h2 class="hero-banner-title">
                    "Transform works anywhere you " <em>"write"</em>
                </h2>
                <p class="hero-banner-sub">
                    "Apply custom rules, writing samples, and instant shortcuts right after dictation — with zero cloud lock-in."
                </p>
                <div class="hero-chips">
                    <button
                        class="btn btn-primary btn-sm"
                        on:click=move |_| {
                            if let Some(el) = playground_ref.get() {
                                let _ = el.focus();
                            }
                        }
                    >
                        "Try it out"
                    </button>
                    <button
                        class="btn btn-sm"
                        on:click=move |_| set_show_how_it_works.update(|v| *v = !*v)
                    >
                        {move || if show_how_it_works.get() { "Hide guide" } else { "How it works" }}
                    </button>
                </div>
                <Show when=move || show_how_it_works.get()>
                    <div class="grid-3" style="margin-top:8px;">
                        <div class="card" style="padding:12px 14px;">
                            <div class="section-eyebrow">"1 · Pick or build"</div>
                            <div style="font-size:0.84rem;margin-top:4px;color:var(--ink-secondary);">
                                "Customize Polish's 5 rules or add up to 8 personal transform cards with writing samples."
                            </div>
                        </div>
                        <div class="card" style="padding:12px 14px;">
                            <div class="section-eyebrow">"2 · Shortcut or Auto"</div>
                            <div style="font-size:0.84rem;margin-top:4px;color:var(--ink-secondary);">
                                "Press Alt+1 / Alt+2 anywhere, or enable Auto Apply per app category below."
                            </div>
                        </div>
                        <div class="card" style="padding:12px 14px;">
                            <div class="section-eyebrow">"3 · Review Diff"</div>
                            <div style="font-size:0.84rem;margin-top:4px;color:var(--ink-secondary);">
                                "Compare Original vs Rewritten before committing — undo or retry in one click."
                            </div>
                        </div>
                    </div>
                </Show>
            </div>

            // Auto Apply After Dictation bar
            <div class="auto-apply-bar">
                <div style="display:flex;flex-direction:column;gap:2px;">
                    <span style="font-weight:600;font-size:0.9rem;">"Auto Apply After Dictation"</span>
                    <span style="font-size:0.8rem;color:var(--ink-muted);">
                        "Automatically run one transform after every dictation (overrides stay available per category)."
                    </span>
                </div>
                <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap;">
                    <select
                        class="select"
                        style="width:auto;min-width:190px;padding:6px 10px;font-size:0.84rem;"
                        aria-label="Default auto-apply transform"
                        prop:value=move || state.get().prefs.auto_apply_transform_id.unwrap_or_default()
                        on:change=move |ev| {
                            let val = event_target_value(&ev);
                            let mut p = state.get().prefs;
                            p.auto_apply_transform_id = if val.is_empty() { None } else { Some(val) };
                            save_prefs(p);
                        }
                    >
                        <option value="">"Select a transform…"</option>
                        <For
                            each=move || state.get().prefs.transform_cards
                            key=|c| format!("{}|{}", c.id, c.name)
                            children=|c| {
                                let id = c.id.clone();
                                let label = c.name.clone();
                                view! { <option value=id>{label}</option> }
                            }
                        />
                    </select>
                    <label class="toggle-switch">
                        <input
                            type="checkbox"
                            prop:checked=move || state.get().prefs.auto_apply_transform_id.is_some()
                            on:change=move |ev| {
                                let checked = event_target_checked(&ev);
                                let mut p = state.get().prefs;
                                if checked {
                                    if p.auto_apply_transform_id.is_none() {
                                        p.auto_apply_transform_id = p
                                            .transform_cards
                                            .iter()
                                            .find(|c| c.enabled)
                                            .map(|c| c.id.clone());
                                    }
                                } else {
                                    p.auto_apply_transform_id = None;
                                }
                                save_prefs(p);
                            }
                        />
                        <span class="toggle-track"></span>
                    </label>
                </div>
            </div>

            // My Transforms header
            <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:10px;">
                <div style="display:flex;align-items:center;gap:10px;">
                    <h2 style="margin:0;font-size:1.08rem;font-weight:600;">"My Transforms"</h2>
                    <span class="mono-badge">
                        {move || {
                            let custom = state.get().prefs.transform_cards.iter().filter(|c| !c.is_builtin).count();
                            format!("{custom}/{MAX_CUSTOM_TRANSFORMS} custom")
                        }}
                    </span>
                </div>
                <div style="display:flex;gap:8px;flex-wrap:wrap;">
                    <button class="btn btn-sm btn-ghost" on:click=reset_defaults>
                        "Reset to defaults"
                    </button>
                    <button class="btn btn-sm btn-teal" on:click=open_create_drawer>
                        "+ Create New"
                    </button>
                </div>
            </div>

            // Cards Grid (keyed on full mutable signature so edits update immediately)
            <div class="transform-grid">
                <For
                    each=move || state.get().prefs.transform_cards
                    key=card_render_key
                    children=move |card: TransformCard| {
                        let cid = card.id.clone();
                        let cid_edit = card.id.clone();
                        let cid_toggle = card.id.clone();
                        let card_for_edit = card.clone();
                        let enabled_rules = card.rules.iter().filter(|r| r.enabled).count();
                        let sample_count = card.writing_samples.len();
                        let auto_cat_count = card.auto_apply_categories.len();
                        let is_enabled = card.enabled;
                        let shortcut_opt = card.shortcut.clone();

                        view! {
                            <div class=if is_enabled { "transform-card" } else { "transform-card disabled" }>
                                <div style="display:flex;justify-content:space-between;align-items:flex-start;gap:8px;">
                                    <div style="display:flex;align-items:center;gap:7px;font-weight:600;min-width:0;">
                                        <SparkleMark size=14 />
                                        <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">
                                            {card.name.clone()}
                                        </span>
                                    </div>
                                    {shortcut_opt.map(|s| {
                                        let caps = split_keycaps(&s);
                                        view! {
                                            <span class="keycap-group">
                                                {caps.into_iter().map(|k| view! { <span class="keycap">{k}</span> }).collect_view()}
                                            </span>
                                        }
                                    })}
                                </div>
                                <div style="font-size:0.84rem;color:var(--ink-muted);line-height:1.45;display:-webkit-box;-webkit-line-clamp:3;-webkit-box-orient:vertical;overflow:hidden;">
                                    {card.prompt.clone()}
                                </div>
                                <div style="display:flex;gap:6px;flex-wrap:wrap;">
                                    {if card.is_builtin {
                                        view! { <span class="beta-pill">"Built-in"</span> }.into_any()
                                    } else {
                                        view! { <span class="sparkle-badge">"Custom"</span> }.into_any()
                                    }}
                                    {if !card.rules.is_empty() {
                                        view! { <span class="mono-badge">{format!("{enabled_rules}/{} rules", card.rules.len())}</span> }.into_any()
                                    } else {
                                        view! { <span></span> }.into_any()
                                    }}
                                    {if sample_count > 0 {
                                        view! { <span class="mono-badge">{format!("{sample_count}/{MAX_WRITING_SAMPLES} samples")}</span> }.into_any()
                                    } else {
                                        view! { <span></span> }.into_any()
                                    }}
                                    {if auto_cat_count > 0 {
                                        view! { <span class="mono-badge">{format!("Auto: {auto_cat_count} cat")}</span> }.into_any()
                                    } else {
                                        view! { <span></span> }.into_any()
                                    }}
                                </div>
                                <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;margin-top:auto;padding-top:6px;">
                                    <div style="display:flex;gap:6px;">
                                        <button
                                            class="btn btn-xs btn-lilac"
                                            on:click=move |_| {
                                                let id = cid.clone();
                                                set_selected_card_id.set(id.clone());
                                                if !test_input.get_untracked().trim().is_empty() {
                                                    run_playground(id);
                                                } else if let Some(el) = playground_ref.get() {
                                                    let _ = el.focus();
                                                }
                                            }
                                        >
                                            "Test"
                                        </button>
                                        <button
                                            class="btn btn-xs"
                                            on:click=move |_| {
                                                let live = state
                                                    .get_untracked()
                                                    .prefs
                                                    .transform_cards
                                                    .into_iter()
                                                    .find(|c| c.id == cid_edit)
                                                    .unwrap_or_else(|| card_for_edit.clone());
                                                open_edit_drawer(live);
                                            }
                                        >
                                            "Edit"
                                        </button>
                                    </div>
                                    <label class="toggle-switch" title="Enable or disable this transform">
                                        <input
                                            type="checkbox"
                                            prop:checked=is_enabled
                                            on:change=move |ev| {
                                                let next_enabled = event_target_checked(&ev);
                                                let mut p = state.get().prefs;
                                                if let Some(c) = p.transform_cards.iter_mut().find(|c| c.id == cid_toggle) {
                                                    c.enabled = next_enabled;
                                                    save_prefs(p);
                                                }
                                            }
                                        />
                                        <span class="toggle-track"></span>
                                    </label>
                                </div>
                            </div>
                        }
                    }
                />
            </div>

            // Playground + Side-by-Side Diff View
            <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:10px;">
                    <div>
                        <div style="font-weight:600;font-size:0.98rem;">"Playground & Diff Comparison"</div>
                        <div style="font-size:0.81rem;color:var(--ink-muted);">
                            "Compare Original vs Rewritten side by side before using a transform in live dictation."
                        </div>
                    </div>
                    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;">
                        <select
                            class="select"
                            style="width:auto;min-width:170px;padding:6px 10px;font-size:0.84rem;"
                            aria-label="Transform card to test"
                            prop:value=selected_card_id
                            on:change=move |ev| set_selected_card_id.set(event_target_value(&ev))
                        >
                            <For
                                each=move || state.get().prefs.transform_cards
                                key=|c| format!("pg|{}|{}", c.id, c.name)
                                children=|c| {
                                    let id = c.id.clone();
                                    let name = c.name.clone();
                                    view! { <option value=id>{name}</option> }
                                }
                            />
                        </select>
                        <button
                            class="btn btn-sm btn-teal"
                            disabled=move || is_running.get()
                            on:click=move |_| run_playground(selected_card_id.get())
                        >
                            {move || if is_running.get() { "Running…" } else { "Run Transform" }}
                        </button>
                    </div>
                </div>

                <textarea
                    node_ref=playground_ref
                    class="textarea"
                    rows="3"
                    placeholder="Paste or dictate EN / বাংলা text here (e.g. 'Hey so um basically I wanted to check if we can ship the release tomorrow morning after we fix the audio bug')."
                    prop:value=test_input
                    on:input=move |ev| set_test_input.set(event_target_value(&ev))
                />

                <Show when=move || run_error.get().is_some()>
                    <div class="card error-banner" style="padding:10px 12px;font-size:0.84rem;color:var(--danger);">
                        {move || run_error.get().unwrap_or_default()}
                    </div>
                </Show>

                <Show when=move || test_output.get().is_some()>
                    {move || {
                        let orig = test_input.get();
                        let out = test_output.get().unwrap_or_default();
                        let (orig_diff, out_diff) = compute_word_diff(&orig, &out);
                        let copy_payload = out.clone();
                        view! {
                            <div style="display:flex;flex-direction:column;gap:10px;">
                                <div class="diff-grid">
                                    <div>
                                        <div class="section-eyebrow" style="margin-bottom:5px;">"Original"</div>
                                        <div class="diff-pane diff-pane-orig">
                                            {orig_diff.into_iter().map(|(word, removed)| {
                                                if removed {
                                                    view! { <><span class="diff-del">{word}</span>" "</> }.into_any()
                                                } else {
                                                    view! { <>{word}" "</> }.into_any()
                                                }
                                            }).collect_view()}
                                        </div>
                                    </div>
                                    <div>
                                        <div class="section-eyebrow" style="margin-bottom:5px;">"Rewritten"</div>
                                        <div class="diff-pane diff-pane-out">
                                            {out_diff.into_iter().map(|(word, added)| {
                                                if added {
                                                    view! { <><span class="diff-ins">{word}</span>" "</> }.into_any()
                                                } else {
                                                    view! { <>{word}" "</> }.into_any()
                                                }
                                            }).collect_view()}
                                        </div>
                                    </div>
                                </div>

                                <div class="feedback-row">
                                    <div style="display:flex;gap:6px;flex-wrap:wrap;">
                                        <button
                                            class="btn btn-xs"
                                            disabled=move || is_running.get()
                                            on:click=move |_| run_playground(selected_card_id.get())
                                        >
                                            "↻ Retry"
                                        </button>
                                        <button
                                            class="btn btn-xs"
                                            disabled=move || prev_output.get().is_none()
                                            on:click=move |_| {
                                                if let Some(p) = prev_output.get() {
                                                    set_test_output.set(Some(p));
                                                    set_prev_output.set(None);
                                                }
                                            }
                                        >
                                            "Undo"
                                        </button>
                                        <button
                                            class="btn btn-xs btn-lilac"
                                            on:click=move |_| {
                                                let txt = copy_payload.clone();
                                                set_copied_notice.set(true);
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let _ = tauri_bridge::invoke::<_, ()>(
                                                        "copy_text",
                                                        &CopyTextArg { text: txt },
                                                    ).await;
                                                });
                                            }
                                        >
                                            <IconCopy size=12 />
                                            {move || if copied_notice.get() { "Copied" } else { "Copy" }}
                                        </button>
                                    </div>
                                    <div style="display:flex;align-items:center;gap:6px;font-size:0.78rem;color:var(--ink-muted);">
                                        <span>"Helpful?"</span>
                                        <button
                                            class=move || if feedback_choice.get() == Some("up") { "btn btn-xs btn-teal" } else { "btn btn-xs" }
                                            on:click=move |_| set_feedback_choice.set(Some("up"))
                                        >"👍"</button>
                                        <button
                                            class=move || if feedback_choice.get() == Some("down") { "btn btn-xs btn-danger" } else { "btn btn-xs" }
                                            on:click=move |_| set_feedback_choice.set(Some("down"))
                                        >"👎"</button>
                                    </div>
                                </div>
                            </div>
                        }
                    }}
                </Show>
            </div>

            // Edit / Create Drawer
            <Show when=move || drawer_open.get()>
                <div class="drawer-backdrop" on:click=move |_| set_drawer_open.set(false)>
                    <div class="drawer-panel" role="dialog" aria-modal="true" aria-label="Edit transform card" on:click=move |ev| ev.stop_propagation()>
                        <div class="modal-head">
                            <div>
                                <div style="font-weight:600;font-size:1.02rem;">
                                    {move || if editing_is_new.get() { "Create Transform" } else { "Edit Transform" }}
                                </div>
                                <div style="font-size:0.78rem;color:var(--ink-muted);">
                                    "Customize prompt, toggle rules, add writing samples (50–500 words), and auto-apply categories."
                                </div>
                            </div>
                            <button class="btn btn-sm btn-ghost" aria-label="Close" on:click=move |_| set_drawer_open.set(false)>
                                <IconClose size=15 />
                            </button>
                        </div>

                        <div class="modal-body" style="flex:1;">
                            <Show when=move || drawer_error.get().is_some()>
                                <div class="card error-banner" style="padding:9px 12px;font-size:0.83rem;color:var(--danger);">
                                    {move || drawer_error.get().unwrap_or_default()}
                                </div>
                            </Show>

                            <div class="grid-2">
                                <div>
                                    <label class="section-eyebrow">"Name"</label>
                                    <input
                                        class="input"
                                        style="margin-top:4px;"
                                        placeholder="e.g. Slack Summary"
                                        prop:value=edit_name
                                        on:input=move |ev| set_edit_name.set(event_target_value(&ev))
                                    />
                                </div>
                                <div>
                                    <label class="section-eyebrow">"Shortcut binding"</label>
                                    <input
                                        class="input"
                                        style="margin-top:4px;font-family:var(--font-mono);"
                                        placeholder="e.g. Alt+3 (optional)"
                                        prop:value=edit_shortcut
                                        on:input=move |ev| set_edit_shortcut.set(event_target_value(&ev))
                                    />
                                </div>
                            </div>

                            <div>
                                <label class="section-eyebrow">"Instruction prompt"</label>
                                <textarea
                                    class="textarea"
                                    style="margin-top:4px;"
                                    rows="3"
                                    placeholder="Describe how Local Flow should rewrite your dictation…"
                                    prop:value=edit_prompt
                                    on:input=move |ev| set_edit_prompt.set(event_target_value(&ev))
                                />
                            </div>

                            <div class="settings-row" style="padding:10px 12px;">
                                <span style="font-size:0.86rem;font-weight:600;">"Enabled"</span>
                                <label class="toggle-switch">
                                    <input
                                        type="checkbox"
                                        prop:checked=edit_enabled
                                        on:change=move |ev| set_edit_enabled.set(event_target_checked(&ev))
                                    />
                                    <span class="toggle-track"></span>
                                </label>
                            </div>

                            // Rules Manager (Base Polish 5 rules + custom rules)
                            <div style="display:flex;flex-direction:column;gap:8px;">
                                <div style="display:flex;justify-content:space-between;align-items:center;">
                                    <span class="section-eyebrow">"Rules"</span>
                                    <Show when=move || edit_id.get() == "polish">
                                        <button
                                            class="btn btn-xs btn-ghost"
                                            on:click=move |_| set_edit_rules.set(builtin_polish_rules())
                                        >
                                            "Restore 5 Polish rules"
                                        </button>
                                    </Show>
                                </div>
                                <For
                                    each=move || edit_rules.get()
                                    key=|r| format!("{}|{}|{}", r.id, r.enabled, r.text)
                                    children=move |rule: TransformRule| {
                                        let rid_toggle = rule.id.clone();
                                        let rid_del = rule.id.clone();
                                        let is_builtin = rule.is_builtin;
                                        view! {
                                            <div class="rule-row">
                                                <label style="display:flex;align-items:flex-start;gap:8px;font-size:0.83rem;cursor:pointer;flex:1;">
                                                    <input
                                                        type="checkbox"
                                                        prop:checked=rule.enabled
                                                        on:change=move |ev| {
                                                            let checked = event_target_checked(&ev);
                                                            set_edit_rules.update(|list| {
                                                                if let Some(item) = list.iter_mut().find(|r| r.id == rid_toggle) {
                                                                    item.enabled = checked;
                                                                }
                                                            });
                                                        }
                                                    />
                                                    <span>{rule.text.clone()}</span>
                                                </label>
                                                {if !is_builtin {
                                                    view! {
                                                        <button
                                                            class="btn btn-xs btn-ghost"
                                                            aria-label="Remove rule"
                                                            on:click=move |_| {
                                                                let id = rid_del.clone();
                                                                set_edit_rules.update(|list| list.retain(|r| r.id != id));
                                                            }
                                                        >
                                                            <IconTrash size=12 />
                                                        </button>
                                                    }.into_any()
                                                } else {
                                                    view! { <span></span> }.into_any()
                                                }}
                                            </div>
                                        }
                                    }
                                />
                                <div style="display:flex;gap:8px;">
                                    <input
                                        class="input"
                                        placeholder="Add a custom rule (e.g. Use bullet points for action items)…"
                                        prop:value=new_rule_text
                                        on:input=move |ev| set_new_rule_text.set(event_target_value(&ev))
                                    />
                                    <button
                                        class="btn btn-sm"
                                        on:click=move |_| {
                                            let txt = new_rule_text.get().trim().to_string();
                                            if txt.is_empty() { return; }
                                            set_edit_rules.update(|list| {
                                                list.push(TransformRule {
                                                    id: uuid::Uuid::new_v4().to_string(),
                                                    text: txt,
                                                    enabled: true,
                                                    is_builtin: false,
                                                });
                                            });
                                            set_new_rule_text.set(String::new());
                                        }
                                    >
                                        "Add Rule"
                                    </button>
                                </div>
                            </div>

                            // Writing Samples Manager (max 5, 50-500 words indicator)
                            <div style="display:flex;flex-direction:column;gap:8px;">
                                <div style="display:flex;justify-content:space-between;align-items:center;">
                                    <span class="section-eyebrow">
                                        {move || format!("Writing Samples ({}/{MAX_WRITING_SAMPLES})", edit_samples.get().len())}
                                    </span>
                                    <span style="font-size:0.74rem;color:var(--ink-muted);">"Recommended: 50–500 words each"</span>
                                </div>
                                <For
                                    each={move || {
                                        let rows: Vec<(usize, String)> = edit_samples
                                            .get()
                                            .into_iter()
                                            .enumerate()
                                            .collect();
                                        rows
                                    }}
                                    key={|(i, s): &(usize, String)| {
                                        let head: String = s.chars().take(16).collect();
                                        format!("{i}|{}|{head}", s.len())
                                    }}
                                    children=move |(idx, sample)| {
                                        let wc = count_words(&sample);
                                        let ok = (50..=500).contains(&wc);
                                        view! {
                                            <div class="sample-card">
                                                <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;">
                                                    <span class=if ok { "sample-counter ok" } else { "sample-counter warn" }>
                                                        {format!("Sample {} · {wc} words{}", idx + 1, if ok { " ✓" } else { " (aim 50–500)" })}
                                                    </span>
                                                    <button
                                                        class="btn btn-xs btn-ghost"
                                                        on:click=move |_| {
                                                            set_edit_samples.update(|list| {
                                                                if idx < list.len() {
                                                                    list.remove(idx);
                                                                }
                                                            });
                                                        }
                                                    >
                                                        <IconTrash size=12 />
                                                    </button>
                                                </div>
                                                <div style="font-size:0.81rem;color:var(--ink-secondary);line-height:1.4;white-space:pre-wrap;">
                                                    {sample}
                                                </div>
                                            </div>
                                        }
                                    }
                                />
                                <Show when=move || edit_samples.get().len() < MAX_WRITING_SAMPLES>
                                    <div style="display:flex;flex-direction:column;gap:6px;">
                                        <textarea
                                            class="textarea"
                                            rows="3"
                                            placeholder="Paste an example paragraph written in your preferred voice…"
                                            prop:value=new_sample_text
                                            on:input=move |ev| set_new_sample_text.set(event_target_value(&ev))
                                        />
                                        <div style="display:flex;justify-content:space-between;align-items:center;">
                                            <span class=move || {
                                                let wc = count_words(&new_sample_text.get());
                                                if wc == 0 {
                                                    "sample-counter"
                                                } else if (50..=500).contains(&wc) {
                                                    "sample-counter ok"
                                                } else {
                                                    "sample-counter warn"
                                                }
                                            }>
                                                {move || format!("{} words (50–500 target)", count_words(&new_sample_text.get()))}
                                            </span>
                                            <button
                                                class="btn btn-sm"
                                                on:click=move |_| {
                                                    let txt = new_sample_text.get().trim().to_string();
                                                    if txt.is_empty() { return; }
                                                    set_edit_samples.update(|list| {
                                                        if list.len() < MAX_WRITING_SAMPLES {
                                                            list.push(txt);
                                                        }
                                                    });
                                                    set_new_sample_text.set(String::new());
                                                }
                                            >
                                                "Add Sample"
                                            </button>
                                        </div>
                                    </div>
                                </Show>
                            </div>

                            // Per-category Auto-Apply checkboxes
                            <div style="display:flex;flex-direction:column;gap:8px;">
                                <span class="section-eyebrow">"Auto-apply in app categories"</span>
                                <div class="grid-2" style="gap:8px;">
                                    {all_app_categories().into_iter().map(|cat| {
                                        view! {
                                            <label class="rule-row" style="cursor:pointer;justify-content:flex-start;">
                                                <input
                                                    type="checkbox"
                                                    prop:checked=move || edit_categories.get().contains(&cat)
                                                    on:change=move |ev| {
                                                        let checked = event_target_checked(&ev);
                                                        set_edit_categories.update(|list| {
                                                            if checked {
                                                                if !list.contains(&cat) {
                                                                    list.push(cat);
                                                                }
                                                            } else {
                                                                list.retain(|c| *c != cat);
                                                            }
                                                        });
                                                    }
                                                />
                                                <span style="font-size:0.83rem;">{category_label(cat)}</span>
                                            </label>
                                        }
                                    }).collect_view()}
                                </div>
                            </div>
                        </div>

                        <div class="modal-foot">
                            <div>
                                <Show when=move || !editing_is_new.get() && !editing_is_builtin.get()>
                                    <button
                                        class="btn btn-sm btn-danger"
                                        on:click=move |_| {
                                            let id = edit_id.get();
                                            let mut p = state.get().prefs;
                                            p.transform_cards.retain(|c| c.id != id);
                                            if p.auto_apply_transform_id.as_deref() == Some(id.as_str()) {
                                                p.auto_apply_transform_id = None;
                                            }
                                            save_prefs(p);
                                            set_drawer_open.set(false);
                                        }
                                    >
                                        <IconTrash size=13 />
                                        "Delete"
                                    </button>
                                </Show>
                            </div>
                            <div style="display:flex;gap:8px;">
                                <button class="btn btn-sm btn-ghost" on:click=move |_| set_drawer_open.set(false)>
                                    "Cancel"
                                </button>
                                <button
                                    class="btn btn-sm btn-teal"
                                    on:click=move |_| {
                                        let name = edit_name.get().trim().to_string();
                                        let prompt = edit_prompt.get().trim().to_string();
                                        if name.is_empty() || prompt.is_empty() {
                                            set_drawer_error.set(Some("Name and instruction prompt are required.".to_string()));
                                            return;
                                        }
                                        let sc_raw = edit_shortcut.get().trim().to_string();
                                        let shortcut = if sc_raw.is_empty() { None } else { Some(sc_raw) };
                                        let card = TransformCard {
                                            id: edit_id.get(),
                                            name,
                                            prompt,
                                            shortcut,
                                            writing_samples: edit_samples.get(),
                                            is_builtin: editing_is_builtin.get(),
                                            enabled: edit_enabled.get(),
                                            rules: edit_rules.get(),
                                            auto_apply_categories: edit_categories.get(),
                                        };
                                        let mut p = state.get().prefs;
                                        if editing_is_new.get() {
                                            if let Err(e) = p.add_custom_transform(card) {
                                                set_drawer_error.set(Some(e.to_string()));
                                                return;
                                            }
                                        } else if let Some(slot) = p.transform_cards.iter_mut().find(|c| c.id == card.id) {
                                            *slot = card;
                                        }
                                        save_prefs(p);
                                        set_drawer_open.set(false);
                                    }
                                >
                                    "Save Transform"
                                </button>
                            </div>
                        </div>
                    </div>
                </div>
            </Show>
        </div>
    }
}
