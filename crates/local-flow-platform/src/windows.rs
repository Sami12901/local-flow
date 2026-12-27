use crate::{
    classify_app_category, is_sensitive_app_or_title, GlobalInputEvent, MonitorRect,
    PlatformBridge, CTRL_WIN_SWALLOW_ENABLED,
};
use local_flow_core::{ActiveWindowContext, LocalFlowError, Result};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F4, VK_HOME,
    VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR,
    VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SNAPSHOT,
    VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetMessageW, GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId,
    SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, GWL_EXSTYLE, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

static HOOK_TX: OnceLock<std::sync::Mutex<Option<Sender<GlobalInputEvent>>>> = OnceLock::new();
/// Prevents `start_global_key_listener` from spawning duplicate hook threads if called more than once.
static HOOK_LISTENER_STARTED: AtomicBool = AtomicBool::new(false);
/// Wait-free 256-bit pressed virtual-key set (tracks individual L/R modifier VKs and filters auto-repeats).
static PRESSED_VKS: [AtomicU64; 4] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];
/// Tracks whether we swallowed `VK_LWIN`/`VK_RWIN` down during `Ctrl+Win` so we also swallow its matching key-up
/// and prevent Windows Start Menu from opening while still allowing normal standalone `Win` key presses.
static WIN_SUPPRESSED: AtomicBool = AtomicBool::new(false);
/// Records which Windows key (`VK_LWIN` or `VK_RWIN`) was swallowed so we can replay it for virtual desktop chords.
static SUPPRESSED_WIN_VK: AtomicU16 = AtomicU16::new(VK_LWIN);

const CLIPBOARD_RESTORE_DELAY_MS: u64 = 900;
const COPY_POLL_TIMEOUT_MS: u64 = 120;
const COPY_POLL_INTERVAL_MS: u64 = 15;
const LLKHF_INJECTED: u32 = 0x10;
const LLMHF_INJECTED: u32 = 0x01;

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
            let window_title = query_window_title(hwnd);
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
        let seq_after_set = unsafe { GetClipboardSequenceNumber() };

        std::thread::sleep(std::time::Duration::from_millis(25));
        unsafe {
            if release_held_modifiers() {
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
            if use_shift_insert {
                send_key_chord(&[VK_SHIFT, VK_INSERT]);
            } else {
                send_key_chord(&[VK_CONTROL, b'V' as u16]);
            }
        }

        if let Some(prev) = previous {
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(CLIPBOARD_RESTORE_DELAY_MS));
                // Only restore if the user or another app hasn't changed the clipboard since our set.
                let current_seq = unsafe { GetClipboardSequenceNumber() };
                if seq_after_set != 0 && current_seq == seq_after_set {
                    if let Ok(mut cb2) = arboard::Clipboard::new() {
                        let _ = cb2.set_text(prev);
                    }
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
        // Never send Ctrl+C into terminal/console windows (it sends SIGINT and terminates processes).
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            let class_name = query_window_class(hwnd);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let proc_path = query_process_name(pid).unwrap_or_default();
            let app_stem = std::path::Path::new(&proc_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            if is_terminal_window_class_or_process(&class_name, app_stem) {
                tracing::debug!(
                    class = %class_name,
                    app = %app_stem,
                    "Skipping Ctrl+C selection read in terminal/console window"
                );
                return None;
            }
        }

        let seq_before = unsafe { GetClipboardSequenceNumber() };
        let mut cb = arboard::Clipboard::new().ok()?;
        let prev = cb.get_text().ok();
        unsafe {
            if release_held_modifiers() {
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
            send_key_chord(&[VK_CONTROL, b'C' as u16]);
        }

        let mut seq_after = seq_before;
        let deadline =
            std::time::Instant::now() + std::time::Duration::from_millis(COPY_POLL_TIMEOUT_MS);
        while std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(COPY_POLL_INTERVAL_MS));
            seq_after = unsafe { GetClipboardSequenceNumber() };
            if seq_after != seq_before {
                break;
            }
        }

        // If the clipboard sequence number didn't change, nothing was selected — avoid returning stale data.
        if seq_after == seq_before {
            return None;
        }

        let selected = cb.get_text().ok().filter(|s| !s.trim().is_empty());
        if let Some(p) = prev {
            if unsafe { GetClipboardSequenceNumber() } == seq_after {
                let _ = cb.set_text(p);
            }
        }
        selected
    }

    fn start_global_key_listener(&self, tx: Sender<GlobalInputEvent>) -> Result<()> {
        let slot = HOOK_TX.get_or_init(|| std::sync::Mutex::new(None));
        if let Ok(mut guard) = slot.lock() {
            *guard = Some(tx);
        }

        if HOOK_LISTENER_STARTED
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            tracing::debug!("Windows global hook listener already running; sender updated.");
            return Ok(());
        }

        let (init_tx, init_rx) =
            std::sync::mpsc::sync_channel::<std::result::Result<(), String>>(1);
        std::thread::Builder::new()
            .name("local-flow-win32-hooks".to_string())
            .spawn(move || unsafe {
                let kb =
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_hook_proc), std::ptr::null_mut(), 0);
                if kb.is_null() {
                    let err = GetLastError();
                    tracing::error!("SetWindowsHookExW(WH_KEYBOARD_LL) failed (err={err})");
                }
                let ms =
                    SetWindowsHookExW(WH_MOUSE_LL, Some(ms_hook_proc), std::ptr::null_mut(), 0);
                if ms.is_null() {
                    let err = GetLastError();
                    tracing::error!("SetWindowsHookExW(WH_MOUSE_LL) failed (err={err})");
                }

                if kb.is_null() && ms.is_null() {
                    HOOK_LISTENER_STARTED.store(false, Ordering::SeqCst);
                    let _ = init_tx.send(Err(
                        "Failed to install both keyboard and mouse global hooks".to_string(),
                    ));
                    return;
                }
                let _ = init_tx.send(Ok(()));

                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                if !kb.is_null() {
                    UnhookWindowsHookEx(kb);
                }
                if !ms.is_null() {
                    UnhookWindowsHookEx(ms);
                }
                HOOK_LISTENER_STARTED.store(false, Ordering::SeqCst);
            })
            .map_err(|e| {
                HOOK_LISTENER_STARTED.store(false, Ordering::SeqCst);
                LocalFlowError::Platform(e.to_string())
            })?;

        match init_rx.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(LocalFlowError::Platform(e)),
            Err(_) => {
                tracing::warn!("Timed out waiting for Windows hook installation confirmation");
                Ok(())
            }
        }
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

    fn set_window_non_activating(&self, raw_handle: isize) -> Result<()> {
        unsafe {
            let hwnd = raw_handle as HWND;
            if hwnd.is_null() {
                return Ok(());
            }
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let target_flags = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize;
            if (ex_style & target_flags) != target_flags {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style | target_flags);
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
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

unsafe fn query_window_title(hwnd: HWND) -> String {
    let mut title_buf = [0u16; 512];
    let len = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
    if len > 0 {
        String::from_utf16_lossy(&title_buf[..len as usize])
    } else {
        String::new()
    }
}

unsafe fn query_window_class(hwnd: HWND) -> String {
    let mut cls_buf = [0u16; 256];
    let len = GetClassNameW(hwnd, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
    if len > 0 {
        String::from_utf16_lossy(&cls_buf[..len as usize])
    } else {
        String::new()
    }
}

fn is_terminal_window_class_or_process(class_name: &str, process_stem: &str) -> bool {
    let cls = class_name.trim().to_lowercase();
    let proc_trimmed = process_stem.trim().to_lowercase();
    let proc_lower = proc_trimmed.strip_suffix(".exe").unwrap_or(&proc_trimmed);

    if matches!(
        cls.as_str(),
        "consolewindowclass"
            | "cascadia_hosting_window_class"
            | "mintty"
            | "alacritty"
            | "org.wezfurlong.wezterm"
            | "wezterm"
            | "kitty"
    ) {
        return true;
    }

    matches!(
        proc_lower,
        "windowsterminal"
            | "wt"
            | "mintty"
            | "alacritty"
            | "wezterm"
            | "wezterm-gui"
            | "kitty"
            | "powershell"
            | "pwsh"
            | "cmd"
            | "bash"
            | "zsh"
            | "wsl"
            | "wslhost"
            | "conhost"
            | "openconsole"
            | "git-bash"
    )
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
        inputs.push(make_key_input(vk, 0));
    }
    for &vk in vks.iter().rev() {
        inputs.push(make_key_input(vk, KEYEVENTF_KEYUP));
    }
    SendInput(
        inputs.len() as u32,
        inputs.as_ptr(),
        std::mem::size_of::<INPUT>() as i32,
    );
}

unsafe fn send_key_down_pair(first_vk: u16, second_vk: u16) {
    let inputs = [make_key_input(first_vk, 0), make_key_input(second_vk, 0)];
    SendInput(
        inputs.len() as u32,
        inputs.as_ptr(),
        std::mem::size_of::<INPUT>() as i32,
    );
}

fn make_key_input(vk: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Briefly release any physically held modifier keys before injecting synthetic paste/copy chords.
/// Returns `true` if at least one key-up event was sent.
unsafe fn release_held_modifiers() -> bool {
    const MOD_VKS: [u16; 8] = [
        VK_LCONTROL,
        VK_RCONTROL,
        VK_LMENU,
        VK_RMENU,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_LWIN,
        VK_RWIN,
    ];
    let mut inputs = Vec::new();
    for vk in MOD_VKS {
        if GetAsyncKeyState(vk as i32) < 0 {
            inputs.push(make_key_input(vk, KEYEVENTF_KEYUP));
        }
    }
    if inputs.is_empty() {
        return false;
    }
    SendInput(
        inputs.len() as u32,
        inputs.as_ptr(),
        std::mem::size_of::<INPUT>() as i32,
    );
    true
}

fn is_virtual_desktop_chord_key(vk: u16) -> bool {
    matches!(
        vk,
        VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | 0x44 /* 'D' */ | VK_F4
    )
}

unsafe fn is_any_virtual_desktop_key_down() -> bool {
    [VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, 0x44, VK_F4]
        .iter()
        .any(|&vk| GetAsyncKeyState(vk as i32) < 0)
}

fn vk_is_pressed(vk: u16) -> bool {
    if vk >= 256 {
        return false;
    }
    let idx = (vk / 64) as usize;
    let mask = 1u64 << (vk % 64);
    (PRESSED_VKS[idx].load(Ordering::Acquire) & mask) != 0
}

fn set_vk_pressed(vk: u16, is_down: bool) -> bool {
    if vk >= 256 {
        return false;
    }
    let idx = (vk / 64) as usize;
    let mask = 1u64 << (vk % 64);
    let prev = if is_down {
        PRESSED_VKS[idx].fetch_or(mask, Ordering::AcqRel)
    } else {
        PRESSED_VKS[idx].fetch_and(!mask, Ordering::AcqRel)
    };
    (prev & mask) != 0
}

fn mod_group_for_vk(vk: u16) -> Option<(&'static str, &'static [u16])> {
    const CTRL_VKS: &[u16] = &[VK_LCONTROL, VK_RCONTROL, VK_CONTROL];
    const ALT_VKS: &[u16] = &[VK_LMENU, VK_RMENU, VK_MENU];
    const SHIFT_VKS: &[u16] = &[VK_LSHIFT, VK_RSHIFT, VK_SHIFT];
    const SUPER_VKS: &[u16] = &[VK_LWIN, VK_RWIN];

    if CTRL_VKS.contains(&vk) {
        Some(("Control", CTRL_VKS))
    } else if ALT_VKS.contains(&vk) {
        Some(("Alt", ALT_VKS))
    } else if SHIFT_VKS.contains(&vk) {
        Some(("Shift", SHIFT_VKS))
    } else if SUPER_VKS.contains(&vk) {
        Some(("Super", SUPER_VKS))
    } else {
        None
    }
}

fn any_vk_pressed_in_group(group: &[u16]) -> bool {
    group.iter().any(|&v| vk_is_pressed(v))
}

unsafe extern "system" fn kb_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mut swallow_event = false;
    if code >= 0 && !lparam.eq(&0) {
        let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
        // Ignore our own synthetic SendInput paste/copy/replay keystrokes.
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

                let mut replayed_win = false;
                if is_win_key {
                    if is_down {
                        if CTRL_WIN_SWALLOW_ENABLED.load(Ordering::Acquire)
                            && ctrl_physically_down
                            && !is_any_virtual_desktop_key_down()
                        {
                            SUPPRESSED_WIN_VK.store(vk, Ordering::Relaxed);
                            WIN_SUPPRESSED.store(true, Ordering::Relaxed);
                            swallow_event = true;
                        } else if !ctrl_physically_down {
                            WIN_SUPPRESSED.store(false, Ordering::Relaxed);
                        }
                    } else if is_up && WIN_SUPPRESSED.swap(false, Ordering::Relaxed) {
                        swallow_event = true;
                    }
                } else if is_down
                    && is_virtual_desktop_chord_key(vk)
                    && WIN_SUPPRESSED.load(Ordering::Relaxed)
                {
                    if ctrl_physically_down {
                        // Replay the suppressed Win key ahead of the virtual desktop shortcut key.
                        WIN_SUPPRESSED.store(false, Ordering::Relaxed);
                        let win_vk = SUPPRESSED_WIN_VK.load(Ordering::Relaxed);
                        send_key_down_pair(win_vk, vk);
                        replayed_win = true;
                        swallow_event = true;
                    } else {
                        WIN_SUPPRESSED.store(false, Ordering::Relaxed);
                    }
                }

                if let Some(key_name) = vk_to_token(vk) {
                    let group = mod_group_for_vk(vk);
                    let group_was_down = group.is_some_and(|(_, vks)| any_vk_pressed_in_group(vks));
                    let vk_was_down = set_vk_pressed(vk, is_down);
                    let group_is_down = group.is_some_and(|(_, vks)| any_vk_pressed_in_group(vks));

                    reconcile_modifier_state(vk, replayed_win);

                    let should_emit = if group.is_some() {
                        if is_down {
                            !group_was_down
                        } else {
                            group_was_down && !group_is_down
                        }
                    } else if is_down {
                        // Suppress OS auto-repeat key-down events for non-modifier keys.
                        !vk_was_down
                    } else {
                        true
                    };

                    if should_emit {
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

unsafe fn reconcile_modifier_state(current_vk: u16, just_replayed_win: bool) {
    let skip_super = WIN_SUPPRESSED.load(Ordering::Relaxed) || just_replayed_win;
    let groups: [(&str, &[u16], bool); 4] = [
        ("Control", &[VK_LCONTROL, VK_RCONTROL, VK_CONTROL], false),
        ("Alt", &[VK_LMENU, VK_RMENU, VK_MENU], false),
        ("Shift", &[VK_LSHIFT, VK_RSHIFT, VK_SHIFT], false),
        ("Super", &[VK_LWIN, VK_RWIN], skip_super),
    ];

    for (name, vks, skip_async_check) in groups {
        if skip_async_check {
            continue;
        }
        let was_any_down = any_vk_pressed_in_group(vks);
        if !was_any_down {
            continue;
        }
        for &vk in vks {
            if vk == current_vk {
                continue;
            }
            if vk_is_pressed(vk) && GetAsyncKeyState(vk as i32) >= 0 {
                set_vk_pressed(vk, false);
            }
        }
        if !any_vk_pressed_in_group(vks) {
            emit_hook_event(name.to_string(), false);
        }
    }
}

unsafe extern "system" fn ms_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && !lparam.eq(&0) {
        let wp = wparam as u32;
        let ms = &*(lparam as *const MSLLHOOKSTRUCT);
        // Ignore synthetic/injected mouse events just like LLKHF_INJECTED on keyboard.
        if ms.flags & LLMHF_INJECTED == 0 {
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
    use super::*;

    #[test]
    fn maps_function_nav_and_punctuation_vks() {
        assert_eq!(vk_to_token(0x70).as_deref(), Some("F1"));
        assert_eq!(vk_to_token(0x77).as_deref(), Some("F8"));
        assert_eq!(vk_to_token(0x7B).as_deref(), Some("F12"));
        assert_eq!(vk_to_token(0xC0).as_deref(), Some("Backquote"));
        assert_eq!(vk_to_token(0x44).as_deref(), Some("KeyD"));
        assert_eq!(vk_to_token(0x31).as_deref(), Some("Digit1"));
    }

    #[test]
    fn detects_terminal_window_classes_and_processes() {
        assert!(is_terminal_window_class_or_process(
            "ConsoleWindowClass",
            "notepad"
        ));
        assert!(is_terminal_window_class_or_process(
            "CASCADIA_HOSTING_WINDOW_CLASS",
            "WindowsTerminal"
        ));
        assert!(is_terminal_window_class_or_process("", "powershell.exe"));
        assert!(is_terminal_window_class_or_process("", "cmd"));
        assert!(is_terminal_window_class_or_process("", "wsl"));
        assert!(is_terminal_window_class_or_process("", "wezterm-gui"));
        assert!(!is_terminal_window_class_or_process(
            "Chrome_WidgetWin_1",
            "chrome"
        ));
    }

    #[test]
    fn identifies_virtual_desktop_chord_keys() {
        assert!(is_virtual_desktop_chord_key(VK_LEFT));
        assert!(is_virtual_desktop_chord_key(VK_RIGHT));
        assert!(is_virtual_desktop_chord_key(VK_UP));
        assert!(is_virtual_desktop_chord_key(VK_DOWN));
        assert!(is_virtual_desktop_chord_key(0x44));
        assert!(is_virtual_desktop_chord_key(VK_F4));
        assert!(!is_virtual_desktop_chord_key(VK_SPACE));
    }
}
