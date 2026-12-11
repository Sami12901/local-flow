use leptos::prelude::*;
use local_flow_core::SharedAppState;

#[component]
pub fn HubInsightsView(state: ReadSignal<SharedAppState>) -> impl IntoView {
    let stats = move || state.get().stats;

    view! {
        <div class="page-container">
            <div>
                <h1 class="display-title">"Your " <em>"Usage"</em></h1>
                <p style="margin:4px 0 0;color:var(--ink-muted);font-size:0.92rem;">
                    "Track your speaking velocity, AI fixes, top apps, and 28-day dictation streak."
                </p>
            </div>

            <div class="grid-4">
                <div class="card-teal">
                    <div class="stat-label">"Words per minute"</div>
                    <div class="stat-value">{move || stats().average_wpm}</div>
                </div>
                <div class="card">
                    <div class="stat-label">"Fixes made by Flow"</div>
                    <div class="stat-value">{move || stats().total_fixes_made}</div>
                </div>
                <div class="card">
                    <div class="stat-label">"Total words dictated"</div>
                    <div class="stat-value">{move || stats().total_words}</div>
                </div>
                <div class="card">
                    <div class="stat-label">"Week / Day Streak"</div>
                    <div class="stat-value">{move || format!("{}w · {}d", stats().week_streak, stats().day_streak)}</div>
                </div>
            </div>

            <div class="grid-2">
                <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                    <div style="display:flex;justify-content:space-between;align-items:center;">
                        <span style="font-weight:600;">"4-Week Activity Grid (Sun–Sat)"</span>
                        <span style="font-size:0.78rem;color:var(--ink-muted);">"0 · 1–249 · 250–499 · 500–749 · 750+"</span>
                    </div>
                    <div style="display:grid;grid-template-columns:repeat(7,1fr);gap:6px;text-align:center;font-size:0.74rem;color:var(--ink-muted);font-weight:600;">
                        <span>"Sun"</span><span>"Mon"</span><span>"Tue"</span><span>"Wed"</span><span>"Thu"</span><span>"Fri"</span><span>"Sat"</span>
                    </div>
                    <div class="heatmap-grid">
                        <For
                            each=move || stats().heatmap_days
                            key=|d| d.date.clone()
                            children=|day| {
                                let cls = format!("heat-cell heat-{}", day.level);
                                let tip = format!("{}: {} words", day.date, day.words);
                                view! {
                                    <div class=cls title=tip>
                                        {if day.words > 0 { day.words.to_string() } else { String::new() }}
                                    </div>
                                }
                            }
                        />
                    </div>
                </div>

                <div class="card" style="display:flex;flex-direction:column;gap:12px;">
                    <div style="font-weight:600;">"Top Dictation Apps"</div>
                    <Show
                        when=move || !stats().top_apps.is_empty()
                        fallback=|| view! {
                            <div style="color:var(--ink-muted);font-size:0.9rem;">
                                "Dictate in any desktop or Android app to see your app breakdown."
                            </div>
                        }
                    >
                        <For
                            each=move || stats().top_apps
                            key=|(name, _)| name.clone()
                            children=|(name, words)| view! {
                                <div class="history-row" style="padding:10px 14px;">
                                    <span style="font-weight:600;">{name}</span>
                                    <span class="mono-badge">{format!("{words} words")}</span>
                                </div>
                            }
                        />
                    </Show>
                </div>
            </div>
        </div>
    }
}
