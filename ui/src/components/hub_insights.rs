use crate::components::icons::{IconClose, IconDownload};
use crate::tauri_bridge;
use leptos::prelude::*;
use local_flow_core::{AppCategory, HeatmapDay, SharedAppState, UsageStats, UserPrefs};
use serde::Serialize;

#[derive(Serialize)]
struct StatsRangeArg {
    range: String,
}

#[derive(Serialize)]
struct UpdatePrefsArg {
    prefs: UserPrefs,
}

fn format_compact(n: i64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 10_000 {
        format!("{}k", n / 1_000)
    } else if n >= 1_000 {
        let k = n as f64 / 1_000.0;
        if (k * 10.0).fract() == 0.0 {
            format!("{:.0}k", k)
        } else {
            format!("{:.1}k", k)
        }
    } else {
        n.to_string()
    }
}

fn words_analogy(words: i64) -> &'static str {
    if words == 0 {
        "Start speaking to build your flow"
    } else if words < 150 {
        "About a sticky note"
    } else if words < 600 {
        "About a crisp email thread"
    } else if words < 1_800 {
        "About a full blog post"
    } else if words < 5_000 {
        "About a book chapter"
    } else if words < 25_000 {
        "About a short novella"
    } else if words < 60_000 {
        "About a paperback book"
    } else {
        "A full-length novel!"
    }
}

fn notetaker_analogy(mins: f64) -> &'static str {
    if mins <= 0.1 {
        "Record or drop a meeting to track"
    } else if mins < 30.0 {
        "About a quick stand-up"
    } else if mins < 120.0 {
        "About a feature-length talk"
    } else if mins < 600.0 {
        "About a workshop series"
    } else {
        "A full conference worth of notes"
    }
}

fn format_notetaker_duration(mins: f64) -> String {
    if mins < 60.0 {
        format!("{}m", mins.round() as u64)
    } else {
        let hrs = mins / 60.0;
        if hrs >= 10.0 {
            format!("{:.0}h", hrs)
        } else {
            format!("{:.1}h", hrs)
        }
    }
}

fn category_name(cat: AppCategory) -> &'static str {
    match cat {
        AppCategory::PersonalMessaging => "Personal messages",
        AppCategory::WorkMessaging => "Work messages",
        AppCategory::Email => "Email",
        AppCategory::Ai => "AI Assistants",
        AppCategory::Document => "Documents",
        AppCategory::Other => "Other",
    }
}

fn normalize_lang_label(code: &str) -> &'static str {
    let low = code.trim().to_ascii_lowercase();
    if low.contains("mix") || (low.contains("bn") && low.contains("en")) || low == "auto" {
        "Mixed"
    } else if low.starts_with("bn") || low.contains("bangla") || low.contains("bengali") {
        "বাংলা"
    } else if low.starts_with("en") || low.contains("eng") {
        "EN"
    } else {
        "EN"
    }
}

fn encode_svg_data_uri(svg: &str) -> String {
    let mut out = String::with_capacity(svg.len() + 64);
    out.push_str("data:image/svg+xml;charset=utf-8,");
    for b in svg.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// Pure aggregate SVG share card — strictly excludes transcripts, meetings, or names.
fn build_share_card_svg(stats: &UsageStats, range_label: &str, baseline_wpm: u32) -> String {
    let wpm = stats.average_wpm.max(0);
    let base = baseline_wpm.max(1) as f64;
    let ratio = wpm as f64 / base;
    let ratio_txt = if wpm > 0 {
        format!("{ratio:.1}x faster than typing ({baseline_wpm} WPM)")
    } else {
        format!("Baseline typing: {baseline_wpm} WPM")
    };
    let words = format_compact(stats.total_words);
    let streak = stats.day_streak.max(0);
    let longest = stats.longest_streak.max(streak as u32);
    let hrs = format_notetaker_duration(stats.meeting_minutes_total);

    let mut dots_svg = String::new();
    let total_cells = 84usize;
    let offset = total_cells.saturating_sub(stats.heatmap_days.len());
    for idx in 0..total_cells {
        let level = if idx >= offset {
            stats
                .heatmap_days
                .get(idx - offset)
                .map(|d| d.level.min(4))
                .unwrap_or(0)
        } else {
            0
        };
        let fill = match level {
            0 => "#262626",
            1 => "#1e5f58",
            2 => "#2c8c7f",
            3 => "#5ec4b3",
            _ => "#b2ebe0",
        };
        let col = idx / 7;
        let row = idx % 7;
        let cx = 42 + col * 19;
        let cy = 194 + row * 18;
        dots_svg.push_str(&format!(
            r#"<circle cx="{cx}" cy="{cy}" r="6" fill="{fill}" />"#
        ));
    }

    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="640" height="360" viewBox="0 0 640 360">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#141414" />
      <stop offset="100%" stop-color="#0b241f" />
    </linearGradient>
    <linearGradient id="speed" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#0d4a3d" />
      <stop offset="100%" stop-color="#062c24" />
    </linearGradient>
  </defs>
  <rect x="0" y="0" width="640" height="360" rx="20" fill="url(#bg)" stroke="#2b3a36" />
  <text x="36" y="46" font-family="Georgia, serif" font-size="24" fill="#f3f2ee">Local Flow · Your Flow ({range_label})</text>
  <text x="36" y="68" font-family="sans-serif" font-size="12" fill="#9d9a90">100% private &amp; offline · No transcript content shared</text>

  <rect x="30" y="92" width="256" height="82" rx="14" fill="#1f1f1f" stroke="#2f2f2f" />
  <text x="48" y="116" font-family="sans-serif" font-size="11" fill="#9d9a90" letter-spacing="1">STREAK</text>
  <text x="48" y="154" font-family="Georgia, serif" font-size="34" fill="#f3f2ee">{streak} days</text>
  <text x="172" y="154" font-family="sans-serif" font-size="12" fill="#5ec4b3">Longest: {longest}d</text>

  <rect x="30" y="180" width="256" height="148" rx="14" fill="#1a1a1a" stroke="#2a2a2a" />
  {dots_svg}

  <rect x="302" y="92" width="144" height="112" rx="14" fill="#1f1f1f" stroke="#2f2f2f" />
  <text x="318" y="116" font-family="sans-serif" font-size="11" fill="#9d9a90" letter-spacing="1">WORDS</text>
  <text x="318" y="160" font-family="Georgia, serif" font-size="36" fill="#f3f2ee">{words}</text>
  <text x="318" y="184" font-family="sans-serif" font-size="11" fill="#9d9a90">dictated locally</text>

  <rect x="302" y="216" width="144" height="112" rx="14" fill="#1f1f1f" stroke="#2f2f2f" />
  <text x="318" y="240" font-family="sans-serif" font-size="11" fill="#9d9a90" letter-spacing="1">NOTETAKER</text>
  <text x="318" y="284" font-family="Georgia, serif" font-size="36" fill="#f3f2ee">{hrs}</text>
  <text x="318" y="308" font-family="sans-serif" font-size="11" fill="#9d9a90">notes recorded</text>

  <rect x="462" y="92" width="148" height="236" rx="14" fill="url(#speed)" stroke="#2c8c7f" />
  <text x="480" y="116" font-family="sans-serif" font-size="11" fill="#b2ebe0" letter-spacing="1">SPEED</text>
  <text x="480" y="198" font-family="Georgia, serif" font-size="48" fill="#f6f5f0">{wpm}</text>
  <text x="480" y="220" font-family="sans-serif" font-size="13" fill="#b2ebe0">words / min</text>
  <text x="480" y="274" font-family="sans-serif" font-size="11" fill="#d9f4ee">{ratio_txt}</text>
  <text x="480" y="306" font-family="monospace" font-size="10" fill="#7fc8ba">EN + বাংলা</text>
</svg>"##
    )
}

fn pad_to_84_days(days: &[HeatmapDay]) -> Vec<HeatmapDay> {
    let target = 84usize;
    if days.len() >= target {
        return days[days.len() - target..].to_vec();
    }
    let mut padded = Vec::with_capacity(target);
    let missing = target - days.len();
    for i in 0..missing {
        padded.push(HeatmapDay {
            date: format!("empty-{i}"),
            words: 0,
            level: 0,
        });
    }
    padded.extend(days.iter().cloned());
    padded
}

#[component]
pub fn HubInsightsView(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let (range, set_range) = signal("28d");
    let (range_stats, set_range_stats) = signal::<Option<UsageStats>>(None);
    let (share_open, set_share_open) = signal(false);
    let (editing_baseline, set_editing_baseline) = signal(false);
    let (baseline_draft, set_baseline_draft) = signal(String::from("45"));

    let fetch_range = move |r: &'static str| {
        set_range.set(r);
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(next) = tauri_bridge::invoke::<_, UsageStats>(
                "get_usage_stats_range",
                &StatsRangeArg {
                    range: r.to_string(),
                },
            )
            .await
            {
                set_range_stats.set(Some(next));
            }
        });
    };

    Effect::new(move |_| {
        let r = range.get();
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(next) = tauri_bridge::invoke::<_, UsageStats>(
                "get_usage_stats_range",
                &StatsRangeArg {
                    range: r.to_string(),
                },
            )
            .await
            {
                set_range_stats.set(Some(next));
            }
        });
    });

    let active_stats = move || {
        let base = state.get().stats;
        range_stats.get().unwrap_or(base)
    };

    let baseline_wpm = move || {
        let p_wpm = state.get().prefs.typing_baseline_wpm;
        let s_wpm = active_stats().typing_baseline_wpm;
        if p_wpm > 0 {
            p_wpm
        } else if s_wpm > 0 {
            s_wpm
        } else {
            45
        }
    };

    let save_baseline = move |_| {
        let parsed = baseline_draft
            .get()
            .trim()
            .parse::<u32>()
            .unwrap_or(45)
            .clamp(10, 200);
        let mut p = state.get().prefs;
        p.typing_baseline_wpm = parsed;
        set_editing_baseline.set(false);
        wasm_bindgen_futures::spawn_local(async move {
            let _ =
                tauri_bridge::invoke::<_, ()>("update_prefs", &UpdatePrefsArg { prefs: p }).await;
            let r = range.get_untracked();
            if let Ok(next) = tauri_bridge::invoke::<_, UsageStats>(
                "get_usage_stats_range",
                &StatsRangeArg {
                    range: r.to_string(),
                },
            )
            .await
            {
                set_range_stats.set(Some(next));
            }
        });
    };

    view! {
        <div class="page-container">
            // Top Header
            <div class="insights-header">
                <div style="display:flex;align-items:baseline;gap:14px;flex-wrap:wrap;">
                    <h1 class="display-title">"Insights"</h1>
                    <span class="underline-tab active" style="padding:4px 2px 6px;cursor:default;">
                        "Your Flow"
                    </span>
                </div>
                <div style="display:flex;align-items:center;gap:10px;">
                    <div class="segmented" role="group" aria-label="Insights date range">
                        <button
                            class=move || if range.get() == "28d" { "seg-btn active" } else { "seg-btn" }
                            on:click=move |_| fetch_range("28d")
                        >"28d"</button>
                        <button
                            class=move || if range.get() == "90d" { "seg-btn active" } else { "seg-btn" }
                            on:click=move |_| fetch_range("90d")
                        >"90d"</button>
                    </div>
                    <button
                        class="share-circle-btn"
                        title="Open private SVG Share Card"
                        aria-label="Share insights card"
                        on:click=move |_| set_share_open.set(true)
                    >
                        "SHARE"
                    </button>
                </div>
            </div>

            // Main Bento Grid
            <div class="insights-bento">
                // Streak + 12-week teal dot heatmap
                <div class="bento-streak">
                    <div style="display:flex;justify-content:space-between;align-items:flex-start;gap:10px;flex-wrap:wrap;">
                        <div>
                            <div class="stat-label">"Streak"</div>
                            <div class="stat-value" style="font-size:2.35rem;">
                                {move || {
                                    let d = active_stats().day_streak;
                                    if d == 1 { "1 day".to_string() } else { format!("{d} days") }
                                }}
                            </div>
                        </div>
                        <span class="mono-badge" style="color:var(--accent-teal-glow);border-color:color-mix(in srgb, var(--accent-teal-glow) 35%, transparent);">
                            {move || {
                                let s = active_stats();
                                let longest = s.longest_streak.max(s.day_streak.max(0) as u32);
                                format!("Longest: {longest} days")
                            }}
                        </span>
                    </div>

                    <div class="heatmap-dots-wrap">
                        <div class="heatmap-dots-grid" aria-label="12-week activity heatmap">
                            <For
                                each=move || pad_to_84_days(&active_stats().heatmap_days)
                                key=|d| format!("{}|{}|{}", d.date, d.words, d.level)
                                children=|day| {
                                    let lvl = day.level.min(4);
                                    let cls = format!("heatmap-dot dot-{lvl}");
                                    let tip = if day.date.starts_with("empty-") {
                                        "No activity".to_string()
                                    } else {
                                        format!("{}: {} words", day.date, day.words)
                                    };
                                    view! { <div class=cls title=tip></div> }
                                }
                            />
                        </div>
                        <div style="display:flex;justify-content:space-between;align-items:center;font-size:0.72rem;color:var(--ink-muted);">
                            <span>"12 weeks"</span>
                            <span style="display:inline-flex;align-items:center;gap:4px;">
                                "Less"
                                <span style="width:9px;height:9px;border-radius:50%;background:var(--heat-0);display:inline-block;"></span>
                                <span style="width:9px;height:9px;border-radius:50%;background:var(--heat-1);display:inline-block;"></span>
                                <span style="width:9px;height:9px;border-radius:50%;background:var(--heat-2);display:inline-block;"></span>
                                <span style="width:9px;height:9px;border-radius:50%;background:var(--heat-3);display:inline-block;"></span>
                                <span style="width:9px;height:9px;border-radius:50%;background:var(--heat-4);display:inline-block;"></span>
                                "More"
                            </span>
                        </div>
                    </div>
                </div>

                // Middle stacked cards: Words dictated + Hours using Notetaker
                <div class="bento-stack">
                    <div class="bento-stat-card">
                        <div class="stat-label">"Words dictated"</div>
                        <div class="stat-value" style="font-size:2.4rem;">
                            {move || format_compact(active_stats().total_words)}
                        </div>
                        <div style="font-size:0.81rem;color:var(--ink-muted);">
                            {move || words_analogy(active_stats().total_words)}
                        </div>
                    </div>

                    <div class="bento-stat-card">
                        <div class="stat-label">"Hours using Notetaker"</div>
                        <div class="stat-value" style="font-size:2.4rem;">
                            {move || format_notetaker_duration(active_stats().meeting_minutes_total)}
                        </div>
                        <div style="font-size:0.81rem;color:var(--ink-muted);">
                            {move || notetaker_analogy(active_stats().meeting_minutes_total)}
                        </div>
                    </div>
                </div>

                // Tall forest-green Dictation speed card with SVG semi-circular gauge
                <div class="bento-speed">
                    <div style="display:flex;justify-content:space-between;align-items:center;">
                        <span class="stat-label" style="color:rgba(246,245,240,0.78);">"Dictation speed"</span>
                        <span style="font-family:var(--font-mono);font-size:0.7rem;color:#b2ebe0;">
                            {move || format!("{} fixes", active_stats().total_fixes_made)}
                        </span>
                    </div>

                    {move || {
                        let wpm = active_stats().average_wpm.max(0);
                        let base = baseline_wpm().max(1);
                        let max_gauge = 220.0_f64;
                        let frac = (wpm as f64 / max_gauge).clamp(0.0, 1.0);
                        // Semi-circle radius 76 => arc length pi * 76 ≈ 238.76
                        let arc_len = std::f64::consts::PI * 76.0;
                        let dash = frac * arc_len;
                        let ratio = wpm as f64 / base as f64;
                        let ratio_text = if wpm > 0 {
                            format!("{ratio:.1}x faster than typing")
                        } else {
                            "Dictate to measure WPM".to_string()
                        };
                        view! {
                            <div class="wpm-gauge-wrap">
                                <svg width="188" height="108" viewBox="0 0 188 108" aria-label="WPM gauge">
                                    <path
                                        d="M 18 96 A 76 76 0 0 1 170 96"
                                        fill="none"
                                        stroke="rgba(255,255,255,0.14)"
                                        stroke-width="14"
                                        stroke-linecap="round"
                                    />
                                    <path
                                        d="M 18 96 A 76 76 0 0 1 170 96"
                                        fill="none"
                                        stroke="#5ec4b3"
                                        stroke-width="14"
                                        stroke-linecap="round"
                                        stroke-dasharray=format!("{dash:.1} {arc_len:.1}")
                                    />
                                </svg>
                                <div class="wpm-gauge-val">{wpm}</div>
                                <div class="wpm-gauge-sub">"words / min"</div>
                                <div style="margin-top:8px;font-size:0.82rem;font-weight:600;color:#b2ebe0;text-align:center;">
                                    {ratio_text}
                                </div>
                            </div>
                        }
                    }}

                    <div style="padding-top:10px;border-top:1px solid rgba(255,255,255,0.12);display:flex;flex-direction:column;gap:6px;">
                        <Show
                            when=move || editing_baseline.get()
                            fallback=move || view! {
                                <div style="display:flex;justify-content:space-between;align-items:center;font-size:0.78rem;color:rgba(246,245,240,0.8);">
                                    <span>{move || format!("vs {} WPM typing", baseline_wpm())}</span>
                                    <button
                                        class="btn btn-xs"
                                        style="background:rgba(255,255,255,0.1);color:#f6f5f0;border-color:rgba(255,255,255,0.18);"
                                        on:click=move |_| {
                                            set_baseline_draft.set(baseline_wpm().to_string());
                                            set_editing_baseline.set(true);
                                        }
                                    >
                                        "Edit"
                                    </button>
                                </div>
                            }
                        >
                            <div style="display:flex;gap:6px;align-items:center;">
                                <input
                                    class="input"
                                    type="number"
                                    min="10"
                                    max="200"
                                    style="padding:4px 8px;font-size:0.8rem;background:rgba(0,0,0,0.3);color:#f6f5f0;border-color:rgba(255,255,255,0.2);"
                                    prop:value=baseline_draft
                                    on:input=move |ev| set_baseline_draft.set(event_target_value(&ev))
                                />
                                <button class="btn btn-xs btn-lilac" on:click=save_baseline>"Save"</button>
                            </div>
                        </Show>
                    </div>
                </div>
            </div>

            // Lower Bento Row: Language Breakdown / Apps by Category / Voice Profile Milestones
            <div class="bento-lower">
                // Language Breakdown (বাংলা / EN / Mixed)
                <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                    <div class="stat-label">"Language breakdown"</div>
                    {move || {
                        let s = active_stats();
                        let mut bn_words = 0i64;
                        let mut en_words = 0i64;
                        let mut mixed_words = 0i64;
                        for item in &s.language_breakdown {
                            match normalize_lang_label(&item.language) {
                                "বাংলা" => bn_words += item.words,
                                "Mixed" => mixed_words += item.words,
                                _ => en_words += item.words,
                            }
                        }
                        let total = (bn_words + en_words + mixed_words).max(1);
                        let rows = [
                            ("বাংলা", bn_words, "#5ec4b3"),
                            ("EN", en_words, "#2c8c7f"),
                            ("Mixed", mixed_words, "#d8b4fe"),
                        ];
                        if bn_words + en_words + mixed_words == 0 {
                            view! {
                                <div style="font-size:0.84rem;color:var(--ink-muted);line-height:1.5;">
                                    "Dictate in English, বাংলা, or mixed Banglish to see your real language split."
                                </div>
                            }.into_any()
                        } else {
                            view! {
                                <div style="display:flex;flex-direction:column;gap:10px;">
                                    {rows.into_iter().map(|(label, words, color)| {
                                        let pct = ((words as f64 / total as f64) * 100.0).round() as u32;
                                        view! {
                                            <div class="metric-bar-row">
                                                <div class="metric-bar-head">
                                                    <span style="font-weight:600;">{label}</span>
                                                    <span class="mono-badge">{format!("{pct}% · {}w", format_compact(words))}</span>
                                                </div>
                                                <div class="metric-bar-track">
                                                    <div
                                                        class="metric-bar-fill"
                                                        style=format!("width:{pct}%;background:{color};")
                                                    ></div>
                                                </div>
                                            </div>
                                        }
                                    }).collect_view()}
                                </div>
                            }.into_any()
                        }
                    }}
                </div>

                // Apps by Category
                <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                    <div class="stat-label">"Apps by category"</div>
                    {move || {
                        let s = active_stats();
                        if !s.apps_by_category.is_empty() {
                            let max_w = s.apps_by_category.iter().map(|a| a.words).max().unwrap_or(1).max(1);
                            view! {
                                <div style="display:flex;flex-direction:column;gap:10px;">
                                    <For
                                        each=move || active_stats().apps_by_category
                                        key=|a| format!("{:?}|{}|{}", a.category, a.words, a.dictations)
                                        children=move |item| {
                                            let pct = ((item.words as f64 / max_w as f64) * 100.0).round() as u32;
                                            view! {
                                                <div class="metric-bar-row">
                                                    <div class="metric-bar-head">
                                                        <span style="font-weight:600;">{category_name(item.category)}</span>
                                                        <span class="mono-badge">{format!("{}w", format_compact(item.words))}</span>
                                                    </div>
                                                    <div class="metric-bar-track">
                                                        <div class="metric-bar-fill" style=format!("width:{pct}%;")></div>
                                                    </div>
                                                </div>
                                            }
                                        }
                                    />
                                </div>
                            }.into_any()
                        } else if !s.top_apps.is_empty() {
                            let max_w = s.top_apps.iter().map(|(_, w)| *w).max().unwrap_or(1).max(1);
                            view! {
                                <div style="display:flex;flex-direction:column;gap:10px;">
                                    <For
                                        each=move || active_stats().top_apps
                                        key=|(name, words)| format!("{name}|{words}")
                                        children=move |(name, words)| {
                                            let pct = ((words as f64 / max_w as f64) * 100.0).round() as u32;
                                            view! {
                                                <div class="metric-bar-row">
                                                    <div class="metric-bar-head">
                                                        <span style="font-weight:600;">{name}</span>
                                                        <span class="mono-badge">{format!("{}w", format_compact(words))}</span>
                                                    </div>
                                                    <div class="metric-bar-track">
                                                        <div class="metric-bar-fill" style=format!("width:{pct}%;")></div>
                                                    </div>
                                                </div>
                                            }
                                        }
                                    />
                                </div>
                            }.into_any()
                        } else {
                            view! {
                                <div style="font-size:0.84rem;color:var(--ink-muted);line-height:1.5;">
                                    "Dictate in any desktop or Android app to see your category breakdown."
                                </div>
                            }.into_any()
                        }
                    }}
                </div>

                // Voice Profile Milestone Progress (2k → 662k)
                <div class="card voice-profile-card">
                    <div style="display:flex;justify-content:space-between;align-items:center;">
                        <span class="stat-label">"Voice Profile"</span>
                        <span class="sparkle-badge">
                            {move || format!("{}w", format_compact(active_stats().total_words))}
                        </span>
                    </div>
                    {move || {
                        let s = active_stats();
                        let cur = s.total_words.max(0) as u64;
                        let start_ms = s.voice_profile_milestone;
                        let next_ms = if s.voice_profile_next_milestone > start_ms {
                            s.voice_profile_next_milestone
                        } else if cur < 2_000 {
                            2_000
                        } else if cur < 10_000 {
                            10_000
                        } else if cur < 50_000 {
                            50_000
                        } else if cur < 200_000 {
                            200_000
                        } else {
                            662_000
                        };
                        let span = (next_ms.saturating_sub(start_ms)).max(1) as f64;
                        let pct = (((cur.saturating_sub(start_ms)) as f64 / span) * 100.0).clamp(0.0, 100.0);
                        let overall_pct = ((cur as f64 / 662_000.0) * 100.0).clamp(2.0, 100.0);
                        view! {
                            <div style="display:flex;flex-direction:column;gap:8px;">
                                <div style="font-family:var(--font-display);font-size:1.38rem;line-height:1.15;">
                                    {format!("Next milestone: {}", format_compact(next_ms as i64))}
                                </div>
                                <div style="font-size:0.8rem;color:var(--ink-muted);">
                                    {format!("{:.0}% to next tier · 100% local adaptation", pct)}
                                </div>
                                <div class="voice-profile-bar" aria-label="Voice profile progress">
                                    <div class="voice-profile-fill" style=format!("width:{overall_pct:.1}%;")></div>
                                </div>
                                <div class="milestone-scale">
                                    <span>"2k"</span>
                                    <span>"10k"</span>
                                    <span>"50k"</span>
                                    <span>"200k"</span>
                                    <span>"662k"</span>
                                </div>
                            </div>
                        }
                    }}
                </div>
            </div>

            // Share SVG Card Modal
            <Show when=move || share_open.get()>
                {move || {
                    let s = active_stats();
                    let svg = build_share_card_svg(&s, range.get(), baseline_wpm());
                    let data_uri = encode_svg_data_uri(&svg);
                    view! {
                        <div class="modal-backdrop" on:click=move |_| set_share_open.set(false)>
                            <div class="modal-card wide" role="dialog" aria-modal="true" aria-label="Share insights SVG card" on:click=move |ev| ev.stop_propagation()>
                                <div class="modal-head">
                                    <div>
                                        <div style="font-weight:600;font-size:1rem;">"Share Your Flow Card"</div>
                                        <div style="font-size:0.79rem;color:var(--ink-muted);">
                                            "Only aggregate stats (streak, words, Notetaker hours, WPM) are included — zero transcripts or meetings."
                                        </div>
                                    </div>
                                    <button class="btn btn-sm btn-ghost" aria-label="Close share dialog" on:click=move |_| set_share_open.set(false)>
                                        <IconClose size=15 />
                                    </button>
                                </div>
                                <div class="modal-body">
                                    <div class="share-modal-preview">
                                        <img
                                            src=data_uri.clone()
                                            alt="Local Flow Insights Share Card"
                                            style="width:100%;display:block;height:auto;"
                                        />
                                    </div>
                                </div>
                                <div class="modal-foot">
                                    <span class="mono-badge">"SVG · 640×360 · Private"</span>
                                    <div style="display:flex;gap:8px;">
                                        <button class="btn btn-sm btn-ghost" on:click=move |_| set_share_open.set(false)>
                                            "Close"
                                        </button>
                                        <a
                                            class="btn btn-sm btn-teal"
                                            style="text-decoration:none;"
                                            download="local-flow-insights.svg"
                                            href=data_uri
                                        >
                                            <IconDownload size=13 />
                                            "Download SVG"
                                        </a>
                                    </div>
                                </div>
                            </div>
                        </div>
                    }
                }}
            </Show>
        </div>
    }
}
