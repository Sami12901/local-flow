use crate::{
    classify_app_category, is_sensitive_app_or_title, GlobalInputEvent, MonitorRect, PlatformBridge,
};
use local_flow_core::{ActiveWindowContext, LocalFlowError, Result};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};
use x11rb::protocol::xproto::Atom;
use x11rb::rust_connection::RustConnection;

const CLIPBOARD_RESTORE_DELAY_MS: u64 = 500;

struct X11ContextCache {
    conn: RustConnection,
    root: u32,
    active_atom: Atom,
    wm_name: Atom,
    utf8: Atom,
}

static X11_CACHE: OnceLock<Mutex<Option<X11ContextCache>>> = OnceLock::new();

/// Linux dual X11 + Wayland platform bridge:
/// - Session auto-detection via WAYLAND_DISPLAY / DISPLAY
/// - X11: cached x11rb active window + clipboard + xdotool paste + keymap polling
/// - Wayland: wl-copy (stdin) + ydotool/wtype paste + Hyprland/Sway active window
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
        // Wayland compositor fallbacks: Hyprland, then Sway.
        if let Ok(out) = Command::new("hyprctl")
            .args(["activewindow", "-j"])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout);
                if let Some((app_name, title)) = parse_hyprland_active_window_json(&s) {
                    return build_context(app_name, title);
                }
            }
        }
        if let Ok(out) = Command::new("swaymsg").args(["-t", "get_tree"]).output() {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout);
                if let Some((app_name, title)) = parse_sway_tree_focused_window_json(&s) {
                    return build_context(app_name, title);
                }
            }
        }
        ActiveWindowContext::default()
    }

    fn paste_text_into_active_app(&self, text: &str, use_shift_insert: bool) -> Result<()> {
        let mut arboard_cb = arboard::Clipboard::new().ok();
        let prev = arboard_cb.as_mut().and_then(|cb| cb.get_text().ok());
        let mut arboard_err = None;
        if let Some(cb) = arboard_cb.as_mut() {
            if let Err(e) = cb.set_text(text.to_string()) {
                arboard_err = Some(e.to_string());
            }
        } else {
            arboard_err = Some("arboard clipboard unavailable".to_string());
        }

        if self.is_wayland {
            let wl_res = run_wl_copy(text);
            if wl_res.is_err() && arboard_err.is_some() {
                return Err(LocalFlowError::Platform(format!(
                    "Failed to copy text on Wayland (arboard: {}; wl-copy: {})",
                    arboard_err.unwrap_or_default(),
                    wl_res.unwrap_err()
                )));
            }

            // Try ydotool first (works across GNOME/KDE/wlroots), then wtype.
            let combo = if use_shift_insert {
                ["42:1", "110:1", "110:0", "42:0"] // Shift+Insert evdev keycodes
            } else {
                ["29:1", "47:1", "47:0", "29:0"] // Ctrl+V evdev keycodes
            };
            let ydo_res = run_command_checked(Command::new("ydotool").arg("key").args(combo));
            if let Err(ydo_err) = ydo_res {
                let wtype_res = run_command_checked(Command::new("wtype").args([
                    "-M",
                    if use_shift_insert { "shift" } else { "ctrl" },
                    "-k",
                    if use_shift_insert { "Insert" } else { "v" },
                    "-m",
                    if use_shift_insert { "shift" } else { "ctrl" },
                ]));
                if let Err(wtype_err) = wtype_res {
                    return Err(LocalFlowError::Platform(format!(
                        "Wayland paste injection failed (ydotool: {ydo_err}; wtype: {wtype_err})"
                    )));
                }
            }
        } else {
            if let Some(err) = arboard_err {
                return Err(LocalFlowError::Platform(err));
            }
            let key = if use_shift_insert {
                "shift+Insert"
            } else {
                "ctrl+v"
            };
            run_command_checked(Command::new("xdotool").args(["key", "--clearmodifiers", key]))
                .map_err(|e| {
                    LocalFlowError::Platform(format!("X11 xdotool paste injection failed: {e}"))
                })?;
        }

        if let Some(p) = prev {
            let pasted = text.to_string();
            let is_wayland = self.is_wayland;
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(CLIPBOARD_RESTORE_DELAY_MS));
                if let Ok(mut cb2) = arboard::Clipboard::new() {
                    let unchanged = cb2.get_text().ok().as_deref() == Some(pasted.as_str());
                    if unchanged {
                        let _ = cb2.set_text(p.clone());
                        if is_wayland {
                            let _ = run_wl_copy(&p);
                        }
                    }
                }
            });
        }
        Ok(())
    }

    fn copy_text_to_clipboard(&self, text: &str) -> Result<()> {
        let arboard_res = arboard::Clipboard::new()
            .and_then(|mut cb| cb.set_text(text.to_string()))
            .map_err(|e| e.to_string());
        if self.is_wayland {
            let wl_res = run_wl_copy(text);
            if wl_res.is_err() && arboard_res.is_err() {
                return Err(LocalFlowError::Platform(format!(
                    "Failed to copy text on Wayland (arboard: {}; wl-copy: {})",
                    arboard_res.unwrap_err(),
                    wl_res.unwrap_err()
                )));
            }
            if let Err(e) = wl_res {
                tracing::warn!("wl-copy failed on Wayland (arboard succeeded): {e}");
            }
            return Ok(());
        }
        arboard_res.map_err(LocalFlowError::Platform)
    }

    fn read_selected_text(&self) -> Option<String> {
        arboard::Clipboard::new().ok()?.get_text().ok()
    }

    fn start_global_key_listener(&self, tx: Sender<GlobalInputEvent>) -> Result<()> {
        let is_wayland = self.is_wayland;
        std::thread::Builder::new()
            .name("local-flow-linux-keys".to_string())
            .spawn(move || {
                if is_wayland {
                    tracing::info!(
                        "Linux Wayland session active; use xdg-desktop-portal or Flow Bar clicks."
                    );
                    return;
                }
                poll_x11_keymap(tx);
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

fn build_context(app_name: String, title: String) -> ActiveWindowContext {
    let category = classify_app_category(&app_name, None, &title);
    let sensitive = is_sensitive_app_or_title(&app_name, &title);
    ActiveWindowContext {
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
    }
}

/// Pass clipboard payload to `wl-copy` via stdin so text never leaks in `/proc/<pid>/cmdline`
/// and leading `-` characters are never interpreted as CLI flags.
fn run_wl_copy(text: &str) -> Result<()> {
    let mut child = Command::new("wl-copy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| LocalFlowError::Platform(format!("wl-copy spawn failed: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| LocalFlowError::Platform(format!("wl-copy stdin write failed: {e}")))?;
    }
    let status = child
        .wait()
        .map_err(|e| LocalFlowError::Platform(format!("wl-copy wait failed: {e}")))?;
    if !status.success() {
        return Err(LocalFlowError::Platform(format!(
            "wl-copy exited with status {status}"
        )));
    }
    Ok(())
}

fn run_command_checked(cmd: &mut Command) -> std::result::Result<(), String> {
    let status = cmd
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("exit status {status}"))
    }
}

fn connect_x11_cache() -> Option<X11ContextCache> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;
    let (conn, screen_num) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots[screen_num].root;
    let active_atom = conn
        .intern_atom(false, b"_NET_ACTIVE_WINDOW")
        .ok()?
        .reply()
        .ok()?
        .atom;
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
    Some(X11ContextCache {
        conn,
        root,
        active_atom,
        wm_name,
        utf8,
    })
}

fn detect_x11_active_window() -> Option<ActiveWindowContext> {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
    let mut guard = X11_CACHE.get_or_init(|| Mutex::new(None)).lock().ok()?;
    if guard.is_none() {
        *guard = connect_x11_cache();
    }
    let cache = guard.as_ref()?;

    let res = (|| -> Option<ActiveWindowContext> {
        let prop = cache
            .conn
            .get_property(false, cache.root, cache.active_atom, AtomEnum::WINDOW, 0, 1)
            .ok()?
            .reply()
            .ok()?;
        let win = prop.value32()?.next()?;
        if win == 0 {
            return None;
        }
        let title_reply = cache
            .conn
            .get_property(false, win, cache.wm_name, cache.utf8, 0, 256)
            .ok()?
            .reply()
            .ok()?;
        let title = String::from_utf8_lossy(&title_reply.value).to_string();
        let wm_class_reply = cache
            .conn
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
        Some(build_context(app_name, title))
    })();

    if res.is_none() {
        // Drop cached connection on failure so the next poll reconnects cleanly if X11 restarted.
        *guard = None;
    }
    res
}

pub(crate) fn parse_hyprland_active_window_json(raw: &str) -> Option<(String, String)> {
    let val: serde_json::Value = serde_json::from_str(raw).ok()?;
    let obj = val.as_object()?;
    let class = obj
        .get("class")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            obj.get("initialClass")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
        });
    let title = obj.get("title").and_then(|v| v.as_str()).unwrap_or("");
    if class.is_none() && title.is_empty() {
        return None;
    }
    Some((class.unwrap_or("WaylandApp").to_string(), title.to_string()))
}

pub(crate) fn parse_sway_tree_focused_window_json(raw: &str) -> Option<(String, String)> {
    let root: serde_json::Value = serde_json::from_str(raw).ok()?;
    find_sway_focused_node(&root)
}

fn find_sway_focused_node(node: &serde_json::Value) -> Option<(String, String)> {
    let obj = node.as_object()?;
    if obj.get("focused").and_then(|v| v.as_bool()) == Some(true) {
        let wp = obj.get("window_properties").and_then(|v| v.as_object());
        let app_name = obj
            .get("app_id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                wp.and_then(|m| m.get("class"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                wp.and_then(|m| m.get("instance"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("WaylandApp")
            .to_string();
        let title = obj
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| wp.and_then(|m| m.get("title")).and_then(|v| v.as_str()))
            .unwrap_or("")
            .to_string();
        return Some((app_name, title));
    }

    for key in ["nodes", "floating_nodes"] {
        if let Some(children) = obj.get(key).and_then(|v| v.as_array()) {
            for child in children {
                if let Some(found) = find_sway_focused_node(child) {
                    return Some(found);
                }
            }
        }
    }
    None
}

pub(crate) fn x11_keysym_to_token(sym: u32) -> Option<&'static str> {
    match sym {
        0xFFE3 | 0xFFE4 => Some("Control"),
        0xFFE9 | 0xFFEA => Some("Alt"),
        0xFFE1 | 0xFFE2 => Some("Shift"),
        0xFFEB | 0xFFEC => Some("Super"),
        0x0020 => Some("Space"),
        0xFF1B => Some("Escape"),
        0xFF0D => Some("Enter"),
        0xFF09 => Some("Tab"),
        0xFF08 => Some("Backspace"),
        0xFFE5 => Some("CapsLock"),
        0xFF63 => Some("Insert"),
        0xFFFF => Some("Delete"),
        0xFF50 => Some("Home"),
        0xFF57 => Some("End"),
        0xFF55 => Some("PageUp"),
        0xFF56 => Some("PageDown"),
        0xFF51 => Some("ArrowLeft"),
        0xFF52 => Some("ArrowUp"),
        0xFF53 => Some("ArrowRight"),
        0xFF54 => Some("ArrowDown"),
        0xFF61 => Some("PrintScreen"),
        0xFFBE => Some("F1"),
        0xFFBF => Some("F2"),
        0xFFC0 => Some("F3"),
        0xFFC1 => Some("F4"),
        0xFFC2 => Some("F5"),
        0xFFC3 => Some("F6"),
        0xFFC4 => Some("F7"),
        0xFFC5 => Some("F8"),
        0xFFC6 => Some("F9"),
        0xFFC7 => Some("F10"),
        0xFFC8 => Some("F11"),
        0xFFC9 => Some("F12"),
        0xFFCA => Some("F13"),
        0xFFCB => Some("F14"),
        0xFFCC => Some("F15"),
        0xFFCD => Some("F16"),
        0xFFCE => Some("F17"),
        0xFFCF => Some("F18"),
        0xFFD0 => Some("F19"),
        0xFFD1 => Some("F20"),
        0xFFD2 => Some("F21"),
        0xFFD3 => Some("F22"),
        0xFFD4 => Some("F23"),
        0xFFD5 => Some("F24"),
        0x0030 => Some("Digit0"),
        0x0031 => Some("Digit1"),
        0x0032 => Some("Digit2"),
        0x0033 => Some("Digit3"),
        0x0034 => Some("Digit4"),
        0x0035 => Some("Digit5"),
        0x0036 => Some("Digit6"),
        0x0037 => Some("Digit7"),
        0x0038 => Some("Digit8"),
        0x0039 => Some("Digit9"),
        0x0061 | 0x0041 => Some("KeyA"),
        0x0062 | 0x0042 => Some("KeyB"),
        0x0063 | 0x0043 => Some("KeyC"),
        0x0064 | 0x0044 => Some("KeyD"),
        0x0065 | 0x0045 => Some("KeyE"),
        0x0066 | 0x0046 => Some("KeyF"),
        0x0067 | 0x0047 => Some("KeyG"),
        0x0068 | 0x0048 => Some("KeyH"),
        0x0069 | 0x0049 => Some("KeyI"),
        0x006A | 0x004A => Some("KeyJ"),
        0x006B | 0x004B => Some("KeyK"),
        0x006C | 0x004C => Some("KeyL"),
        0x006D | 0x004D => Some("KeyM"),
        0x006E | 0x004E => Some("KeyN"),
        0x006F | 0x004F => Some("KeyO"),
        0x0070 | 0x0050 => Some("KeyP"),
        0x0071 | 0x0051 => Some("KeyQ"),
        0x0072 | 0x0052 => Some("KeyR"),
        0x0073 | 0x0053 => Some("KeyS"),
        0x0074 | 0x0054 => Some("KeyT"),
        0x0075 | 0x0055 => Some("KeyU"),
        0x0076 | 0x0056 => Some("KeyV"),
        0x0077 | 0x0057 => Some("KeyW"),
        0x0078 | 0x0058 => Some("KeyX"),
        0x0079 | 0x0059 => Some("KeyY"),
        0x007A | 0x005A => Some("KeyZ"),
        _ => None,
    }
}

fn poll_x11_keymap(tx: Sender<GlobalInputEvent>) {
    use std::collections::{HashMap, HashSet};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;

    let Ok((conn, _)) = x11rb::connect(None) else {
        return;
    };
    let setup = conn.setup();
    let min_kc = setup.min_keycode;
    let max_kc = setup.max_keycode;
    let count = max_kc.saturating_sub(min_kc).saturating_add(1);
    let Some(reply) = conn
        .get_keyboard_mapping(min_kc, count)
        .ok()
        .and_then(|c| c.reply().ok())
    else {
        return;
    };
    let per = reply.keysyms_per_keycode as usize;
    if per == 0 {
        return;
    }

    let mut kc_to_token: HashMap<u8, &'static str> = HashMap::new();
    for idx in 0..(count as usize) {
        let kc = min_kc.wrapping_add(idx as u8);
        let sym = reply.keysyms.get(idx * per).copied().unwrap_or(0);
        if let Some(t) = x11_keysym_to_token(sym) {
            kc_to_token.insert(kc, t);
        }
    }

    let mut prev_tokens: HashSet<&'static str> = HashSet::new();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(22));
        let Some(km) = conn.query_keymap().ok().and_then(|c| c.reply().ok()) else {
            break;
        };
        let mut curr_tokens: HashSet<&'static str> = HashSet::new();
        for (&kc, &tok) in &kc_to_token {
            let byte = (kc as usize) / 8;
            let bit = (kc as usize) % 8;
            if byte < km.keys.len() && (km.keys[byte] & (1 << bit)) != 0 {
                curr_tokens.insert(tok);
            }
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        for tok in prev_tokens.difference(&curr_tokens) {
            let _ = tx.send(GlobalInputEvent {
                key: (*tok).to_string(),
                is_down: false,
                timestamp_ms: now,
            });
        }
        for tok in curr_tokens.difference(&prev_tokens) {
            let _ = tx.send(GlobalInputEvent {
                key: (*tok).to_string(),
                is_down: true,
                timestamp_ms: now,
            });
        }
        prev_tokens = curr_tokens;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hyprland_json_with_escaped_quotes_and_empty_object() {
        let json = r#"{"class":"Code","initialClass":"code-oss","title":"Fix \"bug\" in lib.rs"}"#;
        let parsed = parse_hyprland_active_window_json(json);
        assert_eq!(
            parsed,
            Some(("Code".to_string(), "Fix \"bug\" in lib.rs".to_string()))
        );
        assert_eq!(parse_hyprland_active_window_json("{}"), None);
        assert_eq!(parse_hyprland_active_window_json("not json"), None);

        let fallback_cls = r#"{"class":"","initialClass":"org.wezfurlong.wezterm","title":"bash"}"#;
        assert_eq!(
            parse_hyprland_active_window_json(fallback_cls),
            Some(("org.wezfurlong.wezterm".to_string(), "bash".to_string()))
        );
    }

    #[test]
    fn parses_sway_tree_focused_node() {
        let tree = r#"{
            "nodes": [
                {
                    "focused": false,
                    "nodes": [
                        {
                            "focused": true,
                            "app_id": "firefox",
                            "name": "Inbox - Gmail"
                        }
                    ],
                    "floating_nodes": []
                }
            ],
            "floating_nodes": []
        }"#;
        assert_eq!(
            parse_sway_tree_focused_window_json(tree),
            Some(("firefox".to_string(), "Inbox - Gmail".to_string()))
        );

        let xwayland_tree = r#"{
            "nodes": [],
            "floating_nodes": [
                {
                    "focused": true,
                    "name": "App Title",
                    "window_properties": {"class": "Slack"}
                }
            ]
        }"#;
        assert_eq!(
            parse_sway_tree_focused_window_json(xwayland_tree),
            Some(("Slack".to_string(), "App Title".to_string()))
        );
    }

    #[test]
    fn maps_expanded_x11_keysyms() {
        assert_eq!(x11_keysym_to_token(0x0061), Some("KeyA"));
        assert_eq!(x11_keysym_to_token(0x007A), Some("KeyZ"));
        assert_eq!(x11_keysym_to_token(0x0041), Some("KeyA"));
        assert_eq!(x11_keysym_to_token(0x0030), Some("Digit0"));
        assert_eq!(x11_keysym_to_token(0x0039), Some("Digit9"));
        assert_eq!(x11_keysym_to_token(0xFFBE), Some("F1"));
        assert_eq!(x11_keysym_to_token(0xFFC9), Some("F12"));
        assert_eq!(x11_keysym_to_token(0xFFCA), Some("F13"));
        assert_eq!(x11_keysym_to_token(0xFFD5), Some("F24"));
    }
}
