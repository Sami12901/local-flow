use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Visual theme mode matching Wispr Flow's Light / Dark / System selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    Light,
    Dark,
    #[default]
    System,
}

/// Flow Bar / Bubble dock edge on desktop or mobile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DockEdge {
    #[default]
    Bottom,
    Left,
    Right,
}

/// Auto Cleanup aggressiveness level during dictation formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CleanupLevel {
    None,
    #[default]
    Light,
    Medium,
}

/// Offline Whisper decoding speed/accuracy profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AsrDecodingProfile {
    Fast,
    #[default]
    Balanced,
    AccurateBangla,
}

/// Normalize an API base URL for safe comparison when restoring redacted secrets.
pub fn normalize_endpoint(endpoint: &str) -> String {
    endpoint.trim().trim_end_matches('/').to_ascii_lowercase()
}

/// Direction for offline Live Translate Dictation (বাংলা ⇄ English).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TranslationDirection {
    BnToEn,
    EnToBn,
    #[default]
    Auto,
}

/// Active application context categories (6 priority levels matching Wispr Flow).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppCategory {
    Ai,
    Email,
    WorkMessaging,
    PersonalMessaging,
    Document,
    #[default]
    Other,
}

/// Style category tabs shown in the Hub Style screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StyleTab {
    Personal,
    Work,
    Email,
    Other,
}

impl From<AppCategory> for StyleTab {
    fn from(cat: AppCategory) -> Self {
        match cat {
            AppCategory::PersonalMessaging => StyleTab::Personal,
            AppCategory::WorkMessaging | AppCategory::Ai => StyleTab::Work,
            AppCategory::Email => StyleTab::Email,
            AppCategory::Document | AppCategory::Other => StyleTab::Other,
        }
    }
}

/// Tone style preset applied to formatted English dictation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FlowStyle {
    #[default]
    Formal,
    Casual,
    VeryCasual,
    Excited,
}

/// Local transcript/audio retention policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LocalDataPolicy {
    #[default]
    StoreNormally,
    Keep24Hours,
    NeverStore,
}

/// Scratchpad window open behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ScratchpadOpenBehavior {
    #[default]
    ResumeLast,
    NewTab,
    LastActivePinned,
}

/// ASR provider selection: 100% free offline default or optional BYOK cloud.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AsrProviderConfig {
    LocalWhisper {
        model_id: String,
        use_gpu: bool,
    },
    LocalOnnx {
        model_id: String,
    },
    ByokOpenAiCompatible {
        provider_name: String,
        endpoint: String,
        model: String,
        api_key: String,
    },
    ByokDeepgram {
        api_key: String,
        model: String,
    },
}

impl AsrProviderConfig {
    /// Returns a copy with all BYOK API keys cleared (safe for export/display).
    pub fn redact_secrets(&mut self) {
        match self {
            Self::ByokOpenAiCompatible { api_key, .. } | Self::ByokDeepgram { api_key, .. } => {
                api_key.clear();
            }
            Self::LocalWhisper { .. } | Self::LocalOnnx { .. } => {}
        }
    }

    /// Preserves an existing API key when importing a redacted configuration.
    /// For OpenAI-compatible providers, requires BOTH provider name and normalized endpoint match.
    pub fn restore_empty_secrets_from(&mut self, existing: &Self) {
        match (self, existing) {
            (
                Self::ByokOpenAiCompatible {
                    provider_name,
                    endpoint,
                    api_key,
                    ..
                },
                Self::ByokOpenAiCompatible {
                    provider_name: prev_name,
                    endpoint: prev_endpoint,
                    api_key: prev_key,
                    ..
                },
            ) if api_key.trim().is_empty()
                && !prev_key.trim().is_empty()
                && provider_name.trim().eq_ignore_ascii_case(prev_name.trim())
                && normalize_endpoint(endpoint) == normalize_endpoint(prev_endpoint) =>
            {
                *api_key = prev_key.clone();
            }
            (
                Self::ByokDeepgram { api_key, .. },
                Self::ByokDeepgram {
                    api_key: prev_key, ..
                },
            ) if api_key.trim().is_empty() && !prev_key.trim().is_empty() => {
                *api_key = prev_key.clone();
            }
            _ => {}
        }
    }
}

impl Default for AsrProviderConfig {
    fn default() -> Self {
        Self::LocalWhisper {
            model_id: "whisper-base-q5_1".to_string(),
            use_gpu: true,
        }
    }
}

/// LLM formatting / Transform / Command Mode / Notetaker summary provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LlmProviderConfig {
    /// Fast zero-dependency deterministic cleanup (fillers, backtrack, styles, snippets).
    #[default]
    DeterministicOnly,
    /// Local GGUF model via llama.cpp (Qwen2.5-1.5B/3B, Llama-3.2, etc.).
    LocalLlamaCpp { model_id: String },
    /// Local Ollama HTTP endpoint.
    LocalOllama { endpoint: String, model: String },
    /// Optional BYOK OpenAI-compatible API (Groq, OpenAI, OpenRouter, Together).
    ByokOpenAiCompatible {
        provider_name: String,
        endpoint: String,
        model: String,
        api_key: String,
    },
    /// Optional BYOK Gemini API.
    ByokGemini { model: String, api_key: String },
    /// Optional BYOK Anthropic Claude API.
    ByokAnthropic { model: String, api_key: String },
}

impl LlmProviderConfig {
    /// Clears any embedded BYOK API key cleanly before exporting backups.
    pub fn redact_secrets(&mut self) {
        match self {
            Self::ByokOpenAiCompatible { api_key, .. }
            | Self::ByokGemini { api_key, .. }
            | Self::ByokAnthropic { api_key, .. } => {
                api_key.clear();
            }
            Self::DeterministicOnly | Self::LocalLlamaCpp { .. } | Self::LocalOllama { .. } => {}
        }
    }

    /// Restores an existing local API key if an imported backup had empty redacted secrets.
    /// For OpenAI-compatible providers, requires BOTH provider name and normalized endpoint match.
    pub fn restore_empty_secrets_from(&mut self, existing: &Self) {
        match (self, existing) {
            (
                Self::ByokOpenAiCompatible {
                    provider_name,
                    endpoint,
                    api_key,
                    ..
                },
                Self::ByokOpenAiCompatible {
                    provider_name: prev_name,
                    endpoint: prev_endpoint,
                    api_key: prev_key,
                    ..
                },
            ) if api_key.trim().is_empty()
                && !prev_key.trim().is_empty()
                && provider_name.trim().eq_ignore_ascii_case(prev_name.trim())
                && normalize_endpoint(endpoint) == normalize_endpoint(prev_endpoint) =>
            {
                *api_key = prev_key.clone();
            }
            (
                Self::ByokGemini { api_key, .. },
                Self::ByokGemini {
                    api_key: prev_key, ..
                },
            )
            | (
                Self::ByokAnthropic { api_key, .. },
                Self::ByokAnthropic {
                    api_key: prev_key, ..
                },
            ) if api_key.trim().is_empty() && !prev_key.trim().is_empty() => {
                *api_key = prev_key.clone();
            }
            _ => {}
        }
    }
}

/// Maximum number of user-created (non-built-in) Transform cards allowed.
pub const MAX_CUSTOM_TRANSFORMS: usize = 8;

/// Individual toggleable rule attached to a Transform card (e.g. Polish rules).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransformRule {
    pub id: String,
    pub text: String,
    pub enabled: bool,
    #[serde(default)]
    pub is_builtin: bool,
}

/// Five default-on built-in rules for the Polish Transform card.
pub fn builtin_polish_rules() -> Vec<TransformRule> {
    vec![
        TransformRule {
            id: "concise".to_string(),
            text: "Make the text more concise without dropping key facts.".to_string(),
            enabled: true,
            is_builtin: true,
        },
        TransformRule {
            id: "clarity".to_string(),
            text: "Clarify the main point and remove filler or repetition.".to_string(),
            enabled: true,
            is_builtin: true,
        },
        TransformRule {
            id: "reorder".to_string(),
            text: "Reorder sentences when needed for smoother logical flow.".to_string(),
            enabled: true,
            is_builtin: true,
        },
        TransformRule {
            id: "structure".to_string(),
            text:
                "Improve structure and readability using short paragraphs or bullets when helpful."
                    .to_string(),
            enabled: true,
            is_builtin: true,
        },
        TransformRule {
            id: "maintain_tone".to_string(),
            text:
                "Maintain the author's natural tone, voice, and language (including বাংলা/Banglish)."
                    .to_string(),
            enabled: true,
            is_builtin: true,
        },
    ]
}

/// Custom or built-in AI Transform card (Polish, Prompt Engineer, + up to 8 custom cards).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransformCard {
    pub id: String,
    pub name: String,
    pub prompt: String,
    pub shortcut: Option<String>,
    pub writing_samples: Vec<String>,
    pub is_builtin: bool,
    pub enabled: bool,
    #[serde(default)]
    pub rules: Vec<TransformRule>,
    #[serde(default)]
    pub auto_apply_categories: Vec<AppCategory>,
}

/// Per-category notification toggles in Settings -> System.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationPrefs {
    pub suggestions: bool,
    pub announcements: bool,
    pub milestones: bool,
    pub updates: bool,
    #[serde(default = "default_true")]
    pub reminders: bool,
}

/// Audio source captured during live Video/Meeting Notetaker recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NotetakerCaptureSource {
    #[default]
    MicAndSystem,
    SystemOnly,
    MicOnly,
}

/// Intended workflow role when routing among saved Multi-AI profiles on PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AiProfileRole {
    #[default]
    General,
    Summarizer,
    FastTransform,
}

/// Named AI engine/model configuration saved in the PC Multi-AI Hub.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiModelProfile {
    pub id: String,
    pub name: String,
    pub provider: LlmProviderConfig,
    #[serde(default)]
    pub role: AiProfileRole,
}

/// Convenience alias matching v0.4.0 preset naming.
pub type AiProfileConfig = AiModelProfile;

impl Default for NotificationPrefs {
    fn default() -> Self {
        Self {
            suggestions: true,
            announcements: true,
            milestones: true,
            updates: true,
            reminders: true,
        }
    }
}

/// Shortcut binding definition (supports keyboard keycodes + mouse buttons, up to 4 bindings per action).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutEntry {
    pub action: crate::ShortcutAction,
    /// Primary display label e.g. "Ctrl+Win" or "Fn" or "Mouse4".
    pub label: String,
    /// Virtual/symbolic key tokens in press order.
    pub keys: Vec<String>,
    /// Additional alternative shortcut bindings (total primary + extra capped at 4).
    #[serde(default)]
    pub extra_bindings: Vec<String>,
}

impl ShortcutEntry {
    /// Returns all active binding labels (primary + extra), deduplicated, capped at `MAX_BINDINGS_PER_ACTION`.
    pub fn all_bindings(&self) -> Vec<String> {
        let mut out = Vec::new();
        let primary = self.label.trim();
        if !primary.is_empty() && !primary.eq_ignore_ascii_case("not assigned") {
            out.push(primary.to_string());
        } else if !self.keys.is_empty() {
            out.push(crate::format_binding_label(&self.keys));
        }
        for extra in &self.extra_bindings {
            let trimmed = extra.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("not assigned") {
                continue;
            }
            if !out.iter().any(|b| b.eq_ignore_ascii_case(trimmed)) {
                out.push(trimmed.to_string());
            }
            if out.len() >= crate::MAX_BINDINGS_PER_ACTION {
                break;
            }
        }
        out.truncate(crate::MAX_BINDINGS_PER_ACTION);
        out
    }

    /// Replace primary and extra bindings from a list of binding strings (capped at 4).
    pub fn set_bindings(&mut self, bindings: Vec<String>) {
        let mut cleaned = Vec::new();
        for b in bindings {
            let trimmed = b.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("not assigned") {
                continue;
            }
            if !cleaned
                .iter()
                .any(|prev: &String| prev.eq_ignore_ascii_case(trimmed))
            {
                cleaned.push(trimmed.to_string());
            }
            if cleaned.len() >= crate::MAX_BINDINGS_PER_ACTION {
                break;
            }
        }
        if let Some(first) = cleaned.first() {
            self.label = first.clone();
            self.keys = crate::parse_binding_tokens(first);
            self.extra_bindings = cleaned.into_iter().skip(1).collect();
        } else {
            self.label = "Not assigned".to_string();
            self.keys.clear();
            self.extra_bindings.clear();
        }
    }

    /// Returns all parsed canonical key token sets (primary + extra), capped at 4.
    pub fn all_key_combos(&self) -> Vec<Vec<String>> {
        let mut out = Vec::new();
        if !self.keys.is_empty() {
            out.push(
                self.keys
                    .iter()
                    .map(|k| crate::canonicalize_key_token(k))
                    .collect(),
            );
        }
        for extra in &self.extra_bindings {
            if out.len() >= crate::MAX_BINDINGS_PER_ACTION {
                break;
            }
            let parsed = crate::parse_binding_tokens(extra);
            if !parsed.is_empty() {
                out.push(parsed);
            }
        }
        out
    }
}

fn default_true() -> bool {
    true
}

fn default_audio_retention_days() -> u32 {
    14
}

fn default_typing_baseline_wpm() -> u32 {
    45
}

fn default_embedding_model_id() -> String {
    "multilingual-e5-small-q8".to_string()
}

fn default_mcp_port() -> u16 {
    49152
}

fn default_app_language() -> String {
    "en".to_string()
}

fn default_config_version() -> u32 {
    4
}

pub fn default_action_chips() -> Vec<String> {
    vec![
        "Make shorter".to_string(),
        "Make formal".to_string(),
        "বাংলা⇄EN Translate".to_string(),
        "Extract todos".to_string(),
    ]
}

/// Complete user configuration persisted locally in `config.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserPrefs {
    pub display_name: String,
    pub theme: ThemeMode,
    pub reduce_motion: bool,
    pub ui_zoom_factor: f32,
    pub onboarding_completed: bool,

    // Flow Bar & System
    pub show_flow_bar_always: bool,
    pub dock_edge: DockEdge,
    pub snoozed_until_epoch_ms: Option<i64>,
    pub hide_in_screen_capture: bool,
    pub launch_at_login: bool,
    pub hide_app_in_dock: bool,
    pub scratchpad_open_behavior: ScratchpadOpenBehavior,
    pub notifications: NotificationPrefs,

    // Audio & Sounds
    pub override_audio_device_id: Option<String>,
    pub should_mute_audio: bool,
    pub should_pause_audio: bool,
    pub enable_sounds: bool,
    pub selected_sound_pack: String,
    #[serde(default)]
    pub preferred_audio_device_ids: Vec<String>,
    #[serde(default)]
    pub show_virtual_audio_devices: bool,
    #[serde(default)]
    pub asr_decoding_profile: AsrDecodingProfile,
    #[serde(default = "default_audio_retention_days")]
    pub audio_retention_days: u32,

    // Dictation, Languages & Context
    pub selected_languages: Vec<String>,
    pub cleanup_level: CleanupLevel,
    pub ai_formatting: bool,
    pub use_ax_context: bool,
    pub should_auto_learn_words: bool,
    pub ide_variable_recognition: bool,
    pub ide_file_tagging: bool,
    pub command_mode_enabled: bool,
    pub local_data_policy: LocalDataPolicy,
    #[serde(default)]
    pub translation_enabled: bool,
    #[serde(default)]
    pub translation_direction: TranslationDirection,
    #[serde(default)]
    pub translate_before_paste: bool,
    #[serde(default)]
    pub proofread_bn_auto: bool,
    #[serde(default = "default_true")]
    pub action_chips_enabled: bool,
    #[serde(default = "default_action_chips")]
    pub action_chips: Vec<String>,
    #[serde(default)]
    pub quiet_startup: bool,
    #[serde(default)]
    pub app_blocklist: Vec<String>,
    #[serde(default = "default_typing_baseline_wpm")]
    pub typing_baseline_wpm: u32,
    #[serde(default)]
    pub auto_add_dictionary_suggestions: bool,
    #[serde(default = "default_embedding_model_id")]
    pub embedding_model_id: String,
    #[serde(default)]
    pub mcp_enabled: bool,
    #[serde(default = "default_mcp_port")]
    pub mcp_port: u16,
    #[serde(default)]
    pub mcp_token: Option<String>,
    #[serde(default)]
    pub overlay_pos_x: Option<i32>,
    #[serde(default)]
    pub overlay_pos_y: Option<i32>,
    #[serde(default = "default_app_language")]
    pub app_language: String,
    #[serde(default = "default_config_version")]
    pub config_version: u32,
    #[serde(default)]
    pub setup_checklist_dismissed: bool,

    // Styles per app category
    pub category_styles: HashMap<StyleTab, FlowStyle>,

    // Transforms
    pub transforms_opted_in: bool,
    pub polish_auto_paste: bool,
    pub auto_apply_transform_id: Option<String>,
    pub transform_cards: Vec<TransformCard>,

    // Shortcuts (up to 4 bindings per action)
    pub shortcuts: Vec<ShortcutEntry>,

    // Notetaker
    pub auto_detect_meetings: bool,
    pub auto_start_notetaker: bool,
    pub max_recording_minutes: u32,
    pub stop_when_call_ends: bool,
    pub live_transcript_enabled: bool,
    pub auto_open_summary: bool,
    pub triple_tap_notetaker: bool,
    pub calendar_ics_urls: Vec<String>,
    #[serde(default)]
    pub notetaker_capture_source: NotetakerCaptureSource,

    // Android-specific
    pub android_bubble_enabled: bool,
    pub android_ime_fallback_enabled: bool,
    pub android_shake_to_wake: bool,
    #[serde(default)]
    pub android_permission_prompt_seen: bool,

    // AI Engines (100% Free Local Default + Multi-AI Profiles + Optional BYOK)
    pub asr_provider: AsrProviderConfig,
    pub llm_provider: LlmProviderConfig,
    #[serde(default)]
    pub ai_profiles: Vec<AiModelProfile>,
    #[serde(default)]
    pub active_ai_profile_id: Option<String>,
    #[serde(default)]
    pub summarizer_ai_profile_id: Option<String>,
}

impl Default for UserPrefs {
    fn default() -> Self {
        let mut category_styles = HashMap::new();
        category_styles.insert(StyleTab::Personal, FlowStyle::Casual);
        category_styles.insert(StyleTab::Work, FlowStyle::Formal);
        category_styles.insert(StyleTab::Email, FlowStyle::Formal);
        category_styles.insert(StyleTab::Other, FlowStyle::Formal);

        Self {
            display_name: "Local User".to_string(),
            theme: ThemeMode::System,
            reduce_motion: false,
            ui_zoom_factor: 1.0,
            onboarding_completed: false,

            show_flow_bar_always: true,
            dock_edge: DockEdge::Bottom,
            snoozed_until_epoch_ms: None,
            hide_in_screen_capture: false,
            launch_at_login: false,
            hide_app_in_dock: false,
            scratchpad_open_behavior: ScratchpadOpenBehavior::ResumeLast,
            notifications: NotificationPrefs::default(),

            override_audio_device_id: None,
            should_mute_audio: false,
            should_pause_audio: false,
            enable_sounds: true,
            selected_sound_pack: "default".to_string(),
            preferred_audio_device_ids: Vec::new(),
            show_virtual_audio_devices: false,
            asr_decoding_profile: AsrDecodingProfile::Balanced,
            audio_retention_days: default_audio_retention_days(),

            selected_languages: vec!["en".to_string()],
            cleanup_level: CleanupLevel::Light,
            ai_formatting: true,
            use_ax_context: true,
            should_auto_learn_words: true,
            ide_variable_recognition: true,
            ide_file_tagging: true,
            command_mode_enabled: false,
            local_data_policy: LocalDataPolicy::StoreNormally,
            quiet_startup: false,
            app_blocklist: Vec::new(),
            typing_baseline_wpm: default_typing_baseline_wpm(),
            auto_add_dictionary_suggestions: false,
            embedding_model_id: default_embedding_model_id(),
            mcp_enabled: false,
            mcp_port: default_mcp_port(),
            mcp_token: None,
            overlay_pos_x: None,
            overlay_pos_y: None,
            app_language: default_app_language(),
            config_version: default_config_version(),
            setup_checklist_dismissed: false,

            category_styles,

            transforms_opted_in: true,
            polish_auto_paste: true,
            auto_apply_transform_id: None,
            transform_cards: default_transform_cards(),

            shortcuts: default_shortcuts(),

            auto_detect_meetings: true,
            auto_start_notetaker: false,
            max_recording_minutes: 120,
            stop_when_call_ends: true,
            live_transcript_enabled: true,
            auto_open_summary: true,
            triple_tap_notetaker: true,
            calendar_ics_urls: Vec::new(),
            notetaker_capture_source: NotetakerCaptureSource::MicAndSystem,

            android_bubble_enabled: true,
            android_ime_fallback_enabled: true,
            android_shake_to_wake: true,
            android_permission_prompt_seen: false,

            asr_provider: AsrProviderConfig::default(),
            llm_provider: LlmProviderConfig::default(),
            ai_profiles: default_ai_profiles(),
            active_ai_profile_id: None,
            summarizer_ai_profile_id: None,
            translation_enabled: false,
            translation_direction: TranslationDirection::Auto,
            translate_before_paste: false,
            proofread_bn_auto: false,
            action_chips_enabled: true,
            action_chips: default_action_chips(),
        }
    }
}

impl UserPrefs {
    /// Merge any newly introduced built-in Transform cards, rules, or shortcut actions into
    /// configs deserialized from earlier releases without overwriting user edits.
    pub fn ensure_migrations_and_defaults(&mut self) {
        for builtin in default_transform_cards() {
            if !self.transform_cards.iter().any(|c| c.id == builtin.id) {
                self.transform_cards.push(builtin);
            }
        }
        if let Some(polish) = self.transform_cards.iter_mut().find(|c| c.id == "polish") {
            if polish.rules.is_empty() {
                polish.rules = builtin_polish_rules();
            }
        }
        for shortcut in default_shortcuts() {
            if !self.shortcuts.iter().any(|s| s.action == shortcut.action) {
                self.shortcuts.push(shortcut);
            }
        }
        if self.typing_baseline_wpm == 0 {
            self.typing_baseline_wpm = default_typing_baseline_wpm();
        }
        if self.embedding_model_id.trim().is_empty() {
            self.embedding_model_id = default_embedding_model_id();
        }
        if self.mcp_port == 0 {
            self.mcp_port = default_mcp_port();
        }
        if self.app_language.trim().is_empty() {
            self.app_language = default_app_language();
        }
        if self.config_version < default_config_version() {
            self.config_version = default_config_version();
        }
    }

    /// Count of user-created (non-built-in) Transform cards.
    pub fn custom_transform_count(&self) -> usize {
        self.transform_cards
            .iter()
            .filter(|c| !c.is_builtin)
            .count()
    }

    /// Adds a custom Transform card, enforcing `MAX_CUSTOM_TRANSFORMS = 8`.
    pub fn add_custom_transform(&mut self, mut card: TransformCard) -> crate::Result<()> {
        card.is_builtin = false;
        if self.custom_transform_count() >= MAX_CUSTOM_TRANSFORMS {
            return Err(crate::LocalFlowError::Validation(format!(
                "At most {MAX_CUSTOM_TRANSFORMS} custom transforms are allowed"
            )));
        }
        self.transform_cards.push(card);
        Ok(())
    }

    /// Returns the primary AI engine chosen for Dictation polish, Transforms & Command Mode.
    pub fn effective_general_provider(&self) -> &LlmProviderConfig {
        if let Some(id) = self.active_ai_profile_id.as_deref() {
            if let Some(p) = self.ai_profiles.iter().find(|p| p.id == id) {
                return &p.provider;
            }
        }
        &self.llm_provider
    }

    /// Returns the preferred AI engine for Notetaker video/meeting summarization.
    pub fn effective_summarizer_provider(&self) -> &LlmProviderConfig {
        if let Some(id) = self.summarizer_ai_profile_id.as_deref() {
            if let Some(p) = self.ai_profiles.iter().find(|p| p.id == id) {
                return &p.provider;
            }
        }
        if let Some(id) = self.active_ai_profile_id.as_deref() {
            if let Some(p) = self.ai_profiles.iter().find(|p| p.id == id) {
                return &p.provider;
            }
        }
        &self.llm_provider
    }

    /// Returns a cloned copy with all BYOK API keys stripped so ZIP backups never leak secrets.
    pub fn redacted_for_backup(&self) -> Self {
        let mut copy = self.clone();
        copy.asr_provider.redact_secrets();
        copy.llm_provider.redact_secrets();
        for profile in &mut copy.ai_profiles {
            profile.provider.redact_secrets();
        }
        copy
    }

    /// Preserves local BYOK API keys when importing a redacted backup archive.
    pub fn restore_empty_secrets_from(&mut self, existing: &Self) {
        self.asr_provider
            .restore_empty_secrets_from(&existing.asr_provider);
        self.llm_provider
            .restore_empty_secrets_from(&existing.llm_provider);
        for profile in &mut self.ai_profiles {
            if let Some(prev) = existing.ai_profiles.iter().find(|p| p.id == profile.id) {
                profile.provider.restore_empty_secrets_from(&prev.provider);
            }
        }
    }
}

pub fn default_ai_profiles() -> Vec<AiModelProfile> {
    vec![
        AiModelProfile {
            id: "local-qwen3-1.7b".to_string(),
            name: "Local Qwen3 1.7B (Bilingual EN/বাংলা)".to_string(),
            provider: LlmProviderConfig::LocalLlamaCpp {
                model_id: "qwen3-1.7b-instruct-q4".to_string(),
            },
            role: AiProfileRole::General,
        },
        AiModelProfile {
            id: "local-gemma3-4b".to_string(),
            name: "Local Gemma 3 4B (Pro EN/বাংলা)".to_string(),
            provider: LlmProviderConfig::LocalLlamaCpp {
                model_id: "gemma-3-4b-it-q4".to_string(),
            },
            role: AiProfileRole::Summarizer,
        },
        AiModelProfile {
            id: "local-qwen-1.5b".to_string(),
            name: "Local Qwen 2.5 1.5B (GGUF Offline)".to_string(),
            provider: LlmProviderConfig::LocalLlamaCpp {
                model_id: "qwen2.5-1.5b-instruct-q4".to_string(),
            },
            role: AiProfileRole::FastTransform,
        },
        AiModelProfile {
            id: "local-qwen-3b".to_string(),
            name: "Local Qwen 2.5 3B (Pro Summarizer GGUF)".to_string(),
            provider: LlmProviderConfig::LocalLlamaCpp {
                model_id: "qwen2.5-3b-instruct-q4".to_string(),
            },
            role: AiProfileRole::Summarizer,
        },
        AiModelProfile {
            id: "local-ollama-qwen".to_string(),
            name: "Ollama Local (qwen2.5:3b)".to_string(),
            provider: LlmProviderConfig::LocalOllama {
                endpoint: "http://127.0.0.1:11434".to_string(),
                model: "qwen2.5:3b".to_string(),
            },
            role: AiProfileRole::Summarizer,
        },
    ]
}

/// Recommended BYOK cloud provider presets (Google Gemini, Anthropic Claude, OpenAI, Groq, OpenRouter).
/// Contains NO hardcoded API keys.
pub fn recommended_cloud_presets() -> Vec<AiProfileConfig> {
    vec![
        AiProfileConfig {
            id: "preset-gemini-2.5-flash".to_string(),
            name: "Google Gemini 2.5 Flash".to_string(),
            provider: LlmProviderConfig::ByokGemini {
                model: "gemini-2.5-flash".to_string(),
                api_key: String::new(),
            },
            role: AiProfileRole::General,
        },
        AiProfileConfig {
            id: "preset-gemini-2.5-pro".to_string(),
            name: "Google Gemini 2.5 Pro".to_string(),
            provider: LlmProviderConfig::ByokGemini {
                model: "gemini-2.5-pro".to_string(),
                api_key: String::new(),
            },
            role: AiProfileRole::Summarizer,
        },
        AiProfileConfig {
            id: "preset-claude-sonnet-4-5".to_string(),
            name: "Anthropic Claude Sonnet 4.5".to_string(),
            provider: LlmProviderConfig::ByokAnthropic {
                model: "claude-sonnet-4-5".to_string(),
                api_key: String::new(),
            },
            role: AiProfileRole::Summarizer,
        },
        AiProfileConfig {
            id: "preset-claude-3-5-haiku".to_string(),
            name: "Anthropic Claude 3.5 Haiku".to_string(),
            provider: LlmProviderConfig::ByokAnthropic {
                model: "claude-3-5-haiku".to_string(),
                api_key: String::new(),
            },
            role: AiProfileRole::FastTransform,
        },
        AiProfileConfig {
            id: "preset-openai-gpt-4o-mini".to_string(),
            name: "OpenAI GPT-4o mini".to_string(),
            provider: LlmProviderConfig::ByokOpenAiCompatible {
                provider_name: "OpenAI".to_string(),
                endpoint: "https://api.openai.com/v1".to_string(),
                model: "gpt-4o-mini".to_string(),
                api_key: String::new(),
            },
            role: AiProfileRole::General,
        },
        AiProfileConfig {
            id: "preset-groq-llama-3.3-70b".to_string(),
            name: "Groq Llama 3.3 70B".to_string(),
            provider: LlmProviderConfig::ByokOpenAiCompatible {
                provider_name: "Groq".to_string(),
                endpoint: "https://api.groq.com/openai/v1".to_string(),
                model: "llama-3.3-70b-versatile".to_string(),
                api_key: String::new(),
            },
            role: AiProfileRole::FastTransform,
        },
        AiProfileConfig {
            id: "preset-openrouter-gemini-flash".to_string(),
            name: "OpenRouter (Gemini 2.5 Flash)".to_string(),
            provider: LlmProviderConfig::ByokOpenAiCompatible {
                provider_name: "OpenRouter".to_string(),
                endpoint: "https://openrouter.ai/api/v1".to_string(),
                model: "google/gemini-2.5-flash".to_string(),
                api_key: String::new(),
            },
            role: AiProfileRole::General,
        },
    ]
}

pub fn default_transform_cards() -> Vec<TransformCard> {
    vec![
        TransformCard {
            id: "polish".to_string(),
            name: "Polish".to_string(),
            prompt: "Make the text more concise, clarify the main point, maintain the author's natural tone, and improve readability without inventing facts.".to_string(),
            shortcut: Some("Alt+1".to_string()),
            writing_samples: Vec::new(),
            is_builtin: true,
            enabled: true,
            rules: builtin_polish_rules(),
            auto_apply_categories: Vec::new(),
        },
        TransformCard {
            id: "prompt_engineer".to_string(),
            name: "Prompt Engineer".to_string(),
            prompt: "Rewrite the spoken request into a clear, structured, high-signal prompt for an AI assistant with explicit constraints and output expectations.".to_string(),
            shortcut: Some("Alt+2".to_string()),
            writing_samples: Vec::new(),
            is_builtin: true,
            enabled: true,
            rules: Vec::new(),
            auto_apply_categories: Vec::new(),
        },
        TransformCard {
            id: "bn_proofread".to_string(),
            name: "বাংলা শুদ্ধি".to_string(),
            prompt: "Correct Bengali spelling, kar (ি ী ু ূ ে ো), yuktakshar, punctuation and grammar. Keep the original meaning, register/tone, proper nouns, English words and technical terms written in Banglish exactly as they are. Do NOT translate. Do NOT add or remove information. Output ONLY the corrected Bengali text.".to_string(),
            shortcut: None,
            writing_samples: Vec::new(),
            is_builtin: true,
            enabled: true,
            rules: Vec::new(),
            auto_apply_categories: Vec::new(),
        },
    ]
}

pub fn default_shortcuts() -> Vec<ShortcutEntry> {
    use crate::ShortcutAction::*;
    vec![
        ShortcutEntry {
            action: PushToTalk,
            label: "Ctrl+Win".to_string(),
            keys: vec!["Control".into(), "Super".into()],
            extra_bindings: Vec::new(),
        },
        ShortcutEntry {
            action: HandsFree,
            label: "Ctrl+Win+Space".to_string(),
            keys: vec!["Control".into(), "Super".into(), "Space".into()],
            extra_bindings: Vec::new(),
        },
        ShortcutEntry {
            action: CommandMode,
            label: "Ctrl+Alt+Win".to_string(),
            keys: vec!["Control".into(), "Alt".into(), "Super".into()],
            extra_bindings: Vec::new(),
        },
        ShortcutEntry {
            action: Dismiss,
            label: "Esc".to_string(),
            keys: vec!["Escape".into()],
            extra_bindings: Vec::new(),
        },
        ShortcutEntry {
            action: PasteLastText,
            label: "Alt+Shift+Z".to_string(),
            keys: vec!["Alt".into(), "Shift".into(), "KeyZ".into()],
            extra_bindings: Vec::new(),
        },
        ShortcutEntry {
            action: CopyLastText,
            label: "Alt+Shift+X".to_string(),
            keys: vec!["Alt".into(), "Shift".into(), "KeyX".into()],
            extra_bindings: Vec::new(),
        },
        ShortcutEntry {
            action: OpenMeetingRecorder,
            label: "Alt+Win+M".to_string(),
            keys: vec!["Alt".into(), "Super".into(), "KeyM".into()],
            extra_bindings: Vec::new(),
        },
        ShortcutEntry {
            action: Polish,
            label: "Alt+1".to_string(),
            keys: vec!["Alt".into(), "Digit1".into()],
            extra_bindings: Vec::new(),
        },
        ShortcutEntry {
            action: PolishPrompt1,
            label: "Alt+2".to_string(),
            keys: vec!["Alt".into(), "Digit2".into()],
            extra_bindings: Vec::new(),
        },
        ShortcutEntry {
            action: ViewDiff,
            label: "Alt+O".to_string(),
            keys: vec!["Alt".into(), "KeyO".into()],
            extra_bindings: Vec::new(),
        },
        ShortcutEntry {
            action: ToggleTranslation,
            label: "Not assigned".to_string(),
            keys: Vec::new(),
            extra_bindings: Vec::new(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ShortcutAction;

    #[test]
    fn redacted_backup_strips_all_byok_keys_and_restore_preserves_existing() {
        let mut prefs = UserPrefs::default();
        prefs.asr_provider = AsrProviderConfig::ByokDeepgram {
            api_key: "dg-secret-key".into(),
            model: "nova-2".into(),
        };
        prefs.llm_provider = LlmProviderConfig::ByokGemini {
            model: "gemini-2.5-flash".into(),
            api_key: "gemini-secret-key".into(),
        };
        prefs.ai_profiles.push(AiModelProfile {
            id: "custom-groq".into(),
            name: "Groq".into(),
            provider: LlmProviderConfig::ByokOpenAiCompatible {
                provider_name: "Groq".into(),
                endpoint: "https://api.groq.com/openai/v1".into(),
                model: "llama-3.3-70b".into(),
                api_key: "gsk-secret-key".into(),
            },
            role: AiProfileRole::General,
        });

        let mut redacted = prefs.redacted_for_backup();
        let serialized = serde_json::to_string(&redacted).unwrap();
        assert!(!serialized.contains("dg-secret-key"));
        assert!(!serialized.contains("gemini-secret-key"));
        assert!(!serialized.contains("gsk-secret-key"));

        redacted.restore_empty_secrets_from(&prefs);
        assert_eq!(redacted.asr_provider, prefs.asr_provider);
        assert_eq!(redacted.llm_provider, prefs.llm_provider);
    }

    #[test]
    fn restore_empty_secrets_requires_matching_provider_and_normalized_endpoint() {
        let existing = LlmProviderConfig::ByokOpenAiCompatible {
            provider_name: "Groq".into(),
            endpoint: "https://api.groq.com/openai/v1/".into(),
            model: "llama-3.3-70b".into(),
            api_key: "gsk-secret".into(),
        };

        // Different endpoint must NOT receive the existing API key
        let mut evil = LlmProviderConfig::ByokOpenAiCompatible {
            provider_name: "Groq".into(),
            endpoint: "https://evil.example.com/openai/v1".into(),
            model: "llama-3.3-70b".into(),
            api_key: String::new(),
        };
        evil.restore_empty_secrets_from(&existing);
        match evil {
            LlmProviderConfig::ByokOpenAiCompatible { api_key, .. } => assert!(api_key.is_empty()),
            _ => panic!("wrong variant"),
        }

        // Different provider name must NOT receive the existing API key
        let mut other_provider = LlmProviderConfig::ByokOpenAiCompatible {
            provider_name: "OpenAI".into(),
            endpoint: "https://api.groq.com/openai/v1".into(),
            model: "gpt-4o-mini".into(),
            api_key: String::new(),
        };
        other_provider.restore_empty_secrets_from(&existing);
        match other_provider {
            LlmProviderConfig::ByokOpenAiCompatible { api_key, .. } => assert!(api_key.is_empty()),
            _ => panic!("wrong variant"),
        }

        // Normalized endpoint match (case + trailing slash) restores properly
        let mut matching = LlmProviderConfig::ByokOpenAiCompatible {
            provider_name: "groq".into(),
            endpoint: "https://API.GROQ.COM/openai/v1".into(),
            model: "llama-3.3-70b".into(),
            api_key: "  ".into(),
        };
        matching.restore_empty_secrets_from(&existing);
        match matching {
            LlmProviderConfig::ByokOpenAiCompatible { api_key, .. } => {
                assert_eq!(api_key, "gsk-secret")
            }
            _ => panic!("wrong variant"),
        }

        // Same check for ASR OpenAI-compatible config
        let existing_asr = AsrProviderConfig::ByokOpenAiCompatible {
            provider_name: "OpenAI".into(),
            endpoint: "https://api.openai.com/v1".into(),
            model: "whisper-1".into(),
            api_key: "sk-asr".into(),
        };
        let mut evil_asr = AsrProviderConfig::ByokOpenAiCompatible {
            provider_name: "OpenAI".into(),
            endpoint: "https://attacker.example/v1".into(),
            model: "whisper-1".into(),
            api_key: String::new(),
        };
        evil_asr.restore_empty_secrets_from(&existing_asr);
        match evil_asr {
            AsrProviderConfig::ByokOpenAiCompatible { api_key, .. } => assert!(api_key.is_empty()),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn phase1_prefs_defaults_and_migrations_stay_backwards_compatible() {
        let mut val = serde_json::to_value(UserPrefs::default()).unwrap();
        let obj = val.as_object_mut().unwrap();
        obj.remove("translation_enabled");
        obj.remove("translation_direction");
        obj.remove("translate_before_paste");
        obj.remove("proofread_bn_auto");
        obj.remove("audio_retention_days");
        obj.remove("typing_baseline_wpm");
        obj.remove("embedding_model_id");
        obj.remove("mcp_port");
        obj.remove("app_language");
        obj.remove("config_version");

        let mut parsed: UserPrefs = serde_json::from_value(val).unwrap();
        assert!(!parsed.translation_enabled);
        assert_eq!(parsed.translation_direction, TranslationDirection::Auto);
        assert!(!parsed.translate_before_paste);
        assert!(!parsed.proofread_bn_auto);
        assert!(parsed.action_chips_enabled);
        assert_eq!(parsed.action_chips, default_action_chips());
        assert_eq!(parsed.asr_decoding_profile, AsrDecodingProfile::Balanced);
        assert_eq!(parsed.audio_retention_days, 14);
        assert_eq!(parsed.typing_baseline_wpm, 45);
        assert_eq!(parsed.embedding_model_id, "multilingual-e5-small-q8");
        assert!(!parsed.mcp_enabled);
        assert_eq!(parsed.mcp_port, 49152);
        assert_eq!(parsed.app_language, "en");
        assert_eq!(parsed.config_version, 4);
        assert!(!parsed.auto_add_dictionary_suggestions);

        parsed.transform_cards.retain(|c| c.id != "bn_proofread");
        if let Some(p) = parsed.transform_cards.iter_mut().find(|c| c.id == "polish") {
            p.rules.clear();
        }
        parsed
            .shortcuts
            .retain(|s| s.action != ShortcutAction::ToggleTranslation);
        parsed.ensure_migrations_and_defaults();
        assert!(parsed
            .transform_cards
            .iter()
            .any(|c| c.id == "bn_proofread"));
        assert_eq!(
            parsed
                .transform_cards
                .iter()
                .find(|c| c.id == "polish")
                .unwrap()
                .rules
                .len(),
            5
        );
        assert!(parsed
            .shortcuts
            .iter()
            .any(|s| s.action == ShortcutAction::ToggleTranslation));
    }

    #[test]
    fn custom_transform_limit_shortcut_binding_cap_and_cloud_presets() {
        let mut prefs = UserPrefs::default();
        for i in 0..MAX_CUSTOM_TRANSFORMS {
            prefs
                .add_custom_transform(TransformCard {
                    id: format!("custom-{i}"),
                    name: format!("Custom {i}"),
                    prompt: "Rewrite".into(),
                    shortcut: None,
                    writing_samples: Vec::new(),
                    is_builtin: false,
                    enabled: true,
                    rules: Vec::new(),
                    auto_apply_categories: Vec::new(),
                })
                .unwrap();
        }
        assert!(prefs
            .add_custom_transform(TransformCard {
                id: "custom-overflow".into(),
                name: "Overflow".into(),
                prompt: "Rewrite".into(),
                shortcut: None,
                writing_samples: Vec::new(),
                is_builtin: false,
                enabled: true,
                rules: Vec::new(),
                auto_apply_categories: Vec::new(),
            })
            .is_err());

        let entry = prefs
            .shortcuts
            .iter_mut()
            .find(|s| s.action == ShortcutAction::Polish)
            .unwrap();
        entry.set_bindings(vec![
            "Alt+1".into(),
            "Alt+2".into(),
            "Alt+3".into(),
            "Alt+4".into(),
            "Alt+5".into(),
            "alt+1".into(),
        ]);
        assert_eq!(entry.all_bindings().len(), 4);
        assert_eq!(entry.extra_bindings.len(), 3);
        assert_eq!(entry.all_key_combos().len(), 4);

        let presets = recommended_cloud_presets();
        assert!(presets.iter().any(|p| matches!(
            &p.provider,
            LlmProviderConfig::ByokGemini { model, api_key }
                if model == "gemini-2.5-flash" && api_key.is_empty()
        )));
        assert!(presets.iter().any(|p| matches!(
            &p.provider,
            LlmProviderConfig::ByokGemini { model, api_key }
                if model == "gemini-2.5-pro" && api_key.is_empty()
        )));
        assert!(presets.iter().any(|p| matches!(
            &p.provider,
            LlmProviderConfig::ByokAnthropic { model, api_key }
                if model == "claude-sonnet-4-5" && api_key.is_empty()
        )));
        assert!(presets.iter().any(|p| matches!(
            &p.provider,
            LlmProviderConfig::ByokAnthropic { model, api_key }
                if model == "claude-3-5-haiku" && api_key.is_empty()
        )));
        for p in presets {
            match p.provider {
                LlmProviderConfig::ByokOpenAiCompatible { api_key, .. }
                | LlmProviderConfig::ByokGemini { api_key, .. }
                | LlmProviderConfig::ByokAnthropic { api_key, .. } => assert!(api_key.is_empty()),
                _ => panic!("expected cloud preset"),
            }
        }
    }
}
