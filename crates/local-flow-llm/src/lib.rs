pub mod bangla;

use chrono::{
    DateTime, Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc, Weekday,
};
use local_flow_core::{
    ActiveWindowContext, CleanupLevel, DictionaryEntry, FlowStyle, LlmProviderConfig,
    LocalFlowError, Result, StyleTab, TodoItem, TranscriptSegment, TranslationDirection,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock, RwLock};
use std::time::Duration;

static DEFAULT_MODELS_DIR: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

/// Shared pooled HTTP client for all LLM, Ollama, BYOK, embedding, and runtime bootstrap requests.
/// Callers set per-request timeouts via `.timeout(...)`.
static HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .pool_max_idle_per_host(8)
        .timeout(Duration::from_secs(120))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
});

/// Register the application models directory once at startup so `LocalLlamaCpp` can locate
/// downloaded `.gguf` weights and auto-bootstrap `llama-cli` on desktop.
pub fn set_models_dir(dir: PathBuf) {
    let lock = DEFAULT_MODELS_DIR.get_or_init(|| RwLock::new(None));
    if let Ok(mut g) = lock.write() {
        *g = Some(dir);
    }
}

pub fn get_models_dir() -> Option<PathBuf> {
    if let Some(lock) = DEFAULT_MODELS_DIR.get() {
        if let Ok(g) = lock.read() {
            if let Some(p) = g.clone() {
                return Some(p);
            }
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("APPDATA") {
        let p = PathBuf::from(appdata)
            .join("com.localflow.app")
            .join("models");
        if p.exists() {
            return Some(p);
        }
    }
    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        let p = PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("local-flow")
            .join("models");
        if p.exists() {
            return Some(p);
        }
    }
    #[cfg(all(
        not(target_os = "windows"),
        not(target_os = "macos"),
        not(target_os = "android")
    ))]
    if let Ok(home) = std::env::var("HOME") {
        let p = PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("com.localflow.app")
            .join("models");
        if p.exists() {
            return Some(p);
        }
    }
    None
}

/// Resolve a catalog `model_id` (or `.gguf` filename) to a local GGUF file on disk.
pub fn resolve_gguf_model_path(models_dir: &Path, model_id: &str) -> Option<PathBuf> {
    let mapped = match model_id {
        "qwen2.5-0.5b-instruct-q4" => Some("qwen2.5-0.5b-instruct-q4_k_m.gguf"),
        "qwen2.5-1.5b-instruct-q4" => Some("qwen2.5-1.5b-instruct-q4_k_m.gguf"),
        "qwen2.5-3b-instruct-q4" => Some("qwen2.5-3b-instruct-q4_k_m.gguf"),
        "qwen3-1.7b-instruct-q4" => Some("Qwen3-1.7B-Q4_K_M.gguf"),
        "gemma-3-4b-it-q4" => Some("gemma-3-4b-it-Q4_K_M.gguf"),
        "llama3.2-1b-instruct-q4" => Some("Llama-3.2-1B-Instruct-Q4_K_M.gguf"),
        "llama3.2-3b-instruct-q4" => Some("Llama-3.2-3B-Instruct-Q4_K_M.gguf"),
        _ => None,
    };
    if let Some(fname) = mapped {
        let candidate = models_dir.join(fname);
        if candidate.exists() {
            return Some(candidate);
        }
    }
    let direct = models_dir.join(model_id);
    if direct.exists() {
        return Some(direct);
    }
    let with_ext = models_dir.join(format!("{model_id}.gguf"));
    if with_ext.exists() {
        return Some(with_ext);
    }
    if let Ok(entries) = std::fs::read_dir(models_dir) {
        let needle = model_id.to_lowercase();
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.to_lowercase().ends_with(".gguf")
                && (name.to_lowercase().contains(&needle) || needle.is_empty())
            {
                return Some(e.path());
            }
        }
    }
    None
}

/// Check if the desktop `llama-server` or `llama-cli` runtime binary is installed or on PATH.
pub fn is_llama_cli_available(models_dir: &Path) -> bool {
    let (srv_name, cli_name) = if cfg!(target_os = "windows") {
        ("llama-server.exe", "llama-cli.exe")
    } else {
        ("llama-server", "llama-cli")
    };
    if models_dir.join("bin").join("llama").join(srv_name).exists()
        || models_dir.join("bin").join("llama").join(cli_name).exists()
        || models_dir.join("bin").join(cli_name).exists()
    {
        return true;
    }
    #[cfg(not(target_os = "android"))]
    for candidate in [srv_name, cli_name] {
        if let Ok(st) = std::process::Command::new(candidate)
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            if st.success() {
                return true;
            }
        }
    }
    false
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormattingOutcome {
    pub raw_asr: String,
    pub formatted_text: String,
    pub matched_dictionary_ids: Vec<String>,
    pub num_dictionary_replacements: i32,
    pub num_words_corrected: i32,
    pub applied_style: FlowStyle,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CommandOutcome {
    InsertText(String),
    OpenWebSearchUrl(String),
}

/// Zero-network, sub-millisecond deterministic dictation pipeline (for instant paste before background LLM).
pub fn process_dictation_fast(
    raw_asr: &str,
    cleanup_level: CleanupLevel,
    ai_formatting: bool,
    dictionary: &[DictionaryEntry],
    category_styles: &HashMap<StyleTab, FlowStyle>,
    context: &ActiveWindowContext,
    ide_file_tagging: bool,
) -> FormattingOutcome {
    let tab: StyleTab = context.category.into();
    let style = category_styles
        .get(&tab)
        .copied()
        .unwrap_or(FlowStyle::Formal);

    if !ai_formatting || cleanup_level == CleanupLevel::None {
        let (with_dict, matched_ids, dict_reps) =
            apply_dictionary_and_snippets(raw_asr, dictionary, context.surrounding_text.as_deref());
        return FormattingOutcome {
            raw_asr: raw_asr.to_string(),
            formatted_text: with_dict,
            matched_dictionary_ids: matched_ids,
            num_dictionary_replacements: dict_reps,
            num_words_corrected: 0,
            applied_style: style,
        };
    }

    let mut text = apply_spoken_punctuation(raw_asr);
    let after_backtrack = apply_backtrack(&text);
    let mut corrections = i32::from(after_backtrack != text);
    text = after_backtrack;

    let before_cleanup = text.clone();
    text = apply_deterministic_cleanup(&text, cleanup_level);
    if text != before_cleanup {
        corrections += 1;
    }

    let before_norm = text.clone();
    text = bangla::normalize_bengali_text(&text);
    text = bangla::deduplicate_whisper_hallucinations(&text);
    if text != before_norm {
        corrections += 1;
    }

    let (with_dict, matched_ids, dict_reps, _slots, protected_terms) =
        apply_dictionary_and_snippets_inner(
            &text,
            dictionary,
            context.surrounding_text.as_deref(),
            false,
        );
    text = apply_flow_style_with_protected(&with_dict, style, &protected_terms);

    if ide_file_tagging && !context.ide_workspace_files.is_empty() {
        text = apply_ide_file_tagging(&text, &context.ide_workspace_files);
    }

    FormattingOutcome {
        raw_asr: raw_asr.to_string(),
        formatted_text: text,
        matched_dictionary_ids: matched_ids,
        num_dictionary_replacements: dict_reps,
        num_words_corrected: corrections,
        applied_style: style,
    }
}

/// Optional background LLM cleanup pass (`CleanupLevel::Medium`) executed after fast paste.
pub async fn refine_dictation_with_llm(
    text: &str,
    applied_style: FlowStyle,
    llm_provider: &LlmProviderConfig,
) -> Option<String> {
    if text.trim().is_empty() || matches!(llm_provider, LlmProviderConfig::DeterministicOnly) {
        return None;
    }
    let sys = "Clean up filler words, false starts, and punctuation in this dictated transcript while preserving exact meaning, proper nouns, and the original language (if Bengali, English, or mixed Banglish, keep each word in its natural script — do NOT translate Bengali to English). Return ONLY the cleaned text.";
    let refined = run_llm_prompt_with_max_tokens(llm_provider, sys, text, 1024)
        .await
        .ok()?;
    let trimmed = refined.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(apply_flow_style(trimmed, applied_style))
}

/// Complete text-processing pipeline for dictation:
/// 1) Spoken punctuation & newlines
/// 2) Backtrack self-corrections ("scratch that", "ভুল বললাম", etc.) — replaces last clause only
/// 3) Deterministic cleanup (fillers, spacing, capitalization)
/// 4) Bengali Unicode NFC/Nukta/ZWJ/দাঁড়ি normalization
/// 5) Whisper repetition & silence hallucination deduplication
/// 6) Dictionary & Snippet expansion (longest-first, non-chaining, snippet sentinels protected)
/// 7) Optional Medium LLM cleanup (preserving snippet sentinel placeholders verbatim)
/// 8) Flow Style tone adaptation (Formal / Casual / very casual / Excited!)
/// 9) Optional IDE `@file` voice tagging
pub async fn process_dictation(
    raw_asr: &str,
    cleanup_level: CleanupLevel,
    ai_formatting: bool,
    dictionary: &[DictionaryEntry],
    category_styles: &HashMap<StyleTab, FlowStyle>,
    context: &ActiveWindowContext,
    ide_file_tagging: bool,
    llm_provider: &LlmProviderConfig,
) -> FormattingOutcome {
    let use_llm = ai_formatting
        && cleanup_level == CleanupLevel::Medium
        && !matches!(llm_provider, LlmProviderConfig::DeterministicOnly);
    if !use_llm {
        return process_dictation_fast(
            raw_asr,
            cleanup_level,
            ai_formatting,
            dictionary,
            category_styles,
            context,
            ide_file_tagging,
        );
    }

    let tab: StyleTab = context.category.into();
    let style = category_styles
        .get(&tab)
        .copied()
        .unwrap_or(FlowStyle::Formal);

    let mut text = apply_spoken_punctuation(raw_asr);
    let after_backtrack = apply_backtrack(&text);
    let mut corrections = i32::from(after_backtrack != text);
    text = after_backtrack;

    let before_cleanup = text.clone();
    text = apply_deterministic_cleanup(&text, cleanup_level);
    if text != before_cleanup {
        corrections += 1;
    }

    let before_norm = text.clone();
    text = bangla::normalize_bengali_text(&text);
    text = bangla::deduplicate_whisper_hallucinations(&text);
    if text != before_norm {
        corrections += 1;
    }

    let (with_dict, matched_ids, dict_reps, snippet_slots, protected_terms) =
        apply_dictionary_and_snippets_inner(
            &text,
            dictionary,
            context.surrounding_text.as_deref(),
            true,
        );
    text = with_dict;

    if !text.trim().is_empty() {
        let mut sys = "Clean up filler words, false starts, and punctuation in this dictated transcript while preserving exact meaning, proper nouns, and the original language (if Bengali, English, or mixed Banglish, keep each word in its natural script — do NOT translate Bengali to English). Return ONLY the cleaned text.".to_string();
        if !snippet_slots.is_empty() {
            sys.push_str(
                " Preserve every placeholder token like [[LF_SNIP_0]] verbatim without modifying, translating, or removing it.",
            );
        }
        if let Ok(refined) = run_llm_prompt_with_max_tokens(llm_provider, &sys, &text, 1024).await {
            let trimmed = refined.trim();
            let all_placeholders_kept = snippet_slots
                .iter()
                .all(|(token, _)| trimmed.contains(token.as_str()));
            if !trimmed.is_empty() && all_placeholders_kept {
                text = trimmed.to_string();
                corrections += 1;
            }
        }
    }

    // Restore protected snippet expansions literally before Flow Style (also kept protected from VeryCasual lowercasing).
    for (token, expansion) in &snippet_slots {
        text = text.replace(token.as_str(), expansion.as_str());
    }

    text = apply_flow_style_with_protected(&text, style, &protected_terms);

    if ide_file_tagging && !context.ide_workspace_files.is_empty() {
        text = apply_ide_file_tagging(&text, &context.ide_workspace_files);
    }

    FormattingOutcome {
        raw_asr: raw_asr.to_string(),
        formatted_text: text,
        matched_dictionary_ids: matched_ids,
        num_dictionary_replacements: dict_reps,
        num_words_corrected: corrections,
        applied_style: style,
    }
}

/// Spoken punctuation & structural formatting commands (English & Bengali).
pub fn apply_spoken_punctuation(input: &str) -> String {
    static SPOKEN_PUNCT_RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
        let raw = [
            (r"(?i)\s*\b(new paragraph)\b\s*", "\n\n"),
            (r"(?i)\s*\b(new line|line break)\b\s*", "\n"),
            (r"\s*(?:নতুন প্যারাগ্রাফ|নতুন অনুচ্ছেদ)(?:\s+|$)", "\n\n"),
            (r"\s*(?:নতুন লাইন)(?:\s+|$)", "\n"),
            (r"(?i)\s+\b(period|full stop)\b", "."),
            (r"(?i)\s+\b(dari)\b", "।"),
            // Ensure Bengali punctuation commands don't match prefixes of words like `দাঁড়িয়ে`.
            (r"\s+(?:দাঁড়ি|দাঁড়ি|দাড়ি)(?P<tail>$|\s|[,.;:!?।])", "।${tail}"),
            (r"(?i)\s+\bcomma\b", ","),
            (r"\s+কমা(?P<tail>$|\s|[,.;:!?।])", ",${tail}"),
            (r"(?i)\s+\bquestion mark\b", "?"),
            (
                r"\s+(?:প্রশ্নবোধক চিহ্ন|প্রশ্নবোধক)(?P<tail>$|\s|[,.;:!?।])",
                "?${tail}",
            ),
            (r"(?i)\s+\bexclamation (point|mark)\b", "!"),
            (
                r"\s+(?:বিস্ময়চিহ্ন|বিস্ময়চিহ্ন)(?P<tail>$|\s|[,.;:!?।])",
                "!${tail}",
            ),
            (r"(?i)\s+\bsemicolon\b", ";"),
            (r"\s+সেমিকোলন(?P<tail>$|\s|[,.;:!?।])", ";${tail}"),
            (r"(?i)\s+\bcolon\b", ":"),
            (r"\s+কোলন(?P<tail>$|\s|[,.;:!?।])", ":${tail}"),
            (r"(?i)\s*\bem dash\b\s*", " — "),
        ];
        raw.into_iter()
            .filter_map(|(pat, rep)| Regex::new(pat).ok().map(|re| (re, rep)))
            .collect()
    });

    let mut out = bangla::normalize_nfc_and_nukta(input.trim());
    for (re, rep) in SPOKEN_PUNCT_RULES.iter() {
        out = re.replace_all(&out, *rep).to_string();
    }
    out
}

/// Find the earliest valid backtrack cue span `(start_byte, end_byte)` in normalized text.
fn find_earliest_backtrack_cue(text: &str) -> Option<(usize, usize)> {
    static RE_EN_CUES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(?:scratch that|never mind|wait no|actually[,\s]+(?:make that|i meant|let's say|say))\b",
        )
        .unwrap()
    });

    // Bengali cues matched with true Unicode/Bengali word boundaries so e.g. `থাকবেন` or `সরিষা` never trigger.
    const BN_CUES: &[&str] = &[
        "আসলে বলতে চেয়েছিলাম",
        "আসলে বলতে চাইছিলাম",
        "ভুল বললাম",
        "না না মানে",
        "বাদ দাও",
        "থাক",
        "সরি",
    ];

    let mut best: Option<(usize, usize)> = None;

    if let Some(m) = RE_EN_CUES.find(text) {
        best = Some((m.start(), m.end()));
    }

    for cue in BN_CUES {
        let norm_cue = bangla::normalize_nfc_and_nukta(cue);
        for (start, end) in bangla::find_unicode_boundary_spans(text, &norm_cue, false) {
            // Extra guard for `থাক` at the end of a sentence with no preceding comma/clause separator
            // (protects ordinary imperatives like `"ভালো থাক"` or `"সুস্থ থাক"`).
            if *cue == "থাক" {
                let before_raw = text[..start].trim_end();
                let after_raw = text[end..].trim_start();
                let preceded_by_sep = before_raw.ends_with([',', ';', '।', '.', '—', '–']);
                let has_replacement = !after_raw
                    .trim_start_matches([',', ';', '।', '.', '—', '–', ' '])
                    .is_empty();
                if !preceded_by_sep && !has_replacement {
                    continue;
                }
            }
            if best.is_none_or(|(b_start, _)| start < b_start) {
                best = Some((start, end));
            }
        }
    }

    best
}

/// Split off the canceled final clause from `before_cue`, preserving any earlier clauses
/// separated by `,`, `;`, `.`, `।`, `—`, or `\n`.
fn strip_last_clause(before_cue: &str) -> String {
    // First remove whitespace and delimiter immediately preceding the backtrack cue itself.
    let mut trimmed = before_cue.trim_end();
    while trimmed.ends_with([',', ';', '.', '।', '—', '–']) {
        trimmed = trimmed
            .trim_end_matches([',', ';', '.', '।', '—', '–'])
            .trim_end();
    }
    if trimmed.is_empty() {
        return String::new();
    }

    // Find the last clause delimiter inside `trimmed` and drop only what came after it.
    if let Some((idx, ch)) = trimmed
        .char_indices()
        .rev()
        .find(|(_, c)| matches!(c, ',' | ';' | '.' | '।' | '—' | '\n'))
    {
        let end = idx + ch.len_utf8();
        trimmed[..end].trim_end().to_string()
    } else {
        String::new()
    }
}

/// Backtrack self-correction: replaces ONLY the last clause (split by `,`/`;`/`.`/`।`/`—`),
/// supports English & Bengali cues (`"ভুল বললাম"`, `"বাদ দাও"`, `"আসলে বলতে চেয়েছিলাম"`,
/// `"না না মানে"`, `"থাক"`, `"সরি"`), and handles end-of-text & repeated backtracks gracefully.
pub fn apply_backtrack(input: &str) -> String {
    let mut cur = bangla::normalize_nfc_and_nukta(input);
    let mut changed_any = false;

    for _ in 0..8 {
        let Some((cue_start, cue_end)) = find_earliest_backtrack_cue(&cur) else {
            break;
        };
        let before = &cur[..cue_start];
        // Ignore a cue that appears at the very beginning with nothing before it to cancel.
        if before.trim().is_empty() {
            break;
        }
        let kept_prefix = strip_last_clause(before);
        let after = cur[cue_end..]
            .trim_start()
            .trim_start_matches([',', ';', '—', '–'])
            .trim_start();
        // Also strip stray lone leading period/dari left between cue and end of text (e.g. "বাদ দাও।").
        let after_clean = if after
            .chars()
            .all(|c| matches!(c, '.' | '।' | '!' | '?' | ' ' | '\t'))
        {
            ""
        } else {
            after
        };

        let next = match (kept_prefix.is_empty(), after_clean.is_empty()) {
            (true, true) => String::new(),
            (true, false) => after_clean.to_string(),
            (false, true) => kept_prefix,
            (false, false) => {
                if kept_prefix.ends_with('\n') {
                    format!("{kept_prefix}{after_clean}")
                } else {
                    format!("{kept_prefix} {after_clean}")
                }
            }
        };
        cur = next;
        changed_any = true;
    }

    if changed_any {
        cur.trim().to_string()
    } else {
        input.to_string()
    }
}

/// Filler word removal, whitespace collapse, and sentence capitalization.
pub fn apply_deterministic_cleanup(input: &str, level: CleanupLevel) -> String {
    if level == CleanupLevel::None {
        return input.trim().to_string();
    }
    static RE_FILLERS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(?:um+|uh+|erm+|ah+)\b[,\s]*").unwrap());
    let mut out = RE_FILLERS.replace_all(input, " ").to_string();

    if level == CleanupLevel::Medium {
        static RE_MEDIUM: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)\b(?:you know|i mean|sort of|kind of)\b[,\s]*").unwrap()
        });
        out = RE_MEDIUM.replace_all(&out, " ").to_string();
        for bn_filler in ["ইয়ে মানে ", "ইয়ে মানে ", "আসলে মানে "]
        {
            out = out.replace(bn_filler, "");
        }
    }

    static RE_SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]{2,}").unwrap());
    out = RE_SPACES.replace_all(out.trim(), " ").to_string();
    out = out
        .replace(" ,", ",")
        .replace(" .", ".")
        .replace(" ?", "?")
        .replace(" !", "!")
        .replace(" ।", "।");

    capitalize_sentences(&out)
}

fn capitalize_sentences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cap_next = true;
    for ch in input.chars() {
        if cap_next && ch.is_alphabetic() {
            for up in ch.to_uppercase() {
                out.push(up);
            }
            cap_next = false;
        } else {
            out.push(ch);
            if matches!(ch, '.' | '?' | '!' | '।' | '\n') {
                cap_next = true;
            } else if !ch.is_whitespace() {
                cap_next = false;
            }
        }
    }
    out
}

fn pick_unique_sentinel(haystack: &str, entries: &[DictionaryEntry], prefix: &str) -> String {
    let mut candidate = prefix.to_string();
    loop {
        let collision = haystack.contains(&candidate)
            || entries.iter().any(|e| {
                e.phrase.contains(&candidate)
                    || e.replacement
                        .as_deref()
                        .is_some_and(|r| r.contains(&candidate))
            });
        if !collision {
            return candidate;
        }
        candidate.push('_');
    }
}

/// Apply Dictionary misspelling fixes and Snippet trigger expansions, returning placeholder slots
/// for expanded snippets so an optional LLM pass cannot rewrite snippet outputs.
pub fn apply_dictionary_and_snippets_with_placeholders(
    input: &str,
    entries: &[DictionaryEntry],
    surrounding_text: Option<&str>,
) -> (String, Vec<String>, i32, Vec<(String, String)>) {
    let (masked, ids, reps, slots, _protected) =
        apply_dictionary_and_snippets_inner(input, entries, surrounding_text, true);
    (masked, ids, reps, slots)
}

fn apply_dictionary_and_snippets_inner(
    input: &str,
    entries: &[DictionaryEntry],
    surrounding_text: Option<&str>,
    hold_snippet_placeholders: bool,
) -> (String, Vec<String>, i32, Vec<(String, String)>, Vec<String>) {
    // Collect active entries and sort longest phrase first (snippets win exact-length ties).
    let mut sorted: Vec<&DictionaryEntry> = entries
        .iter()
        .filter(|e| !e.is_deleted && !e.phrase.trim().is_empty())
        .collect();
    sorted.sort_by(|a, b| {
        b.phrase
            .trim()
            .chars()
            .count()
            .cmp(&a.phrase.trim().chars().count())
            .then_with(|| b.is_snippet.cmp(&a.is_snippet))
    });

    let mut out = input.to_string();
    let mut matched_ids = Vec::new();
    let mut total_replacements = 0i32;

    let dict_open = pick_unique_sentinel(input, entries, "\u{E000}LF_D");
    let snip_prefix = pick_unique_sentinel(input, entries, "[[LF_SNIP_");
    let mut dict_slots: Vec<(String, String)> = Vec::new();
    let mut snippet_slots: Vec<(String, String)> = Vec::new();
    let mut protected_terms: Vec<String> = Vec::new();

    for entry in sorted {
        let phrase = entry.phrase.trim();
        let target_raw = if entry.is_snippet {
            let Some(expansion) = entry.replacement.as_deref() else {
                continue;
            };
            adapt_snippet_expansion(expansion, input, surrounding_text)
        } else {
            entry.replacement.as_deref().unwrap_or(phrase).to_string()
        };

        let mut entry_changed = 0i32;
        let (masked, matched_count) =
            bangla::replace_with_unicode_boundary_fn(&out, phrase, false, |matched| {
                let adapted = if entry.is_snippet {
                    target_raw.clone()
                } else {
                    bangla::adapt_replacement_casing(matched, &target_raw, false)
                };
                if adapted != matched {
                    entry_changed += 1;
                }
                protected_terms.push(adapted.clone());
                if entry.is_snippet {
                    let token = format!("{snip_prefix}{}]]", snippet_slots.len());
                    snippet_slots.push((token.clone(), adapted));
                    token
                } else {
                    // Protect even exact-match vocabulary entries from being broken by shorter entries
                    // or lowercased by FlowStyle::VeryCasual.
                    let token = format!("{dict_open}{}\u{E001}", dict_slots.len());
                    dict_slots.push((token.clone(), adapted));
                    token
                }
            });

        if matched_count > 0 {
            out = masked;
            if entry_changed > 0 {
                matched_ids.push(entry.id.clone());
                total_replacements += entry_changed;
            }
        }
    }

    // Restore non-snippet dictionary slots immediately (literal, non-chaining).
    for (token, target) in dict_slots {
        out = out.replace(&token, &target);
    }

    if !hold_snippet_placeholders {
        for (token, expansion) in &snippet_slots {
            out = out.replace(token.as_str(), expansion.as_str());
        }
        snippet_slots.clear();
    }

    (
        out,
        matched_ids,
        total_replacements,
        snippet_slots,
        protected_terms,
    )
}

/// Apply Dictionary misspelling fixes and Snippet trigger expansions (longest-match-first,
/// single-pass placeholder-protected non-chaining, literal replacement with Bengali-aware boundaries).
pub fn apply_dictionary_and_snippets(
    input: &str,
    entries: &[DictionaryEntry],
    surrounding_text: Option<&str>,
) -> (String, Vec<String>, i32) {
    let (out, ids, reps, _slots, _protected) =
        apply_dictionary_and_snippets_inner(input, entries, surrounding_text, false);
    (out, ids, reps)
}

fn adapt_snippet_expansion(expansion: &str, current: &str, surrounding: Option<&str>) -> String {
    let mid_sentence = surrounding
        .map(|s| !s.trim_end().is_empty() && !s.trim_end().ends_with(['.', '?', '!', '\n', '।']))
        .unwrap_or(false)
        || (!current.trim().is_empty() && current.split_whitespace().count() > 2);

    if mid_sentence {
        expansion.trim_end_matches('.').to_string()
    } else {
        expansion.to_string()
    }
}

fn lowercase_very_casual_preserving_tokens(input: &str, protected_terms: &[String]) -> String {
    // 1. Mask protected dictionary terms and snippet expansions first so their casing stays intact.
    let mut masked = input.to_string();
    let mut slots: Vec<(String, String)> = Vec::new();
    let mut sorted_terms: Vec<String> = protected_terms
        .iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    sorted_terms.sort_by_key(|t| std::cmp::Reverse(t.chars().count()));
    sorted_terms.dedup();

    for term in sorted_terms {
        let token = format!("\u{E002}P{}\u{E003}", slots.len());
        let (next, _) = bangla::replace_with_unicode_boundary(&masked, &term, &token, true);
        if next != masked {
            masked = next;
            slots.push((token, term));
        }
    }

    // 2. Lowercase ASCII sentences word-by-word while preserving:
    //    - standalone `"I"` and English `"I"` contractions (`I'm`, `I've`, `I'd`, `I'll`)
    //    - acronyms (`AI`, `API`, `PDF`, etc.: 2+ ASCII chars containing uppercase & digits only, all letters uppercase)
    //    - placeholder tokens and non-ASCII/Bengali characters
    let mut out = String::with_capacity(masked.len());
    let chars: Vec<char> = masked.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\u{E002}' {
            while i < chars.len() {
                out.push(chars[i]);
                if chars[i] == '\u{E003}' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if c.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '\'' || chars[i] == '\u{2019}')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let core = word
                .split(['\'', '\u{2019}'])
                .next()
                .unwrap_or(word.as_str());
            let core_alpha: Vec<char> =
                core.chars().filter(|ch| ch.is_ascii_alphabetic()).collect();
            let is_pronoun_i = core == "I";
            let is_acronym = core.len() >= 2
                && !core_alpha.is_empty()
                && core_alpha.len() <= 8
                && core_alpha.iter().all(|ch| ch.is_ascii_uppercase())
                && core.chars().all(|ch| ch.is_ascii_alphanumeric());
            if is_pronoun_i || is_acronym {
                out.push_str(&word);
            } else {
                out.push_str(&word.to_ascii_lowercase());
            }
        } else {
            out.push(c);
            i += 1;
        }
    }

    for (token, term) in slots {
        out = out.replace(&token, &term);
    }
    out
}

/// Apply one of Wispr Flow's 4 Flow Styles (`Formal.`, `Casual`, `very casual`, `Excited!`).
pub fn apply_flow_style(input: &str, style: FlowStyle) -> String {
    apply_flow_style_with_protected(input, style, &[])
}

/// Apply a Flow Style while preserving exact casing of protected dictionary/snippet terms
/// in `VeryCasual` mode and preventing `।!` / `.!` double punctuation in `Excited` mode.
pub fn apply_flow_style_with_protected(
    input: &str,
    style: FlowStyle,
    protected_terms: &[String],
) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match style {
        FlowStyle::Formal => {
            let mut s = capitalize_sentences(trimmed);
            if !s.ends_with(['.', '?', '!', ':', ';', '।']) {
                let last_alpha = s
                    .chars()
                    .rev()
                    .find(|c| bangla::is_bengali_word_char(*c) || c.is_alphanumeric());
                if last_alpha.is_some_and(bangla::is_bengali_word_char) {
                    s.push('।');
                } else {
                    s.push('.');
                }
            }
            s
        }
        FlowStyle::Casual => {
            let mut s = capitalize_sentences(trimmed);
            let sentence_count = s.matches(['.', '?', '!', '।']).count();
            if sentence_count <= 10
                && ((s.ends_with('.') && !s.ends_with(".."))
                    || (s.ends_with('।') && !s.ends_with("।।")))
            {
                s.pop();
            }
            s
        }
        FlowStyle::VeryCasual => {
            let mut s = lowercase_very_casual_preserving_tokens(trimmed, protected_terms);
            if (s.ends_with('.') && !s.ends_with("..")) || (s.ends_with('।') && !s.ends_with("।।"))
            {
                s.pop();
            }
            s
        }
        FlowStyle::Excited => {
            let mut s = capitalize_sentences(trimmed);
            if (s.ends_with('.') && !s.ends_with("..")) || (s.ends_with('।') && !s.ends_with("।।"))
            {
                s.pop();
                s.push('!');
            } else if !s.ends_with(['!', '?']) {
                s.push('!');
            }
            s
        }
    }
}

/// Voice file tagging for Cursor / Windsurf / VS Code (e.g. "check index dot ts" -> "@index.ts").
pub fn apply_ide_file_tagging(input: &str, workspace_files: &[String]) -> String {
    static RE_SPOKEN_DOT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b([a-z0-9_\-]+)\s+dot\s+([a-z0-9]{1,6})\b").unwrap());
    let mut out = RE_SPOKEN_DOT.replace_all(input, "$1.$2").to_string();
    for file in workspace_files {
        let base = std::path::Path::new(file)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(file.as_str());
        if base.is_empty() {
            continue;
        }
        let pat = format!(r"(?i)(?:at\s+|tag\s+)?\b{}\b", regex::escape(base));
        if let Ok(re) = Regex::new(&pat) {
            if re.is_match(&out) && !out.contains(&format!("@{base}")) {
                out = re.replace(&out, format!("@{base}")).to_string();
            }
        }
    }
    out
}

/// Command Mode execution: rewrite selected text, draft new text, or open Perplexity for web search.
pub async fn execute_command_mode(
    spoken_instruction: &str,
    selected_text: Option<&str>,
    llm_provider: &LlmProviderConfig,
) -> Result<CommandOutcome> {
    let lower = spoken_instruction.trim().to_lowercase();
    if selected_text.is_none()
        && (lower.starts_with("search ")
            || lower.starts_with("look up ")
            || lower.starts_with("perplexity "))
    {
        let query = spoken_instruction
            .trim()
            .split_once(' ')
            .map(|(_, q)| q)
            .unwrap_or(spoken_instruction);
        let encoded = urlencoding_simple(query);
        return Ok(CommandOutcome::OpenWebSearchUrl(format!(
            "https://www.perplexity.ai/search?q={encoded}"
        )));
    }

    let system = "You are Local Flow Command Mode. Follow the user's voice command precisely. Return ONLY the resulting text with no commentary.";
    let prompt = match selected_text {
        Some(sel) if !sel.trim().is_empty() => {
            format!("Instruction: {spoken_instruction}\n\nSelected text:\n{sel}")
        }
        _ => format!("Draft text for instruction: {spoken_instruction}"),
    };

    if matches!(llm_provider, LlmProviderConfig::DeterministicOnly) {
        return Ok(CommandOutcome::InsertText(match selected_text {
            Some(sel) => format!("{sel} ({spoken_instruction})"),
            None => capitalize_sentences(spoken_instruction),
        }));
    }

    let result = run_llm_prompt(llm_provider, system, &prompt).await?;
    Ok(CommandOutcome::InsertText(result.trim().to_string()))
}

/// Run an AI Transform card (Polish, Prompt Engineer, or custom user prompt + active rules + up to 5 writing samples).
pub async fn run_transform_with_rules(
    llm_provider: &LlmProviderConfig,
    prompt_instruction: &str,
    rules: &[String],
    writing_samples: &[String],
    input_text: &str,
) -> Result<String> {
    if matches!(llm_provider, LlmProviderConfig::DeterministicOnly) {
        return Ok(apply_deterministic_cleanup(
            input_text,
            CleanupLevel::Medium,
        ));
    }

    let mut sys = format!(
        "Transform the provided text according to this instruction: {prompt_instruction}\nReturn ONLY the transformed text."
    );
    let active_rules: Vec<&str> = rules
        .iter()
        .map(|r| r.trim())
        .filter(|r| !r.is_empty())
        .collect();
    if !active_rules.is_empty() {
        sys.push_str("\n\nFollow these active rules:\n");
        for rule in active_rules {
            sys.push_str(&format!("- {rule}\n"));
        }
    }

    let samples: Vec<String> = writing_samples
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .take(5)
        .map(|s| {
            // Cap each sample cleanly at 500 words (designed for 50–500 word samples).
            let words: Vec<&str> = s.split_whitespace().collect();
            if words.len() > 500 {
                words[..500].join(" ")
            } else {
                s.to_string()
            }
        })
        .collect();
    if !samples.is_empty() {
        sys.push_str("\n\nMatch the user's writing style shown in these samples:\n");
        for (i, sample) in samples.iter().enumerate() {
            sys.push_str(&format!("Sample {}: {}\n", i + 1, sample));
        }
    }

    let out = run_llm_prompt(llm_provider, &sys, input_text).await?;
    Ok(out.trim().to_string())
}

/// Run an AI Transform card (delegates to `run_transform_with_rules` with no extra rules).
pub async fn run_transform(
    llm_provider: &LlmProviderConfig,
    prompt_instruction: &str,
    writing_samples: &[String],
    input_text: &str,
) -> Result<String> {
    run_transform_with_rules(
        llm_provider,
        prompt_instruction,
        &[],
        writing_samples,
        input_text,
    )
    .await
}

/// Exact system directive for the `বাংলা শুদ্ধি` (Bangla Proofreader) transform and auto-proofread mode.
pub const BN_PROOFREAD_DIRECTIVE: &str = "Correct Bengali spelling, kar (ি ী ু ূ ে ো), yuktakshar, punctuation and grammar. Keep the original meaning, register/tone, proper nouns, English words and technical terms written in Banglish exactly as they are. Do NOT translate. Do NOT add or remove information. Output ONLY the corrected Bengali text.";

/// Returns `true` when an offline GGUF weight is present on disk, Ollama has a model, or BYOK has an API key.
pub fn has_usable_llm(llm_provider: &LlmProviderConfig) -> bool {
    match llm_provider {
        LlmProviderConfig::DeterministicOnly => false,
        LlmProviderConfig::LocalLlamaCpp { model_id } => {
            #[cfg(target_os = "android")]
            {
                let _ = model_id;
                false
            }
            #[cfg(not(target_os = "android"))]
            {
                get_models_dir()
                    .and_then(|d| resolve_gguf_model_path(&d, model_id))
                    .is_some()
            }
        }
        LlmProviderConfig::LocalOllama { model, .. } => !model.trim().is_empty(),
        LlmProviderConfig::ByokOpenAiCompatible { api_key, .. }
        | LlmProviderConfig::ByokAnthropic { api_key, .. }
        | LlmProviderConfig::ByokGemini { api_key, .. } => !api_key.trim().is_empty(),
    }
}

/// Detect whether text is primarily Bengali (`\u{0980}..=\u{09FF}`) using script ratio
/// so English prose containing a few Bengali characters is never misclassified as `BnToEn`.
pub fn is_predominantly_bengali(text: &str) -> bool {
    bangla::is_predominantly_bengali_ratio(text)
}

/// Resolve `TranslationDirection::Auto` into `BnToEn` or `EnToBn` using script heuristics.
pub fn resolve_translation_direction(
    input: &str,
    direction: TranslationDirection,
) -> TranslationDirection {
    match direction {
        TranslationDirection::Auto => {
            if is_predominantly_bengali(input) {
                TranslationDirection::BnToEn
            } else {
                TranslationDirection::EnToBn
            }
        }
        explicit => explicit,
    }
}

/// Build the dedicated offline translation directive preserving tone, code, URLs, numbers, and Banglish terms.
pub fn build_translation_system_prompt(
    direction: TranslationDirection,
    style: FlowStyle,
) -> String {
    build_translation_system_prompt_with_glossary(direction, style, &[])
}

/// Build the translation directive with optional glossary/dictionary hints `(source_term, preferred_target)`.
/// When `preferred_target` is empty or identical to `source_term`, the model is told to preserve the term verbatim.
pub fn build_translation_system_prompt_with_glossary(
    direction: TranslationDirection,
    style: FlowStyle,
    glossary: &[(String, String)],
) -> String {
    let dir_line = match direction {
        TranslationDirection::BnToEn => {
            "Translate the user's Bengali (or mixed Banglish) text into natural, fluent English."
        }
        TranslationDirection::EnToBn => {
            "Translate the user's English text into natural, fluent Bengali (বাংলা)."
        }
        TranslationDirection::Auto => {
            "Translate between Bengali (বাংলা) and English (auto-detect source language and output the other)."
        }
    };
    let tone_line = match style {
        FlowStyle::Formal => "Use a clear, polite, formal register.",
        FlowStyle::Casual => "Use a friendly, conversational tone.",
        FlowStyle::VeryCasual => "Keep the phrasing concise and relaxed.",
        FlowStyle::Excited => "Keep energetic phrasing natural without overdoing punctuation.",
    };
    let mut prompt = format!(
        "{dir_line} {tone_line} Preserve exact meaning, proper nouns, code identifiers, URLs, numbers, and technical English words naturally used in Banglish where appropriate. Output ONLY the translated text with zero explanations or quotes."
    );
    let hints: Vec<String> = glossary
        .iter()
        .filter_map(|(src, dst)| {
            let s = src.trim();
            if s.is_empty() {
                return None;
            }
            let d = dst.trim();
            if d.is_empty() || d == s {
                Some(format!("- Preserve `{s}` verbatim"))
            } else {
                Some(format!("- `{s}` -> `{d}`"))
            }
        })
        .take(60)
        .collect();
    if !hints.is_empty() {
        prompt.push_str("\n\nGlossary / preferred terms:\n");
        prompt.push_str(&hints.join("\n"));
    }
    prompt
}

/// Offline-first Live Translate Dictation (`বাংলা ⇄ English`) powered by the configured LLM.
pub async fn translate_text(
    input: &str,
    direction: TranslationDirection,
    style: FlowStyle,
    llm_provider: &LlmProviderConfig,
) -> Result<String> {
    translate_text_with_glossary(input, direction, style, &[], llm_provider).await
}

/// Offline-first Live Translate Dictation with optional dictionary/glossary term hints.
pub async fn translate_text_with_glossary(
    input: &str,
    direction: TranslationDirection,
    style: FlowStyle,
    glossary: &[(String, String)],
    llm_provider: &LlmProviderConfig,
) -> Result<String> {
    if input.trim().is_empty() {
        return Ok(String::new());
    }
    if !has_usable_llm(llm_provider) {
        return Err(LocalFlowError::Config(
            "Download an AI model in Settings -> Models (or configure Ollama/BYOK) to enable translation."
                .into(),
        ));
    }
    let resolved = resolve_translation_direction(input, direction);
    let sys = build_translation_system_prompt_with_glossary(resolved, style, glossary);
    let out = run_llm_prompt(llm_provider, &sys, input).await?;
    Ok(out.trim().to_string())
}

/// Offline-first `বাংলা শুদ্ধি` (Bangla spelling, কার, যুক্তাক্ষর, grammar) proofreader.
pub async fn proofread_bengali_text(
    input: &str,
    llm_provider: &LlmProviderConfig,
) -> Result<String> {
    if input.trim().is_empty() {
        return Ok(String::new());
    }
    if !has_usable_llm(llm_provider) {
        return Err(LocalFlowError::Config(
            "Download a local AI model in Settings -> Models to enable বাংলা শুদ্ধি proofreading."
                .into(),
        ));
    }
    let out = run_llm_prompt(llm_provider, BN_PROOFREAD_DIRECTIVE, input).await?;
    let trimmed = out.trim();
    if trimmed.is_empty() {
        Ok(input.to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

/// Execute one post-dictation Action Chip (`Make shorter`, `Make formal`, `বাংলা⇄EN Translate`, `Extract todos`).
pub async fn run_post_dictation_chip(
    chip: &str,
    input: &str,
    llm_provider: &LlmProviderConfig,
) -> Result<String> {
    if input.trim().is_empty() {
        return Ok(String::new());
    }
    let key = chip.trim();
    if key.eq_ignore_ascii_case("Make shorter") {
        if !has_usable_llm(llm_provider) {
            return Ok(apply_deterministic_cleanup(input, CleanupLevel::Medium));
        }
        return run_transform(
            llm_provider,
            "Make this text concise and crisp while keeping key meaning and the original language (do NOT translate Bengali/English).",
            &[],
            input,
        )
        .await;
    }
    if key.eq_ignore_ascii_case("Make formal") {
        if !has_usable_llm(llm_provider) {
            let cleaned = apply_deterministic_cleanup(input, CleanupLevel::Medium);
            return Ok(apply_flow_style(&cleaned, FlowStyle::Formal));
        }
        return run_transform(
            llm_provider,
            "Rewrite this text in a polite, clear, professional tone preserving exact meaning and original language (do NOT translate Bengali/English).",
            &[],
            input,
        )
        .await;
    }
    if key.contains("Translate") || key == "বাংলা⇄EN Translate" {
        return translate_text(
            input,
            TranslationDirection::Auto,
            FlowStyle::Formal,
            llm_provider,
        )
        .await;
    }
    if key.eq_ignore_ascii_case("Extract todos") {
        if !has_usable_llm(llm_provider) {
            let mut items = Vec::new();
            for part in input.split(['.', '!', '?', '।', '\n']) {
                let p = part.trim();
                if !p.is_empty() {
                    items.push(format!("- [ ] {p}"));
                }
            }
            return Ok(if items.is_empty() {
                format!("- [ ] {}", input.trim())
            } else {
                items.join("\n")
            });
        }
        let sys = "Extract concrete action items and next steps from the text. Output ONLY markdown checkboxes formatted strictly one per line as '- [ ] <task>'. Preserve English or Bengali language naturally with no intro or extra commentary.";
        let out = run_llm_prompt(llm_provider, sys, input).await?;
        let trimmed = out.trim();
        return Ok(if trimmed.is_empty() {
            format!("- [ ] {}", input.trim())
        } else {
            trimmed.to_string()
        });
    }
    run_transform(llm_provider, key, &[], input).await
}

/// Output language preference when generating or regenerating Video/Meeting notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SummaryOutputLang {
    #[default]
    Auto,
    Bengali,
    English,
}

impl SummaryOutputLang {
    pub fn from_str_opt(s: Option<&str>) -> Self {
        match s.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("bn") | Some("bengali") | Some("bangla") => Self::Bengali,
            Some("en") | Some("english") => Self::English,
            _ => Self::Auto,
        }
    }

    pub fn prompt_directive(self) -> &'static str {
        match self {
            Self::Bengali => {
                "\nWrite the entire summary (section titles, takeaways, timeline, decisions, discussion, and action items) in natural, fluent Bengali (বাংলা), keeping technical/product names accurate."
            }
            Self::English => {
                "\nWrite the entire summary (section titles, takeaways, timeline, decisions, discussion, and action items) in crisp, natural English (accurately translating non-English spoken points where helpful)."
            }
            Self::Auto => {
                "\nWrite the summary in the primary spoken language of the transcript (natural Bengali বাংলা if speakers mostly spoke Bengali, crisp English if English, or clean bilingual notes if mixed)."
            }
        }
    }
}

/// Summary formatting preset selectable when generating or regenerating Meeting / Video notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SummaryStyle {
    #[default]
    Balanced,
    Chapters,
    ActionFocused,
    Concise,
}

impl SummaryStyle {
    pub fn from_str_opt(s: Option<&str>) -> Self {
        match s.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("chapters") | Some("detailed") | Some("video") => Self::Chapters,
            Some("actions") | Some("action_focused") | Some("todos") => Self::ActionFocused,
            Some("concise") | Some("tldr") => Self::Concise,
            _ => Self::Balanced,
        }
    }

    fn system_instruction(self) -> &'static str {
        match self {
            Self::Balanced => "You create crisp, executive-grade notes from meeting or video transcripts. Output clean Markdown with exact sections separating settled commitments from tentative discussion:\n'## Overview'\n'### Decisions Made' (ONLY settled commitments explicitly agreed upon; write `- None explicitly confirmed.` if none)\n'### Discussion & Ideas' (tentative points, options explored, open ideas, and context with `[MM:SS]` timestamps)\n'### Timeline Highlights' (prefix bullets with `[MM:SS]`)\n'### Next Steps / Action Items' (use `- [ ] ` checkboxes; if a deadline/time like tomorrow 10am, Friday 3pm, or কাল সকাল ৯টা is stated, append ` · due: YYYY-MM-DDTHH:MM:00Z` otherwise omit `· due:`).\nUse ONLY facts grounded in the transcript and user notes. Preserve the speaker's language (English, Bengali বাংলা, or bilingual Banglish) naturally.",
            Self::Chapters => "You convert videos, lectures, and long meetings into structured chapter-by-chapter study notes. Output Markdown with exact sections:\n'## Overview'\n'### Chapter Breakdown' (chronological `[MM:SS]` timestamped topic headings & concise bullets)\n'### Decisions Made' (settled commitments/conclusions only; `- None explicitly confirmed.` if none)\n'### Discussion & Ideas' (core concepts, tentative points, and proposals explored)\n'### Next Steps / Action Items' (use `- [ ] ` checkboxes; append ` · due: YYYY-MM-DDTHH:MM:00Z` ONLY when a deadline is explicitly stated).\nOnly use facts from the transcript and notes. Preserve English/Bengali wording where natural.",
            Self::ActionFocused => "You extract concrete commitments, owners, blockers, and decisions from meeting or video transcripts. Output Markdown with exact sections:\n'## Overview'\n'### Next Steps / Action Items' (every task as `- [ ] [Owner/Context] Task`, appending ` · due: YYYY-MM-DDTHH:MM:00Z` only when a deadline/time is stated)\n'### Decisions Made' (ONLY settled commitments explicitly agreed upon)\n'### Discussion & Ideas' (tentative points, open questions, and unconfirmed proposals).\nOnly use facts from the transcript and notes.",
            Self::Concise => "You produce a fast TL;DR briefing from meeting or video audio. Output Markdown with exact sections:\n'## Overview' (2-3 tight sentences)\n'### Decisions Made' (settled commitments only; max 3 bullets)\n'### Discussion & Ideas' (max 5 high-signal tentative points with `[MM:SS]` timestamps)\n'### Next Steps / Action Items' (only concrete `- [ ] ` tasks; append ` · due: YYYY-MM-DDTHH:MM:00Z` only if a deadline was spoken).\nOnly use facts from the transcript and notes.",
        }
    }
}

/// Structured meeting summary separating settled decisions from tentative discussion points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredSummary {
    pub markdown: String,
    pub decisions_md: String,
    pub discussed_md: String,
}

/// Parse a Markdown meeting summary into its full Markdown plus extracted
/// `decisions_md` (`Decisions Made` / `সিদ্ধান্ত`) and `discussed_md` (`Discussion & Ideas` / `আলোচনা`).
pub fn parse_structured_summary(markdown: &str) -> StructuredSummary {
    let mut decisions_lines: Vec<String> = Vec::new();
    let mut discussed_lines: Vec<String> = Vec::new();

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Other,
        Decisions,
        Discussion,
    }
    let mut current = Section::Other;

    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            let heading = trimmed.trim_start_matches('#').trim().to_lowercase();
            let is_action_heading = heading.contains("action item")
                || heading.contains("next step")
                || heading.contains("পরবর্তী করণীয়")
                || heading.contains("পরবর্তী করণীয়");
            let is_decision_heading = !is_action_heading
                && (heading.contains("decisions made")
                    || heading.contains("decision log")
                    || heading.contains("decisions")
                    || heading.contains("সিদ্ধান্ত"));
            let is_discussion_heading = !is_action_heading
                && !is_decision_heading
                && (heading.contains("discussion & ideas")
                    || heading.contains("discussion")
                    || heading.contains("ideas")
                    || heading.contains("আলোচনা")
                    || heading.contains("ধারণা")
                    || heading.contains("open questions"));

            current = if is_decision_heading {
                Section::Decisions
            } else if is_discussion_heading {
                Section::Discussion
            } else {
                Section::Other
            };
            continue;
        }

        match current {
            Section::Decisions => decisions_lines.push(line.to_string()),
            Section::Discussion => discussed_lines.push(line.to_string()),
            Section::Other => {}
        }
    }

    StructuredSummary {
        markdown: markdown.to_string(),
        decisions_md: decisions_lines.join("\n").trim().to_string(),
        discussed_md: discussed_lines.join("\n").trim().to_string(),
    }
}

/// Split an oversized line cleanly on sentence boundaries, word boundaries, or UTF-8 char boundaries
/// so no segment content is ever silently truncated.
fn split_long_line_utf8(line: &str, max_chars: usize) -> Vec<String> {
    let limit = max_chars.max(16);
    if line.chars().count() <= limit {
        return vec![line.to_string()];
    }

    let mut pieces = Vec::new();
    let mut rest = line.trim_end();
    while !rest.is_empty() {
        if rest.chars().count() <= limit {
            pieces.push(rest.to_string());
            break;
        }
        // Take the byte index of the `limit`-th char as hard ceiling.
        let hard_end = rest
            .char_indices()
            .nth(limit)
            .map(|(idx, _)| idx)
            .unwrap_or(rest.len());
        let window = &rest[..hard_end];

        // Prefer sentence break in the second half of the window, then whitespace, then hard char cut.
        let min_preferred = hard_end / 2;
        let split_at = window
            .char_indices()
            .rev()
            .find(|(idx, c)| *idx >= min_preferred && matches!(c, '.' | '!' | '?' | '।' | '\n'))
            .map(|(idx, c)| idx + c.len_utf8())
            .or_else(|| {
                window
                    .char_indices()
                    .rev()
                    .find(|(idx, c)| *idx > 0 && c.is_whitespace())
                    .map(|(idx, _)| idx)
            })
            .unwrap_or(hard_end);

        let head = rest[..split_at].trim_end();
        if !head.is_empty() {
            pieces.push(head.to_string());
        }
        rest = rest[split_at..].trim_start();
    }
    pieces
}

/// Format transcript segments with `[MM:SS] [Speaker] Text` lines and split safely across
/// segment, sentence, word, or UTF-8 char boundaries up to `max_chars` per chunk (zero truncation).
pub fn chunk_formatted_transcript(
    transcript: &[TranscriptSegment],
    max_chars: usize,
) -> Vec<String> {
    let limit = max_chars.max(16);
    let mut chunks = Vec::new();
    let mut cur = String::new();
    for s in transcript {
        let mins = s.start_ms / 60_000;
        let secs = (s.start_ms % 60_000) / 1000;
        let line = format!(
            "[{mins:02}:{secs:02}] [{}] {}",
            s.speaker_name,
            s.text.trim()
        );
        let pieces = if line.chars().count() > limit {
            split_long_line_utf8(&line, limit)
        } else {
            vec![line]
        };

        for piece in pieces {
            let piece_chars = piece.chars().count() + 1;
            let cur_chars = cur.chars().count();
            if !cur.is_empty() && cur_chars + piece_chars > limit {
                chunks.push(cur.trim_end().to_string());
                cur.clear();
            }
            cur.push_str(&piece);
            cur.push('\n');
        }
    }
    if !cur.trim().is_empty() {
        chunks.push(cur.trim_end().to_string());
    }
    chunks
}

/// Two-tier reduction helper: collapses digest batches so the final reduce prompt fits safely
/// inside `llama-server`'s `-c 6144` context window even for very long (>10 chunk) meetings.
async fn collapse_digests_to_budget(
    llm_provider: &LlmProviderConfig,
    title: &str,
    digests: Vec<String>,
    output_lang: SummaryOutputLang,
    char_budget: usize,
) -> String {
    let mut current = digests;
    let collapse_sys = format!(
        "Merge these partial meeting digests into one tighter, non-redundant digest preserving `[MM:SS]` timestamps, settled decisions, tentative ideas, names, numbers, and concrete `- [ ]` action items.{}",
        output_lang.prompt_directive()
    );

    for tier in 1..=4 {
        let combined = current.join("\n\n");
        if combined.chars().count() <= char_budget || current.len() <= 1 {
            if combined.chars().count() <= char_budget {
                return combined;
            }
            return combined.chars().take(char_budget).collect();
        }

        // Pack current digests into groups sized to stay comfortably within `-c 6144`.
        let group_limit = (char_budget * 3 / 4).max(2_000);
        let mut groups: Vec<String> = Vec::new();
        let mut cur_group = String::new();
        for d in &current {
            let d_chars = d.chars().count() + 2;
            if !cur_group.is_empty() && cur_group.chars().count() + d_chars > group_limit {
                groups.push(std::mem::take(&mut cur_group));
            }
            if !cur_group.is_empty() {
                cur_group.push_str("\n\n");
            }
            cur_group.push_str(d);
        }
        if !cur_group.trim().is_empty() {
            groups.push(cur_group);
        }
        // Guarantee forward progress if everything packed into 1 oversize group.
        if groups.len() >= current.len() && current.len() >= 2 {
            let mid = current.len() / 2;
            groups = vec![current[..mid].join("\n\n"), current[mid..].join("\n\n")];
        }

        let total_groups = groups.len();
        let mut next_tier = Vec::with_capacity(total_groups);
        for (gi, grp) in groups.into_iter().enumerate() {
            let prompt = format!(
                "Recording: {title} (Rollup Tier {tier}, Part {} of {total_groups})\n\n{grp}",
                gi + 1
            );
            match run_llm_prompt_with_max_tokens(llm_provider, &collapse_sys, &prompt, 1024).await {
                Ok(out) if !out.trim().is_empty() => {
                    next_tier.push(format!("### Merged Part {}\n{}", gi + 1, out.trim()));
                }
                Ok(_) | Err(_) => {
                    let per_part = (char_budget / total_groups.max(1)).max(400);
                    let excerpt: String = grp.chars().take(per_part).collect();
                    next_tier.push(excerpt);
                }
            }
        }
        current = next_tier;
    }

    let final_joined = current.join("\n\n");
    if final_joined.chars().count() <= char_budget {
        final_joined
    } else {
        let per_item = (char_budget / current.len().max(1)).max(250);
        current
            .iter()
            .map(|d| d.chars().take(per_item).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n\n")
            .chars()
            .take(char_budget)
            .collect()
    }
}

/// Generate a structured Video/Meeting Notetaker summary (*Overview*, *Decisions Made*, *Discussion & Ideas*, *Next Steps / Action Items*).
pub async fn summarize_meeting(
    llm_provider: &LlmProviderConfig,
    title: &str,
    transcript: &[TranscriptSegment],
    user_notes: &str,
) -> Result<String> {
    summarize_meeting_with_style(
        llm_provider,
        title,
        transcript,
        user_notes,
        SummaryStyle::Balanced,
    )
    .await
}

/// Generate a structured summary with a specific preset style and UTF-8-safe Map-Reduce chunking.
pub async fn summarize_meeting_with_style(
    llm_provider: &LlmProviderConfig,
    title: &str,
    transcript: &[TranscriptSegment],
    user_notes: &str,
    style: SummaryStyle,
) -> Result<String> {
    summarize_meeting_with_options(
        llm_provider,
        title,
        transcript,
        user_notes,
        style,
        SummaryOutputLang::Auto,
    )
    .await
}

/// Generate a structured summary with a preset style and explicit output language (`Auto`, `Bengali`, `English`).
/// Processes all chunks (no silent 10-chunk drop) with two-tier map-reduce and `max_tokens = 4096`.
pub async fn summarize_meeting_with_options(
    llm_provider: &LlmProviderConfig,
    title: &str,
    transcript: &[TranscriptSegment],
    user_notes: &str,
    style: SummaryStyle,
    output_lang: SummaryOutputLang,
) -> Result<String> {
    if matches!(llm_provider, LlmProviderConfig::DeterministicOnly) {
        return Ok(generate_extractive_summary_with_options(
            title,
            transcript,
            user_notes,
            None,
            style,
            output_lang,
        ));
    }

    let chunks = chunk_formatted_transcript(transcript, 8_000);
    if chunks.is_empty() && user_notes.trim().is_empty() {
        return Ok(generate_extractive_summary_with_options(
            title,
            transcript,
            user_notes,
            None,
            style,
            output_lang,
        ));
    }

    // Reserve conservative input budget so prompt + 4096 completion tokens stay safe inside `-c 6144`.
    let raw_sample: String = transcript
        .iter()
        .take(30)
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let is_bn = matches!(output_lang, SummaryOutputLang::Bengali)
        || bangla::is_predominantly_bengali_ratio(&raw_sample);
    let reduce_char_budget = if is_bn { 4_200 } else { 7_200 };

    let sys = format!(
        "{}{}",
        style.system_instruction(),
        output_lang.prompt_directive()
    );
    let total_chunks = chunks.len();
    let single_or_notes = if total_chunks <= 1
        && chunks
            .first()
            .is_none_or(|c| c.chars().count() <= reduce_char_budget)
    {
        chunks.first().cloned().unwrap_or_default()
    } else {
        let map_sys = format!(
            "Extract key points with `[MM:SS]` timestamps, clearly marking settled decisions (`DECISION:`), tentative ideas (`IDEA:`), names, numbers, and concrete action items (`- [ ] ...`). Preserve facts & original English/Bengali terms.{}",
            output_lang.prompt_directive()
        );
        let mut part_notes = Vec::with_capacity(total_chunks);
        for (idx, chunk) in chunks.iter().enumerate() {
            let map_prompt = format!(
                "Recording: {title} (Section {} of {total_chunks})\n\n{chunk}",
                idx + 1,
            );
            match run_llm_prompt_with_max_tokens(llm_provider, &map_sys, &map_prompt, 1024).await {
                Ok(out) if !out.trim().is_empty() => {
                    part_notes.push(format!("### Section {} Digest\n{}", idx + 1, out.trim()));
                }
                Ok(_) | Err(_) => {
                    let preview: String = chunk.chars().take(900).collect();
                    part_notes.push(format!("### Section {} Excerpt\n{}", idx + 1, preview));
                }
            }
        }
        collapse_digests_to_budget(
            llm_provider,
            title,
            part_notes,
            output_lang,
            reduce_char_budget,
        )
        .await
    };

    let notes_block = if user_notes.trim().is_empty() {
        "(none)".to_string()
    } else {
        user_notes.trim().to_string()
    };
    let reduce_prompt = format!(
        "Title: {title}\n\nUser Notes:\n{notes_block}\n\nTranscript / Extracted Sections:\n{single_or_notes}"
    );
    match run_llm_prompt_with_max_tokens(llm_provider, &sys, &reduce_prompt, 4096).await {
        Ok(out) if !out.trim().is_empty() => Ok(out.trim().to_string()),
        Ok(_) => Ok(generate_extractive_summary_with_options(
            title,
            transcript,
            user_notes,
            Some("AI model returned empty output; generated offline extractive summary instead."),
            style,
            output_lang,
        )),
        Err(err) => {
            tracing::warn!(
                "LLM summarize failed ({err}); falling back to offline extractive summary"
            );
            Ok(generate_extractive_summary_with_options(
                title,
                transcript,
                user_notes,
                Some(&err.to_string()),
                style,
                output_lang,
            ))
        }
    }
}

/// Pure-Rust TF/cue-weighted bilingual extractive summarizer producing structured notes 100% offline.
pub fn generate_extractive_summary(
    title: &str,
    transcript: &[TranscriptSegment],
    user_notes: &str,
    fallback_notice: Option<&str>,
) -> String {
    generate_extractive_summary_with_options(
        title,
        transcript,
        user_notes,
        fallback_notice,
        SummaryStyle::Balanced,
        SummaryOutputLang::Auto,
    )
}

/// Pure-Rust TF/cue-weighted bilingual extractive summarizer respecting `SummaryStyle` and `SummaryOutputLang`,
/// separating `Decisions Made`, `Discussion & Ideas`, and `Next Steps / Action Items`.
pub fn generate_extractive_summary_with_options(
    title: &str,
    transcript: &[TranscriptSegment],
    user_notes: &str,
    fallback_notice: Option<&str>,
    style: SummaryStyle,
    output_lang: SummaryOutputLang,
) -> String {
    let raw_text = transcript
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let use_bn_headers = match output_lang {
        SummaryOutputLang::Bengali => true,
        SummaryOutputLang::English => false,
        SummaryOutputLang::Auto => bangla::is_predominantly_bengali_ratio(&raw_text),
    };

    let (
        h_overview,
        h_decisions,
        h_discussion,
        h_timeline,
        h_chapters,
        h_actions,
        h_notes,
        empty_msg,
        no_decision_msg,
        no_action_msg,
    ) = if use_bn_headers {
        (
            "সারাংশ",
            "চূড়ান্ত সিদ্ধান্ত",
            "আলোচনা ও ধারণা",
            "সময়রেখা",
            "অধ্যায়ভিত্তিক নোট",
            "পরবর্তী করণীয়",
            "আপনার নোট",
            "এখনো কোনো ট্রান্সক্রিপ্ট বা নোট রেকর্ড করা হয়নি।",
            "- কোনো চূড়ান্ত সিদ্ধান্ত স্পষ্টভাবে নিশ্চিত হয়নি।",
            "- উপরের মূল পয়েন্টগুলো দেখে পরবর্তী করণীয় যোগ করুন।",
        )
    } else {
        (
            "Overview",
            "Decisions Made",
            "Discussion & Ideas",
            "Timeline Highlights",
            "Chapter Breakdown",
            "Next Steps / Action Items",
            "Your Notes",
            "No spoken transcript or notes recorded yet.",
            "- None explicitly confirmed.",
            "- Review discussion points above and capture any follow-up steps.",
        )
    };

    let word_count = raw_text.split_whitespace().count();
    let total_ms = transcript.last().map(|s| s.end_ms).unwrap_or(0);
    let dur_mins = total_ms / 60_000;
    let dur_secs = (total_ms % 60_000) / 1000;

    if word_count == 0 && user_notes.trim().is_empty() {
        return format!("## {h_overview}: {title}\n\n{empty_msg}");
    }

    const STOP: &[&str] = &[
        "the",
        "and",
        "for",
        "that",
        "this",
        "with",
        "you",
        "are",
        "was",
        "were",
        "from",
        "have",
        "has",
        "had",
        "not",
        "but",
        "what",
        "when",
        "where",
        "which",
        "who",
        "will",
        "would",
        "could",
        "should",
        "can",
        "just",
        "like",
        "know",
        "about",
        "into",
        "over",
        "then",
        "than",
        "them",
        "they",
        "their",
        "there",
        "here",
        "been",
        "being",
        "your",
        "our",
        "out",
        "all",
        "some",
        "any",
        "more",
        "very",
        "also",
        "okay",
        "yeah",
        "well",
        "actually",
        "going",
        "really",
        "এবং",
        "কিন্তু",
        "যে",
        "এই",
        "করা",
        "হবে",
        "হয়",
        "হয়েছে",
        "আমি",
        "আমরা",
        "তুমি",
        "আপনি",
        "তার",
        "থেকে",
    ];
    let mut freq: HashMap<String, usize> = HashMap::new();
    for tok in raw_text.split(|c: char| !bangla::is_unicode_word_char(c)) {
        let low = bangla::normalize_nfc_and_nukta(tok).to_lowercase();
        if low.chars().count() >= 3 && !STOP.contains(&low.as_str()) {
            *freq.entry(low).or_insert(0) += 1;
        }
    }

    let decision_cues = [
        "decided",
        "agreed",
        "confirmed",
        "finalized",
        "approved",
        "committed",
        "we'll go with",
        "we will go with",
        "সিদ্ধান্ত হয়েছে",
        "সিদ্ধান্ত নেওয়া",
        "চূড়ান্ত হয়েছে",
        "একমত",
        "কনফার্ম",
        "সিদ্ধান্ত",
    ];
    let action_cues = [
        "need to",
        "must ",
        "should ",
        "action item",
        "todo",
        "to-do",
        "follow up",
        "deadline",
        "next step",
        "make sure",
        "করতে হবে",
        "দরকার",
        "ফলো আপ",
        "ডেডলাইন",
        "চেক করতে",
    ];

    struct Cand {
        idx: usize,
        formatted: String,
        score: f64,
        is_decision: bool,
        is_action: bool,
    }
    let mut candidates: Vec<Cand> = Vec::new();
    for (seg_idx, seg) in transcript.iter().enumerate() {
        let mins = seg.start_ms / 60_000;
        let secs = (seg.start_ms % 60_000) / 1000;
        let norm_seg = bangla::normalize_nfc_and_nukta(&seg.text);
        for raw_sent in norm_seg.split(['.', '!', '?', '।']) {
            let trimmed = raw_sent.trim();
            let words: Vec<&str> = trimmed.split_whitespace().collect();
            if words.len() < 4 {
                continue;
            }
            let score_sum: usize = words
                .iter()
                .map(|w| {
                    let k = w
                        .trim_matches(|c: char| !bangla::is_unicode_word_char(c))
                        .to_lowercase();
                    freq.get(&k).copied().unwrap_or(0)
                })
                .sum();
            let norm_score = score_sum as f64 / (words.len() as f64).sqrt();
            let low = trimmed.to_lowercase();
            let is_decision = decision_cues.iter().any(|c| low.contains(c));
            let is_action = action_cues.iter().any(|c| low.contains(c));
            let boost = if is_decision || is_action { 1.35 } else { 1.0 }
                * if seg_idx == 0 || seg_idx + 1 == transcript.len() {
                    1.15
                } else {
                    1.0
                };
            let formatted = format!("[{mins:02}:{secs:02}] {}: {}", seg.speaker_name, trimmed);
            candidates.push(Cand {
                idx: candidates.len(),
                formatted,
                score: norm_score * boost,
                is_decision,
                is_action,
            });
        }
    }

    if candidates.is_empty() {
        for (i, seg) in transcript.iter().take(6).enumerate() {
            let mins = seg.start_ms / 60_000;
            let secs = (seg.start_ms % 60_000) / 1000;
            candidates.push(Cand {
                idx: i,
                formatted: format!(
                    "[{mins:02}:{secs:02}] {}: {}",
                    seg.speaker_name,
                    seg.text.trim()
                ),
                score: 1.0,
                is_decision: false,
                is_action: false,
            });
        }
    }

    let (max_decisions, max_discussed, max_actions) = match style {
        SummaryStyle::Balanced => (5, 6, 6),
        SummaryStyle::Chapters => (4, 6, 6),
        SummaryStyle::ActionFocused => (5, 4, 8),
        SummaryStyle::Concise => (3, 4, 4),
    };

    let decisions_vec: Vec<String> = candidates
        .iter()
        .filter(|c| c.is_decision)
        .take(max_decisions)
        .map(|c| format!("- {}", c.formatted))
        .collect();
    let decisions_md = if decisions_vec.is_empty() {
        no_decision_msg.to_string()
    } else {
        decisions_vec.join("\n")
    };

    let mut discussion_ranked: Vec<&Cand> = candidates
        .iter()
        .filter(|c| !c.is_decision && !c.is_action)
        .collect();
    if discussion_ranked.is_empty() {
        discussion_ranked = candidates.iter().collect();
    }
    discussion_ranked.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    discussion_ranked.truncate(max_discussed);
    discussion_ranked.sort_by_key(|c| c.idx);
    let discussed_md = if discussion_ranked.is_empty() {
        "- Audio captured; add transcript or notes to summarize.".to_string()
    } else {
        discussion_ranked
            .iter()
            .map(|c| format!("- {}", c.formatted))
            .collect::<Vec<_>>()
            .join("\n")
    };

    let actions: Vec<String> = candidates
        .iter()
        .filter(|c| c.is_action)
        .take(max_actions)
        .map(|c| format!("- [ ] {}", c.formatted))
        .collect();
    let actions_md = if actions.is_empty() {
        no_action_msg.to_string()
    } else {
        actions.join("\n")
    };

    let timeline_md = if !transcript.is_empty()
        && (matches!(style, SummaryStyle::Chapters)
            || (matches!(style, SummaryStyle::Balanced) && transcript.len() >= 4))
    {
        let bucket_count = match style {
            SummaryStyle::Chapters => 8.min(transcript.len()),
            _ => 5.min(transcript.len()),
        };
        let step = (transcript.len() / bucket_count).max(1);
        let mut lines = Vec::new();
        for seg in transcript.iter().step_by(step).take(bucket_count) {
            let mins = seg.start_ms / 60_000;
            let secs = (seg.start_ms % 60_000) / 1000;
            let snippet: String = seg.text.trim().chars().take(150).collect();
            if !snippet.is_empty() {
                if matches!(style, SummaryStyle::Chapters) {
                    lines.push(format!(
                        "#### `[{mins:02}:{secs:02}]` {}\n- {snippet}",
                        seg.speaker_name
                    ));
                } else {
                    lines.push(format!("- `[{mins:02}:{secs:02}]` {snippet}"));
                }
            }
        }
        if lines.is_empty() {
            String::new()
        } else {
            let heading = if matches!(style, SummaryStyle::Chapters) {
                h_chapters
            } else {
                h_timeline
            };
            format!("\n\n### {heading}\n{}", lines.join("\n"))
        }
    } else {
        String::new()
    };

    let mut top_words: Vec<(String, usize)> = freq.into_iter().collect();
    top_words.sort_by_key(|a| std::cmp::Reverse(a.1));
    let topics: Vec<String> = top_words
        .into_iter()
        .take(6)
        .map(|(w, c)| format!("`{w}` ({c})"))
        .collect();
    let topic_str = if topics.is_empty() {
        if use_bn_headers {
            "সাধারণ আলোচনা".to_string()
        } else {
            "General conversation".to_string()
        }
    } else {
        topics.join(", ")
    };

    let overview_body = if use_bn_headers {
        format!(
            "**{} টি সেগমেন্টে** মোট **{word_count} টি শব্দ** (`{dur_mins:02}:{dur_secs:02}`)। মূল বিষয়: {topic_str}।",
            transcript.len()
        )
    } else {
        format!(
            "Captured **{word_count} words** across **{} segments** (`{dur_mins:02}:{dur_secs:02}`). Key topics: {topic_str}.",
            transcript.len()
        )
    };

    let notes_section = if user_notes.trim().is_empty() {
        String::new()
    } else {
        format!("\n\n### {h_notes}\n{}", user_notes.trim())
    };
    let notice_line = fallback_notice
        .map(|n| format!("\n\n> **Offline Summarizer Note:** {n}\n> Download a Local GGUF model or configure Ollama / BYOK in **Settings -> AI Engines** for full AI synthesis."))
        .unwrap_or_default();

    match style {
        SummaryStyle::Balanced => format!(
            "## {h_overview}: {title}\n\n{overview_body}\n\n### {h_decisions}\n{decisions_md}\n\n### {h_discussion}\n{discussed_md}{timeline_md}\n\n### {h_actions}\n{actions_md}{notes_section}{notice_line}"
        ),
        SummaryStyle::Chapters => format!(
            "## {h_overview}: {title}\n\n{overview_body}{timeline_md}\n\n### {h_decisions}\n{decisions_md}\n\n### {h_discussion}\n{discussed_md}\n\n### {h_actions}\n{actions_md}{notes_section}{notice_line}"
        ),
        SummaryStyle::ActionFocused => format!(
            "## {h_overview}: {title}\n\n{overview_body}\n\n### {h_actions}\n{actions_md}\n\n### {h_decisions}\n{decisions_md}\n\n### {h_discussion}\n{discussed_md}{notes_section}{notice_line}"
        ),
        SummaryStyle::Concise => format!(
            "## {h_overview}: {title}\n\n{overview_body}\n\n### {h_decisions}\n{decisions_md}\n\n### {h_discussion}\n{discussed_md}\n\n### {h_actions}\n{actions_md}{notes_section}{notice_line}"
        ),
    }
}

/// Discover locally installed models exposed by Ollama (`GET /api/tags`).
pub async fn discover_ollama_models(endpoint: &str) -> Result<Vec<String>> {
    let base = if endpoint.trim().is_empty() {
        "http://127.0.0.1:11434"
    } else {
        endpoint.trim().trim_end_matches('/')
    };
    let resp = HTTP_CLIENT
        .get(format!("{base}/api/tags"))
        .timeout(Duration::from_secs(4))
        .send()
        .await
        .map_err(|e| {
            LocalFlowError::Network(format!("Could not connect to Ollama at {base}: {e}"))
        })?;
    if !resp.status().is_success() {
        return Err(LocalFlowError::Network(format!(
            "Ollama returned HTTP {}",
            resp.status()
        )));
    }
    let json: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| LocalFlowError::Llm(e.to_string()))?;
    let mut names: Vec<String> = json["models"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names.dedup();
    Ok(names)
}

/// Low-level multi-provider LLM invocation defaulting to `max_tokens = 1024`.
pub async fn run_llm_prompt(
    provider: &LlmProviderConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String> {
    run_llm_prompt_with_max_tokens(provider, system_prompt, user_prompt, 1024).await
}

/// Low-level multi-provider LLM invocation with explicit `max_tokens` budget
/// (e.g. `1024` for dictation/polish, `4096` for meeting summarization).
pub async fn run_llm_prompt_with_max_tokens(
    provider: &LlmProviderConfig,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: u32,
) -> Result<String> {
    let clamped_tokens = max_tokens.clamp(64, 8192);
    match provider {
        LlmProviderConfig::DeterministicOnly => Ok(user_prompt.to_string()),
        LlmProviderConfig::LocalLlamaCpp { model_id } => {
            run_local_llama_cpp(model_id, system_prompt, user_prompt, clamped_tokens).await
        }
        LlmProviderConfig::LocalOllama { endpoint, model } => {
            let url = format!("{}/api/chat", endpoint.trim_end_matches('/'));
            let body = serde_json::json!({
                "model": model,
                "stream": false,
                "options": {
                    "num_predict": clamped_tokens
                },
                "messages": [
                    {"role": "system", "content": system_prompt},
                    {"role": "user", "content": user_prompt}
                ]
            });
            let resp = HTTP_CLIENT
                .post(&url)
                .timeout(Duration::from_secs(120))
                .json(&body)
                .send()
                .await
                .map_err(|e| LocalFlowError::Network(e.to_string()))?;
            if !resp.status().is_success() {
                return Err(LocalFlowError::Network(format!(
                    "Ollama HTTP {}",
                    resp.status()
                )));
            }
            let json: serde_json::Value = resp
                .json()
                .await
                .map_err(|e| LocalFlowError::Llm(e.to_string()))?;
            let content = json["message"]["content"].as_str().unwrap_or("");
            Ok(strip_think_blocks(content))
        }
        LlmProviderConfig::ByokOpenAiCompatible {
            provider_name,
            endpoint,
            model,
            api_key,
        } => {
            if api_key.trim().is_empty() {
                return Err(LocalFlowError::Config(format!(
                    "{provider_name} API key is empty"
                )));
            }
            let url = format!("{}/chat/completions", endpoint.trim_end_matches('/'));
            let body = serde_json::json!({
                "model": model,
                "temperature": 0.2,
                "max_tokens": clamped_tokens,
                "messages": [
                    {"role": "system", "content": system_prompt},
                    {"role": "user", "content": user_prompt}
                ]
            });
            let resp = HTTP_CLIENT
                .post(&url)
                .timeout(Duration::from_secs(120))
                .bearer_auth(api_key.trim())
                .json(&body)
                .send()
                .await
                .map_err(|e| {
                    LocalFlowError::Network(redact_secret(&e.without_url().to_string(), api_key))
                })?;
            if !resp.status().is_success() {
                let txt = resp.text().await.unwrap_or_default();
                return Err(LocalFlowError::Network(format!(
                    "{provider_name} LLM error: {}",
                    redact_secret(&txt, api_key)
                )));
            }
            let json: serde_json::Value = resp
                .json()
                .await
                .map_err(|e| LocalFlowError::Llm(e.to_string()))?;
            let content = json["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or("");
            Ok(strip_think_blocks(content))
        }
        LlmProviderConfig::ByokGemini { model, api_key } => {
            if api_key.trim().is_empty() {
                return Err(LocalFlowError::Config("Gemini API key is empty".into()));
            }
            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent"
            );
            let body = serde_json::json!({
                "systemInstruction": {"parts": [{"text": system_prompt}]},
                "contents": [{"parts": [{"text": user_prompt}]}],
                "generationConfig": {"maxOutputTokens": clamped_tokens}
            });
            let resp = HTTP_CLIENT
                .post(&url)
                .timeout(Duration::from_secs(120))
                .header("x-goog-api-key", api_key.trim())
                .json(&body)
                .send()
                .await
                .map_err(|e| {
                    LocalFlowError::Network(redact_secret(&e.without_url().to_string(), api_key))
                })?;
            if !resp.status().is_success() {
                let txt = resp.text().await.unwrap_or_default();
                return Err(LocalFlowError::Network(format!(
                    "Gemini error: {}",
                    redact_secret(&txt, api_key)
                )));
            }
            let json: serde_json::Value = resp
                .json()
                .await
                .map_err(|e| LocalFlowError::Llm(e.to_string()))?;
            let content = json["candidates"][0]["content"]["parts"][0]["text"]
                .as_str()
                .unwrap_or("");
            Ok(strip_think_blocks(content))
        }
        LlmProviderConfig::ByokAnthropic { model, api_key } => {
            if api_key.trim().is_empty() {
                return Err(LocalFlowError::Config("Anthropic API key is empty".into()));
            }
            let body = serde_json::json!({
                "model": model,
                "max_tokens": clamped_tokens,
                "system": system_prompt,
                "messages": [{"role": "user", "content": user_prompt}]
            });
            let resp = HTTP_CLIENT
                .post("https://api.anthropic.com/v1/messages")
                .timeout(Duration::from_secs(120))
                .header("x-api-key", api_key.trim())
                .header("anthropic-version", "2023-06-01")
                .json(&body)
                .send()
                .await
                .map_err(|e| {
                    LocalFlowError::Network(redact_secret(&e.without_url().to_string(), api_key))
                })?;
            if !resp.status().is_success() {
                let txt = resp.text().await.unwrap_or_default();
                return Err(LocalFlowError::Network(format!(
                    "Anthropic error: {}",
                    redact_secret(&txt, api_key)
                )));
            }
            let json: serde_json::Value = resp
                .json()
                .await
                .map_err(|e| LocalFlowError::Llm(e.to_string()))?;
            let content = json["content"][0]["text"].as_str().unwrap_or("");
            Ok(strip_think_blocks(content))
        }
    }
}

fn redact_secret(msg: &str, secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return msg.to_string();
    }
    msg.replace(trimmed, "[REDACTED]")
}

fn urlencoding_simple(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".to_string(),
            _ => format!("%{:02X}", b),
        })
        .collect()
}

#[cfg(not(target_os = "android"))]
fn optimal_llm_threads() -> usize {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    cores.saturating_sub(1).clamp(1, 10)
}

#[cfg(not(target_os = "android"))]
struct LlamaRuntimeBins {
    bin_dir: PathBuf,
    server_bin: Option<PathBuf>,
    completion_bin: Option<PathBuf>,
    cli_bin: Option<PathBuf>,
}

#[cfg(not(target_os = "android"))]
struct WarmLlamaServer {
    model_path: PathBuf,
    port: u16,
    child: std::process::Child,
    last_used: std::time::Instant,
}

#[cfg(not(target_os = "android"))]
impl Drop for WarmLlamaServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(not(target_os = "android"))]
static WARM_LLAMA_SERVER: tokio::sync::OnceCell<tokio::sync::Mutex<Option<WarmLlamaServer>>> =
    tokio::sync::OnceCell::const_new();

#[cfg(not(target_os = "android"))]
static WARM_EMBED_SERVER: tokio::sync::OnceCell<tokio::sync::Mutex<Option<WarmLlamaServer>>> =
    tokio::sync::OnceCell::const_new();

/// Cleanly terminate both warm `llama-server` and embedding server child processes (call on app exit).
pub async fn shutdown_warm_llama_servers() {
    #[cfg(not(target_os = "android"))]
    {
        if let Some(mutex) = WARM_LLAMA_SERVER.get() {
            let mut guard = mutex.lock().await;
            *guard = None;
        }
        if let Some(mutex) = WARM_EMBED_SERVER.get() {
            let mut guard = mutex.lock().await;
            *guard = None;
        }
    }
}

/// Unload any warm `llama-server` / embedding server that has been idle for at least `max_idle_secs`.
pub async fn unload_idle_llama_servers(max_idle_secs: u64) {
    #[cfg(not(target_os = "android"))]
    {
        let max_idle = Duration::from_secs(max_idle_secs);
        for slot in [&WARM_LLAMA_SERVER, &WARM_EMBED_SERVER] {
            if let Some(mutex) = slot.get() {
                let mut guard = mutex.lock().await;
                let should_drop = match guard.as_mut() {
                    Some(srv) => {
                        !matches!(srv.child.try_wait(), Ok(None))
                            || srv.last_used.elapsed() >= max_idle
                    }
                    None => false,
                };
                if should_drop {
                    *guard = None;
                }
            }
        }
    }
    #[cfg(target_os = "android")]
    let _ = max_idle_secs;
}

/// Locate downloaded offline `multilingual-e5-small` embedding GGUF model if present.
pub fn resolve_embedding_model_path(models_dir: &Path) -> Option<PathBuf> {
    for name in [
        "multilingual-e5-small-Q8_0.gguf",
        "multilingual-e5-small-q8_0.gguf",
        "multilingual-e5-small.gguf",
    ] {
        let p = models_dir.join(name);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

/// Compute a normalized 384-d multilingual semantic vector (`query:` / `passage:`) using `llama-server --embeddings`.
pub async fn compute_embedding(models_dir: &Path, text: &str, is_query: bool) -> Result<Vec<f32>> {
    #[cfg(target_os = "android")]
    {
        let _ = (models_dir, text, is_query);
        Err(LocalFlowError::Llm(
            "Embedding model execution runs on desktop PC; FTS5 search remains active.".into(),
        ))
    }

    #[cfg(not(target_os = "android"))]
    {
        let Some(model_path) = resolve_embedding_model_path(models_dir) else {
            return Err(LocalFlowError::Config(
                "Embedding model not downloaded yet.".into(),
            ));
        };
        let bins = resolve_or_bootstrap_llama_bins(models_dir)
            .await
            .ok_or_else(|| LocalFlowError::Llm("llama-server runtime unavailable.".into()))?;
        let server_bin = bins
            .server_bin
            .ok_or_else(|| LocalFlowError::Llm("llama-server binary unavailable.".into()))?;

        let port = ensure_warm_embed_server(&server_bin, &bins.bin_dir, &model_path)
            .await
            .map_err(LocalFlowError::Llm)?;

        let prefixed = if is_query {
            format!("query: {}", text.trim())
        } else {
            format!("passage: {}", text.trim())
        };
        let url = format!("http://127.0.0.1:{port}/v1/embeddings");
        let resp = HTTP_CLIENT
            .post(&url)
            .timeout(Duration::from_secs(30))
            .json(&serde_json::json!({ "input": prefixed }))
            .send()
            .await
            .map_err(|e| LocalFlowError::Network(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(LocalFlowError::Llm(format!(
                "Embedding HTTP {}",
                resp.status()
            )));
        }
        let json: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| LocalFlowError::Llm(e.to_string()))?;
        let arr = json["data"][0]["embedding"]
            .as_array()
            .ok_or_else(|| LocalFlowError::Llm("Missing embedding vector array".into()))?;
        let mut vec: Vec<f32> = arr
            .iter()
            .filter_map(|v| v.as_f64().map(|x| x as f32))
            .collect();
        let norm: f32 = vec.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 1e-8 {
            for v in &mut vec {
                *v /= norm;
            }
        }
        touch_warm_embed_server().await;
        Ok(vec)
    }
}

#[cfg(not(target_os = "android"))]
async fn touch_warm_llama_server() {
    if let Some(mutex) = WARM_LLAMA_SERVER.get() {
        let mut guard = mutex.lock().await;
        if let Some(srv) = guard.as_mut() {
            srv.last_used = std::time::Instant::now();
        }
    }
}

#[cfg(not(target_os = "android"))]
async fn touch_warm_embed_server() {
    if let Some(mutex) = WARM_EMBED_SERVER.get() {
        let mut guard = mutex.lock().await;
        if let Some(srv) = guard.as_mut() {
            srv.last_used = std::time::Instant::now();
        }
    }
}

#[cfg(not(target_os = "android"))]
async fn ensure_warm_embed_server(
    server_bin: &Path,
    bin_dir: &Path,
    model_path: &Path,
) -> std::result::Result<u16, String> {
    let mutex = WARM_EMBED_SERVER
        .get_or_init(|| async { tokio::sync::Mutex::new(None) })
        .await;
    let mut guard = mutex.lock().await;
    if let Some(existing) = guard.as_mut() {
        let alive = matches!(existing.child.try_wait(), Ok(None));
        if alive && existing.model_path == model_path {
            existing.last_used = std::time::Instant::now();
            return Ok(existing.port);
        }
    }
    *guard = None;

    let port = {
        let listener =
            std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| format!("port bind: {e}"))?;
        listener
            .local_addr()
            .map_err(|e| format!("port addr: {e}"))?
            .port()
    };

    let threads = optimal_llm_threads().to_string();
    let mut cmd = std::process::Command::new(server_bin);
    if bin_dir.is_dir() {
        cmd.current_dir(bin_dir);
    }
    cmd.arg("-m")
        .arg(model_path)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--embeddings",
            "--pooling",
            "mean",
            "-c",
            "512",
            "-t",
            &threads,
            "--no-webui",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn embed llama-server: {e}"))?;

    let health_url = format!("http://127.0.0.1:{port}/health");
    for _ in 0..160 {
        if let Ok(Some(st)) = child.try_wait() {
            return Err(format!("embed llama-server exited early with {st}"));
        }
        if let Ok(resp) = HTTP_CLIENT
            .get(&health_url)
            .timeout(Duration::from_secs(2))
            .send()
            .await
        {
            if resp.status().is_success() {
                *guard = Some(WarmLlamaServer {
                    model_path: model_path.to_path_buf(),
                    port,
                    child,
                    last_used: std::time::Instant::now(),
                });
                return Ok(port);
            }
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
    let _ = child.kill();
    let _ = child.wait();
    Err("embed llama-server health timeout".to_string())
}

/// Warm up the desktop `llama-server` in RAM with the selected GGUF model.
pub async fn prewarm_local_llm(models_dir: &Path, model_id: &str) {
    #[cfg(not(target_os = "android"))]
    {
        let Some(model_path) = resolve_gguf_model_path(models_dir, model_id) else {
            return;
        };
        if let Some(bins) = resolve_or_bootstrap_llama_bins(models_dir).await {
            if let Some(server_bin) = bins.server_bin {
                let _ = ensure_warm_llama_server(&server_bin, &bins.bin_dir, &model_path).await;
            }
        }
    }
    #[cfg(target_os = "android")]
    let _ = (models_dir, model_id);
}

#[cfg(not(target_os = "android"))]
async fn ensure_warm_llama_server(
    server_bin: &Path,
    bin_dir: &Path,
    model_path: &Path,
) -> std::result::Result<u16, String> {
    let mutex = WARM_LLAMA_SERVER
        .get_or_init(|| async { tokio::sync::Mutex::new(None) })
        .await;
    let mut guard = mutex.lock().await;

    if let Some(existing) = guard.as_mut() {
        let alive = matches!(existing.child.try_wait(), Ok(None));
        if alive && existing.model_path == model_path {
            existing.last_used = std::time::Instant::now();
            return Ok(existing.port);
        }
    }
    *guard = None;

    let port = {
        let listener =
            std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| format!("port bind: {e}"))?;
        listener
            .local_addr()
            .map_err(|e| format!("port addr: {e}"))?
            .port()
    };

    let threads = optimal_llm_threads().to_string();
    let mut cmd = std::process::Command::new(server_bin);
    if bin_dir.is_dir() {
        cmd.current_dir(bin_dir);
    }
    cmd.arg("-m")
        .arg(model_path)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "-c",
            "6144",
            "-t",
            &threads,
            "--no-webui",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn llama-server: {e}"))?;

    let health_url = format!("http://127.0.0.1:{port}/health");

    for _ in 0..200 {
        if let Ok(Some(st)) = child.try_wait() {
            return Err(format!("llama-server exited early with {st}"));
        }
        if let Ok(resp) = HTTP_CLIENT
            .get(&health_url)
            .timeout(Duration::from_secs(2))
            .send()
            .await
        {
            if resp.status().is_success() {
                *guard = Some(WarmLlamaServer {
                    model_path: model_path.to_path_buf(),
                    port,
                    child,
                    last_used: std::time::Instant::now(),
                });
                return Ok(port);
            }
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    let _ = child.kill();
    let _ = child.wait();
    Err("llama-server health timeout".to_string())
}

#[cfg(not(target_os = "android"))]
fn format_system_prompt_for_model(
    model_id: &str,
    model_path: &Path,
    system_prompt: &str,
) -> String {
    let is_qwen3 = model_id.to_ascii_lowercase().contains("qwen3")
        || model_path
            .to_string_lossy()
            .to_ascii_lowercase()
            .contains("qwen3");
    if is_qwen3 {
        if system_prompt.trim().is_empty() {
            "/no_think".to_string()
        } else {
            format!("{}\n/no_think", system_prompt.trim())
        }
    } else {
        system_prompt.trim().to_string()
    }
}

#[cfg(not(target_os = "android"))]
async fn run_via_warm_llama_server(
    port: u16,
    model_id: &str,
    model_path: &Path,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: u32,
) -> std::result::Result<String, String> {
    let sys_content = format_system_prompt_for_model(model_id, model_path, system_prompt);

    let mut messages = Vec::new();
    if !sys_content.is_empty() {
        messages.push(serde_json::json!({ "role": "system", "content": sys_content }));
    }
    messages.push(serde_json::json!({ "role": "user", "content": user_prompt }));

    let payload = serde_json::json!({
        "messages": messages,
        "temperature": 0.25,
        "max_tokens": max_tokens,
        "stream": false
    });

    let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
    let resp = HTTP_CLIENT
        .post(&url)
        .timeout(Duration::from_secs(if max_tokens > 1024 {
            180
        } else {
            90
        }))
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("llama-server request failed: {e}"))?;

    touch_warm_llama_server().await;

    if !resp.status().is_success() {
        let code = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("llama-server HTTP {code}: {body}"));
    }

    let json: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("llama-server invalid JSON: {e}"))?;
    let content = json["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("");
    let cleaned = strip_think_blocks(content);
    if cleaned.is_empty() {
        return Err("llama-server returned empty completion".to_string());
    }
    Ok(cleaned)
}

#[cfg(not(target_os = "android"))]
struct TempFileGuard(PathBuf);

#[cfg(not(target_os = "android"))]
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn run_local_llama_cpp(
    model_id: &str,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: u32,
) -> Result<String> {
    #[cfg(target_os = "android")]
    {
        let _ = (model_id, system_prompt, user_prompt, max_tokens);
        return Err(LocalFlowError::Llm(
            "Local GGUF llama-cli execution on Android requires desktop PC, Ollama, or BYOK cloud API.".into(),
        ));
    }

    #[cfg(not(target_os = "android"))]
    {
        let models_dir = get_models_dir().ok_or_else(|| {
            LocalFlowError::Config("Models directory is not initialized yet.".into())
        })?;
        let model_path = resolve_gguf_model_path(&models_dir, model_id).ok_or_else(|| {
            LocalFlowError::Config(format!(
                "Local GGUF model '{model_id}' is not downloaded yet. Download it in Settings -> Models."
            ))
        })?;

        let bins = resolve_or_bootstrap_llama_bins(&models_dir)
            .await
            .ok_or_else(|| {
                LocalFlowError::Llm(
                    "Could not locate or auto-download local llama-server/llama-cli runtime. Check network once or configure Ollama/BYOK.".into(),
                )
            })?;

        if let Some(ref server_bin) = bins.server_bin {
            if let Ok(port) = ensure_warm_llama_server(server_bin, &bins.bin_dir, &model_path).await
            {
                if let Ok(txt) = run_via_warm_llama_server(
                    port,
                    model_id,
                    &model_path,
                    system_prompt,
                    user_prompt,
                    max_tokens,
                )
                .await
                {
                    return Ok(txt);
                }
            }
        }

        let bin = bins
            .completion_bin
            .or(bins.cli_bin)
            .ok_or_else(|| LocalFlowError::Llm("No local llama executable available.".into()))?;

        let tmp_prompt =
            std::env::temp_dir().join(format!("local_flow_prompt_{}.txt", uuid::Uuid::new_v4()));
        let _tmp_guard = TempFileGuard(tmp_prompt.clone());
        tokio::fs::write(&tmp_prompt, user_prompt)
            .await
            .map_err(|e| LocalFlowError::Llm(e.to_string()))?;

        // Pass `/no_think` on cold llama-cli fallback for Qwen3 models too.
        let sys_arg = format_system_prompt_for_model(model_id, &model_path, system_prompt);
        let prompt_file_arg = tmp_prompt.clone();
        let model_arg = model_path.clone();
        let threads = optimal_llm_threads().to_string();
        let max_tok_str = max_tokens.to_string();

        let output = tokio::task::spawn_blocking(move || {
            let mut cmd = std::process::Command::new(&bin);
            if let Some(parent) = bin.parent() {
                cmd.current_dir(parent);
            }
            cmd.arg("-m").arg(&model_arg).args([
                "--single-turn",
                "--simple-io",
                "--no-display-prompt",
                "-n",
                &max_tok_str,
                "-t",
                &threads,
                "--temp",
                "0.25",
                "-c",
                "6144",
            ]);
            if !sys_arg.is_empty() {
                cmd.arg("-sys").arg(&sys_arg);
            }
            cmd.arg("-f").arg(&prompt_file_arg);

            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            cmd.output()
        })
        .await
        .map_err(|e| LocalFlowError::Llm(e.to_string()))?
        .map_err(|e| LocalFlowError::Llm(format!("Failed to launch llama-cli: {e}")))?;

        drop(_tmp_guard);

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        if !output.status.success() && stdout.trim().is_empty() {
            return Err(LocalFlowError::Llm(format!(
                "llama-cli failed ({}): {}",
                output.status,
                stderr.lines().take(6).collect::<Vec<_>>().join(" | ")
            )));
        }

        let cleaned = clean_llama_cli_output(&stdout);
        if cleaned.is_empty() {
            return Err(LocalFlowError::Llm(format!(
                "llama-cli produced empty response ({})",
                stderr.lines().take(4).collect::<Vec<_>>().join(" ")
            )));
        }
        Ok(cleaned)
    }
}

/// Remove `<think>...</think>` chain-of-thought tags (e.g. from Qwen3) while keeping clean output.
pub fn strip_think_blocks(raw: &str) -> String {
    let mut s = raw.to_string();
    while let Some(start) = s.find("<think>") {
        if let Some(end_rel) = s[start..].find("</think>") {
            let end = start + end_rel + "</think>".len();
            s.replace_range(start..end, "");
        } else {
            s.truncate(start);
            break;
        }
    }
    s.trim()
        .trim_end_matches("<|im_end|>")
        .trim_end_matches("<|eot_id|>")
        .trim_end_matches("<end_of_turn>")
        .trim()
        .to_string()
}

#[cfg_attr(target_os = "android", allow(dead_code))]
fn clean_llama_cli_output(raw: &str) -> String {
    let without_think = strip_think_blocks(raw);
    let mut lines: Vec<&str> = Vec::new();
    let mut seen_content = false;
    for line in without_think.lines() {
        let t = line.trim();
        let is_banner_glyph = !t.is_empty()
            && t.chars().all(|c| {
                matches!(c, '█' | '▀' | '▄' | '▌' | '▐' | '─' | '│' | '═' | ' ') || c == '░'
            });
        if is_banner_glyph
            || t == "Loading model..."
            || t.starts_with("build      :")
            || t.starts_with("model      :")
            || t.starts_with("modalities :")
            || t == "available commands:"
            || t.starts_with("/exit")
            || t.starts_with("/regen")
            || t.starts_with("/clear")
            || t.starts_with("/read")
            || t.starts_with("[ Prompt:")
            || t == "Exiting..."
            || t == "> EOF by user"
            || t == "[end of text]"
            || t == "<|im_end|>"
            || t == "<|eot_id|>"
            || t == "<end_of_turn>"
        {
            continue;
        }
        // Strip interactive `> <user prompt>` echo line emitted by llama-cli b13265 before the answer
        if !seen_content && (t == ">" || t.starts_with("> ")) {
            continue;
        }
        if !t.is_empty() {
            seen_content = true;
        }
        lines.push(line.trim_end());
    }
    lines
        .join("\n")
        .trim()
        .trim_end_matches("<|im_end|>")
        .trim_end_matches("<|eot_id|>")
        .trim_end_matches("<end_of_turn>")
        .trim_end_matches("> ")
        .trim()
        .to_string()
}

#[cfg(not(target_os = "android"))]
async fn resolve_or_bootstrap_llama_bins(models_dir: &Path) -> Option<LlamaRuntimeBins> {
    let (srv_name, comp_name, cli_name) = if cfg!(target_os = "windows") {
        ("llama-server.exe", "llama-completion.exe", "llama-cli.exe")
    } else {
        ("llama-server", "llama-completion", "llama-cli")
    };
    let bin_dir = models_dir.join("bin").join("llama");
    let srv_path = bin_dir.join(srv_name);
    let comp_path = bin_dir.join(comp_name);
    let cli_path = bin_dir.join(cli_name);
    if srv_path.exists() {
        return Some(LlamaRuntimeBins {
            bin_dir,
            server_bin: Some(srv_path),
            completion_bin: comp_path.exists().then_some(comp_path),
            cli_bin: cli_path.exists().then_some(cli_path),
        });
    }

    if let Ok(st) = std::process::Command::new(srv_name)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        if st.success() {
            return Some(LlamaRuntimeBins {
                bin_dir,
                server_bin: Some(PathBuf::from(srv_name)),
                completion_bin: Some(PathBuf::from(comp_name)),
                cli_bin: Some(PathBuf::from(cli_name)),
            });
        }
    }

    static LLAMA_BOOT_LOCK: tokio::sync::OnceCell<tokio::sync::Mutex<()>> =
        tokio::sync::OnceCell::const_new();
    let mutex = LLAMA_BOOT_LOCK
        .get_or_init(|| async { tokio::sync::Mutex::new(()) })
        .await;
    let _guard = mutex.lock().await;
    if srv_path.exists() {
        return Some(LlamaRuntimeBins {
            bin_dir,
            server_bin: Some(srv_path),
            completion_bin: comp_path.exists().then_some(comp_path),
            cli_bin: cli_path.exists().then_some(cli_path),
        });
    }

    tokio::fs::create_dir_all(&bin_dir).await.ok()?;

    #[cfg(target_os = "windows")]
    {
        let url = if cfg!(target_arch = "aarch64") {
            "https://github.com/ggml-org/llama.cpp/releases/download/b13265/llama-b13265-bin-win-cpu-arm64.zip"
        } else {
            "https://github.com/ggml-org/llama.cpp/releases/download/b13265/llama-b13265-bin-win-cpu-x64.zip"
        };
        if let Ok(resp) = HTTP_CLIENT
            .get(url)
            .timeout(Duration::from_secs(120))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(bytes) = resp.bytes().await {
                    let bin_dir_clone = bin_dir.clone();
                    let _ =
                        tokio::task::spawn_blocking(move || -> std::result::Result<(), String> {
                            let reader = std::io::Cursor::new(bytes);
                            let mut archive =
                                zip::ZipArchive::new(reader).map_err(|e| e.to_string())?;
                            for i in 0..archive.len() {
                                let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
                                if file.is_dir() {
                                    continue;
                                }
                                let Some(name) = file.name().rsplit('/').next() else {
                                    continue;
                                };
                                if name.ends_with(".dll")
                                    || name == "llama-server.exe"
                                    || name == "llama-completion.exe"
                                    || name == "llama-cli.exe"
                                {
                                    let dst = bin_dir_clone.join(name);
                                    let mut out =
                                        std::fs::File::create(&dst).map_err(|e| e.to_string())?;
                                    std::io::copy(&mut file, &mut out)
                                        .map_err(|e| e.to_string())?;
                                }
                            }
                            Ok(())
                        })
                        .await;
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        let url = if cfg!(target_arch = "aarch64") {
            "https://github.com/ggml-org/llama.cpp/releases/download/b13265/llama-b13265-bin-ubuntu-arm64.tar.gz"
        } else {
            "https://github.com/ggml-org/llama.cpp/releases/download/b13265/llama-b13265-bin-ubuntu-x64.tar.gz"
        };
        if let Ok(resp) = HTTP_CLIENT
            .get(url)
            .timeout(Duration::from_secs(120))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(bytes) = resp.bytes().await {
                    let tgz = std::env::temp_dir()
                        .join(format!("llama_bin_{}.tar.gz", uuid::Uuid::new_v4()));
                    let _tgz_guard = TempFileGuard(tgz.clone());
                    if tokio::fs::write(&tgz, &bytes).await.is_ok() {
                        match tokio::process::Command::new("tar")
                            .args(["-xzf"])
                            .arg(&tgz)
                            .args(["-C"])
                            .arg(&bin_dir)
                            .arg("--strip-components=1")
                            .status()
                            .await
                        {
                            Ok(status) if status.success() => {}
                            Ok(status) => {
                                tracing::warn!(
                                    "Failed to extract llama.cpp tarball (exit status {status})"
                                );
                            }
                            Err(err) => {
                                tracing::warn!("Failed to spawn tar to extract llama.cpp: {err}");
                            }
                        }
                    }
                }
            }
        }
    }

    // Also accept legacy `models_dir/bin/llama-cli.exe` if offline upgrade failed
    let legacy_cli = models_dir.join("bin").join(cli_name);
    let final_srv = srv_path.exists().then_some(srv_path);
    let final_comp = comp_path.exists().then_some(comp_path);
    let final_cli = cli_path
        .exists()
        .then_some(cli_path)
        .or_else(|| legacy_cli.exists().then_some(legacy_cli));

    if final_srv.is_some() || final_comp.is_some() || final_cli.is_some() {
        Some(LlamaRuntimeBins {
            bin_dir,
            server_bin: final_srv,
            completion_bin: final_comp,
            cli_bin: final_cli,
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    #[test]
    fn fast_deterministic_dictation_skips_llm_and_preserves_style_and_backtrack() {
        let styles = HashMap::from([(StyleTab::Work, FlowStyle::Casual)]);
        let ctx = ActiveWindowContext {
            category: local_flow_core::AppCategory::WorkMessaging,
            ..Default::default()
        };
        let out = process_dictation_fast(
            "um let's meet at 3, scratch that, let's meet at 4",
            CleanupLevel::Medium,
            true,
            &[],
            &styles,
            &ctx,
            false,
        );
        assert_eq!(out.applied_style, FlowStyle::Casual);
        assert!(out.formatted_text.contains("meet at 4"));
        assert!(!out.formatted_text.contains("meet at 3"));
    }

    #[test]
    fn backtrack_removes_false_starts_without_breaking_normal_actually() {
        assert_eq!(
            apply_backtrack("Let's meet at two, scratch that, let's meet at four"),
            "let's meet at four"
        );
        assert_eq!(
            apply_backtrack("I actually really enjoyed the movie"),
            "I actually really enjoyed the movie"
        );
    }

    #[test]
    fn styles_and_dictionary_work_together() {
        let dict = vec![DictionaryEntry {
            id: "1".into(),
            phrase: "whispr".into(),
            replacement: Some("Local Flow".into()),
            replacement_html: None,
            is_snippet: false,
            is_starred: false,
            manual_entry: true,
            source: "manual".into(),
            frequency_used: 0,
            last_used: None,
            created_at: Utc::now(),
            modified_at: Utc::now(),
            is_deleted: false,
            case_sensitive: false,
            whole_word: true,
            category: None,
        }];
        let (txt, ids, count) = apply_dictionary_and_snippets("um hello whispr", &dict, None);
        assert_eq!(ids, vec!["1"]);
        assert_eq!(count, 1);
        assert_eq!(
            apply_flow_style(&txt, FlowStyle::Excited),
            "Um hello Local Flow!"
        );
        assert_eq!(
            apply_flow_style("Hello world.", FlowStyle::VeryCasual),
            "hello world"
        );
    }

    #[test]
    fn ide_file_tagging_attaches_workspace_files() {
        let tagged =
            apply_ide_file_tagging("check main dot rs for bugs", &["src/main.rs".to_string()]);
        assert_eq!(tagged, "check @main.rs for bugs");
    }

    #[test]
    fn extractive_summarizer_builds_structured_notes() {
        let segs = vec![
            TranscriptSegment {
                entry_id: "1".into(),
                speaker_id: "s1".into(),
                speaker_name: "Video".into(),
                speaker_color: "#054d3d".into(),
                start_ms: 0,
                end_ms: 15_000,
                text: "We decided to rewrite the audio capture engine in pure Rust for lower latency.".into(),
            },
            TranscriptSegment {
                entry_id: "2".into(),
                speaker_id: "s1".into(),
                speaker_name: "Video".into(),
                speaker_color: "#054d3d".into(),
                start_ms: 15_000,
                end_ms: 35_000,
                text: "Next step is to make sure every unit test passes before releasing version zero point two point three.".into(),
            },
        ];
        let summary = generate_extractive_summary("Rust Audio Talk", &segs, "Check latency", None);
        assert!(summary.contains("## Overview: Rust Audio Talk"));
        assert!(summary.contains("### Decisions Made"));
        assert!(summary.contains("### Discussion & Ideas"));
        assert!(summary.contains("### Next Steps / Action Items"));
        assert!(summary.contains("latency"));
        assert!(summary.contains("Check latency"));
        let structured = parse_structured_summary(&summary);
        assert!(structured.decisions_md.contains("decided to rewrite"));
    }

    #[test]
    fn bengali_punctuation_style_and_utf8_chunking_work() {
        let p = apply_spoken_punctuation("আজকে মিটিং আছে দাঁড়ি পরের পয়েন্ট কমা ঠিক আছে প্রশ্নবোধক");
        assert_eq!(p, "আজকে মিটিং আছে। পরের পয়েন্ট, ঠিক আছে?");
        // Must NOT corrupt Bengali words that merely start with দাঁড়ি
        assert_eq!(
            apply_spoken_punctuation("আমরা এখানে দাঁড়িয়ে আছি"),
            bangla::normalize_nfc_and_nukta("আমরা এখানে দাঁড়িয়ে আছি")
        );
        assert_eq!(
            apply_flow_style("আজকে কাজ শেষ।", FlowStyle::Formal),
            "আজকে কাজ শেষ।"
        );
        assert_eq!(
            apply_flow_style("আজকে কাজ শেষ", FlowStyle::Formal),
            "আজকে কাজ শেষ।"
        );

        let bn_segs = vec![
            TranscriptSegment {
                entry_id: "b1".into(),
                speaker_id: "s1".into(),
                speaker_name: "বক্তা".into(),
                speaker_color: "#054d3d".into(),
                start_ms: 0,
                end_ms: 10_000,
                text: "আমাদের আগামীকালের প্রজেক্ট রিভিউ করতে হবে এবং টেস্ট চেক করতে হবে।".into(),
            },
            TranscriptSegment {
                entry_id: "b2".into(),
                speaker_id: "s1".into(),
                speaker_name: "বক্তা".into(),
                speaker_color: "#054d3d".into(),
                start_ms: 12_000,
                end_ms: 25_000,
                text: "এই ভিডিওতে আমরা পুরো আর্কিটেকচার ধাপে ধাপে বুঝবো।".into(),
            },
        ];
        let chunks = chunk_formatted_transcript(&bn_segs, 60);
        assert!(chunks.len() >= 2);
        let joined = chunks.join(" ");
        assert!(joined.contains("টেস্ট চেক করতে হবে।"));
        assert!(joined.contains("আর্কিটেকচার ধাপে ধাপে বুঝবো।"));
        let summary = generate_extractive_summary("বাংলা মিটিং", &bn_segs, "", None);
        assert!(summary.contains("- [ ]"));
        assert!(summary.contains("প্রজেক্ট"));
    }

    #[test]
    fn clean_llama_output_and_think_blocks_strip_cli_banners() {
        let noisy = "Loading model...\n██████████\nbuild      : b13265\nmodel      : qwen3\nmodalities : text\navailable commands:\n  /exit or /q\n> Hello\n<think>internal reasoning\n</think>\n## Overview\nসারাংশ তৈরি হয়েছে।\n[ Prompt: 2.1 t/s ]\nExiting...\n";
        let cleaned = clean_llama_cli_output(noisy);
        assert!(cleaned.contains("## Overview"));
        assert!(cleaned.contains("সারাংশ তৈরি হয়েছে।"));
        assert!(!cleaned.contains("available commands"));
        assert!(!cleaned.contains("internal reasoning"));
        assert!(!cleaned.contains("Exiting..."));
        assert!(!cleaned.contains("██"));
    }

    #[test]
    fn summary_output_lang_parses_and_directs() {
        assert_eq!(
            SummaryOutputLang::from_str_opt(Some("bn")),
            SummaryOutputLang::Bengali
        );
        assert_eq!(
            SummaryOutputLang::from_str_opt(Some("en")),
            SummaryOutputLang::English
        );
        assert_eq!(
            SummaryOutputLang::from_str_opt(None),
            SummaryOutputLang::Auto
        );
        assert!(SummaryOutputLang::Bengali
            .prompt_directive()
            .contains("Bengali (বাংলা)"));
    }

    #[test]
    fn translation_direction_auto_and_prompts_preserve_constraints() {
        assert_eq!(
            resolve_translation_direction(
                "আজকে আমার API endpoint ডিপ্লয় করতে হবে",
                TranslationDirection::Auto
            ),
            TranslationDirection::BnToEn
        );
        assert_eq!(
            resolve_translation_direction(
                "Let us review the pull request tomorrow morning",
                TranslationDirection::Auto
            ),
            TranslationDirection::EnToBn
        );
        let p_en = build_translation_system_prompt(TranslationDirection::BnToEn, FlowStyle::Formal);
        assert!(p_en.contains("English"));
        assert!(p_en.contains("code identifiers"));
        assert!(p_en.contains("URLs"));
        assert!(!has_usable_llm(&LlmProviderConfig::DeterministicOnly));
    }

    #[test]
    fn bn_proofread_handles_five_bad_bangla_sentences_safely_offline() {
        let bad_cases = [
            // Wrong kar + missing yuktakshar
            "আমী কালকে অভিস যাব এবং মিতিং করব।",
            // Missing yuktakshar + spelling mistake
            "বিজ্ঞান আর পযুক্তি আমাদের জিবন সহজ করছে।",
            // Wrong anusvara / chandrabindu + verb spelling
            "আপনারা সবাই ভলো থাকবেন আশা কোরি।",
            // English-mix punctuation & spacing
            "আজকে Rust এবং GitHub দিয়ে ভয়েস অ্যাপ আপডেট করব কমা ঠিক আছে দাঁড়ি",
            // Spoken mixed Banglish grammar
            "দয়া করে ডাটাবেস ব্যাকআপ টা চ্যাক করো এবং আমাকে জানায়ো।",
        ];

        assert!(BN_PROOFREAD_DIRECTIVE.contains("Do NOT translate"));
        assert!(BN_PROOFREAD_DIRECTIVE.contains("yuktakshar"));
        assert!(BN_PROOFREAD_DIRECTIVE.contains("Banglish"));

        let rt = tokio::runtime::Runtime::new().unwrap();
        for sample in bad_cases {
            // Confirm spoken punctuation & Bengali detection work without corrupting Banglish script
            let cleaned = apply_spoken_punctuation(sample);
            assert!(is_predominantly_bengali(&cleaned));
            // Without an LLM model downloaded, proofread gracefully returns Config error instead of hanging/panicking
            let res = rt.block_on(proofread_bengali_text(
                &cleaned,
                &LlmProviderConfig::DeterministicOnly,
            ));
            assert!(res.is_err());
        }
    }

    #[tokio::test]
    #[ignore = "requires local GGUF model on disk"]
    async fn integration_local_gguf_proofread_and_translate() {
        let Some(dir) = get_models_dir() else {
            return;
        };
        let Some(model_id) = ["qwen3-1.7b-instruct-q4", "gemma-3-4b-it-q4"]
            .into_iter()
            .find(|id| resolve_gguf_model_path(&dir, id).is_some())
        else {
            return;
        };
        let cfg = LlmProviderConfig::LocalLlamaCpp {
            model_id: model_id.into(),
        };
        let proof = proofread_bengali_text("আমী কালকে অফিসে যাব এবং মিটিং করব।", &cfg)
            .await
            .unwrap();
        assert!(!proof.trim().is_empty());
        let tr = translate_text(
            "আজকে বিকেল চারটায় মিটিং আছে।",
            TranslationDirection::BnToEn,
            FlowStyle::Formal,
            &cfg,
        )
        .await
        .unwrap();
        assert!(tr.is_ascii() || !tr.is_empty());
    }

    #[test]
    fn post_dictation_chips_offline_fallbacks_work_and_preserve_todos() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let det = LlmProviderConfig::DeterministicOnly;

        let formal = rt
            .block_on(run_post_dictation_chip(
                "Make formal",
                "um let us deploy tomorrow",
                &det,
            ))
            .unwrap();
        assert_eq!(formal, "Let us deploy tomorrow.");

        let shorter = rt
            .block_on(run_post_dictation_chip(
                "Make shorter",
                "um I mean let us ship today.",
                &det,
            ))
            .unwrap();
        assert_eq!(shorter, "Let us ship today.");

        let todos = rt
            .block_on(run_post_dictation_chip(
                "Extract todos",
                "Check build logs। Update readme.",
                &det,
            ))
            .unwrap();
        assert!(todos.contains("- [ ] Check build logs"));
        assert!(todos.contains("- [ ] Update readme"));

        let tr_err = rt.block_on(run_post_dictation_chip(
            "বাংলা⇄EN Translate",
            "আজকে মিটিং আছে।",
            &det,
        ));
        assert!(tr_err.is_err());
    }

    #[test]
    fn parses_english_and_bengali_relative_due_dates_without_guessing() {
        let base = chrono::DateTime::parse_from_rfc3339("2026-12-17T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc); // Thursday

        let (t1, d1) = parse_action_item_with_due("- [ ] Finish the report by Friday 3pm", base);
        assert_eq!(t1, "Finish the report by Friday 3pm");
        assert_eq!(d1.unwrap().to_rfc3339(), "2026-12-18T15:00:00+00:00");

        let (t2, d2) = parse_action_item_with_due("- [ ] কাল সকাল ৯টায় ক্লায়েন্ট কল", base);
        assert!(t2.contains("কাল সকাল"));
        assert_eq!(d2.unwrap().to_rfc3339(), "2026-12-18T09:00:00+00:00");

        let (_, d3) = parse_action_item_with_due("- [ ] পরশু বিকাল ৪টায় ডিপ্লয়", base);
        assert_eq!(d3.unwrap().to_rfc3339(), "2026-12-19T16:00:00+00:00");

        let (t4, d4) =
            parse_action_item_with_due("- [ ] Submit tax audit · due: 2026-12-22T14:30:00Z", base);
        assert_eq!(t4, "Submit tax audit");
        assert_eq!(d4.unwrap().to_rfc3339(), "2026-12-22T14:30:00+00:00");

        let (t5, d5) = parse_action_item_with_due("- [ ] Review architecture docs", base);
        assert_eq!(t5, "Review architecture docs");
        assert!(d5.is_none());
    }

    #[test]
    fn generates_valid_rfc5545_ics_with_vtodo_and_valarm() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-17T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let due = chrono::DateTime::parse_from_rfc3339("2026-12-18T15:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let todos = vec![TodoItem {
            id: "todo-42".into(),
            meeting_id: Some("meet-7".into()),
            title: "Ship release, check notes".into(),
            status: "open".into(),
            sort_order: 0,
            created_at: now,
            modified_at: now,
            due_at: Some(due),
            remind_at: Some(due),
            fired_at: None,
            assignee_contact_id: None,
            priority: None,
        }];
        let ics = generate_meeting_ics("Weekly Sync", "meet-7", &todos, now);
        assert!(ics.contains("BEGIN:VCALENDAR"));
        assert!(ics.contains("BEGIN:VTODO"));
        assert!(ics.contains("UID:todo-42@localflow.app"));
        assert!(ics.contains("DUE:20261218T150000Z"));
        assert!(ics.contains("BEGIN:VALARM"));
        assert!(ics.contains("TRIGGER:-PT0M"));
        assert!(ics.contains("END:VTODO"));
        assert!(ics.contains("END:VCALENDAR"));
    }

    fn make_entry(
        id: &str,
        phrase: &str,
        replacement: Option<&str>,
        is_snippet: bool,
    ) -> DictionaryEntry {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "phrase": phrase,
            "replacement": replacement,
            "replacement_html": null,
            "is_snippet": is_snippet,
            "is_starred": false,
            "manual_entry": true,
            "source": "manual",
            "frequency_used": 0,
            "last_used": null,
            "created_at": Utc::now().to_rfc3339(),
            "modified_at": Utc::now().to_rfc3339(),
            "is_deleted": false
        }))
        .unwrap()
    }

    #[test]
    fn mixed_bengali_banglish_examples_survive_full_pipeline_intact() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let ctx = ActiveWindowContext::default();
        let styles = HashMap::new();
        let ex1 = "এই গেমটা তো পুরা AI দিয়ে তৈরি বস্তু মনে হয়, হ্যাঁ?";
        let out1 = rt.block_on(process_dictation(
            ex1,
            CleanupLevel::Medium,
            true,
            &[],
            &styles,
            &ctx,
            false,
            &LlmProviderConfig::DeterministicOnly,
        ));
        assert_eq!(out1.formatted_text, bangla::normalize_nfc_and_nukta(ex1));
        assert!(is_predominantly_bengali(&out1.formatted_text));

        let ex2 = "ফ্রি কোর্সের অ্যানিমেশন রেখে 50,000-40,000 টাকার উল্লেখ বাদ যাবে।";
        let out2 = rt.block_on(process_dictation(
            ex2,
            CleanupLevel::Medium,
            true,
            &[],
            &styles,
            &ctx,
            false,
            &LlmProviderConfig::DeterministicOnly,
        ));
        assert_eq!(out2.formatted_text, bangla::normalize_nfc_and_nukta(ex2));
        assert!(out2.formatted_text.contains("50,000-40,000"));
    }

    #[test]
    fn backtrack_replaces_last_clause_and_handles_bangla_cues_and_repeats() {
        // Replaces ONLY last clause, keeping earlier sentences/clauses!
        assert_eq!(
            apply_backtrack("We should ship Monday. Meet at 2, scratch that, meet at 4"),
            "We should ship Monday. meet at 4"
        );
        assert_eq!(
            apply_backtrack("Hi John, tomorrow at 3, never mind, Friday at 2"),
            "Hi John, Friday at 2"
        );
        // End-of-text backtrack
        assert_eq!(
            apply_backtrack("First item. Call Bob at 5, scratch that."),
            "First item."
        );
        assert_eq!(apply_backtrack("Let's meet at two, scratch that"), "");
        // Repeated backtracks
        assert_eq!(
            apply_backtrack("meet at 2, scratch that, meet at 3, never mind, meet at 4"),
            "meet at 4"
        );
        // Bengali backtrack cues
        assert_eq!(
            apply_backtrack("মিটিং শুরু হবে। কাল যাব, ভুল বললাম, পরশু যাব।"),
            "মিটিং শুরু হবে। পরশু যাব।"
        );
        assert_eq!(
            apply_backtrack("পিজ্জা অর্ডার করো, বাদ দাও, বার্গার অর্ডার করো"),
            "বার্গার অর্ডার করো"
        );
        assert_eq!(
            apply_backtrack("দশটায় আসবো আসলে বলতে চেয়েছিলাম এগারোটায় আসবো"),
            bangla::normalize_nfc_and_nukta("এগারোটায় আসবো")
        );
        assert_eq!(apply_backtrack("দাম ৫০০ টাকা না না মানে ৪০০ টাকা"), "৪০০ টাকা");
        assert_eq!(
            apply_backtrack("বাজেট বাড়াও, থাক, আগেরটাই ঠিক আছে"),
            "আগেরটাই ঠিক আছে"
        );
        assert_eq!(apply_backtrack("কালকে পাঠাব সরি পরশু পাঠাব"), "পরশু পাঠাব");
        // False-positive safety (word boundaries + imperative থাক)
        assert_eq!(apply_backtrack("আপনারা সবাই ভালো থাকবেন"), "আপনারা সবাই ভালো থাকবেন");
        assert_eq!(apply_backtrack("সরিষা তেল লাগবে"), "সরিষা তেল লাগবে");
        assert_eq!(apply_backtrack("সবাই ভালো থাক"), "সবাই ভালো থাক");
    }

    #[test]
    fn dictionary_longest_match_non_chaining_dollar_literal_and_bangla_boundaries() {
        let entries = vec![
            make_entry("1", "new york", Some("New York City"), false),
            make_entry("2", "new york times", Some("NYT"), false),
            make_entry("3", "sig", Some("Best regards, Local Flow"), true),
            make_entry("4", "flow", Some("FLOW_MODIFIED"), false),
            make_entry("5", "price", Some("$100"), false),
            make_entry("6", "দিবা", Some("দীপা"), false),
            make_entry("7", "whispr", Some("Local Flow"), false),
            make_entry("8", "keep", None, false),
        ];

        // Longest match wins ("new york times" before "new york"), snippet output NOT chained into "flow",
        // literal "$100" NOT regex-expanded, দিবা NOT matched inside দিবাকর, possessive 's works,
        // occurrence count counts actual replacements (not entries, not no-op "keep")!
        let (out, ids, count) = apply_dictionary_and_snippets(
            "read new york times and sig; price price; দিবাকর এবং দিবা; whispr's app; keep",
            &entries,
            None,
        );
        assert!(out.contains("NYT"));
        assert!(!out.contains("New York City times"));
        assert!(out.contains("Best regards, Local Flow"));
        assert!(!out.contains("FLOW_MODIFIED"));
        assert!(out.contains("$100 $100"));
        assert!(out.contains("দিবাকর এবং দীপা"));
        assert!(out.contains("Local Flow's app"));
        assert!(!ids.contains(&"8".to_string())); // no-op not counted
        assert_eq!(count, 6); // 1 NYT + 1 sig + 2 price + 1 দিবা + 1 whispr

        // Snippet placeholder locking protects snippets from LLM pass
        let (masked, _, _, slots) =
            apply_dictionary_and_snippets_with_placeholders("please add sig", &entries, None);
        assert_eq!(slots.len(), 1);
        assert!(masked.contains(&slots[0].0));
        assert!(!masked.contains("Best regards"));
    }

    #[test]
    fn flow_styles_prevent_dari_bang_and_preserve_i_acronyms_and_protected_terms() {
        // Never emit `।!` or `.!`
        assert_eq!(
            apply_flow_style("আজকে কাজ শেষ।", FlowStyle::Excited),
            "আজকে কাজ শেষ!"
        );
        assert_eq!(
            apply_flow_style("Great job.", FlowStyle::Excited),
            "Great job!"
        );
        assert!(!apply_flow_style("হ্যালো বন্ধু।", FlowStyle::Excited).contains("।!"));

        // Casual strips trailing `।` and `.`
        assert_eq!(
            apply_flow_style("আজকে কাজ শেষ।", FlowStyle::Casual),
            "আজকে কাজ শেষ"
        );
        assert_eq!(
            apply_flow_style("All good today.", FlowStyle::Casual),
            "All good today"
        );

        // VeryCasual preserves "I", "I'm", acronyms (AI, API, PDF), and protected dictionary terms!
        let protected = vec!["Local Flow".to_string(), "GitHub".to_string()];
        assert_eq!(
            apply_flow_style_with_protected(
                "I'm building AI and API tools for PDF in Local Flow on GitHub.",
                FlowStyle::VeryCasual,
                &protected
            ),
            "I'm building AI and API tools for PDF in Local Flow on GitHub"
        );
        assert_eq!(
            apply_flow_style("আজকে কাজ শেষ।", FlowStyle::VeryCasual),
            "আজকে কাজ শেষ"
        );
    }

    #[test]
    fn deadline_parser_fixes_sokal_bikal_rat_invalid_hours_and_bn_weekdays() {
        let base = chrono::DateTime::parse_from_rfc3339("2026-12-17T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc); // Thursday

        // "আজ সকাল ১০টায় মিটিং আছে" MUST be today (Dec 17 10:00), NOT tomorrow!
        let (_, d_sokal) = parse_action_item_with_due("- [ ] আজ সকাল ১০টায় মিটিং আছে", base);
        assert_eq!(d_sokal.unwrap().to_rfc3339(), "2026-12-17T10:00:00+00:00");

        // "বিকাল ৫টায়" without আজ/কাল MUST NOT falsely match "কাল" -> None!
        let (_, d_bikal_only) = parse_action_item_with_due("- [ ] বিকাল ৫টায় রিভিউ", base);
        assert!(d_bikal_only.is_none());

        // রাত ১২টা → 00:00, রাত ১টা → 01:00, রাত ৪টা → 04:00, রাত ৯টা → 21:00
        let (_, d_rat12) = parse_action_item_with_due("- [ ] আজ রাত ১২টায় ডিপ্লয়", base);
        assert_eq!(d_rat12.unwrap().to_rfc3339(), "2026-12-17T00:00:00+00:00");
        let (_, d_rat1) = parse_action_item_with_due("- [ ] কাল রাত ১টায় ব্যাকআপ", base);
        assert_eq!(d_rat1.unwrap().to_rfc3339(), "2026-12-18T01:00:00+00:00");
        let (_, d_rat4) = parse_action_item_with_due("- [ ] কাল রাত ৪টায় ক্রন জব", base);
        assert_eq!(d_rat4.unwrap().to_rfc3339(), "2026-12-18T04:00:00+00:00");
        let (_, d_rat9) = parse_action_item_with_due("- [ ] আজ রাত ৯টায় কল", base);
        assert_eq!(d_rat9.unwrap().to_rfc3339(), "2026-12-17T21:00:00+00:00");

        // Invalid hours rejected
        assert!(extract_time_hint("meeting at 13pm").is_none());
        assert!(extract_time_hint("meeting at 25pm").is_none());
        assert!(extract_time_hint("meeting at 0am").is_none());
        assert!(extract_time_hint("meeting at 24:00").is_none());
        assert!(extract_time_hint("meeting at 25:30").is_none());
        assert!(extract_time_hint("রাত ১৩টা").is_none());

        // Bengali weekdays (base is Thursday Dec 17 -> Friday Dec 18, Sunday Dec 20)
        let (_, d_fri) = parse_action_item_with_due("- [ ] শুক্রবার বিকাল ৩টায় ডেমো", base);
        assert_eq!(d_fri.unwrap().to_rfc3339(), "2026-12-18T15:00:00+00:00");
        let (_, d_sun) = parse_action_item_with_due("- [ ] রবিবারে রিপোর্ট পাঠাব", base);
        assert_eq!(d_sun.unwrap().to_rfc3339(), "2026-12-20T09:00:00+00:00");

        // Local timezone helper executes cleanly
        let (title_loc, d_loc) = parse_action_item_with_due_local("- [ ] কাল সকাল ১০টায় মিটিং");
        assert!(title_loc.contains("কাল"));
        assert!(d_loc.is_some());
    }

    #[test]
    fn ratio_detection_glossary_prompt_and_extractive_options_work() {
        // English text with >=6 Bengali chars must NOT be classified as BnToEn!
        assert_eq!(
            resolve_translation_direction(
                "Please render this বাংলায় string properly inside our React layout.",
                TranslationDirection::Auto
            ),
            TranslationDirection::EnToBn
        );

        let gp = build_translation_system_prompt_with_glossary(
            TranslationDirection::BnToEn,
            FlowStyle::Formal,
            &[
                ("লোকাল ফ্লো".into(), "Local Flow".into()),
                ("Supabase".into(), "".into()),
            ],
        );
        assert!(gp.contains("`লোকাল ফ্লো` -> `Local Flow`"));
        assert!(gp.contains("Preserve `Supabase` verbatim"));

        // Deterministic transform with rules delegates cleanly
        let rt = tokio::runtime::Runtime::new().unwrap();
        let tr = rt
            .block_on(run_transform_with_rules(
                &LlmProviderConfig::DeterministicOnly,
                "Polish",
                &["Keep concise".into()],
                &["Sample one".into()],
                "um hello world",
            ))
            .unwrap();
        assert_eq!(tr, "Hello world");

        // Extractive summary respects SummaryStyle & SummaryOutputLang
        let segs = vec![
            TranscriptSegment {
                entry_id: "1".into(),
                speaker_id: "s1".into(),
                speaker_name: "Alice".into(),
                speaker_color: "#054d3d".into(),
                start_ms: 0,
                end_ms: 15_000,
                text: "We agreed to ship the release next Monday with full Bengali support.".into(),
            },
            TranscriptSegment {
                entry_id: "2".into(),
                speaker_id: "s2".into(),
                speaker_name: "Bob".into(),
                speaker_color: "#2255aa".into(),
                start_ms: 16_000,
                end_ms: 30_000,
                text: "Maybe we could also explore a mobile widget idea later this quarter.".into(),
            },
        ];
        let chapters_bn = generate_extractive_summary_with_options(
            "রিলিজ মিটিং",
            &segs,
            "",
            None,
            SummaryStyle::Chapters,
            SummaryOutputLang::Bengali,
        );
        assert!(chapters_bn.contains("## সারাংশ: রিলিজ মিটিং"));
        assert!(chapters_bn.contains("### অধ্যায়ভিত্তিক নোট"));
        assert!(chapters_bn.contains("### চূড়ান্ত সিদ্ধান্ত"));
        assert!(chapters_bn.contains("### আলোচনা ও ধারণা"));

        let parsed_bn = parse_structured_summary(&chapters_bn);
        assert!(parsed_bn.decisions_md.contains("agreed to ship"));
        assert!(parsed_bn.discussed_md.contains("mobile widget idea"));

        let actions_en = generate_extractive_summary_with_options(
            "Release Sync",
            &segs,
            "",
            None,
            SummaryStyle::ActionFocused,
            SummaryOutputLang::English,
        );
        let action_pos = actions_en.find("### Next Steps / Action Items").unwrap();
        let dec_pos = actions_en.find("### Decisions Made").unwrap();
        assert!(action_pos < dec_pos);
    }
}

fn normalize_bengali_digits(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '০' => '0',
            '১' => '1',
            '২' => '2',
            '৩' => '3',
            '৪' => '4',
            '৫' => '5',
            '৬' => '6',
            '৭' => '7',
            '৮' => '8',
            '৯' => '9',
            other => other,
        })
        .collect()
}

fn extract_time_hint(text: &str) -> Option<NaiveTime> {
    let norm =
        normalize_bengali_digits(&bangla::normalize_nfc_and_nukta(text)).to_ascii_lowercase();
    static RE_BN_TIME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(সকাল|দুপুর|বিকাল|বিকেল|সন্ধ্যা|রাত)\s*(\d{1,2})(?::(\d{2}))?\s*টা").unwrap()
    });
    if let Some(caps) = RE_BN_TIME.captures(&norm) {
        let period = &caps[1];
        let mut h: u32 = caps[2].parse().ok()?;
        let m: u32 = caps
            .get(3)
            .and_then(|v| v.as_str().parse().ok())
            .unwrap_or(0);
        if h == 0 || h > 12 || m >= 60 {
            return None;
        }
        h = match period {
            "সকাল" => {
                if h == 12 {
                    0
                } else {
                    h
                }
            }
            "রাত" => {
                if h == 12 {
                    0
                } else if (1..=4).contains(&h) {
                    h
                } else {
                    h + 12
                }
            }
            "দুপুর" | "বিকাল" | "বিকেল" | "সন্ধ্যা" => {
                if h < 12 {
                    h + 12
                } else {
                    12
                }
            }
            _ => h,
        };
        return NaiveTime::from_hms_opt(h, m, 0);
    }

    static RE_EN_TIME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(\d{1,2})(?::(\d{2}))?\s*(am|pm)\b").unwrap());
    if let Some(caps) = RE_EN_TIME.captures(&norm) {
        let mut h: u32 = caps[1].parse().ok()?;
        let m: u32 = caps
            .get(2)
            .and_then(|v| v.as_str().parse().ok())
            .unwrap_or(0);
        let ap = &caps[3];
        if h == 0 || h > 12 || m >= 60 {
            return None;
        }
        if ap == "pm" && h < 12 {
            h += 12;
        } else if ap == "am" && h == 12 {
            h = 0;
        }
        return NaiveTime::from_hms_opt(h, m, 0);
    }

    // Optional 24-hour HH:MM time (ignore `[MM:SS]` transcript brackets and reject >=24h or >=60m).
    static RE_24H_TIME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(\d{1,2}):(\d{2})\b").unwrap());
    for caps in RE_24H_TIME.captures_iter(&norm) {
        let full = caps.get(0).unwrap();
        let before = norm[..full.start()].chars().next_back();
        let after = norm[full.end()..].chars().next();
        if before == Some('[') && after == Some(']') {
            continue;
        }
        let h: u32 = caps[1].parse().ok()?;
        let m: u32 = caps[2].parse().ok()?;
        if h >= 24 || m >= 60 {
            return None;
        }
        return NaiveTime::from_hms_opt(h, m, 0);
    }
    None
}

fn naive_in_tz_to_utc<Tz: TimeZone>(
    tz: &Tz,
    date: NaiveDate,
    time: NaiveTime,
) -> Option<DateTime<Utc>> {
    let ndt = date.and_time(time);
    match tz.from_local_datetime(&ndt) {
        chrono::LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
        chrono::LocalResult::Ambiguous(early, _) => Some(early.with_timezone(&Utc)),
        chrono::LocalResult::None => {
            // Shift forward 1 hour across spring-forward DST gaps.
            tz.from_local_datetime(&(ndt + chrono::Duration::hours(1)))
                .earliest()
                .map(|dt| dt.with_timezone(&Utc))
        }
    }
}

/// Parse an extracted action item relative to the machine's `chrono::Local` timezone,
/// converting any resolved deadline cleanly into UTC.
pub fn parse_action_item_with_due_local(raw_line: &str) -> (String, Option<DateTime<Utc>>) {
    parse_action_item_with_due_tz(raw_line, Local::now())
}

/// Parse an extracted action item (`- [ ] Task · due: <ISO>` or explicit EN/বাংলা deadline keywords)
/// using the timezone carried by `reference`, returning UTC `DateTime<Utc>`.
/// Unknown dates strictly return `None` without guessing.
pub fn parse_action_item_with_due_tz<Tz: TimeZone>(
    raw_line: &str,
    reference: DateTime<Tz>,
) -> (String, Option<DateTime<Utc>>) {
    let stripped = raw_line
        .trim()
        .trim_start_matches("- [ ] ")
        .trim_start_matches("* [ ] ")
        .trim();
    let norm_stripped = bangla::normalize_nfc_and_nukta(stripped);

    if let Some(pos) = stripped.to_ascii_lowercase().find("· due:") {
        let clean_title = stripped[..pos].trim().to_string();
        let raw_date = stripped[pos + "· due:".len()..].trim();
        let parsed = DateTime::parse_from_rfc3339(raw_date)
            .map(|dt| dt.with_timezone(&Utc))
            .ok()
            .or_else(|| {
                NaiveDate::parse_from_str(raw_date, "%Y-%m-%d")
                    .ok()
                    .and_then(|d| {
                        naive_in_tz_to_utc(
                            &reference.timezone(),
                            d,
                            NaiveTime::from_hms_opt(9, 0, 0).unwrap(),
                        )
                    })
            })
            .or_else(|| {
                NaiveDateTime::parse_from_str(raw_date, "%Y-%m-%dT%H:%M:%S")
                    .ok()
                    .map(|ndt| DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc))
            });
        if !clean_title.is_empty() {
            return (clean_title, parsed);
        }
    }

    let time = extract_time_hint(&norm_stripped)
        .unwrap_or_else(|| NaiveTime::from_hms_opt(9, 0, 0).unwrap());
    let low = norm_stripped.to_ascii_lowercase();
    let ref_date = reference.date_naive();
    let tz = reference.timezone();

    // Explicit YYYY-MM-DD in line
    static RE_ISO_DATE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(20\d{2}-\d{2}-\d{2})\b").unwrap());
    if let Some(caps) = RE_ISO_DATE.captures(&low) {
        if let Ok(d) = NaiveDate::parse_from_str(&caps[1], "%Y-%m-%d") {
            return (stripped.to_string(), naive_in_tz_to_utc(&tz, d, time));
        }
    }

    // Relative days (EN + বাংলা) with true Unicode/Bengali word boundaries so
    // `"আজ সকাল ১০টা"` and `"বিকাল ৫টা"` NEVER falsely match `"কাল"`!
    let day_offset = if bangla::contains_unicode_word(&norm_stripped, "পরশু", false)
        || bangla::contains_unicode_word(&low, "day after tomorrow", false)
    {
        Some(2)
    } else if bangla::contains_unicode_word(&norm_stripped, "আগামীকাল", false)
        || bangla::contains_unicode_word(&norm_stripped, "কালকে", false)
        || bangla::contains_unicode_word(&norm_stripped, "কাল", false)
        || bangla::contains_unicode_word(&low, "tomorrow", false)
    {
        Some(1)
    } else if bangla::contains_unicode_word(&norm_stripped, "আজকে", false)
        || bangla::contains_unicode_word(&norm_stripped, "আজ", false)
        || bangla::contains_unicode_word(&low, "today", false)
    {
        Some(0)
    } else {
        None
    };
    if let Some(days) = day_offset {
        let target = ref_date + chrono::Duration::days(days);
        return (stripped.to_string(), naive_in_tz_to_utc(&tz, target, time));
    }

    // Weekday names (English + বাংলা including locative `-ে` forms like `শুক্রবারে`).
    let en_weekdays = [
        ("monday", Weekday::Mon),
        ("tuesday", Weekday::Tue),
        ("wednesday", Weekday::Wed),
        ("thursday", Weekday::Thu),
        ("friday", Weekday::Fri),
        ("saturday", Weekday::Sat),
        ("sunday", Weekday::Sun),
    ];
    for (name, wd) in en_weekdays {
        if bangla::contains_unicode_word(&low, name, false) {
            let force_next = low.contains(&format!("next {name}"));
            let cur_num = ref_date.weekday().num_days_from_monday() as i64;
            let tgt_num = wd.num_days_from_monday() as i64;
            let mut delta = (tgt_num - cur_num).rem_euclid(7);
            if delta == 0 || force_next {
                delta += 7;
            }
            let target = ref_date + chrono::Duration::days(delta);
            return (stripped.to_string(), naive_in_tz_to_utc(&tz, target, time));
        }
    }

    let bn_weekdays = [
        ("রবিবার", "রবিবারে", Weekday::Sun),
        ("সোমবার", "সোমবারে", Weekday::Mon),
        ("মঙ্গলবার", "মঙ্গলবারে", Weekday::Tue),
        ("বুধবার", "বুধবারে", Weekday::Wed),
        ("বৃহস্পতিবার", "বৃহস্পতিবারে", Weekday::Thu),
        ("শুক্রবার", "শুক্রবারে", Weekday::Fri),
        ("শনিবার", "শনিবারে", Weekday::Sat),
    ];
    for (name, locative, wd) in bn_weekdays {
        if bangla::contains_unicode_word(&norm_stripped, name, false)
            || bangla::contains_unicode_word(&norm_stripped, locative, false)
        {
            let force_next = bangla::contains_unicode_word(&norm_stripped, "আগামী", false)
                || bangla::contains_unicode_word(&norm_stripped, "সামনের", false);
            let cur_num = ref_date.weekday().num_days_from_monday() as i64;
            let tgt_num = wd.num_days_from_monday() as i64;
            let mut delta = (tgt_num - cur_num).rem_euclid(7);
            if delta == 0 || force_next {
                delta += 7;
            }
            let target = ref_date + chrono::Duration::days(delta);
            return (stripped.to_string(), naive_in_tz_to_utc(&tz, target, time));
        }
    }

    (stripped.to_string(), None)
}

/// Deterministic UTC-referenced action item parser (kept for backward compatibility and tests).
/// Unknown dates strictly return `None` without guessing.
pub fn parse_action_item_with_due(
    raw_line: &str,
    reference: DateTime<Utc>,
) -> (String, Option<DateTime<Utc>>) {
    parse_action_item_with_due_tz(raw_line, reference)
}

fn escape_ics_text(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace(';', "\\;")
        .replace(',', "\\,")
}

/// Generate a valid RFC 5545 `.ics` calendar file with `VTODO` + `VALARM` items for a meeting.
pub fn generate_meeting_ics(
    meeting_title: &str,
    meeting_id: &str,
    todos: &[TodoItem],
    now: DateTime<Utc>,
) -> String {
    let dtstamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let desc = escape_ics_text(&format!("Meeting: {meeting_title} ({meeting_id})"));
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".to_string(),
        "PRODID:-//Local Flow//Meeting Action Items//EN".to_string(),
        "CALSCALE:GREGORIAN".to_string(),
    ];

    for t in todos {
        let status = if t.status == "done" {
            "COMPLETED"
        } else {
            "NEEDS-ACTION"
        };
        let summary = escape_ics_text(&t.title);
        lines.push("BEGIN:VTODO".to_string());
        lines.push(format!("UID:{}@localflow.app", t.id));
        lines.push(format!("DTSTAMP:{dtstamp}"));
        lines.push(format!("SUMMARY:{summary}"));
        lines.push(format!("DESCRIPTION:{desc}"));
        lines.push(format!("STATUS:{status}"));

        let effective_due = t.due_at.or(t.remind_at);
        if let Some(due) = effective_due {
            let formatted = due.format("%Y%m%dT%H%M%SZ").to_string();
            lines.push(format!("DTSTART:{formatted}"));
            lines.push(format!("DUE:{formatted}"));
        }
        if t.remind_at.is_some() {
            lines.push("BEGIN:VALARM".to_string());
            lines.push("ACTION:DISPLAY".to_string());
            lines.push(format!("DESCRIPTION:Reminder: {summary}"));
            lines.push("TRIGGER:-PT0M".to_string());
            lines.push("END:VALARM".to_string());
        }
        lines.push("END:VTODO".to_string());
    }

    lines.push("END:VCALENDAR".to_string());
    lines.join("\r\n") + "\r\n"
}
