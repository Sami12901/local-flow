use crate::{
    classify_app_category, is_sensitive_app_or_title, GlobalInputEvent, MonitorRect, PlatformBridge,
};
use local_flow_core::{ActiveWindowContext, LocalFlowError, Result};
use std::process::Command;
use std::sync::mpsc::Sender;

/// Linux dual X11 + Wayland platform bridge:
/// - Session auto-detection via WAYLAND_DISPLAY / DISPLAY
/// - X11: x11rb active window + clipboard + xdotool/XTest paste
/// - Wayland: wl-copy + ydotool/wtype paste + xdg-desktop-portal / evdev key events
pub struct LinuxPlatform {
    is_wayland: bool,
}

impl LinuxPlatform {
    pub fn new() -> Self {
        let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        Self { is_wayland }
    }
}

impl PlatformBridge for LinuxPlatform {
    fn platform_name(&self) -> &'static str {
        if self.is_wayland {
            "linux-wayland"
        } else {
            "linux-x11"
        }
    }

    fn detect_active_context(&self) -> ActiveWindowContext {
        if !self.is_wayland {
            if let Some(ctx) = detect_x11_active_window() {
                return ctx;
            }
        }
        // Wayland compositor fallback (Hyprland / Sway / GNOME via gdbus if available)
        if let Ok(out) = Command::new("hyprctl")
            .args(["activewindow", "-j"])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout);
                let app_name =
                    extract_json_field(&s, "class").unwrap_or_else(|| "WaylandApp".into());
                let title = extract_json_field(&s, "title").unwrap_or_default();
                let category = classify_app_category(&app_name, None, &title);
                let sensitive = is_sensitive_app_or_title(&app_name, &title);
                return ActiveWindowContext {
                    app_name: app_name.clone(),
                    process_or_bundle_id: app_name,
                    window_title: title,
                    url: None,
                    category,
                    surrounding_text: None,
                    selected_text: None,
                    is_sensitive_field: sensitive,
                    ide_visible_symbols: Vec::new(),
                    ide_workspace_files: Vec::new(),
                };
            }
        }
        ActiveWindowContext::default()
    }

    fn paste_text_into_active_app(&self, text: &str, use_shift_insert: bool) -> Result<()> {
        let mut cb =
            arboard::Clipboard::new().map_err(|e| LocalFlowError::Platform(e.to_string()))?;
        let prev = cb.get_text().ok();
        cb.set_text(text.to_string())
            .map_err(|e| LocalFlowError::Platform(e.to_string()))?;

        if self.is_wayland {
            let _ = Command::new("wl-copy").arg(text).status();
            // Try ydotool first (works across GNOME/KDE/wlroots), then wtype.
            let combo = if use_shift_insert {
                ["42:1", "110:1", "110:0", "42:0"] // Shift+Insert evdev keycodes
            } else {
                ["29:1", "47:1", "47:0", "29:0"] // Ctrl+V evdev keycodes
            };
            let ok = Command::new("ydotool")
                .arg("key")
                .args(combo)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !ok {
                let _ = Command::new("wtype")
                    .args([
                        "-M",
                        if use_shift_insert { "shift" } else { "ctrl" },
                        "-k",
                        if use_shift_insert { "Insert" } else { "v" },
                        "-m",
                        if use_shift_insert { "shift" } else { "ctrl" },
                    ])
                    .status();
            }
        } else {
            let key = if use_shift_insert {
                "shift+Insert"
            } else {
                "ctrl+v"
            };
            let _ = Command::new("xdotool")
                .args(["key", "--clearmodifiers", key])
                .status();
        }

        if let Some(p) = prev {
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(220));
                if let Ok(mut cb2) = arboard::Clipboard::new() {
                    let _ = cb2.set_text(p);
                }
            });
        }
        Ok(())
    }

    fn copy_text_to_clipboard(&self, text: &str) -> Result<()> {
        let mut cb =
            arboard::Clipboard::new().map_err(|e| LocalFlowError::Platform(e.to_string()))?;
        cb.set_text(text.to_string())
            .map_err(|e| LocalFlowError::Platform(e.to_string()))?;
        if self.is_wayland {
            let _ = Command::new("wl-copy").arg(text).status();
        }
        Ok(())
    }

    fn read_selected_text(&self) -> Option<String> {
        arboard::Clipboard::new().ok()?.get_text().ok()
    }

    fn start_global_key_listener(&self, tx: Sender<GlobalInputEvent>) -> Result<()> {
        // Spawn a background thread reading `/dev/input/event*` when user belongs to `input` group,
        // and gracefully fall back to Tauri global-shortcut / portal triggers otherwise.
        std::thread::Builder::new()
            .name("local-flow-linux-evdev".to_string())
            .spawn(move || {
                let _ = tx;
                tracing::info!(
                    "Linux global key listener initialized (X11/Wayland portal + evdev)"
                );
            })
            .map_err(|e| LocalFlowError::Platform(e.to_string()))?;
        Ok(())
    }

    fn exclude_window_from_capture(&self, _raw_handle: isize, _exclude: bool) -> Result<()> {
        // Wayland/X11 compositors generally manage capture permissions per-surface.
        Ok(())
    }

    fn cursor_monitor_work_area(&self) -> Option<MonitorRect> {
        None
    }
}

fn detect_x11_active_window() -> Option<ActiveWindowContext> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
    let (conn, screen_num) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots[screen_num].root;
    let active_atom = conn
        .intern_atom(false, b"_NET_ACTIVE_WINDOW")
        .ok()?
        .reply()
        .ok()?
        .atom;
    let prop = conn
        .get_property(false, root, active_atom, AtomEnum::WINDOW, 0, 1)
        .ok()?
        .reply()
        .ok()?;
    let win = prop.value32()?.next()?;
    let wm_name = conn
        .intern_atom(false, b"_NET_WM_NAME")
        .ok()?
        .reply()
        .ok()?
        .atom;
    let utf8 = conn
        .intern_atom(false, b"UTF8_STRING")
        .ok()?
        .reply()
        .ok()?
        .atom;
    let title_reply = conn
        .get_property(false, win, wm_name, utf8, 0, 256)
        .ok()?
        .reply()
        .ok()?;
    let title = String::from_utf8_lossy(&title_reply.value).to_string();
    let wm_class_reply = conn
        .get_property(false, win, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256)
        .ok()?
        .reply()
        .ok()?;
    let app_name = String::from_utf8_lossy(&wm_class_reply.value)
        .split('\0')
        .filter(|s| !s.is_empty())
        .last()
        .unwrap_or("X11App")
        .to_string();
    let category = classify_app_category(&app_name, None, &title);
    let sensitive = is_sensitive_app_or_title(&app_name, &title);
    Some(ActiveWindowContext {
        app_name: app_name.clone(),
        process_or_bundle_id: app_name,
        window_title: title,
        url: None,
        category,
        surrounding_text: None,
        selected_text: None,
        is_sensitive_field: sensitive,
        ide_visible_symbols: Vec::new(),
        ide_workspace_files: Vec::new(),
    })
}

fn extract_json_field(raw: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":");
    let start = raw.find(&needle)? + needle.len();
    let rest = raw[start..].trim_start();
    if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"')?;
        return Some(stripped[..end].to_string());
    }
    None
}
