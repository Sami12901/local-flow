use crate::components::brand::{FlowLogoMark, FlowMark};
use crate::components::hub_models::ModelManager;
use crate::components::icons::{IconMic, IconSparkles, IconVideo};
use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{SharedAppState, ShortcutAction, UserPrefs};
use serde::Serialize;

#[derive(Serialize)]
struct UpdatePrefsArg {
    prefs: UserPrefs,
}

fn lang_mode_code(langs: &[String]) -> &'static str {
    let has_bn = langs.iter().any(|l| l.eq_ignore_ascii_case("bn"));
    let has_en = langs.iter().any(|l| l.eq_ignore_ascii_case("en"));
    let has_auto = langs.iter().any(|l| l.eq_ignore_ascii_case("auto"));
    if has_auto || (has_bn && has_en) {
        "auto"
    } else if has_bn {
        "bn"
    } else {
        "en"
    }
}

fn shortcut_hint(prefs: &UserPrefs, action: ShortcutAction, fallback: &str) -> String {
    let raw = prefs
        .shortcuts
        .iter()
        .find(|s| s.action == action)
        .map(|s| s.label.as_str())
        .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("not assigned"))
        .unwrap_or(fallback);
    tauri_bridge::format_hotkey_for_os(raw)
}

#[component]
pub fn OnboardingView(state: ReadSignal<SharedAppState>, on_finish: Callback<()>) -> impl IntoView {
    let (step, set_step) = signal(0u8);
    let (demo_text, set_demo_text) = signal(String::new());
    let (focus_mode, set_focus_mode) = signal("both");

    let finish = move |_| {
        let mut p = state.get().prefs;
        p.onboarding_completed = true;
        wasm_bindgen_futures::spawn_local(async move {
            let _ =
                tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
        });
        on_finish.run(());
    };

    let set_lang_preset = move |mode: &'static str| {
        let mut p = state.get().prefs;
        p.selected_languages = match mode {
            "bn" => vec!["bn".to_string()],
            "auto" => vec!["en".to_string(), "bn".to_string()],
            _ => vec!["en".to_string()],
        };
        wasm_bindgen_futures::spawn_local(async move {
            let _ =
                tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
        });
    };

    let ptt_label =
        move || shortcut_hint(&state.get().prefs, ShortcutAction::PushToTalk, "Ctrl+Win");
    let meeting_label = move || {
        shortcut_hint(
            &state.get().prefs,
            ShortcutAction::OpenMeetingRecorder,
            "Alt+Win+M",
        )
    };
    let ptt_parts = move || {
        ptt_label()
            .split('+')
            .map(|s| s.trim().to_string())
            .collect::<Vec<_>>()
    };

    let step_titles = [
        "1 · Goal, Language & Model",
        "2 · Voice to Text",
        "3 · Video & Meetings",
        "4 · Live Try-Out",
    ];

    view! {
        <div class="page-container" style="max-width:840px;padding:28px 20px 44px;">
            <div style="display:flex;align-items:center;gap:12px;flex-wrap:wrap;">
                <span style="color:var(--accent-teal);display:inline-flex;">
                    <FlowLogoMark size=28 />
                </span>
                <div>
                    <div class="brand-name" style="line-height:1;">"Welcome to Local Flow"</div>
                    <div style="font-size:0.78rem;color:var(--ink-muted);">"Free, local, open-source · বাংলা ও English"</div>
                </div>
                <div style="margin-left:auto;display:flex;align-items:center;gap:8px;">
                    <span class="mono-badge">{move || format!("Step {} / 4", step.get() + 1)}</span>
                    <button class="btn btn-sm btn-ghost" on:click=finish title="Skip walkthrough and go directly to the app">
                        "Skip Guide →"
                    </button>
                </div>
            </div>

            // Stepper navigation bar
            <div style="display:flex;gap:6px;flex-wrap:wrap;" role="tablist" aria-label="Onboarding steps">
                {step_titles.into_iter().enumerate().map(|(idx, lbl)| {
                    let i = idx as u8;
                    view! {
                        <button
                            role="tab"
                            aria-selected=move || if step.get() == i { "true" } else { "false" }
                            class=move || if step.get() == i { "btn btn-sm btn-lilac" } else { "btn btn-sm" }
                            on:click=move |_| set_step.set(i)
                        >
                            {lbl}
                        </button>
                    }
                }).collect_view()}
            </div>

            {move || match step.get() {
                0 => view! {
                    <div style="display:flex;flex-direction:column;gap:14px;">
                        <div class="card motion-hero-card">
                            <div class="motion-stage-box">
                                <div class="motion-orbit-ring"></div>
                                <div class="motion-eq-pill">
                                    <FlowMark size=18 tone="light" />
                                    <span class="motion-wave">
                                        <span></span><span></span><span></span><span></span><span></span><span></span>
                                    </span>
                                    <span style="font-size:0.78rem;font-weight:600;color:#E8D5FF;">"বাংলা + EN Ready"</span>
                                </div>
                            </div>
                            <h1 class="display-title" style="margin-top:6px;">"How will you use " <em>"Local Flow?"</em></h1>
                            <p style="color:var(--ink-muted);line-height:1.55;margin:4px 0 8px;">
                                "Choose your primary workflow and speaking language below. 100% free & offline — no account needed."
                            </p>

                            // Product-aware intro choice
                            <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(180px,1fr));gap:8px;margin-bottom:10px;">
                                {[
                                    ("dictation", "Dictation", "Type with your voice in any app"),
                                    ("notetaker", "Notetaker", "Bot-free meeting & video notes"),
                                    ("both", "Both (Recommended)", "Full Hub, Dictation & Notetaker"),
                                ].into_iter().map(|(id, title, sub)| {
                                    view! {
                                        <button
                                            class=move || if focus_mode.get() == id { "card-stone onboarding-choice active" } else { "card-stone onboarding-choice" }
                                            style=move || {
                                                if focus_mode.get() == id {
                                                    "text-align:left;cursor:pointer;padding:12px;border:1.5px solid var(--accent-teal);display:flex;flex-direction:column;gap:4px;"
                                                } else {
                                                    "text-align:left;cursor:pointer;padding:12px;border:1px solid var(--border-subtle);display:flex;flex-direction:column;gap:4px;"
                                                }
                                            }
                                            on:click=move |_| set_focus_mode.set(id)
                                        >
                                            <div style="display:flex;align-items:center;gap:6px;font-weight:600;font-size:0.9rem;">
                                                {if id == "notetaker" {
                                                    view! { <IconVideo size=14 /> }.into_any()
                                                } else if id == "dictation" {
                                                    view! { <IconMic size=14 /> }.into_any()
                                                } else {
                                                    view! { <IconSparkles size=14 /> }.into_any()
                                                }}
                                                <span>{title}</span>
                                            </div>
                                            <span style="font-size:0.78rem;color:var(--ink-muted);">{sub}</span>
                                        </button>
                                    }
                                }).collect_view()}
                            </div>

                            <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;">
                                <span style="font-size:0.82rem;font-weight:600;color:var(--ink-muted);">"Speaking Language:"</span>
                                <div class="segmented">
                                    <button
                                        class=move || if lang_mode_code(&state.get().prefs.selected_languages) == "en" { "seg-btn active" } else { "seg-btn" }
                                        on:click=move |_| set_lang_preset("en")
                                    >"English (en)"</button>
                                    <button
                                        class=move || if lang_mode_code(&state.get().prefs.selected_languages) == "bn" { "seg-btn active" } else { "seg-btn" }
                                        on:click=move |_| set_lang_preset("bn")
                                    >"বাংলা (bn)"</button>
                                    <button
                                        class=move || if lang_mode_code(&state.get().prefs.selected_languages) == "auto" { "seg-btn active" } else { "seg-btn" }
                                        on:click=move |_| set_lang_preset("auto")
                                    >"Auto (EN + বাংলা)"</button>
                                </div>
                            </div>

                            // Recommend Bangla Whisper Medium Q6_K when Bengali or Auto is selected
                            <Show when=move || matches!(lang_mode_code(&state.get().prefs.selected_languages), "bn" | "auto")>
                                <div style="margin-top:10px;padding:10px 12px;border-radius:10px;border:1px solid rgba(44,140,127,0.4);background:rgba(44,140,127,0.08);font-size:0.84rem;display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;">
                                    <span>
                                        <strong>"Recommended for বাংলা: "</strong>
                                        "Bangla Whisper Medium Q6_K (610 MB · Apache-2.0) — crisp Bengali & Banglish accuracy offline."
                                    </span>
                                    <span class="mono-badge">"Below ↓"</span>
                                </div>
                            </Show>
                        </div>

                        <ModelManager state=state />

                        <div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:10px;">
                            <button class="btn btn-ghost" on:click=finish>"Skip Guide & Open Hub"</button>
                            <button
                                class="btn btn-teal"
                                on:click=move |_| {
                                    if focus_mode.get_untracked() == "notetaker" {
                                        set_step.set(2);
                                    } else {
                                        set_step.set(1);
                                    }
                                }
                            >
                                {move || if focus_mode.get() == "notetaker" {
                                    "Next: Video & Meeting AI →"
                                } else {
                                    "Next: Voice Shortcuts →"
                                }}
                            </button>
                        </div>
                    </div>
                }.into_any(),
                1 => view! {
                    <div class="card" style="display:flex;flex-direction:column;gap:16px;">
                        <div class="motion-stage-box motion-dictate-stage">
                            <div class="motion-kbd-combo">
                                {move || {
                                    let parts = ptt_parts();
                                    let len = parts.len();
                                    parts.into_iter().enumerate().map(|(i, k)| {
                                        let is_last = i + 1 == len;
                                        view! {
                                            <kbd class=if is_last { "motion-key motion-key-accent" } else { "motion-key" }>{k}</kbd>
                                            {if !is_last { view! { <span>"+"</span> }.into_any() } else { view! { <span></span> }.into_any() }}
                                        }
                                    }).collect_view()
                                }}
                            </div>
                            <div class="motion-arrow">"→"</div>
                            <div class="motion-eq-pill">
                                <span class="motion-rec-dot"></span>
                                <span class="motion-wave">
                                    <span></span><span></span><span></span><span></span><span></span>
                                </span>
                            </div>
                            <div class="motion-arrow">"→"</div>
                            <div class="motion-typed-card">
                                <span class="motion-typed-line">"\"হ্যালো, আজকে afternoon-এ meeting আছে।\""</span>
                            </div>
                        </div>

                        <h2 class="display-title" style="font-size:1.7rem;margin:0;">"Type anywhere with " <em>"your Voice"</em></h2>
                        <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:10px;">
                            <div class="history-row" style="flex-direction:column;gap:4px;">
                                <span class="mono-badge">{move || format!("Hold {}", ptt_label())}</span>
                                <div style="font-weight:600;margin-top:4px;">"Push-to-Talk (PC)"</div>
                                <div style="font-size:0.82rem;color:var(--ink-muted);">"Click any text box, hold keys while speaking, release to paste automatically."</div>
                            </div>
                            <div class="history-row" style="flex-direction:column;gap:4px;">
                                <span class="mono-badge">{move || format!("Double-tap {}", ptt_label())}</span>
                                <div style="font-weight:600;margin-top:4px;">"Hands-Free Lock"</div>
                                <div style="font-size:0.82rem;color:var(--ink-muted);">"Tap twice to speak long thoughts without holding keys."</div>
                            </div>
                            <div class="history-row" style="flex-direction:column;gap:4px;">
                                <span class="mono-badge">"Tap Logo / Bubble"</span>
                                <div style="font-weight:600;margin-top:4px;">"Android Mobile Mode"</div>
                                <div style="font-size:0.82rem;color:var(--ink-muted);">"Tap the glowing voice orb or floating bubble anytime to record & copy."</div>
                            </div>
                        </div>

                        <div style="display:flex;justify-content:space-between;flex-wrap:wrap;gap:8px;">
                            <div style="display:flex;gap:8px;">
                                <button class="btn" on:click=move |_| set_step.set(0)>"← Back"</button>
                                <button class="btn btn-ghost" on:click=finish>"Skip"</button>
                            </div>
                            <button class="btn btn-teal" on:click=move |_| set_step.set(2)>"Next: Video & Meeting AI →"</button>
                        </div>
                    </div>
                }.into_any(),
                2 => view! {
                    <div class="card" style="display:flex;flex-direction:column;gap:16px;">
                        <div class="motion-stage-box motion-video-stage">
                            <div class="motion-video-chip">
                                <IconVideo size=18 />
                                <span>"lecture.mp4 / Call"</span>
                            </div>
                            <div class="motion-arrow">"→"</div>
                            <div class="motion-summary-mini">
                                <div class="motion-bar" style="width:82%;"></div>
                                <div class="motion-bar" style="width:65%;"></div>
                                <div class="motion-bar motion-bar-accent" style="width:74%;"></div>
                            </div>
                        </div>

                        <h2 class="display-title" style="font-size:1.7rem;margin:0;">"Turn Videos & Meetings into " <em>"Smart Notes"</em></h2>
                        <div style="display:flex;flex-direction:column;gap:8px;">
                            <div class="history-row">
                                <div>
                                    <div style="font-weight:600;">"1. Drop any Video/Audio or Record Live"</div>
                                    <div style="font-size:0.82rem;color:var(--ink-muted);">{move || format!("Press {} or open Notetaker to capture system sound + mic, or drop MP4/MKV/MP3 files.", meeting_label())}</div>
                                </div>
                                <span class="mono-badge">"No Bot Needed"</span>
                            </div>
                            <div class="history-row">
                                <div>
                                    <div style="font-weight:600;">"2. Structured Decisions & Action Items"</div>
                                    <div style="font-size:0.82rem;color:var(--ink-muted);">"Generate Decisions Made, Discussion, Chapters, & Action Items using local GGUF, Ollama, Gemini/Claude/Groq, or offline extractive AI."</div>
                                </div>
                                <span class="mono-badge"><IconSparkles size=12 />" Map-Reduce"</span>
                            </div>
                        </div>

                        <div style="display:flex;justify-content:space-between;flex-wrap:wrap;gap:8px;">
                            <div style="display:flex;gap:8px;">
                                <button class="btn" on:click=move |_| set_step.set(1)>"← Back"</button>
                                <button class="btn btn-ghost" on:click=finish>"Skip"</button>
                            </div>
                            <button class="btn btn-teal" on:click=move |_| set_step.set(3)>"Next: Practice Live →"</button>
                        </div>
                    </div>
                }.into_any(),
                _ => view! {
                    <div class="card" style="display:flex;flex-direction:column;gap:14px;">
                        <h2 class="display-title" style="font-size:1.7rem;margin:0;">"Try speaking " <em>"right here"</em></h2>
                        <p style="color:var(--ink-muted);margin:0;">
                            {move || format!("Click inside the box below, hold {} (on PC) and say a sentence in English or বাংলা, then release — or jump straight into Local Flow Hub.", ptt_label())}
                        </p>
                        <textarea
                            class="textarea"
                            rows="4"
                            placeholder=move || format!("Click here, hold {}, speak (e.g. 'হ্যালো, আজকে আমাদের প্রজেক্ট রিভিউ।'), and release…", ptt_label())
                            prop:value=demo_text
                            on:input=move |ev| set_demo_text.set(event_target_value(&ev))
                        />
                        <div style="display:flex;justify-content:space-between;flex-wrap:wrap;gap:8px;">
                            <button class="btn" on:click=move |_| set_step.set(2)>"← Back"</button>
                            <button class="btn btn-lilac" on:click=finish>"Enter Local Flow Hub ✓"</button>
                        </div>
                    </div>
                }.into_any(),
            }}
        </div>
    }
}
