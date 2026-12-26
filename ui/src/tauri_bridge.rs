use serde::{de::DeserializeOwned, Serialize};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI_INTERNALS__"], js_name = invoke, catch)]
    async fn tauri_invoke_raw(cmd: &str, args: JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "event"], js_name = listen, catch)]
    async fn tauri_listen_raw(
        event: &str,
        cb: &Closure<dyn FnMut(JsValue)>,
    ) -> Result<JsValue, JsValue>;
}

/// Returns true when running inside a Tauri v2 WebView.
pub fn has_tauri() -> bool {
    let window = web_sys::window();
    let Some(w) = window else { return false };
    js_sys::Reflect::has(&w, &JsValue::from_str("__TAURI_INTERNALS__")).unwrap_or(false)
}

/// Invoke a Tauri command cleanly with serde JSON serialization.
pub async fn invoke<A: Serialize, R: DeserializeOwned>(cmd: &str, args: &A) -> Result<R, String> {
    if !has_tauri() {
        return Err("Tauri runtime unavailable (browser preview)".to_string());
    }
    let js_args = serde_wasm_bindgen::to_value(args).map_err(|e| e.to_string())?;
    let val = tauri_invoke_raw(cmd, js_args)
        .await
        .map_err(|e| js_error_to_string(e))?;
    serde_wasm_bindgen::from_value(val).map_err(|e| e.to_string())
}

/// Extract a readable error string from a Tauri/JS rejection value.
fn js_error_to_string(val: JsValue) -> String {
    if let Some(s) = val.as_string() {
        return s;
    }
    if let Ok(msg) = js_sys::Reflect::get(&val, &JsValue::from_str("message")) {
        if let Some(s) = msg.as_string() {
            return s;
        }
    }
    format!("{val:?}")
}

/// Simplified invoke with no arguments.
pub async fn invoke_empty<R: DeserializeOwned>(cmd: &str) -> Result<R, String> {
    #[derive(Serialize)]
    struct Empty {}
    invoke(cmd, &Empty {}).await
}

struct ListenerInner {
    cancelled: Cell<bool>,
    unlisten_fn: RefCell<Option<js_sys::Function>>,
    closure: RefCell<Option<Closure<dyn FnMut(JsValue)>>>,
}

impl ListenerInner {
    fn dispose(&self) {
        if self.cancelled.replace(true) {
            return;
        }
        if let Some(unlisten) = self.unlisten_fn.borrow_mut().take() {
            let _ = unlisten.call0(&JsValue::NULL);
        }
        // Dropping the closure after unlisten releases the JS callback cleanly.
        let _ = self.closure.borrow_mut().take();
    }
}

/// Guard handle that unsubscribes a Tauri event listener and releases its WASM closure when dropped.
#[derive(Clone)]
pub struct ListenerGuard {
    inner: Rc<ListenerInner>,
}

impl ListenerGuard {
    /// Explicitly unsubscribe and drop the JS callback before scope exit.
    pub fn unlisten(&self) {
        self.inner.dispose();
    }
}

/// Subscribes to a Tauri event stream and returns a [`ListenerGuard`] so callers can
/// unregister inside `on_cleanup(...)` without leaking closures across remounts.
pub fn listen_event_managed<F>(event_name: &'static str, mut handler: F) -> ListenerGuard
where
    F: FnMut(serde_json::Value) + 'static,
{
    let inner = Rc::new(ListenerInner {
        cancelled: Cell::new(false),
        unlisten_fn: RefCell::new(None),
        closure: RefCell::new(None),
    });

    if !has_tauri() {
        return ListenerGuard { inner };
    }

    let inner_task = Rc::clone(&inner);
    wasm_bindgen_futures::spawn_local(async move {
        if inner_task.cancelled.get() {
            return;
        }
        let cb = Closure::wrap(Box::new(move |ev: JsValue| {
            if let Ok(payload) = js_sys::Reflect::get(&ev, &JsValue::from_str("payload")) {
                if let Ok(val) = serde_wasm_bindgen::from_value::<serde_json::Value>(payload) {
                    handler(val);
                }
            }
        }) as Box<dyn FnMut(JsValue)>);

        let res = tauri_listen_raw(event_name, &cb).await;
        if let Ok(val) = res {
            if let Ok(func) = val.dyn_into::<js_sys::Function>() {
                if inner_task.cancelled.get() {
                    let _ = func.call0(&JsValue::NULL);
                    return;
                }
                *inner_task.unlisten_fn.borrow_mut() = Some(func);
                *inner_task.closure.borrow_mut() = Some(cb);
                return;
            }
        }
        // Failed to register or cancelled before resolve; keep closure dropped cleanly.
    });

    ListenerGuard { inner }
}

/// Subscribe to a Tauri event stream for the lifetime of the root window
/// (falls back quietly outside Tauri). Prefer [`listen_event_managed`] inside
/// components that may mount/unmount.
pub fn listen_event<F>(event_name: &'static str, handler: F)
where
    F: FnMut(serde_json::Value) + 'static,
{
    // Retain the guard for the lifetime of the page by intentionally leaking only the Rc shell.
    let guard = listen_event_managed(event_name, handler);
    std::mem::forget(guard);
}

/// Returns a short OS identifier (`"windows"`, `"macos"`, `"linux"`) inferred from the browser navigator.
pub fn detect_os_kind() -> &'static str {
    let Some(win) = web_sys::window() else {
        return "windows";
    };
    let nav = js_sys::Reflect::get(&win, &JsValue::from_str("navigator")).ok();
    let get_str = |key: &str| -> String {
        nav.as_ref()
            .and_then(|n| js_sys::Reflect::get(n, &JsValue::from_str(key)).ok())
            .and_then(|v| v.as_string())
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let platform = get_str("platform");
    let ua = get_str("userAgent");
    if platform.contains("mac") || ua.contains("macintosh") || ua.contains("mac os x") {
        "macos"
    } else if platform.contains("win") || ua.contains("windows") {
        "windows"
    } else if platform.contains("linux") || ua.contains("linux") || ua.contains("x11") {
        "linux"
    } else {
        "windows"
    }
}

/// OS-aware display name for the `Super` / `Meta` modifier key.
pub fn os_super_label() -> &'static str {
    match detect_os_kind() {
        "macos" => "Cmd",
        "linux" => "Super",
        _ => "Win",
    }
}

/// Formats a stored shortcut label with OS-aware `Super`/`Win`/`Cmd` naming.
pub fn format_hotkey_for_os(raw_label: &str) -> String {
    let super_lbl = os_super_label();
    raw_label
        .split('+')
        .map(|part| {
            let trimmed = part.trim();
            match trimmed.to_ascii_lowercase().as_str() {
                "win" | "super" | "meta" | "os" => super_lbl.to_string(),
                "control" | "ctrl" => "Ctrl".to_string(),
                "escape" => "Esc".to_string(),
                "option" if detect_os_kind() == "macos" => "Opt".to_string(),
                _ => trimmed.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Formats a list of canonical key tokens into an OS-aware shortcut label.
pub fn format_keys_for_os(keys: &[String]) -> String {
    if keys.is_empty() {
        return "Not assigned".to_string();
    }
    let super_lbl = os_super_label();
    keys.iter()
        .map(|k| match k.as_str() {
            "Control" => "Ctrl".to_string(),
            "Super" => super_lbl.to_string(),
            "Alt" if detect_os_kind() == "macos" => "Opt".to_string(),
            "Escape" => "Esc".to_string(),
            "Backquote" => "~".to_string(),
            "Mouse3" | "MouseMiddle" => "Middle Click".to_string(),
            "Mouse4" => "Mouse 4".to_string(),
            "Mouse5" => "Mouse 5".to_string(),
            other => other
                .strip_prefix("Key")
                .or_else(|| other.strip_prefix("Digit"))
                .unwrap_or(other)
                .to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Schedule a one-shot timeout callback in milliseconds (used for auto-clearing `"Copied"` badges, etc.).
pub fn set_timeout_ms<F: FnOnce() + 'static>(ms: i32, callback: F) {
    if let Some(win) = web_sys::window() {
        let cb = Closure::once_into_js(callback);
        if let Some(func) = cb.dyn_ref::<js_sys::Function>() {
            let _ = win.set_timeout_with_callback_and_timeout_and_arguments_0(func, ms);
        }
    }
}
