#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod windows;

use local_flow_core::{ActiveWindowContext, AppCategory, Result};
use serde::{Deserialize, Serialize};
use std::sync::mpsc::Sender;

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

/// Show a local OS notification banner/toast on desktop without blocking UI threads.
pub fn send_desktop_notification(title: &str, body: &str) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let esc = |s: &str| {
            s.replace('\'', "''")
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        let t = esc(title);
        let b = esc(body);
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
        let _ = (title, body);
        // TODO(Phase 4b): Schedule local Android AlarmManager notifications via JNI `LocalFlowBridge`.
    }
}

/// Classify an active app/URL/title into Wispr Flow's 6 priority categories.
pub fn classify_app_category(app: &str, url: Option<&str>, title: &str) -> AppCategory {
    let haystack = format!(
        "{} {} {}",
        app.to_lowercase(),
        url.unwrap_or("").to_lowercase(),
        title.to_lowercase()
    );

    if [
        "chatgpt",
        "claude",
        "gemini",
        "perplexity",
        "grok",
        "cursor",
        "windsurf",
        "antigravity",
        "code",
        "copilot",
        "aistudio",
    ]
    .iter()
    .any(|k| haystack.contains(k))
    {
        return AppCategory::Ai;
    }

    if [
        "gmail",
        "outlook",
        "superhuman",
        "thunderbird",
        "mail.google",
        "protonmail",
        "shortwave",
    ]
    .iter()
    .any(|k| haystack.contains(k))
    {
        return AppCategory::Email;
    }

    if ["slack", "teams", "linear", "asana", "jira", "discord"]
        .iter()
        .any(|k| haystack.contains(k))
    {
        return AppCategory::WorkMessaging;
    }

    if [
        "whatsapp",
        "telegram",
        "messenger",
        "signal",
        "messages",
        "wechat",
    ]
    .iter()
    .any(|k| haystack.contains(k))
    {
        return AppCategory::PersonalMessaging;
    }

    if [
        "notion",
        "docs.google",
        "word",
        "obsidian",
        "onenote",
        "figma",
        "libreoffice",
    ]
    .iter()
    .any(|k| haystack.contains(k))
    {
        return AppCategory::Document;
    }

    AppCategory::Other
}

/// Detect IDE apps that prefer `Shift+Insert` over `Ctrl+V` on Windows/Linux.
pub fn prefers_shift_insert(app_name: &str) -> bool {
    let lower = app_name.to_lowercase();
    [
        "cursor",
        "windsurf",
        "code",
        "wezterm",
        "alacritty",
        "kitty",
        "gnome-terminal",
        "konsole",
        "windowsterminal",
    ]
    .iter()
    .any(|k| lower.contains(k))
}

/// Guard sensitive password/banking fields & apps.
pub fn is_sensitive_app_or_title(app_or_pkg: &str, title: &str) -> bool {
    let combined = format!("{} {}", app_or_pkg.to_lowercase(), title.to_lowercase());
    [
        "1password",
        "bitwarden",
        "keepass",
        "google pay",
        "gpay",
        "bhim",
        "banking",
        "password",
        "passcode",
        "incognito",
    ]
    .iter()
    .any(|k| combined.contains(k))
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
    }
}
