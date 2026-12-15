use crate::{
    classify_app_category, is_sensitive_app_or_title, GlobalInputEvent, MonitorRect, PlatformBridge,
};
use local_flow_core::{ActiveWindowContext, LocalFlowError, Result};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_INSERT,
    VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RCONTROL,
    VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SNAPSHOT, VK_SPACE, VK_TAB,
    VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetCursorPos, GetForegroundWindow, GetMessageW,
    GetWindowTextW, GetWindowThreadProcessId, SetWindowDisplayAffinity, SetWindowsHookExW,
    TranslateMessage, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

static HOOK_TX: OnceLock<std::sync::Mutex<Option<Sender<GlobalInputEvent>>>> = OnceLock::new();
/// Bitmask of currently tracked modifiers (1=Control, 2=Alt, 4=Shift, 8=Super) so missed
/// `WM_KEYUP` events during UAC/Start Menu/Alt-Tab can be reconciled via `GetAsyncKeyState`.
static TRACKED_MODS: AtomicU8 = AtomicU8::new(0);
/// Tracks whether we swallowed `VK_LWIN`/`VK_RWIN` down during `Ctrl+Win` so we also swallow its matching key-up
/// and prevent Windows Start Menu from opening while still allowing normal standalone `Win` key presses.
static WIN_SUPPRESSED: AtomicBool = AtomicBool::new(false);

pub struct WindowsPlatform;

impl WindowsPlatform {
    pub fn new() -> Self {
        Self
    }
}

impl PlatformBridge for WindowsPlatform {
    fn platform_name(&self) -> &'static str {
        "windows"
    }

    fn detect_active_context(&self) -> ActiveWindowContext {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return ActiveWindowContext::default();
            }
            let mut title_buf = [0u16; 512];
            let len = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
            let window_title = if len > 0 {
                String::from_utf16_lossy(&title_buf[..len as usize])
            } else {
                String::new()
            };

            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let process_path = query_process_name(pid).unwrap_or_default();
            let app_name = std::path::Path::new(&process_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Unknown")
                .to_string();

            let category = classify_app_category(&app_name, None, &window_title);
            let is_sensitive_field = is_sensitive_app_or_title(&app_name, &window_title);

            ActiveWindowContext {
                app_name: app_name.clone(),
                process_or_bundle_id: app_name,
                window_title,
                url: None,
                category,
                surrounding_text: None,
                selected_text: None,
                is_sensitive_field,
                ide_visible_symbols: Vec::new(),
                ide_workspace_files: Vec::new(),
            }
        }
    }

    fn paste_text_into_active_app(&self, text: &str, use_shift_insert: bool) -> Result<()> {
        let mut cb =
            arboard::Clipboard::new().map_err(|e| LocalFlowError::Platform(e.to_string()))?;
        let previous = cb.get_text().ok();
        cb.set_text(text.to_string())
            .map_err(|e| LocalFlowError::Platform(e.to_string()))?;

        std::thread::sleep(std::time::Duration::from_millis(25));
        unsafe {
            if use_shift_insert {
                send_key_chord(&[VK_SHIFT, VK_INSERT]);
            } else {
                send_key_chord(&[VK_CONTROL, b'V' as u16]);
            }
        }

        if let Some(prev) = previous {
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(180));
                if let Ok(mut cb2) = arboard::Clipboard::new() {
                    let _ = cb2.set_text(prev);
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
        Ok(())
    }

    fn read_selected_text(&self) -> Option<String> {
        let mut cb = arboard::Clipboard::new().ok()?;
        let prev = cb.get_text().ok();
        unsafe {
            send_key_chord(&[VK_CONTROL, b'C' as u16]);
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
        let selected = cb.get_text().ok().filter(|s| !s.trim().is_empty());
        if let Some(p) = prev {
            let _ = cb.set_text(p);
        }
        selected
    }

    fn start_global_key_listener(&self, tx: Sender<GlobalInputEvent>) -> Result<()> {
        let slot = HOOK_TX.get_or_init(|| std::sync::Mutex::new(None));
        if let Ok(mut guard) = slot.lock() {
            *guard = Some(tx);
        }

        std::thread::Builder::new()
            .name("local-flow-win32-hooks".to_string())
            .spawn(|| unsafe {
                let _kb =
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_hook_proc), std::ptr::null_mut(), 0);
                let _ms =
                    SetWindowsHookExW(WH_MOUSE_LL, Some(ms_hook_proc), std::ptr::null_mut(), 0);
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            })
            .map_err(|e| LocalFlowError::Platform(e.to_string()))?;

        Ok(())
    }

    fn exclude_window_from_capture(&self, raw_handle: isize, exclude: bool) -> Result<()> {
        unsafe {
            let hwnd = raw_handle as HWND;
            let affinity = if exclude {
                WDA_EXCLUDEFROMCAPTURE
            } else {
                WDA_NONE
            };
            let ok = SetWindowDisplayAffinity(hwnd, affinity);
            if ok == 0 {
                return Err(LocalFlowError::Platform(
                    "SetWindowDisplayAffinity failed".to_string(),
                ));
            }
        }
        Ok(())
    }

    fn cursor_monitor_work_area(&self) -> Option<MonitorRect> {
        unsafe {
            let mut pt = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut pt) == 0 {
                return None;
            }
            let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            if hmon.is_null() {
                return None;
            }
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(hmon, &mut mi) == 0 {
                return None;
            }
            let r: RECT = mi.rcWork;
            Some(MonitorRect {
                x: r.left,
                y: r.top,
                width: r.right - r.left,
                height: r.bottom - r.top,
            })
        }
    }
}

unsafe fn query_process_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if handle.is_null() {
        return None;
    }
    let mut buf = [0u16; 1024];
    let mut size = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
    windows_sys::Win32::Foundation::CloseHandle(handle);
    if ok == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..size as usize]))
}

unsafe fn send_key_chord(vks: &[u16]) {
    let mut inputs: Vec<INPUT> = Vec::with_capacity(vks.len() * 2);
    for &vk in vks {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: 0,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    for &vk in vks.iter().rev() {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    SendInput(
        inputs.len() as u32,
        inputs.as_ptr(),
        std::mem::size_of::<INPUT>() as i32,
    );
}

unsafe extern "system" fn kb_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mut swallow_event = false;
    if code >= 0 && !lparam.eq(&0) {
        let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
        // Ignore our own synthetic SendInput paste/copy keystrokes.
        const LLKHF_INJECTED: u32 = 0x10;
        if kb.flags & LLKHF_INJECTED == 0 {
            let wp = wparam as u32;
            let is_down = wp == WM_KEYDOWN || wp == WM_SYSKEYDOWN;
            let is_up = wp == WM_KEYUP || wp == WM_SYSKEYUP;
            if is_down || is_up {
                let vk = kb.vkCode as u16;
                let is_win_key = vk == VK_LWIN || vk == VK_RWIN;
                let ctrl_physically_down = GetAsyncKeyState(VK_CONTROL as i32) < 0
                    || GetAsyncKeyState(VK_LCONTROL as i32) < 0
                    || GetAsyncKeyState(VK_RCONTROL as i32) < 0;

                if is_win_key {
                    if is_down && ctrl_physically_down {
                        WIN_SUPPRESSED.store(true, Ordering::Relaxed);
                        swallow_event = true;
                    } else if is_up && WIN_SUPPRESSED.swap(false, Ordering::Relaxed) {
                        swallow_event = true;
                    }
                }

                if let Some(key_name) = vk_to_token(vk) {
                    let was_down = mod_bit(&key_name)
                        .is_some_and(|bit| (TRACKED_MODS.load(Ordering::Relaxed) & bit) != 0);
                    reconcile_modifier_state(&key_name, is_down);
                    if !(is_down && was_down) {
                        emit_hook_event(key_name, is_down);
                    }
                }
            }
        }
    }
    if swallow_event {
        return 1;
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

fn mod_bit(name: &str) -> Option<u8> {
    match name {
        "Control" => Some(1),
        "Alt" => Some(2),
        "Shift" => Some(4),
        "Super" => Some(8),
        _ => None,
    }
}

unsafe fn reconcile_modifier_state(current_key: &str, is_down: bool) {
    let mut tracked = TRACKED_MODS.load(Ordering::Relaxed);
    let checks: [(u8, &str, bool); 4] = [
        (
            1,
            "Control",
            GetAsyncKeyState(VK_CONTROL as i32) < 0
                || GetAsyncKeyState(VK_LCONTROL as i32) < 0
                || GetAsyncKeyState(VK_RCONTROL as i32) < 0,
        ),
        (
            2,
            "Alt",
            GetAsyncKeyState(VK_MENU as i32) < 0
                || GetAsyncKeyState(VK_LMENU as i32) < 0
                || GetAsyncKeyState(VK_RMENU as i32) < 0,
        ),
        (
            4,
            "Shift",
            GetAsyncKeyState(VK_SHIFT as i32) < 0
                || GetAsyncKeyState(VK_LSHIFT as i32) < 0
                || GetAsyncKeyState(VK_RSHIFT as i32) < 0,
        ),
        (
            8,
            "Super",
            GetAsyncKeyState(VK_LWIN as i32) < 0 || GetAsyncKeyState(VK_RWIN as i32) < 0,
        ),
    ];
    for (bit, name, physical_down) in checks {
        if name == current_key {
            if is_down {
                tracked |= bit;
            } else {
                tracked &= !bit;
            }
            continue;
        }
        if (tracked & bit) != 0 && !physical_down {
            tracked &= !bit;
            emit_hook_event(name.to_string(), false);
        }
    }
    TRACKED_MODS.store(tracked, Ordering::Relaxed);
}

unsafe extern "system" fn ms_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && !lparam.eq(&0) {
        let wp = wparam as u32;
        let ms = &*(lparam as *const MSLLHOOKSTRUCT);
        match wp {
            WM_MBUTTONDOWN => emit_hook_event("MouseMiddle".into(), true),
            WM_MBUTTONUP => emit_hook_event("MouseMiddle".into(), false),
            WM_XBUTTONDOWN | WM_XBUTTONUP => {
                let is_down = wp == WM_XBUTTONDOWN;
                let xbtn = (ms.mouseData >> 16) & 0xffff;
                let name = if xbtn == 1 { "Mouse4" } else { "Mouse5" };
                emit_hook_event(name.into(), is_down);
            }
            _ => {}
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

fn emit_hook_event(key: String, is_down: bool) {
    if let Some(lock) = HOOK_TX.get() {
        if let Ok(guard) = lock.lock() {
            if let Some(tx) = guard.as_ref() {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                let _ = tx.send(GlobalInputEvent {
                    key,
                    is_down,
                    timestamp_ms: now,
                });
            }
        }
    }
}

fn vk_to_token(vk: u16) -> Option<String> {
    if vk == VK_LCONTROL || vk == VK_RCONTROL || vk == VK_CONTROL {
        return Some("Control".into());
    }
    if vk == VK_LWIN || vk == VK_RWIN {
        return Some("Super".into());
    }
    if vk == VK_LMENU || vk == VK_RMENU || vk == VK_MENU {
        return Some("Alt".into());
    }
    if vk == VK_LSHIFT || vk == VK_RSHIFT || vk == VK_SHIFT {
        return Some("Shift".into());
    }
    match vk {
        VK_SPACE => Some("Space".into()),
        VK_ESCAPE => Some("Escape".into()),
        VK_RETURN => Some("Enter".into()),
        VK_TAB => Some("Tab".into()),
        VK_BACK => Some("Backspace".into()),
        VK_CAPITAL => Some("CapsLock".into()),
        VK_INSERT => Some("Insert".into()),
        VK_DELETE => Some("Delete".into()),
        VK_HOME => Some("Home".into()),
        VK_END => Some("End".into()),
        VK_PRIOR => Some("PageUp".into()),
        VK_NEXT => Some("PageDown".into()),
        VK_LEFT => Some("ArrowLeft".into()),
        VK_UP => Some("ArrowUp".into()),
        VK_RIGHT => Some("ArrowRight".into()),
        VK_DOWN => Some("ArrowDown".into()),
        VK_SNAPSHOT => Some("PrintScreen".into()),
        0x70..=0x87 => Some(format!("F{}", vk - 0x6F)),
        0x30..=0x39 => Some(format!("Digit{}", (vk as u8) as char)),
        0x41..=0x5A => Some(format!("Key{}", (vk as u8) as char)),
        0xBA => Some("Semicolon".into()),
        0xBB => Some("Equal".into()),
        0xBC => Some("Comma".into()),
        0xBD => Some("Minus".into()),
        0xBE => Some("Period".into()),
        0xBF => Some("Slash".into()),
        0xC0 => Some("Backquote".into()),
        0xDB => Some("BracketLeft".into()),
        0xDC => Some("Backslash".into()),
        0xDD => Some("BracketRight".into()),
        0xDE => Some("Quote".into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::vk_to_token;

    #[test]
    fn maps_function_nav_and_punctuation_vks() {
        assert_eq!(vk_to_token(0x70).as_deref(), Some("F1"));
        assert_eq!(vk_to_token(0x77).as_deref(), Some("F8"));
        assert_eq!(vk_to_token(0x7B).as_deref(), Some("F12"));
        assert_eq!(vk_to_token(0xC0).as_deref(), Some("Backquote"));
        assert_eq!(vk_to_token(0x44).as_deref(), Some("KeyD"));
        assert_eq!(vk_to_token(0x31).as_deref(), Some("Digit1"));
    }
}
