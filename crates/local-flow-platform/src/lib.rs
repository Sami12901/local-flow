#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod windows;

use local_flow_core::{ActiveWindowContext, AppCategory, Result};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

/// Controls whether the Windows low-level keyboard hook swallows `Ctrl+Win`
/// to prevent the Start Menu from opening. Defaults to `true` for compatibility
/// until the host updates it based on active hotkey bindings.
pub static CTRL_WIN_SWALLOW_ENABLED: AtomicBool = AtomicBool::new(true);

/// Enable or disable `Ctrl+Win` Start-Menu suppression on Windows.
pub fn set_ctrl_win_swallow_enabled(enabled: bool) {
    CTRL_WIN_SWALLOW_ENABLED.store(enabled, Ordering::Release);
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalInputEvent {
    pub key: String,
    pub is_down: bool,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub trait PlatformBridge: Send + Sync {
    fn platform_name(&self) -> &'static str;
    fn detect_active_context(&self) -> ActiveWindowContext;
    fn paste_text_into_active_app(&self, text: &str, use_shift_insert: bool) -> Result<()>;
    fn copy_text_to_clipboard(&self, text: &str) -> Result<()>;
    fn read_selected_text(&self) -> Option<String>;
    fn start_global_key_listener(&self, tx: Sender<GlobalInputEvent>) -> Result<()>;
    fn exclude_window_from_capture(&self, raw_handle: isize, exclude: bool) -> Result<()>;
    fn set_window_non_activating(&self, _raw_handle: isize) -> Result<()> {
        Ok(())
    }
    fn cursor_monitor_work_area(&self) -> Option<MonitorRect>;
}

pub fn create_platform_bridge() -> Box<dyn PlatformBridge> {
    #[cfg(windows)]
    {
        Box::new(windows::WindowsPlatform::new())
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxPlatform::new())
    }
    #[cfg(target_os = "android")]
    {
        Box::new(android::AndroidPlatform::new())
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
    {
        Box::new(NoopPlatform)
    }
}

/// Escape text safely for Windows Toast XML embedded inside a PowerShell single-quoted literal.
/// Strips non-whitespace control characters and maps newlines/tabs to spaces.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn escape_windows_toast_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' | '\r' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Show a local OS notification banner/toast on desktop without blocking UI threads.
pub fn send_desktop_notification(title: &str, body: &str) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let t = escape_windows_toast_xml(title);
        let b = escape_windows_toast_xml(body);
        let script = format!(
            "$t=[Windows.UI.Notifications.ToastNotificationManager,Windows.UI.Notifications,ContentType=WindowsRuntime];$x=New-Object Windows.Data.Xml.Dom.XmlDocument;$x.LoadXml('<toast><visual><binding template=\"ToastGeneric\"><text>{t}</text><text>{b}</text></binding></visual></toast>');$t::CreateToastNotifier('Local Flow').Show([Windows.UI.Notifications.ToastNotification]::new($x));"
        );
        let _ = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("notify-send")
            .args(["--app-name=Local Flow", title, body])
            .spawn();
    }
    #[cfg(target_os = "android")]
    {
        android::post_android_notification(title, body);
    }
}

fn contains_word_token(lower_text: &str, needle: &str) -> bool {
    lower_text
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| tok == needle)
}

fn normalized_app_stem(raw: &str) -> String {
    let trimmed = raw.trim();
    let base = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    let lower = base.to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

fn is_vscode_app(stem: &str) -> bool {
    if matches!(
        stem,
        "code"
            | "code-oss"
            | "code-insiders"
            | "code - insiders"
            | "vscode"
            | "vscodium"
            | "codium"
            | "visual studio code"
    ) {
        return true;
    }
    stem.split('.').next_back().is_some_and(|seg| {
        matches!(
            seg,
            "code" | "code-oss" | "code-insiders" | "vscode" | "vscodium" | "codium"
        )
    })
}

fn classify_by_app(app: &str) -> Option<AppCategory> {
    let stem = normalized_app_stem(app);
    if stem.is_empty() {
        return None;
    }

    if is_vscode_app(&stem)
        || [
            "chatgpt",
            "claude",
            "gemini",
            "perplexity",
            "grok",
            "cursor",
            "windsurf",
            "antigravity",
            "copilot",
            "aistudio",
            "com.google.android.apps.bard",
        ]
        .iter()
        .any(|k| stem.contains(k))
    {
        return Some(AppCategory::Ai);
    }

    if [
        "gmail",
        "outlook",
        "superhuman",
        "thunderbird",
        "protonmail",
        "shortwave",
        "fastmail",
        "com.google.android.gm",
    ]
    .iter()
    .any(|k| stem.contains(k))
    {
        return Some(AppCategory::Email);
    }

    if ["slack", "linear", "asana", "jira", "discord"]
        .iter()
        .any(|k| stem.contains(k))
        || contains_word_token(&stem, "teams")
        || stem == "msteams"
    {
        return Some(AppCategory::WorkMessaging);
    }

    if [
        "whatsapp",
        "telegram",
        "messenger",
        "wechat",
        "com.facebook.orca",
        "org.thoughtcrime.securesms",
        "com.google.android.apps.messaging",
    ]
    .iter()
    .any(|k| stem.contains(k))
        || contains_word_token(&stem, "signal")
        || contains_word_token(&stem, "messages")
    {
        return Some(AppCategory::PersonalMessaging);
    }

    if [
        "notion",
        "obsidian",
        "onenote",
        "figma",
        "libreoffice",
        "winword",
    ]
    .iter()
    .any(|k| stem.contains(k))
        || contains_word_token(&stem, "word")
    {
        return Some(AppCategory::Document);
    }

    None
}

fn classify_by_url(url: &str) -> Option<AppCategory> {
    let lower = url.to_lowercase();
    if lower.is_empty() {
        return None;
    }

    if [
        "chatgpt",
        "openai.com",
        "claude.ai",
        "gemini.google",
        "perplexity",
        "grok",
        "cursor",
        "windsurf",
        "antigravity",
        "copilot",
        "aistudio",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        return Some(AppCategory::Ai);
    }

    if [
        "mail.google",
        "outlook.",
        "superhuman",
        "protonmail",
        "mail.proton",
        "shortwave",
        "fastmail",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        return Some(AppCategory::Email);
    }

    if [
        "slack.com",
        "teams.microsoft",
        "linear.app",
        "asana.com",
        "jira",
        "discord.com",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        return Some(AppCategory::WorkMessaging);
    }

    if [
        "web.whatsapp",
        "web.telegram",
        "messenger.com",
        "messages.google",
        "wechat",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        return Some(AppCategory::PersonalMessaging);
    }

    if ["notion.so", "docs.google", "figma.com"]
        .iter()
        .any(|k| lower.contains(k))
    {
        return Some(AppCategory::Document);
    }

    None
}

fn classify_by_title(title: &str) -> Option<AppCategory> {
    let lower = title.to_lowercase();
    if lower.is_empty() {
        return None;
    }

    if [
        "gmail",
        "outlook",
        "superhuman",
        "thunderbird",
        "mail.google",
        "protonmail",
        "proton mail",
        "shortwave",
        "fastmail",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        return Some(AppCategory::Email);
    }

    if [
        "chatgpt",
        "claude",
        "gemini",
        "perplexity",
        "grok",
        "cursor",
        "windsurf",
        "antigravity",
        "copilot",
        "aistudio",
        "ai studio",
        "visual studio code",
        "vs code",
        "vscode",
        "vscodium",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        return Some(AppCategory::Ai);
    }

    if ["slack", "linear", "asana", "jira", "discord"]
        .iter()
        .any(|k| lower.contains(k))
        || contains_word_token(&lower, "teams")
    {
        return Some(AppCategory::WorkMessaging);
    }

    if ["whatsapp", "telegram", "messenger", "wechat"]
        .iter()
        .any(|k| lower.contains(k))
        || contains_word_token(&lower, "signal")
        || contains_word_token(&lower, "messages")
    {
        return Some(AppCategory::PersonalMessaging);
    }

    if [
        "notion",
        "docs.google",
        "google docs",
        "microsoft word",
        "obsidian",
        "onenote",
        "figma",
        "libreoffice",
    ]
    .iter()
    .any(|k| lower.contains(k))
        || contains_word_token(&lower, "word")
    {
        return Some(AppCategory::Document);
    }

    None
}

/// Classify an active app/URL/title into Wispr Flow's 6 priority categories.
/// Inspects process/executable/WM_CLASS first, then URL, and only falls back to window title.
pub fn classify_app_category(app: &str, url: Option<&str>, title: &str) -> AppCategory {
    if let Some(cat) = classify_by_app(app) {
        return cat;
    }
    if let Some(u) = url {
        if let Some(cat) = classify_by_url(u) {
            return cat;
        }
    }
    if let Some(cat) = classify_by_title(title) {
        return cat;
    }
    AppCategory::Other
}

/// Detect terminal/IDE apps that prefer `Shift+Insert` over `Ctrl+V` on Windows/Linux.
/// Matches normalized executable/WM_CLASS names cleanly to avoid false positives like `leetcode`/`barcode`.
pub fn prefers_shift_insert(app_name: &str) -> bool {
    let stem = normalized_app_stem(app_name);
    if stem.is_empty() {
        return false;
    }
    const EXACT_APPS: &[&str] = &[
        "cursor",
        "windsurf",
        "code",
        "code-oss",
        "code-insiders",
        "code - insiders",
        "visual studio code",
        "vscode",
        "vscodium",
        "codium",
        "wezterm",
        "wezterm-gui",
        "alacritty",
        "kitty",
        "gnome-terminal",
        "gnome-terminal-server",
        "konsole",
        "windowsterminal",
        "wt",
        "mintty",
        "terminator",
        "tilix",
        "foot",
        "rio",
        "ghostty",
        "xterm",
        "urxvt",
        "rxvt",
        "st",
        "powershell",
        "pwsh",
        "cmd",
        "bash",
        "zsh",
        "wsl",
        "wslhost",
        "consolewindowclass",
        "cascadia_hosting_window_class",
        "hyper",
        "warp",
        "tabby",
        "zed",
    ];
    if EXACT_APPS.contains(&stem.as_str()) {
        return true;
    }
    // Handle reverse-DNS WM_CLASS / app_id values like `org.wezfurlong.wezterm` or `com.microsoft.VSCode`.
    if stem.contains('.') {
        if let Some(last) = stem.split('.').next_back() {
            if EXACT_APPS.contains(&last) || last == "terminal" && stem.contains("gnome") {
                return true;
            }
        }
    }
    false
}

/// Guard sensitive password/banking/OTP fields & apps.
pub fn is_sensitive_app_or_title(app_or_pkg: &str, title: &str) -> bool {
    let combined = format!("{} {}", app_or_pkg.to_lowercase(), title.to_lowercase());
    const SUBSTRINGS: &[&str] = &[
        "1password",
        "bitwarden",
        "keepass",
        "lastpass",
        "dashlane",
        "inprivate",
        "incognito",
        "private browsing",
        "verification code",
        "one-time password",
        "one time password",
        "authenticator",
        "google pay",
        "gpay",
        "bhim",
        "bkash",
        "nagad",
        "upay",
        "banking",
        "password",
        "passcode",
        "passphrase",
        "secret key",
        "seed phrase",
        "recovery phrase",
    ];
    if SUBSTRINGS.iter().any(|k| combined.contains(k)) {
        return true;
    }
    const WORD_TOKENS: &[&str] = &["otp", "2fa", "rocket"];
    WORD_TOKENS
        .iter()
        .any(|t| contains_word_token(&combined, t))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
struct NoopPlatform;

#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
impl PlatformBridge for NoopPlatform {
    fn platform_name(&self) -> &'static str {
        "other"
    }
    fn detect_active_context(&self) -> ActiveWindowContext {
        ActiveWindowContext::default()
    }
    fn paste_text_into_active_app(&self, _text: &str, _use_shift_insert: bool) -> Result<()> {
        Ok(())
    }
    fn copy_text_to_clipboard(&self, _text: &str) -> Result<()> {
        Ok(())
    }
    fn read_selected_text(&self) -> Option<String> {
        None
    }
    fn start_global_key_listener(&self, _tx: Sender<GlobalInputEvent>) -> Result<()> {
        Ok(())
    }
    fn exclude_window_from_capture(&self, _raw_handle: isize, _exclude: bool) -> Result<()> {
        Ok(())
    }
    fn cursor_monitor_work_area(&self) -> Option<MonitorRect> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categorizes_apps_accurately() {
        assert_eq!(
            classify_app_category("Code.exe", None, "main.rs - Visual Studio Code"),
            AppCategory::Ai
        );
        assert_eq!(
            classify_app_category("chrome.exe", Some("https://mail.google.com"), "Inbox"),
            AppCategory::Email
        );
        assert_eq!(
            classify_app_category(
                "chrome.exe",
                Some("https://mail.google.com"),
                "Verification code"
            ),
            AppCategory::Email
        );
        assert_eq!(
            classify_app_category("chrome.exe", None, "Your verification code - Gmail"),
            AppCategory::Email
        );
        assert_eq!(
            classify_app_category("thunderbird.exe", None, "Claude API invite"),
            AppCategory::Email
        );
        assert_eq!(
            classify_app_category("Slack.exe", None, "Gemini code review"),
            AppCategory::WorkMessaging
        );
        assert_eq!(
            classify_app_category("chrome.exe", None, "LeetCode - Two Sum"),
            AppCategory::Other
        );
        assert_eq!(
            classify_app_category("chrome.exe", None, "Password reset"),
            AppCategory::Other
        );
        assert_eq!(
            classify_app_category("Telegram.exe", None, "Chat"),
            AppCategory::PersonalMessaging
        );
        assert_eq!(
            classify_app_category("Slack.exe", None, "#engineering"),
            AppCategory::WorkMessaging
        );
        assert_eq!(
            classify_app_category("Obsidian.exe", None, "Notes"),
            AppCategory::Document
        );
        assert_eq!(
            classify_app_category("Winword.exe", None, "Quarterly Report.docx"),
            AppCategory::Document
        );
        assert_eq!(
            classify_app_category("com.google.android.gm", None, ""),
            AppCategory::Email
        );
    }

    #[test]
    fn prefers_shift_insert_avoids_false_positives() {
        assert!(prefers_shift_insert("Code.exe"));
        assert!(prefers_shift_insert("code-insiders"));
        assert!(prefers_shift_insert("com.microsoft.VSCode"));
        assert!(prefers_shift_insert("org.wezfurlong.wezterm"));
        assert!(prefers_shift_insert("WindowsTerminal.exe"));
        assert!(prefers_shift_insert("wt.exe"));
        assert!(prefers_shift_insert("gnome-terminal-server"));
        assert!(prefers_shift_insert(
            "C:\\Program Files\\Alacritty\\alacritty.exe"
        ));
        assert!(!prefers_shift_insert("leetcode"));
        assert!(!prefers_shift_insert("barcode-scanner.exe"));
        assert!(!prefers_shift_insert("decode"));
        assert!(!prefers_shift_insert("chrome.exe"));
        assert!(!prefers_shift_insert("notepad.exe"));
    }

    #[test]
    fn detects_sensitive_apps_and_titles() {
        for app in [
            "1Password.exe",
            "Bitwarden",
            "KeePassXC",
            "LastPass",
            "com.dashlane",
            "com.bKash.customerapp",
            "com.konasl.nagad",
            "com.dbbl.rocket",
            "com.ucb.upay",
        ] {
            assert!(
                is_sensitive_app_or_title(app, ""),
                "expected sensitive: {app}"
            );
        }
        for title in [
            "New tab - InPrivate",
            "Incognito - Google Chrome",
            "Private Browsing - Mozilla Firefox",
            "Enter your OTP",
            "Enable 2FA security",
            "Verification code - Gmail",
            "Online Banking Portal",
            "Change Password",
        ] {
            assert!(
                is_sensitive_app_or_title("chrome.exe", title),
                "expected sensitive: {title}"
            );
        }
        assert!(!is_sensitive_app_or_title("chrome.exe", "Footpath map"));
        assert!(!is_sensitive_app_or_title("chrome.exe", "Sprocket catalog"));
        assert!(!is_sensitive_app_or_title("notepad.exe", "Meeting notes"));
    }

    #[test]
    fn escapes_windows_toast_xml_and_control_chars() {
        let raw = "He said \"hi\" & 'bye' <script>\n\t\r\x00\x07\x1fok$()";
        let escaped = escape_windows_toast_xml(raw);
        assert_eq!(
            escaped,
            "He said &quot;hi&quot; &amp; &apos;bye&apos; &lt;script&gt;   ok$()"
        );
        assert!(!escaped.contains('\''));
        assert!(!escaped.contains('<'));
        assert!(!escaped.contains('>'));
        assert!(!escaped.contains('"'));
        assert!(!escaped.chars().any(|c| c.is_control()));
    }

    #[test]
    fn toggles_ctrl_win_swallow_flag() {
        let prev = CTRL_WIN_SWALLOW_ENABLED.load(Ordering::Acquire);
        set_ctrl_win_swallow_enabled(false);
        assert!(!CTRL_WIN_SWALLOW_ENABLED.load(Ordering::Acquire));
        set_ctrl_win_swallow_enabled(true);
        assert!(CTRL_WIN_SWALLOW_ENABLED.load(Ordering::Acquire));
        set_ctrl_win_swallow_enabled(prev);
    }
}
