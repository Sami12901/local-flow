use local_flow_core::{
    ActiveWindowContext, CleanupLevel, DictionaryEntry, FlowStyle, LlmProviderConfig,
    LocalFlowError, Result, StyleTab, TranscriptSegment,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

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
            "Clean up filler words, false starts, and grammar in this dictated transcript while preserving exact meaning and proper nouns. Return ONLY the cleaned text.",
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

/// Spoken punctuation & structural formatting commands matching Wispr Flow docs.
pub fn apply_spoken_punctuation(input: &str) -> String {
    let replacements = [
        (r"(?i)\s*\b(new paragraph)\b\s*", "\n\n"),
        (r"(?i)\s*\b(new line|line break)\b\s*", "\n"),
        (r"(?i)\s+\b(period|full stop)\b", "."),
        (r"(?i)\s+\bcomma\b", ","),
        (r"(?i)\s+\bquestion mark\b", "?"),
        (r"(?i)\s+\bexclamation (point|mark)\b", "!"),
        (r"(?i)\s+\bsemicolon\b", ";"),
        (r"(?i)\s+\bcolon\b", ":"),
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
    }

    static RE_SPACES: OnceLock<Regex> = OnceLock::new();
    let re_sp = RE_SPACES.get_or_init(|| Regex::new(r"[ \t]{2,}").unwrap());
    out = re_sp.replace_all(out.trim(), " ").to_string();
    out = out
        .replace(" ,", ",")
        .replace(" .", ".")
        .replace(" ?", "?")
        .replace(" !", "!");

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
            if matches!(ch, '.' | '?' | '!' | '\n') {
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
            if !s.ends_with(['.', '?', '!', ':', ';']) {
                s.push('.');
            }
            s
        }
        FlowStyle::Casual => {
            let mut s = capitalize_sentences(trimmed);
            let sentence_count = s.matches(['.', '?', '!']).count();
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

/// Generate a structured Meeting Notetaker summary (*Decisions Made* & *Next Steps*).
pub async fn summarize_meeting(
    llm_provider: &LlmProviderConfig,
    title: &str,
    transcript: &[TranscriptSegment],
    user_notes: &str,
) -> Result<String> {
    let joined = transcript
        .iter()
        .map(|s| format!("[{}] {}", s.speaker_name, s.text))
        .collect::<Vec<_>>()
        .join("\n");

    if matches!(llm_provider, LlmProviderConfig::DeterministicOnly) {
        let word_count: usize = transcript
            .iter()
            .map(|s| s.text.split_whitespace().count())
            .sum();
        return Ok(format!(
            "## Summary: {title}\n\n### Key Notes\n{}\n\n### Decisions Made\n- Recorded {word_count} words across {} speaker segments.\n\n### Next Steps\n- Review transcript and assign follow-up tasks.",
            if user_notes.trim().is_empty() { "No manual thoughts recorded." } else { user_notes.trim() },
            transcript.len()
        ));
    }

    let sys = "Summarize the meeting transcript and user thoughts in Markdown with exact sections: '### Overview', '### Decisions Made', and '### Next Steps' (as bullet tasks).";
    let user_msg =
        format!("Meeting: {title}\n\nMy Thoughts:\n{user_notes}\n\nTranscript:\n{joined}");
    run_llm_prompt(llm_provider, sys, &user_msg).await
}

/// Low-level multi-provider LLM invocation (Ollama, OpenAI/Groq/OpenRouter, Gemini, Anthropic).
pub async fn run_llm_prompt(
    provider: &LlmProviderConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String> {
    let client = reqwest::Client::new();
    match provider {
        LlmProviderConfig::DeterministicOnly => Ok(user_prompt.to_string()),
        LlmProviderConfig::LocalLlamaCpp { model_id } => Err(LocalFlowError::Llm(format!(
            "Local llama.cpp backend for '{model_id}' is not running; select Ollama or BYOK in Settings -> AI Engines."
        ))),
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
                .map_err(|e| LocalFlowError::Network(e.to_string()))?;
            if !resp.status().is_success() {
                let txt = resp.text().await.unwrap_or_default();
                return Err(LocalFlowError::Network(format!(
                    "{provider_name} LLM error: {txt}"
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
                "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent?key={}",
                api_key.trim()
            );
            let body = serde_json::json!({
                "systemInstruction": {"parts": [{"text": system_prompt}]},
                "contents": [{"parts": [{"text": user_prompt}]}]
            });
            let resp = client
                .post(&url)
                .json(&body)
                .send()
                .await
                .map_err(|e| LocalFlowError::Network(e.to_string()))?;
            if !resp.status().is_success() {
                let txt = resp.text().await.unwrap_or_default();
                return Err(LocalFlowError::Network(format!("Gemini error: {txt}")));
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
                .map_err(|e| LocalFlowError::Network(e.to_string()))?;
            if !resp.status().is_success() {
                let txt = resp.text().await.unwrap_or_default();
                return Err(LocalFlowError::Network(format!("Anthropic error: {txt}")));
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
}
