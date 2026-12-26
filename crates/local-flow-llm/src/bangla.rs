use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// Returns `true` for any codepoint in the Bengali Unicode block (`U+0980..=U+09FF`).
#[inline]
pub fn is_bengali_char(c: char) -> bool {
    ('\u{0980}'..='\u{09FF}').contains(&c)
}

/// Returns `true` for Bengali letters, vowel signs (কার), হসন্ত, অনুস্বার, বিসর্গ,
/// চন্দ্রবিন্দু, Nukta, Khanda-Ta, precomposed Nukta consonants, and Bengali digits.
/// Excludes Bengali currency symbols (`৳`, `৲`, etc.) and punctuation.
#[inline]
pub fn is_bengali_word_char(c: char) -> bool {
    matches!(
        c,
        '\u{0981}'..='\u{0983}'
            | '\u{0985}'..='\u{098C}'
            | '\u{098F}'..='\u{0990}'
            | '\u{0993}'..='\u{09A8}'
            | '\u{09AA}'..='\u{09B0}'
            | '\u{09B2}'
            | '\u{09B6}'..='\u{09B9}'
            | '\u{09BC}'..='\u{09C4}'
            | '\u{09C7}'..='\u{09C8}'
            | '\u{09CB}'..='\u{09CE}'
            | '\u{09D7}'
            | '\u{09DC}'..='\u{09DD}'
            | '\u{09DF}'..='\u{09E3}'
            | '\u{09E6}'..='\u{09EF}'
            | '\u{09F0}'..='\u{09F1}'
    )
}

/// Returns `true` for Bengali alphabetic/orthographic characters (excluding Bengali digits).
#[inline]
pub fn is_bengali_alpha_char(c: char) -> bool {
    is_bengali_word_char(c) && !('\u{09E6}'..='\u{09EF}').contains(&c)
}

/// Returns `true` for characters treated as interior to a word during boundary matching.
/// Bengali vowel signs, হসন্ত, অনুস্বার, বিসর্গ, চন্দ্রবিন্দু, Nukta, and ZWJ/ZWNJ are all word chars.
#[inline]
pub fn is_unicode_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || is_bengali_word_char(c) || c == '\u{200C}' || c == '\u{200D}'
}

/// Apply Unicode NFC normalization and explicitly precompose Bengali Nukta pairs
/// (`ড + ় → ড়`, `ঢ + ় → ঢ়`, `য + ় → য়`), which are excluded from standard NFC composition.
pub fn normalize_nfc_and_nukta(input: &str) -> String {
    let nfc: String = input.nfc().collect();
    let chars: Vec<char> = nfc.chars().collect();
    let mut out = String::with_capacity(nfc.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if i + 1 < chars.len() && chars[i + 1] == '\u{09BC}' {
            let composed = match c {
                '\u{09A1}' => Some('\u{09DC}'), // ড + ় → ড়
                '\u{09A2}' => Some('\u{09DD}'), // ঢ + ় → ঢ়
                '\u{09AF}' => Some('\u{09DF}'), // য + ় → য়
                _ => None,
            };
            if let Some(comp) = composed {
                out.push(comp);
                i += 2;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Normalize Bengali and mixed Bengali+English/Banglish text:
/// - Unicode NFC normalization
/// - Precompose decomposed Nukta pairs (`ড+় → ড়`, `ঢ+় → ঢ়`, `য+় → য়`)
/// - Strip stray zero-width chars (`\u{200B}`, `\u{FEFF}`, `\u{2060}`) while preserving
///   valid Bengali `ZWJ` (`\u{200D}`) / `ZWNJ` (`\u{200C}`) when adjacent to Bengali chars
/// - Normalize `দাঁড়ি` (`।`) spacing (no space before, single space after before letters/digits)
/// - Preserve mixed Bengali + English digits & Banglish untouched (e.g. `50,000-40,000`, `AI`, `Project`)
pub fn normalize_bengali_text(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    let pre = normalize_nfc_and_nukta(input);
    let chars: Vec<char> = pre.chars().collect();

    // Strip stray zero-width chars; preserve ZWJ/ZWNJ when adjacent to Bengali chars.
    let mut filtered: Vec<char> = Vec::with_capacity(chars.len());
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '\u{200B}' | '\u{FEFF}' | '\u{2060}' => continue,
            '\u{200C}' | '\u{200D}' => {
                let prev_bn = (i > 0) && is_bengali_word_char(chars[i - 1]);
                let next_bn = (i + 1 < chars.len()) && is_bengali_word_char(chars[i + 1]);
                if prev_bn || next_bn {
                    filtered.push(c);
                }
            }
            other => filtered.push(other),
        }
    }

    // Normalize দাঁড়ি (`।`) spacing without disturbing English/mixed digits or line breaks.
    let mut out = String::with_capacity(pre.len());
    for (i, &c) in filtered.iter().enumerate() {
        if c == '।' {
            while out.ends_with([' ', '\t']) {
                out.pop();
            }
            out.push('।');
            if let Some(&next) = filtered.get(i + 1) {
                if next.is_alphanumeric() || is_bengali_word_char(next) {
                    out.push(' ');
                }
            }
        } else {
            out.push(c);
        }
    }

    out
}

/// Ratio of Bengali orthographic characters to total alphabetic/orthographic characters (`0.0..=1.0`).
pub fn bengali_char_ratio(text: &str) -> f32 {
    let (bn, total) = count_alpha_chars(text);
    if total == 0 {
        0.0
    } else {
        bn as f32 / total as f32
    }
}

fn count_alpha_chars(text: &str) -> (usize, usize) {
    let mut bn = 0usize;
    let mut other = 0usize;
    for c in text.chars() {
        if is_bengali_alpha_char(c) {
            bn += 1;
        } else if c.is_alphabetic() {
            other += 1;
        }
    }
    (bn, bn + other)
}

/// Returns `true` when text is predominantly Bengali (ratio `>= 0.45` with at least 2 Bengali chars).
/// Handles short Bengali utterances (e.g. `"হ্যাঁ"`, `"ঠিক"`) while avoiding false positives on
/// English prose containing a single Bengali word.
pub fn is_predominantly_bengali_ratio(text: &str) -> bool {
    let (bn, total) = count_alpha_chars(text);
    bn >= 2 && total > 0 && (bn as f32 / total as f32) >= 0.45
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}')
}

fn build_char_map_and_match_case(
    norm_text: &str,
    norm_phrase: &str,
    case_sensitive: bool,
) -> Vec<(usize, usize)> {
    let text_chars: Vec<(usize, char)> = norm_text.char_indices().collect();
    let phrase_chars: Vec<char> = if case_sensitive {
        norm_phrase.chars().collect()
    } else {
        norm_phrase.chars().flat_map(|c| c.to_lowercase()).collect()
    };
    if phrase_chars.is_empty() || text_chars.is_empty() {
        return Vec::new();
    }

    let first_is_word = is_unicode_word_char(phrase_chars[0]);
    let last_is_word = is_unicode_word_char(*phrase_chars.last().unwrap());

    let mut matches = Vec::new();
    let mut ti = 0usize;
    while ti < text_chars.len() {
        let start_byte = text_chars[ti].0;

        // Check left boundary before matching characters.
        let prev_char = if ti > 0 {
            Some(text_chars[ti - 1].1)
        } else {
            None
        };
        let left_ok = if first_is_word {
            match prev_char {
                None => true,
                Some(pc) if is_unicode_word_char(pc) => false,
                // Do not match inside contractions/possessives after an apostrophe (e.g. `don't` -> `t`).
                Some(pc) if is_apostrophe(pc) => {
                    !(ti >= 2 && is_unicode_word_char(text_chars[ti - 2].1))
                }
                Some(_) => true,
            }
        } else {
            true
        };

        if !left_ok {
            ti += 1;
            continue;
        }

        // Compare `phrase_chars` against `text_chars` starting at `ti`.
        let mut cur_ti = ti;
        let mut pi = 0usize;
        let mut ok = true;
        while pi < phrase_chars.len() {
            if cur_ti >= text_chars.len() {
                ok = false;
                break;
            }
            let tc = text_chars[cur_ti].1;
            if case_sensitive {
                if tc != phrase_chars[pi] {
                    ok = false;
                    break;
                }
                pi += 1;
            } else {
                let mut matched_all = true;
                for lc in tc.to_lowercase() {
                    if pi >= phrase_chars.len() || lc != phrase_chars[pi] {
                        matched_all = false;
                        break;
                    }
                    pi += 1;
                }
                if !matched_all {
                    ok = false;
                    break;
                }
            }
            cur_ti += 1;
        }

        if !ok {
            ti += 1;
            continue;
        }

        let end_byte = if cur_ti < text_chars.len() {
            text_chars[cur_ti].0
        } else {
            norm_text.len()
        };

        // Check right boundary.
        let next_char = text_chars.get(cur_ti).map(|(_, c)| *c);
        let right_ok = if last_is_word {
            match next_char {
                None => true,
                Some(nc) if is_unicode_word_char(nc) => false,
                // Support English possessive `'s` (e.g. `OpenAI's`, `whispr's`) without clobbering
                // contractions (`n't`, `'re`, `'ve`, `'ll`, `'d`, `'m`).
                Some(nc) if is_apostrophe(nc) => {
                    let after_apos = text_chars.get(cur_ti + 1).map(|(_, c)| *c);
                    let after_after = text_chars.get(cur_ti + 2).map(|(_, c)| *c);
                    match after_apos {
                        Some('s') | Some('S') => !after_after.is_some_and(is_unicode_word_char),
                        _ => false,
                    }
                }
                Some(_) => true,
            }
        } else {
            true
        };

        if right_ok {
            matches.push((start_byte, end_byte));
            ti = cur_ti.max(ti + 1);
        } else {
            ti += 1;
        }
    }
    matches
}

pub(crate) fn adapt_replacement_casing(
    matched: &str,
    replacement: &str,
    case_sensitive: bool,
) -> String {
    if case_sensitive || replacement.is_empty() {
        return replacement.to_string();
    }
    // Preserve explicit casing in replacement (e.g. "Local Flow", "OpenAI", "API", "I").
    let has_upper_in_rep = replacement.chars().any(|c| c.is_ascii_uppercase());
    if has_upper_in_rep {
        return replacement.to_string();
    }
    let matched_alpha: Vec<char> = matched
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .collect();
    if matched_alpha.len() >= 2 && matched_alpha.iter().all(|c| c.is_ascii_uppercase()) {
        return replacement.to_ascii_uppercase();
    }
    if matched
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_uppercase())
    {
        let mut chars = replacement.chars();
        if let Some(first) = chars.next() {
            let mut res = String::with_capacity(replacement.len());
            for up in first.to_uppercase() {
                res.push(up);
            }
            res.push_str(chars.as_str());
            return res;
        }
    }
    replacement.to_string()
}

/// Replace each Unicode-boundary match using a caller-supplied closure over the matched slice.
pub(crate) fn replace_with_unicode_boundary_fn<F>(
    text: &str,
    phrase: &str,
    case_sensitive: bool,
    mut replacer: F,
) -> (String, usize)
where
    F: FnMut(&str) -> String,
{
    let norm_phrase = normalize_nfc_and_nukta(phrase);
    if norm_phrase.is_empty() {
        return (text.to_string(), 0);
    }
    let norm_text = normalize_nfc_and_nukta(text);
    let spans = build_char_map_and_match_case(&norm_text, &norm_phrase, case_sensitive);
    if spans.is_empty() {
        return (text.to_string(), 0);
    }

    let mut out = String::with_capacity(norm_text.len());
    let mut cursor = 0usize;
    let count = spans.len();
    for (start, end) in spans {
        out.push_str(&norm_text[cursor..start]);
        let matched = &norm_text[start..end];
        out.push_str(&replacer(matched));
        cursor = end;
    }
    out.push_str(&norm_text[cursor..]);
    (out, count)
}

/// True Unicode + Bengali-aware word-boundary literal replacement.
/// - Treats Bengali vowel signs, হসন্ত, অনুস্বার, বিসর্গ, চন্দ্রবিন্দু, Nukta, and ZWJ/ZWNJ as word chars.
/// - Performs strictly literal replacement (never interprets `$1`/`$100` regex capture syntax).
/// - Supports English possessives (`'s`) without clobbering contractions (`n't`, `'re`, `'ve`, etc.).
/// - Preserves `"I"` / proper-noun capitalization when appropriate.
/// - Returns `(updated_text, actual_change_count)`.
pub fn replace_with_unicode_boundary(
    text: &str,
    phrase: &str,
    replacement: &str,
    case_sensitive: bool,
) -> (String, usize) {
    let norm_phrase = normalize_nfc_and_nukta(phrase);
    if norm_phrase.is_empty() {
        return (text.to_string(), 0);
    }
    let norm_text = normalize_nfc_and_nukta(text);
    let spans = build_char_map_and_match_case(&norm_text, &norm_phrase, case_sensitive);
    if spans.is_empty() {
        return (text.to_string(), 0);
    }

    let mut out = String::with_capacity(norm_text.len());
    let mut cursor = 0usize;
    let mut count = 0usize;
    for (start, end) in spans {
        out.push_str(&norm_text[cursor..start]);
        let matched = &norm_text[start..end];
        let adapted = adapt_replacement_casing(matched, replacement, case_sensitive);
        if adapted != matched {
            count += 1;
        }
        out.push_str(&adapted);
        cursor = end;
    }
    out.push_str(&norm_text[cursor..]);
    if count == 0 {
        (text.to_string(), 0)
    } else {
        (out, count)
    }
}

/// Find non-overlapping Unicode-boundary match spans for `phrase` inside `text`
/// (assumes `text` is already NFC+Nukta normalized if exact byte offsets are needed).
pub fn find_unicode_boundary_spans(
    text: &str,
    phrase: &str,
    case_sensitive: bool,
) -> Vec<(usize, usize)> {
    let norm_phrase = normalize_nfc_and_nukta(phrase);
    if norm_phrase.is_empty() {
        return Vec::new();
    }
    build_char_map_and_match_case(text, &norm_phrase, case_sensitive)
}

/// Returns `true` if `word` appears in `text` bounded by Unicode + Bengali word boundaries.
pub fn contains_unicode_word(text: &str, word: &str, case_sensitive: bool) -> bool {
    let norm_text = normalize_nfc_and_nukta(text);
    let norm_word = normalize_nfc_and_nukta(word);
    if norm_word.is_empty() {
        return false;
    }
    !build_char_map_and_match_case(&norm_text, &norm_word, case_sensitive).is_empty()
}

/// Clean a token down to its comparable core (NFC+Nukta normalized, lowercased ASCII, stripped edge punctuation).
fn token_compare_key(tok: &str) -> String {
    normalize_nfc_and_nukta(tok)
        .trim_matches(|c: char| !is_unicode_word_char(c))
        .to_lowercase()
}

/// Collapse repeated single words (3+ consecutive → 1) and repeated 2–6 word phrases (2+ consecutive → 1).
fn collapse_token_repetitions(line: &str) -> String {
    let mut tokens: Vec<String> = line.split_whitespace().map(|s| s.to_string()).collect();
    if tokens.len() < 3 {
        return line.trim().to_string();
    }

    for _pass in 0..6 {
        let mut changed = false;

        // 1. Repeated single tokens (3+ consecutive identical words → 1) FIRST so
        //    e.g. `"আমি আমি আমি আমি"` collapses to `"আমি"` instead of matching k=2 (`"আমি আমি"` × 2).
        let mut out_single: Vec<String> = Vec::with_capacity(tokens.len());
        let mut si = 0usize;
        while si < tokens.len() {
            let key = token_compare_key(&tokens[si]);
            if !key.is_empty() {
                let mut j = si + 1;
                while j < tokens.len() && token_compare_key(&tokens[j]) == key {
                    j += 1;
                }
                if j - si >= 3 {
                    let last_tok = &tokens[j - 1];
                    let end_punct: String = last_tok
                        .chars()
                        .rev()
                        .take_while(|c| matches!(c, '.' | '।' | '!' | '?'))
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    let base = tokens[si]
                        .trim_end_matches(|c: char| matches!(c, ',' | ';' | '.' | '।' | '!' | '?'));
                    if !end_punct.is_empty() {
                        out_single.push(format!("{base}{end_punct}"));
                    } else {
                        out_single.push(base.to_string());
                    }
                    si = j;
                    changed = true;
                    continue;
                }
            }
            out_single.push(tokens[si].clone());
            si += 1;
        }
        tokens = out_single;

        // 2. Repeated 2..=6 word phrases (2+ consecutive identical blocks → 1).
        let mut k = 6usize;
        while k >= 2 {
            let mut out: Vec<String> = Vec::with_capacity(tokens.len());
            let mut i = 0usize;
            while i < tokens.len() {
                if i + 2 * k <= tokens.len() {
                    let block_keys: Vec<String> = tokens[i..i + k]
                        .iter()
                        .map(|t| token_compare_key(t))
                        .collect();
                    let block_non_empty = block_keys.iter().all(|s| !s.is_empty());
                    if block_non_empty {
                        let mut reps = 1usize;
                        while i + (reps + 1) * k <= tokens.len() {
                            let next_keys: Vec<String> = tokens[i + reps * k..i + (reps + 1) * k]
                                .iter()
                                .map(|t| token_compare_key(t))
                                .collect();
                            if next_keys == block_keys {
                                reps += 1;
                            } else {
                                break;
                            }
                        }
                        if reps >= 2 {
                            // Keep first block, preserving terminal punctuation from the last block if present.
                            let mut kept: Vec<String> = tokens[i..i + k].to_vec();
                            let last_tok = &tokens[i + reps * k - 1];
                            let end_punct: String = last_tok
                                .chars()
                                .rev()
                                .take_while(|c| matches!(c, '.' | '।' | '!' | '?'))
                                .collect::<String>()
                                .chars()
                                .rev()
                                .collect();
                            if !end_punct.is_empty() {
                                if let Some(last_kept) = kept.last_mut() {
                                    let trimmed = last_kept.trim_end_matches(|c: char| {
                                        matches!(c, ',' | ';' | '.' | '।' | '!' | '?')
                                    });
                                    *last_kept = format!("{trimmed}{end_punct}");
                                }
                            }
                            out.extend(kept);
                            i += reps * k;
                            changed = true;
                            continue;
                        }
                    }
                }
                out.push(tokens[i].clone());
                i += 1;
            }
            tokens = out;
            k -= 1;
        }

        if !changed {
            break;
        }
    }

    tokens.join(" ")
}

static RE_INLINE_TAGS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:\[\s*(?:blank_audio|silence|music|applause|laughter|inaudible|no audio)\s*\]|\(\s*(?:music|applause|laughter|silence|blank audio|inaudible)\s*\)|♪+)",
    )
    .unwrap()
});

static RE_TRAILING_HALLUCINATIONS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:^|(?P<p>[।.!?])[\s,\-—]*|[\s,\-—]+)(?:",
        r"(?:সবাইকে\s+|আমাদের\s+ভিডিও\s+|ভিডিওটি\s+)?দেখার\s+জন্য\s+ধন্যবাদ",
        r"|ধন্যবাদ\s+দেখার\s+জন্য",
        r"|(?:দয়া\s+করে\s+|প্লিজ\s+|চ্যানেলটি\s+|লাইক\s+(?:এবং|ও)\s+)?সাবস্ক্রাইব\s+করুন",
        r"|thank(?:s|\s+you)\s+for\s+watching",
        r"|please\s+(?:like\s+and\s+)?subscribe",
        r")[\s।.!?,]*$",
    ))
    .unwrap()
});

static RE_MULTI_SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]{2,}").unwrap());

fn is_standalone_garbage(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return true;
    }
    t.chars().all(|c| {
        matches!(
            c,
            '.' | '…' | '-' | '—' | '–' | '_' | ',' | ';' | ' ' | '\t' | '♪'
        )
    })
}

fn strip_hallucination_markers_from_line(line: &str) -> String {
    let mut s = normalize_nfc_and_nukta(line);
    s = RE_INLINE_TAGS.replace_all(&s, " ").to_string();
    s = RE_MULTI_SPACE.replace_all(s.trim(), " ").to_string();

    if is_standalone_garbage(&s) {
        return String::new();
    }

    // Collapse loops first so e.g. "সাবস্ক্রাইব করুন সাবস্ক্রাইব করুন" becomes one trailing artifact.
    s = collapse_token_repetitions(&s);

    // Strip trailing classic Whisper silence hallucinations (iteratively in case two appear back-to-back).
    for _ in 0..3 {
        let stripped = RE_TRAILING_HALLUCINATIONS
            .replace(&s, "$p")
            .trim()
            .to_string();
        if stripped == s {
            break;
        }
        s = stripped;
    }

    // Re-check standalone garbage after stripping.
    if is_standalone_garbage(&s) {
        return String::new();
    }

    s = RE_MULTI_SPACE.replace_all(s.trim(), " ").to_string();
    s.replace(" ,", ",")
        .replace(" .", ".")
        .replace(" ?", "?")
        .replace(" !", "!")
        .replace(" ।", "।")
}

/// Remove Whisper repetition loops and silence hallucinations while preserving real speech
/// and legitimate 2-word Bengali reduplications (e.g. `"ধীরে ধীরে"`, `"বার বার"`).
pub fn deduplicate_whisper_hallucinations(input: &str) -> String {
    if input.trim().is_empty() {
        return String::new();
    }
    let mut cleaned_lines: Vec<String> = Vec::new();
    let mut prev_key: Option<String> = None;
    for raw_line in input.lines() {
        if raw_line.trim().is_empty() {
            if cleaned_lines.last().is_some_and(|l| !l.is_empty()) {
                cleaned_lines.push(String::new());
            }
            continue;
        }
        let cleaned = strip_hallucination_markers_from_line(raw_line);
        if cleaned.is_empty() {
            continue;
        }
        let key = token_compare_key(&cleaned);
        if !key.is_empty() && prev_key.as_deref() == Some(key.as_str()) {
            // Collapse consecutive identical non-empty hallucinated lines.
            continue;
        }
        prev_key = if key.is_empty() { None } else { Some(key) };
        cleaned_lines.push(cleaned);
    }

    while cleaned_lines.last().is_some_and(|l| l.is_empty()) {
        cleaned_lines.pop();
    }
    cleaned_lines.join("\n")
}

/// Collect unique normalized non-empty tokens from a list of protected phrases (for style preservation).
pub fn build_protected_term_set(terms: &[String]) -> HashSet<String> {
    terms
        .iter()
        .map(|t| normalize_nfc_and_nukta(t.trim()))
        .filter(|t| !t.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_nfc_nukta_zwc_and_dari_preserving_banglish_and_numbers() {
        // Decomposed ড + ়, ঢ + ়, য + ়
        let decomposed = "ব\u{09A1}\u{09BC} গা\u{09A2}\u{09BC} সম\u{09AF}\u{09BC}";
        let norm = normalize_bengali_text(decomposed);
        assert_eq!(norm, "ব\u{09DC} গা\u{09DD} সম\u{09DF}");

        // Preserve Bengali ZWJ/ZWNJ adjacent to Bengali chars, strip stray U+200B/FEFF/2060 & ASCII ZWJ.
        let zw = "\u{FEFF}র\u{200D}\u{09CD}\u{09AF}াব\u{200B} A\u{200D}B\u{2060} ক\u{200C}খ";
        let norm_zw = normalize_bengali_text(zw);
        assert!(norm_zw.contains("র\u{200D}\u{09CD}\u{09AF}াব"));
        assert!(norm_zw.contains("ক\u{200C}খ"));
        assert!(norm_zw.contains("AB"));
        assert!(!norm_zw.contains('\u{200B}'));
        assert!(!norm_zw.contains('\u{FEFF}'));
        assert!(!norm_zw.contains('\u{2060}'));

        // Dari spacing
        assert_eq!(
            normalize_bengali_text("কাজ শেষ ।পরের ধাপ ।"),
            "কাজ শেষ। পরের ধাপ।"
        );

        // Preserve mixed Bengali + English digits & Banglish untouched
        let mixed = "ফ্রি কোর্সের অ্যানিমেশন রেখে 50,000-40,000 টাকার উল্লেখ বাদ যাবে। AI Project!";
        assert_eq!(normalize_bengali_text(mixed), mixed);
    }

    #[test]
    fn deduplicates_whisper_loops_and_silence_hallucinations() {
        assert_eq!(
            deduplicate_whisper_hallucinations("আমি আমি আমি আমি যাব"),
            "আমি যাব"
        );
        // Preserves natural 2-word Bengali reduplication!
        assert_eq!(
            deduplicate_whisper_hallucinations("আমরা ধীরে ধীরে এগিয়ে যাচ্ছি"),
            normalize_nfc_and_nukta("আমরা ধীরে ধীরে এগিয়ে যাচ্ছি")
        );
        // 2-6 word phrase loops (2+ consecutive)
        assert_eq!(
            deduplicate_whisper_hallucinations("এটা ভালো আইডিয়া এটা ভালো আইডিয়া এখন কাজ শুরু করি"),
            normalize_nfc_and_nukta("এটা ভালো আইডিয়া এখন কাজ শুরু করি")
        );
        assert_eq!(
            deduplicate_whisper_hallucinations("আজকের মিটিং শেষ। ধন্যবাদ দেখার জন্য।"),
            "আজকের মিটিং শেষ।"
        );
        assert_eq!(
            deduplicate_whisper_hallucinations("আলোচনা শেষ। সাবস্ক্রাইব করুন"),
            "আলোচনা শেষ।"
        );
        assert_eq!(
            deduplicate_whisper_hallucinations("Thank you for watching."),
            ""
        );
        assert_eq!(deduplicate_whisper_hallucinations("[BLANK_AUDIO]"), "");
        assert_eq!(
            deduplicate_whisper_hallucinations("(music) Hello world (music)"),
            "Hello world"
        );
        assert_eq!(deduplicate_whisper_hallucinations("..."), "");
    }

    #[test]
    fn bengali_ratio_handles_short_bn_and_mixed_english() {
        assert!(is_predominantly_bengali_ratio("হ্যাঁ"));
        assert!(is_predominantly_bengali_ratio(
            "এই গেমটা তো পুরা AI দিয়ে তৈরি বস্তু মনে হয়, হ্যাঁ?"
        ));
        assert!(is_predominantly_bengali_ratio(
            "আজকে আমার API endpoint ডিপ্লয় করতে হবে"
        ));
        assert!(!is_predominantly_bengali_ratio(
            "This English documentation mentions বাংলায় once as an example."
        ));
        assert!(!is_predominantly_bengali_ratio("Pure English sentence"));
        assert!(bengali_char_ratio("হ্যাঁ") > 0.99);
        assert!(bengali_char_ratio("This English documentation mentions বাংলায় once.") < 0.25);
    }

    #[test]
    fn unicode_boundary_handles_bangla_vowels_literal_dollar_possessives_and_contractions() {
        // Must NOT match দিবা inside দিবাকর or দিবাগত or দিবার
        let (out1, c1) =
            replace_with_unicode_boundary("দিবাকর এবং দিবাগত দিনে দিবা আসবে", "দিবা", "দীপা", false);
        assert_eq!(out1, "দিবাকর এবং দিবাগত দিনে দীপা আসবে");
        assert_eq!(c1, 1);

        // Must NOT match দিন inside দিনে
        let (out2, c2) =
            replace_with_unicode_boundary("দিনে দিনে ভালো দিন আসবে", "দিন", "দিবস", false);
        assert_eq!(out2, "দিনে দিনে ভালো দিবস আসবে");
        assert_eq!(c2, 1);

        // Literal $100 replacement (no regex capture expansion!)
        let (out3, c3) = replace_with_unicode_boundary("price is usd", "usd", "$100", false);
        assert_eq!(out3, "price is $100");
        assert_eq!(c3, 1);

        // Possessive 's allowed without clobbering contractions n't
        let (out4, c4) =
            replace_with_unicode_boundary("whispr's speed is great", "whispr", "Local Flow", false);
        assert_eq!(out4, "Local Flow's speed is great");
        assert_eq!(c4, 1);

        let (out5, c5) =
            replace_with_unicode_boundary("I can't and don't stop", "can", "could", false);
        assert_eq!(out5, "I can't and don't stop");
        assert_eq!(c5, 0);

        // Capitalization preservation
        let (out6, c6) =
            replace_with_unicode_boundary("Colour and colour", "colour", "color", false);
        assert_eq!(out6, "Color and color");
        assert_eq!(c6, 2);

        let (out7, c7) = replace_with_unicode_boundary("i think ai works", "i", "I", false);
        assert_eq!(out7, "I think ai works");
        assert_eq!(c7, 1);
    }
}
