use serde::{de::DeserializeOwned, Serialize};
use wasm_bindgen::prelude::*;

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
        .map_err(|e| format!("{e:?}"))?;
    serde_wasm_bindgen::from_value(val).map_err(|e| e.to_string())
}

/// Simplified invoke with no arguments.
pub async fn invoke_empty<R: DeserializeOwned>(cmd: &str) -> Result<R, String> {
    #[derive(Serialize)]
    struct Empty {}
    invoke(cmd, &Empty {}).await
}

/// Subscribe to a Tauri event stream (falls back quietly outside Tauri).
pub fn listen_event<F>(event_name: &'static str, mut handler: F)
where
    F: FnMut(serde_json::Value) + 'static,
{
    if !has_tauri() {
        return;
    }
    wasm_bindgen_futures::spawn_local(async move {
        let cb = Closure::wrap(Box::new(move |ev: JsValue| {
            if let Ok(payload) = js_sys::Reflect::get(&ev, &JsValue::from_str("payload")) {
                if let Ok(val) = serde_wasm_bindgen::from_value::<serde_json::Value>(payload) {
                    handler(val);
                }
            }
        }) as Box<dyn FnMut(JsValue)>);
        let _ = tauri_listen_raw(event_name, &cb).await;
        cb.forget();
    });
}
