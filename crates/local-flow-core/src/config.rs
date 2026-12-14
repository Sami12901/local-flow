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

impl Default for AsrProviderConfig {
    fn default() -> Self {
        Self::LocalWhisper {
            model_id: "whisper-base-q5_1".to_string(),
            use_gpu: true,
        }
    }
}

/// LLM formatting / Transform / Command Mode / Notetaker summary provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LlmProviderConfig {
    /// Fast zero-dependency deterministic cleanup (fillers, backtrack, styles, snippets).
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

impl Default for LlmProviderConfig {
    fn default() -> Self {
        Self::DeterministicOnly
    }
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
}

/// Per-category notification toggles in Settings -> System.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationPrefs {
    pub suggestions: bool,
    pub announcements: bool,
    pub milestones: bool,
    pub updates: bool,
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

impl Default for NotificationPrefs {
    fn default() -> Self {
        Self {
            suggestions: true,
            announcements: true,
            milestones: true,
            updates: true,
        }
    }
}

/// Shortcut binding definition (supports keyboard keycodes + mouse buttons).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutEntry {
    pub action: crate::ShortcutAction,
    /// Primary display label e.g. "Ctrl+Win" or "Fn" or "Mouse4".
    pub label: String,
    /// Virtual/symbolic key tokens in press order.
    pub keys: Vec<String>,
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

            selected_languages: vec!["en".to_string()],
            cleanup_level: CleanupLevel::Light,
            ai_formatting: true,
            use_ax_context: true,
            should_auto_learn_words: true,
            ide_variable_recognition: true,
            ide_file_tagging: true,
            command_mode_enabled: false,
            local_data_policy: LocalDataPolicy::StoreNormally,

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
        }
    }
}

impl UserPrefs {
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
}

pub fn default_ai_profiles() -> Vec<AiModelProfile> {
    vec![
        AiModelProfile {
            id: "local-qwen-1.5b".to_string(),
            name: "Local Qwen 2.5 1.5B (GGUF Offline)".to_string(),
            provider: LlmProviderConfig::LocalLlamaCpp {
                model_id: "qwen2.5-1.5b-instruct-q4".to_string(),
            },
            role: AiProfileRole::General,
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
        },
        TransformCard {
            id: "prompt_engineer".to_string(),
            name: "Prompt Engineer".to_string(),
            prompt: "Rewrite the spoken request into a clear, structured, high-signal prompt for an AI assistant with explicit constraints and output expectations.".to_string(),
            shortcut: Some("Alt+2".to_string()),
            writing_samples: Vec::new(),
            is_builtin: true,
            enabled: true,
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
        },
        ShortcutEntry {
            action: HandsFree,
            label: "Ctrl+Win+Space".to_string(),
            keys: vec!["Control".into(), "Super".into(), "Space".into()],
        },
        ShortcutEntry {
            action: CommandMode,
            label: "Ctrl+Alt+Win".to_string(),
            keys: vec!["Control".into(), "Alt".into(), "Super".into()],
        },
        ShortcutEntry {
            action: Dismiss,
            label: "Esc".to_string(),
            keys: vec!["Escape".into()],
        },
        ShortcutEntry {
            action: PasteLastText,
            label: "Alt+Shift+Z".to_string(),
            keys: vec!["Alt".into(), "Shift".into(), "KeyZ".into()],
        },
        ShortcutEntry {
            action: CopyLastText,
            label: "Alt+Shift+X".to_string(),
            keys: vec!["Alt".into(), "Shift".into(), "KeyX".into()],
        },
        ShortcutEntry {
            action: OpenMeetingRecorder,
            label: "Alt+Win+M".to_string(),
            keys: vec!["Alt".into(), "Super".into(), "KeyM".into()],
        },
        ShortcutEntry {
            action: Polish,
            label: "Alt+1".to_string(),
            keys: vec!["Alt".into(), "Digit1".into()],
        },
        ShortcutEntry {
            action: PolishPrompt1,
            label: "Alt+2".to_string(),
            keys: vec!["Alt".into(), "Digit2".into()],
        },
        ShortcutEntry {
            action: ViewDiff,
            label: "Alt+O".to_string(),
            keys: vec!["Alt".into(), "KeyO".into()],
        },
    ]
}
