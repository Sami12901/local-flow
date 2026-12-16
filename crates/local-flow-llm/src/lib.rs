use local_flow_core::{
    ActiveWindowContext, CleanupLevel, DictionaryEntry, FlowStyle, LlmProviderConfig,
    LocalFlowError, Result, StyleTab, TranscriptSegment,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

static DEFAULT_MODELS_DIR: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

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
    #[cfg(not(any(target_os = "windows", target_os = "android")))]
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

/// Complete text-processing pipeline for dictation:
/// 1) Spoken punctuation & newlines
/// 2) Backtrack self-corrections ("scratch that", "never mind", etc.)
/// 3) Auto Cleanup (None / Light / Medium) + optional LLM polish
/// 4) Dictionary misspelling fixes & context-aware Snippet expansion
/// 5) Flow Style tone adaptation (Formal / Casual / very casual / Excited!)
/// 6) Optional IDE `@file` voice tagging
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

    // If an external/local LLM is configured and cleanup is Medium, let it refine grammar & flow.
    if cleanup_level == CleanupLevel::Medium
        && !matches!(llm_provider, LlmProviderConfig::DeterministicOnly)
    {
        if let Ok(refined) = run_llm_prompt(
            llm_provider,
            "Clean up filler words, false starts, and punctuation in this dictated transcript while preserving exact meaning, proper nouns, and the original language (if Bengali, English, or mixed Banglish, keep each word in its natural script — do NOT translate Bengali to English). Return ONLY the cleaned text.",
            &text,
        )
        .await
        {
            if !refined.trim().is_empty() {
                text = refined.trim().to_string();
                corrections += 1;
            }
        }
    }

    let (with_dict, matched_ids, dict_reps) =
        apply_dictionary_and_snippets(&text, dictionary, context.surrounding_text.as_deref());
    text = with_dict;

    text = apply_flow_style(&text, style);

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
    let replacements = [
        (r"(?i)\s*\b(new paragraph)\b\s*", "\n\n"),
        (r"(?i)\s*\b(new line|line break)\b\s*", "\n"),
        (r"\s*(?:নতুন প্যারাগ্রাফ|নতুন অনুচ্ছেদ)\s*", "\n\n"),
        (r"\s*(?:নতুন লাইন)\s*", "\n"),
        (r"(?i)\s+\b(period|full stop)\b", "."),
        (r"(?i)\s+\b(dari)\b", "।"),
        (r"\s+(?:দাঁড়ি|দাঁড়ি|দাড়ি)", "।"),
        (r"(?i)\s+\bcomma\b|\s+কমা", ","),
        (
            r"(?i)\s+\bquestion mark\b|\s+(?:প্রশ্নবোধক চিহ্ন|প্রশ্নবোধক)",
            "?",
        ),
        (
            r"(?i)\s+\bexclamation (point|mark)\b|\s+(?:বিস্ময়চিহ্ন|বিস্ময়চিহ্ন)",
            "!",
        ),
        (r"(?i)\s+\bsemicolon\b|\s+সেমিকোলন", ";"),
        (r"(?i)\s+\bcolon\b|\s+কোলন", ":"),
        (r"(?i)\s*\bem dash\b\s*", " — "),
    ];
    let mut out = input.trim().to_string();
    for (pat, rep) in replacements {
        if let Ok(re) = Regex::new(pat) {
            out = re.replace_all(&out, rep).to_string();
        }
    }
    out
}

/// Backtrack self-correction: handles phrases like "scratch that", "never mind",
/// while preserving ordinary uses like "I actually enjoyed the movie".
pub fn apply_backtrack(input: &str) -> String {
    static RE_SCRATCH: OnceLock<Regex> = OnceLock::new();
    let re = RE_SCRATCH.get_or_init(|| {
        Regex::new(r"(?i)^(.*?)[,\s]+(?:scratch that|never mind|wait no)[,\s]+(.+)$").unwrap()
    });
    if let Some(caps) = re.captures(input) {
        if let Some(rest) = caps.get(2) {
            return rest.as_str().trim().to_string();
        }
    }

    static RE_ACTUALLY: OnceLock<Regex> = OnceLock::new();
    let re_act = RE_ACTUALLY.get_or_init(|| {
        Regex::new(r"(?i)^(.*?)[,\s]+actually[,\s]+(?:make that|i meant|let's say|say)\s+(.+)$")
            .unwrap()
    });
    if let Some(caps) = re_act.captures(input) {
        if let Some(rest) = caps.get(2) {
            return rest.as_str().trim().to_string();
        }
    }

    input.to_string()
}

/// Filler word removal, whitespace collapse, and sentence capitalization.
pub fn apply_deterministic_cleanup(input: &str, level: CleanupLevel) -> String {
    if level == CleanupLevel::None {
        return input.trim().to_string();
    }
    static RE_FILLERS: OnceLock<Regex> = OnceLock::new();
    let re_fillers =
        RE_FILLERS.get_or_init(|| Regex::new(r"(?i)\b(?:um+|uh+|erm+|ah+)\b[,\s]*").unwrap());
    let mut out = re_fillers.replace_all(input, " ").to_string();

    if level == CleanupLevel::Medium {
        static RE_MEDIUM: OnceLock<Regex> = OnceLock::new();
        let re_med = RE_MEDIUM.get_or_init(|| {
            Regex::new(r"(?i)\b(?:you know|i mean|sort of|kind of)\b[,\s]*").unwrap()
        });
        out = re_med.replace_all(&out, " ").to_string();
        for bn_filler in ["ইয়ে মানে ", "ইয়ে মানে ", "আসলে মানে "]
        {
            out = out.replace(bn_filler, "");
        }
    }

    static RE_SPACES: OnceLock<Regex> = OnceLock::new();
    let re_sp = RE_SPACES.get_or_init(|| Regex::new(r"[ \t]{2,}").unwrap());
    out = re_sp.replace_all(out.trim(), " ").to_string();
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

/// Apply Dictionary misspelling fixes and Snippet trigger expansions.
pub fn apply_dictionary_and_snippets(
    input: &str,
    entries: &[DictionaryEntry],
    surrounding_text: Option<&str>,
) -> (String, Vec<String>, i32) {
    let mut out = input.to_string();
    let mut matched_ids = Vec::new();
    let mut replacements = 0i32;

    // 1. Exact snippet trigger match or inline snippet replacement.
    for entry in entries.iter().filter(|e| e.is_snippet && !e.is_deleted) {
        if let Some(expansion) = &entry.replacement {
            let pat = format!(r"(?i)\b{}\b", regex::escape(&entry.phrase));
            if let Ok(re) = Regex::new(&pat) {
                if re.is_match(&out) {
                    let adapted = adapt_snippet_expansion(expansion, &out, surrounding_text);
                    out = re.replace_all(&out, adapted.as_str()).to_string();
                    matched_ids.push(entry.id.clone());
                    replacements += 1;
                }
            }
        }
    }

    // 2. Dictionary word/misspelling corrections.
    for entry in entries.iter().filter(|e| !e.is_snippet && !e.is_deleted) {
        let target = entry.replacement.as_deref().unwrap_or(&entry.phrase);
        let pat = format!(r"(?i)\b{}\b", regex::escape(&entry.phrase));
        if let Ok(re) = Regex::new(&pat) {
            if re.is_match(&out) {
                let updated = re.replace_all(&out, target).to_string();
                if updated != out {
                    out = updated;
                    matched_ids.push(entry.id.clone());
                    replacements += 1;
                }
            }
        }
    }

    (out, matched_ids, replacements)
}

fn adapt_snippet_expansion(expansion: &str, current: &str, surrounding: Option<&str>) -> String {
    let mid_sentence = surrounding
        .map(|s| !s.trim_end().is_empty() && !s.trim_end().ends_with(['.', '?', '!', '\n']))
        .unwrap_or(false)
        || (!current.trim().is_empty() && current.split_whitespace().count() > 2);

    if mid_sentence {
        expansion.trim_end_matches('.').to_string()
    } else {
        expansion.to_string()
    }
}

/// Apply one of Wispr Flow's 4 Flow Styles (`Formal.`, `Casual`, `very casual`, `Excited!`).
pub fn apply_flow_style(input: &str, style: FlowStyle) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match style {
        FlowStyle::Formal => {
            let mut s = capitalize_sentences(trimmed);
            if !s.ends_with(['.', '?', '!', ':', ';', '।']) {
                if s.chars().any(|c| ('\u{0980}'..='\u{09FF}').contains(&c))
                    && s.chars()
                        .last()
                        .is_some_and(|c| ('\u{0980}'..='\u{09FF}').contains(&c))
                {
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
            if sentence_count <= 10 && s.ends_with('.') && !s.ends_with("..") {
                s.pop();
            }
            s
        }
        FlowStyle::VeryCasual => {
            let mut s = trimmed.to_lowercase();
            if s.ends_with('.') && !s.ends_with("..") {
                s.pop();
            }
            s
        }
        FlowStyle::Excited => {
            let mut s = capitalize_sentences(trimmed);
            if s.ends_with('.') {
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
    let mut out = input.to_string();
    // Normalize spoken "dot" in file mentions, e.g. "main dot rs" -> "main.rs".
    if let Ok(re) = Regex::new(r"(?i)\b([a-z0-9_\-]+)\s+dot\s+([a-z0-9]{1,6})\b") {
        out = re.replace_all(&out, "$1.$2").to_string();
    }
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

/// Run an AI Transform card (Polish, Prompt Engineer, or custom user prompt + writing samples).
pub async fn run_transform(
    llm_provider: &LlmProviderConfig,
    prompt_instruction: &str,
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
    if !writing_samples.is_empty() {
        sys.push_str("\n\nMatch the user's writing style shown in these samples:\n");
        for (i, sample) in writing_samples.iter().take(3).enumerate() {
            sys.push_str(&format!("Sample {}: {}\n", i + 1, sample));
        }
    }
    let out = run_llm_prompt(llm_provider, &sys, input_text).await?;
    Ok(out.trim().to_string())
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
                "\nWrite the entire summary (section titles, takeaways, timeline, and action items) in natural, fluent Bengali (বাংলা), keeping technical/product names accurate."
            }
            Self::English => {
                "\nWrite the entire summary (section titles, takeaways, timeline, and action items) in crisp, natural English (accurately translating non-English spoken points where helpful)."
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
            Self::Balanced => "You create crisp, executive-grade notes from meeting or video transcripts. Output clean Markdown with exact sections:\n'## Overview'\n'### Key Takeaways'\n'### Timeline Highlights' (prefix bullets with `[MM:SS]`)\n'### Decisions & Important Points'\n'### Action Items' (use `- [ ] ` checkboxes).\nUse ONLY facts grounded in the transcript and user notes. Preserve the speaker's language (English, Bengali বাংলা, or bilingual Banglish) naturally.",
            Self::Chapters => "You convert videos, lectures, and long meetings into structured chapter-by-chapter study notes. Output Markdown with exact sections:\n'## Overview'\n'### Chapter Breakdown' (chronological `[MM:SS]` timestamped topic headings & concise bullets)\n'### Core Concepts & Definitions'\n'### Action Items' (use `- [ ] ` checkboxes).\nOnly use facts from the transcript and notes. Preserve English/Bengali wording where natural.",
            Self::ActionFocused => "You extract concrete commitments, owners, blockers, and decisions from meeting or video transcripts. Output Markdown with exact sections:\n'## Overview'\n'### Action Items' (every task as `- [ ] [Owner/Context] Task — timeline if stated`)\n'### Decisions Made'\n'### Open Questions & Follow-Ups'.\nOnly use facts from the transcript and notes.",
            Self::Concise => "You produce a fast TL;DR briefing from meeting or video audio. Output Markdown with exact sections:\n'## Overview' (2-3 tight sentences)\n'### Top Takeaways' (max 5 high-signal bullets with `[MM:SS]` timestamps)\n'### Action Items' (only concrete `- [ ] ` tasks).\nOnly use facts from the transcript and notes.",
        }
    }
}

/// Format transcript segments with `[MM:SS] [Speaker] Text` lines and split safely across
/// segment boundaries up to `max_chars` per chunk (zero risk of mid-UTF8 byte-index panics).
pub fn chunk_formatted_transcript(
    transcript: &[TranscriptSegment],
    max_chars: usize,
) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut cur = String::new();
    for s in transcript {
        let mins = s.start_ms / 60_000;
        let secs = (s.start_ms % 60_000) / 1000;
        let line = format!(
            "[{mins:02}:{secs:02}] [{}] {}\n",
            s.speaker_name,
            s.text.trim()
        );
        let line_chars = line.chars().count();
        let cur_chars = cur.chars().count();
        if !cur.is_empty() && cur_chars + line_chars > max_chars {
            chunks.push(cur.trim_end().to_string());
            cur.clear();
        }
        if line_chars > max_chars {
            let truncated: String = line.chars().take(max_chars).collect();
            cur.push_str(&truncated);
            cur.push('\n');
        } else {
            cur.push_str(&line);
        }
    }
    if !cur.trim().is_empty() {
        chunks.push(cur.trim_end().to_string());
    }
    chunks
}

/// Generate a structured Video/Meeting Notetaker summary (*Overview*, *Key Takeaways*, *Timeline*, *Action Items*).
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
pub async fn summarize_meeting_with_options(
    llm_provider: &LlmProviderConfig,
    title: &str,
    transcript: &[TranscriptSegment],
    user_notes: &str,
    style: SummaryStyle,
    output_lang: SummaryOutputLang,
) -> Result<String> {
    if matches!(llm_provider, LlmProviderConfig::DeterministicOnly) {
        return Ok(generate_extractive_summary(
            title, transcript, user_notes, None,
        ));
    }

    let chunks = chunk_formatted_transcript(transcript, 8_500);
    if chunks.is_empty() && user_notes.trim().is_empty() {
        return Ok(generate_extractive_summary(
            title, transcript, user_notes, None,
        ));
    }

    let sys = format!(
        "{}{}",
        style.system_instruction(),
        output_lang.prompt_directive()
    );
    let single_or_notes = if chunks.len() <= 1 {
        chunks.first().cloned().unwrap_or_default()
    } else {
        let map_sys = format!(
            "Extract key points, `[MM:SS]` timestamps, decisions, names, numbers, and action items (`- [ ] ...`) from this transcript section as concise bullets. Preserve facts & original English/Bengali terms.{}",
            output_lang.prompt_directive()
        );
        let mut part_notes = Vec::with_capacity(chunks.len());
        for (idx, chunk) in chunks.iter().take(10).enumerate() {
            let map_prompt = format!(
                "Recording: {title} (Section {} of {})\n\n{}",
                idx + 1,
                chunks.len().min(10),
                chunk
            );
            match run_llm_prompt(llm_provider, &map_sys, &map_prompt).await {
                Ok(out) if !out.trim().is_empty() => {
                    part_notes.push(format!("### Section {} Digest\n{}", idx + 1, out.trim()));
                }
                Ok(_) | Err(_) => {
                    let preview: String = chunk.chars().take(1_200).collect();
                    part_notes.push(format!("### Section {} Excerpt\n{}", idx + 1, preview));
                }
            }
        }
        part_notes.join("\n\n")
    };

    let notes_block = if user_notes.trim().is_empty() {
        "(none)".to_string()
    } else {
        user_notes.trim().to_string()
    };
    let reduce_prompt = format!(
        "Title: {title}\n\nUser Notes:\n{notes_block}\n\nTranscript / Extracted Sections:\n{single_or_notes}"
    );
    match run_llm_prompt(llm_provider, &sys, &reduce_prompt).await {
        Ok(out) if !out.trim().is_empty() => Ok(out.trim().to_string()),
        Ok(_) => Ok(generate_extractive_summary(
            title,
            transcript,
            user_notes,
            Some("AI model returned empty output; generated offline extractive summary instead."),
        )),
        Err(err) => {
            tracing::warn!(
                "LLM summarize failed ({err}); falling back to offline extractive summary"
            );
            Ok(generate_extractive_summary(
                title,
                transcript,
                user_notes,
                Some(&err.to_string()),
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
    let raw_text = transcript
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let word_count = raw_text.split_whitespace().count();
    let total_ms = transcript.last().map(|s| s.end_ms).unwrap_or(0);
    let dur_mins = total_ms / 60_000;
    let dur_secs = (total_ms % 60_000) / 1000;

    if word_count == 0 && user_notes.trim().is_empty() {
        return format!("## Overview: {title}\n\nNo spoken transcript or notes recorded yet.");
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
    for tok in raw_text.split(|c: char| !c.is_alphanumeric()) {
        let low = tok.to_lowercase();
        if low.chars().count() >= 3 && !STOP.contains(&low.as_str()) {
            *freq.entry(low).or_insert(0) += 1;
        }
    }

    let action_cues = [
        "will ",
        "need to",
        "must ",
        "should ",
        "action",
        "todo",
        "to-do",
        "decide",
        "decided",
        "agreed",
        "follow up",
        "deadline",
        "next step",
        "remember",
        "important",
        "make sure",
        "করতে হবে",
        "সিদ্ধান্ত",
        "দরকার",
        "ফলো আপ",
        "ডেডলাইন",
        "চেক করতে",
    ];
    let mut candidates: Vec<(usize, String, f64, bool)> = Vec::new();
    for (seg_idx, seg) in transcript.iter().enumerate() {
        let mins = seg.start_ms / 60_000;
        let secs = (seg.start_ms % 60_000) / 1000;
        for raw_sent in seg.text.split(['.', '!', '?', '।']) {
            let trimmed = raw_sent.trim();
            let words: Vec<&str> = trimmed.split_whitespace().collect();
            if words.len() < 4 {
                continue;
            }
            let score_sum: usize = words
                .iter()
                .map(|w| {
                    let k = w
                        .trim_matches(|c: char| !c.is_alphanumeric())
                        .to_lowercase();
                    freq.get(&k).copied().unwrap_or(0)
                })
                .sum();
            let norm_score = score_sum as f64 / (words.len() as f64).sqrt();
            let low = trimmed.to_lowercase();
            let is_action = action_cues.iter().any(|c| low.contains(c));
            let boost = if is_action { 1.35 } else { 1.0 }
                * if seg_idx == 0 || seg_idx + 1 == transcript.len() {
                    1.15
                } else {
                    1.0
                };
            let formatted = format!("[{mins:02}:{secs:02}] {}: {}", seg.speaker_name, trimmed);
            candidates.push((candidates.len(), formatted, norm_score * boost, is_action));
        }
    }

    if candidates.is_empty() {
        for (i, seg) in transcript.iter().take(6).enumerate() {
            let mins = seg.start_ms / 60_000;
            let secs = (seg.start_ms % 60_000) / 1000;
            candidates.push((
                i,
                format!(
                    "[{mins:02}:{secs:02}] {}: {}",
                    seg.speaker_name,
                    seg.text.trim()
                ),
                1.0,
                false,
            ));
        }
    }

    let mut ranked = candidates.clone();
    ranked.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    ranked.truncate(7);
    ranked.sort_by_key(|item| item.0);

    let takeaways = if ranked.is_empty() {
        "- Audio captured; add transcript or notes to summarize.".to_string()
    } else {
        ranked
            .iter()
            .map(|item| format!("- {}", item.1))
            .collect::<Vec<_>>()
            .join("\n")
    };

    let timeline_md = if transcript.len() >= 4 {
        let bucket_count = 5.min(transcript.len());
        let step = (transcript.len() / bucket_count).max(1);
        let mut lines = Vec::new();
        for seg in transcript.iter().step_by(step).take(5) {
            let mins = seg.start_ms / 60_000;
            let secs = (seg.start_ms % 60_000) / 1000;
            let snippet: String = seg.text.trim().chars().take(150).collect();
            if !snippet.is_empty() {
                lines.push(format!("- `[{mins:02}:{secs:02}]` {snippet}"));
            }
        }
        if lines.is_empty() {
            String::new()
        } else {
            format!("\n\n### Timeline Highlights\n{}", lines.join("\n"))
        }
    } else {
        String::new()
    };

    let actions: Vec<String> = candidates
        .iter()
        .filter(|c| c.3)
        .take(6)
        .map(|c| format!("- [ ] {}", c.1))
        .collect();
    let actions_md = if actions.is_empty() {
        "- Review key takeaways above and capture any follow-up steps.".to_string()
    } else {
        actions.join("\n")
    };

    let mut top_words: Vec<(String, usize)> = freq.into_iter().collect();
    top_words.sort_by_key(|a| std::cmp::Reverse(a.1));
    let topics: Vec<String> = top_words
        .into_iter()
        .take(6)
        .map(|(w, c)| format!("`{w}` ({c})"))
        .collect();

    let notes_section = if user_notes.trim().is_empty() {
        String::new()
    } else {
        format!("\n\n### Your Notes\n{}", user_notes.trim())
    };
    let notice_line = fallback_notice
        .map(|n| format!("\n\n> **Offline Summarizer Note:** {n}\n> Download a Local GGUF model or configure Ollama / BYOK in **Settings -> AI Engines** for full AI synthesis."))
        .unwrap_or_default();

    format!(
        "## Overview: {title}\n\nCaptured **{word_count} words** across **{} segments** (`{dur_mins:02}:{dur_secs:02}`). Key topics: {}.\n\n### Key Takeaways\n{takeaways}{timeline_md}\n\n### Decisions & Action Items\n{actions_md}{notes_section}{notice_line}",
        transcript.len(),
        if topics.is_empty() {
            "General conversation".to_string()
        } else {
            topics.join(", ")
        }
    )
}

/// Discover locally installed models exposed by Ollama (`GET /api/tags`).
pub async fn discover_ollama_models(endpoint: &str) -> Result<Vec<String>> {
    let base = if endpoint.trim().is_empty() {
        "http://127.0.0.1:11434"
    } else {
        endpoint.trim().trim_end_matches('/')
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .build()
        .map_err(|e| LocalFlowError::Network(e.to_string()))?;
    let resp = client
        .get(format!("{base}/api/tags"))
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

/// Low-level multi-provider LLM invocation (Local GGUF/llama.cpp, Ollama, OpenAI/Groq/OpenRouter, Gemini, Anthropic).
pub async fn run_llm_prompt(
    provider: &LlmProviderConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| LocalFlowError::Network(e.to_string()))?;
    match provider {
        LlmProviderConfig::DeterministicOnly => Ok(user_prompt.to_string()),
        LlmProviderConfig::LocalLlamaCpp { model_id } => {
            run_local_llama_cpp(model_id, system_prompt, user_prompt).await
        }
        LlmProviderConfig::LocalOllama { endpoint, model } => {
            let url = format!("{}/api/chat", endpoint.trim_end_matches('/'));
            let body = serde_json::json!({
                "model": model,
                "stream": false,
                "messages": [
                    {"role": "system", "content": system_prompt},
                    {"role": "user", "content": user_prompt}
                ]
            });
            let resp = client
                .post(&url)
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
            Ok(json["message"]["content"]
                .as_str()
                .unwrap_or("")
                .to_string())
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
                "messages": [
                    {"role": "system", "content": system_prompt},
                    {"role": "user", "content": user_prompt}
                ]
            });
            let resp = client
                .post(&url)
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
            Ok(json["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or("")
                .to_string())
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
                "contents": [{"parts": [{"text": user_prompt}]}]
            });
            let resp = client
                .post(&url)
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
            Ok(json["candidates"][0]["content"]["parts"][0]["text"]
                .as_str()
                .unwrap_or("")
                .to_string())
        }
        LlmProviderConfig::ByokAnthropic { model, api_key } => {
            if api_key.trim().is_empty() {
                return Err(LocalFlowError::Config("Anthropic API key is empty".into()));
            }
            let body = serde_json::json!({
                "model": model,
                "max_tokens": 1024,
                "system": system_prompt,
                "messages": [{"role": "user", "content": user_prompt}]
            });
            let resp = client
                .post("https://api.anthropic.com/v1/messages")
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
            Ok(json["content"][0]["text"]
                .as_str()
                .unwrap_or("")
                .to_string())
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
    cores.saturating_sub(1).clamp(4, 10)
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

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|e| format!("http client: {e}"))?;
    let health_url = format!("http://127.0.0.1:{port}/health");

    for _ in 0..200 {
        if let Ok(Some(st)) = child.try_wait() {
            return Err(format!("llama-server exited early with {st}"));
        }
        if let Ok(resp) = client.get(&health_url).send().await {
            if resp.status().is_success() {
                *guard = Some(WarmLlamaServer {
                    model_path: model_path.to_path_buf(),
                    port,
                    child,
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
async fn run_via_warm_llama_server(
    port: u16,
    model_id: &str,
    model_path: &Path,
    system_prompt: &str,
    user_prompt: &str,
) -> std::result::Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|e| format!("http client: {e}"))?;

    let is_qwen3 = model_id.to_ascii_lowercase().contains("qwen3")
        || model_path
            .to_string_lossy()
            .to_ascii_lowercase()
            .contains("qwen3");
    let sys_content = if is_qwen3 {
        if system_prompt.trim().is_empty() {
            "/no_think".to_string()
        } else {
            format!("{}\n/no_think", system_prompt.trim())
        }
    } else {
        system_prompt.trim().to_string()
    };

    let mut messages = Vec::new();
    if !sys_content.is_empty() {
        messages.push(serde_json::json!({ "role": "system", "content": sys_content }));
    }
    messages.push(serde_json::json!({ "role": "user", "content": user_prompt }));

    let payload = serde_json::json!({
        "messages": messages,
        "temperature": 0.25,
        "max_tokens": 1024,
        "stream": false
    });

    let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
    let resp = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("llama-server request failed: {e}"))?;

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

async fn run_local_llama_cpp(
    model_id: &str,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String> {
    #[cfg(target_os = "android")]
    {
        let _ = (model_id, system_prompt, user_prompt);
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
        tokio::fs::write(&tmp_prompt, user_prompt)
            .await
            .map_err(|e| LocalFlowError::Llm(e.to_string()))?;

        let sys_arg = system_prompt.trim().to_string();
        let prompt_file_arg = tmp_prompt.clone();
        let model_arg = model_path.clone();
        let threads = optimal_llm_threads().to_string();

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
                "1024",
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

        let _ = tokio::fs::remove_file(&tmp_prompt).await;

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
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .ok()?;

    #[cfg(target_os = "windows")]
    {
        let url = if cfg!(target_arch = "aarch64") {
            "https://github.com/ggml-org/llama.cpp/releases/download/b13265/llama-b13265-bin-win-cpu-arm64.zip"
        } else {
            "https://github.com/ggml-org/llama.cpp/releases/download/b13265/llama-b13265-bin-win-cpu-x64.zip"
        };
        if let Ok(resp) = client.get(url).send().await {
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
        if let Ok(resp) = client.get(url).send().await {
            if resp.status().is_success() {
                if let Ok(bytes) = resp.bytes().await {
                    let tgz = std::env::temp_dir()
                        .join(format!("llama_bin_{}.tar.gz", uuid::Uuid::new_v4()));
                    if tokio::fs::write(&tgz, &bytes).await.is_ok() {
                        let _ = std::process::Command::new("tar")
                            .args(["-xzf"])
                            .arg(&tgz)
                            .args(["-C"])
                            .arg(&bin_dir)
                            .arg("--strip-components=1")
                            .status();
                        let _ = tokio::fs::remove_file(&tgz).await;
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
        assert!(summary.contains("### Key Takeaways"));
        assert!(summary.contains("### Decisions & Action Items"));
        assert!(summary.contains("latency"));
        assert!(summary.contains("Check latency"));
    }

    #[test]
    fn bengali_punctuation_style_and_utf8_chunking_work() {
        let p = apply_spoken_punctuation("আজকে মিটিং আছে দাঁড়ি পরের পয়েন্ট কমা ঠিক আছে প্রশ্নবোধক");
        assert_eq!(p, "আজকে মিটিং আছে। পরের পয়েন্ট, ঠিক আছে?");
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
        assert_eq!(chunks.len(), 2);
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
}
