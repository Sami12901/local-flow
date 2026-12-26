use crate::{
    classify_app_category, is_sensitive_app_or_title, GlobalInputEvent, MonitorRect, PlatformBridge,
};
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use local_flow_core::{ActiveWindowContext, AndroidPermissionStatus, LocalFlowError, Result};
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

const MAX_PENDING_QUEUE_LEN: usize = 64;

static ANDROID_CONTEXT: OnceLock<Mutex<ActiveWindowContext>> = OnceLock::new();
static BRIDGE_CLASS_REF: OnceLock<GlobalRef> = OnceLock::new();
static PENDING_ANDROID_PASTE: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
static PENDING_ANDROID_ACTION: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
static PENDING_OVERLAY_ACTION: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
type AudioSink = Box<dyn Fn(&[f32]) + Send + Sync>;
static ANDROID_AUDIO_SINK: OnceLock<Mutex<Option<AudioSink>>> = OnceLock::new();

fn push_queue(slot: &OnceLock<Mutex<VecDeque<String>>>, item: String) {
    if let Ok(mut guard) = slot.get_or_init(|| Mutex::new(VecDeque::new())).lock() {
        if guard.len() >= MAX_PENDING_QUEUE_LEN {
            guard.pop_front();
        }
        guard.push_back(item);
    }
}

fn pop_queue(slot: &OnceLock<Mutex<VecDeque<String>>>) -> Option<String> {
    slot.get_or_init(|| Mutex::new(VecDeque::new()))
        .lock()
        .ok()
        .and_then(|mut g| g.pop_front())
}

pub struct AndroidPlatform;

impl AndroidPlatform {
    pub fn new() -> Self {
        Self
    }
}

impl PlatformBridge for AndroidPlatform {
    fn platform_name(&self) -> &'static str {
        "android"
    }

    fn detect_active_context(&self) -> ActiveWindowContext {
        ANDROID_CONTEXT
            .get_or_init(|| Mutex::new(ActiveWindowContext::default()))
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    fn paste_text_into_active_app(&self, text: &str, _use_shift_insert: bool) -> Result<()> {
        push_queue(&PENDING_ANDROID_PASTE, text.to_string());
        let _ = copy_text_via_jni(text);
        Ok(())
    }

    fn copy_text_to_clipboard(&self, text: &str) -> Result<()> {
        push_queue(&PENDING_ANDROID_PASTE, text.to_string());
        copy_text_via_jni(text)
    }

    fn read_selected_text(&self) -> Option<String> {
        None
    }

    fn start_global_key_listener(
        &self,
        _tx: std::sync::mpsc::Sender<GlobalInputEvent>,
    ) -> Result<()> {
        Ok(())
    }

    fn exclude_window_from_capture(&self, _raw_handle: isize, _exclude: bool) -> Result<()> {
        Ok(())
    }

    fn cursor_monitor_work_area(&self) -> Option<MonitorRect> {
        None
    }
}

fn clear_pending_exception(env: &mut jni::JNIEnv<'_>) {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

fn resolve_bridge_class_ref(
    env: &mut jni::JNIEnv<'_>,
    context_ptr: *mut std::ffi::c_void,
) -> std::result::Result<GlobalRef, jni::errors::Error> {
    if let Some(cached) = BRIDGE_CLASS_REF.get() {
        return Ok(cached.clone());
    }
    let app_obj = unsafe { JObject::from_raw(context_ptr.cast()) };
    let cl_val = env
        .call_method(&app_obj, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    let cls_name = env.new_string("com.localflow.app.LocalFlowBridge")?;
    let cls_obj = env
        .call_method(
            &cl_val,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&cls_name)],
        )?
        .l()?;
    let global = env.new_global_ref(cls_obj)?;
    let _ = BRIDGE_CLASS_REF.set(global.clone());
    Ok(global)
}

fn with_bridge_class<T>(
    f: impl FnOnce(&mut jni::JNIEnv<'_>, &JClass<'_>) -> std::result::Result<T, jni::errors::Error>,
) -> Result<T> {
    let ctx = ndk_context::android_context();
    if ctx.vm().is_null() || ctx.context().is_null() {
        return Err(LocalFlowError::Platform(
            "Android JNI context not initialized yet".into(),
        ));
    }
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }
        .map_err(|e| LocalFlowError::Platform(e.to_string()))?;
    let mut env = vm
        .attach_current_thread()
        .map_err(|e| LocalFlowError::Platform(e.to_string()))?;
    let result = env.with_local_frame(16, |env| -> std::result::Result<T, jni::errors::Error> {
        let global_ref = resolve_bridge_class_ref(env, ctx.context())?;
        let local_cls_obj = env.new_local_ref(global_ref.as_obj())?;
        let bridge_cls = JClass::from(local_cls_obj);
        f(env, &bridge_cls)
    });
    match result {
        Ok(val) => Ok(val),
        Err(e) => {
            clear_pending_exception(&mut env);
            Err(LocalFlowError::Platform(format!("JNI call failed: {e}")))
        }
    }
}

fn copy_text_via_jni(text: &str) -> Result<()> {
    with_bridge_class(|env, cls| {
        let jtxt = env.new_string(text)?;
        env.call_static_method(
            cls,
            "copyToClipboard",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&jtxt)],
        )?;
        Ok(())
    })
}

/// Post a local Android notification via `LocalFlowBridge.postNotification` if available.
/// Silently logs at debug level when the Kotlin helper is missing or notifications fail.
pub fn post_android_notification(title: &str, body: &str) {
    if let Err(e) = with_bridge_class(|env, cls| {
        let jt = env.new_string(title)?;
        let jb = env.new_string(body)?;
        env.call_static_method(
            cls,
            "postNotification",
            "(Ljava/lang/String;Ljava/lang/String;)V",
            &[JValue::Object(&jt), JValue::Object(&jb)],
        )?;
        Ok(())
    }) {
        tracing::debug!("post_android_notification unavailable or failed: {e}");
    }
}

pub fn request_android_permissions() -> Result<()> {
    with_bridge_class(|env, cls| {
        env.call_static_method(cls, "requestRuntimePermissions", "()V", &[])?;
        Ok(())
    })
}

pub fn query_android_permission_status() -> AndroidPermissionStatus {
    let raw = with_bridge_class(|env, cls| {
        let res =
            env.call_static_method(cls, "getPermissionStatusJson", "()Ljava/lang/String;", &[])?;
        let obj = res.l()?;
        let jstr = JString::from(obj);
        let s: String = env.get_string(&jstr)?.into();
        Ok(s)
    });
    match raw {
        Ok(json) => match serde_json::from_str(&json) {
            Ok(status) => status,
            Err(e) => {
                tracing::warn!(error = %e, raw_json = %json, "Failed to parse Android permission status JSON");
                AndroidPermissionStatus {
                    is_android: true,
                    mic: false,
                    notifications: false,
                    overlay: false,
                }
            }
        },
        Err(e) => {
            tracing::warn!(error = %e, "Failed to query Android permission status via JNI");
            AndroidPermissionStatus {
                is_android: true,
                mic: false,
                notifications: false,
                overlay: false,
            }
        }
    }
}

pub fn open_android_permission_target(target: &str) -> Result<()> {
    with_bridge_class(|env, cls| {
        let jt = env.new_string(target)?;
        env.call_static_method(
            cls,
            "openPermissionTarget",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&jt)],
        )?;
        Ok(())
    })
}

pub fn set_android_overlay_bubble(enabled: bool) -> Result<()> {
    with_bridge_class(|env, cls| {
        env.call_static_method(
            cls,
            "setOverlayBubbleActive",
            "(Z)V",
            &[JValue::Bool(if enabled { 1 } else { 0 })],
        )?;
        Ok(())
    })
}

pub fn start_android_audio_capture() -> Result<()> {
    with_bridge_class(|env, cls| {
        let res = env.call_static_method(cls, "startAudioCapture", "()Z", &[])?;
        let ok = res.z().unwrap_or(false);
        if !ok {
            return Err(jni::errors::Error::JavaException);
        }
        Ok(())
    })
    .map_err(|_| {
        LocalFlowError::Audio(
            "Unable to start Android AudioRecord. Ensure Microphone permission is allowed."
                .to_string(),
        )
    })
}

pub fn stop_android_audio_capture() {
    let _ = with_bridge_class(|env, cls| {
        env.call_static_method(cls, "stopAudioCapture", "()V", &[])?;
        Ok(())
    });
}

pub fn set_android_overlay_status(phase: &str, rms: f32, message: &str) {
    let _ = with_bridge_class(|env, cls| {
        let jp = env.new_string(phase)?;
        let jm = env.new_string(message)?;
        env.call_static_method(
            cls,
            "updateOverlayStatus",
            "(Ljava/lang/String;FLjava/lang/String;)V",
            &[JValue::Object(&jp), JValue::Float(rms), JValue::Object(&jm)],
        )?;
        Ok(())
    });
}

pub fn set_android_audio_sink<F>(sink: Option<F>)
where
    F: Fn(&[f32]) + Send + Sync + 'static,
{
    if let Ok(mut guard) = ANDROID_AUDIO_SINK.get_or_init(|| Mutex::new(None)).lock() {
        *guard = sink.map(|f| Box::new(f) as AudioSink);
    }
}

pub fn take_pending_overlay_action() -> Option<String> {
    pop_queue(&PENDING_OVERLAY_ACTION)
}

/// Update current foreground package/input context from Kotlin.
pub fn update_android_context_from_jni(package_name: &str, is_sensitive: bool) {
    let category = classify_app_category(package_name, None, "");
    let sensitive = is_sensitive || is_sensitive_app_or_title(package_name, "");
    if let Ok(mut guard) = ANDROID_CONTEXT
        .get_or_init(|| Mutex::new(ActiveWindowContext::default()))
        .lock()
    {
        *guard = ActiveWindowContext {
            app_name: package_name.to_string(),
            process_or_bundle_id: package_name.to_string(),
            window_title: String::new(),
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

/// Drain the oldest pending dictated text queued for Kotlin IME insertion.
pub fn take_pending_android_paste() -> Option<String> {
    pop_queue(&PENDING_ANDROID_PASTE)
}

/// Queue a UI action dispatched from Android native overlay/notification intents.
pub fn queue_android_action(action: &str) {
    push_queue(&PENDING_ANDROID_ACTION, action.to_string());
}

/// Drain the oldest pending Android UI action once handled by the WebView hub.
pub fn take_pending_android_action() -> Option<String> {
    pop_queue(&PENDING_ANDROID_ACTION)
}

#[no_mangle]
pub extern "system" fn Java_com_localflow_app_LocalFlowBridge_nativeQueueAction(
    mut env: jni::JNIEnv,
    _class: JClass,
    action: JString,
) {
    let act: String = match env.get_string(&action) {
        Ok(s) => s.into(),
        Err(_) => {
            clear_pending_exception(&mut env);
            return;
        }
    };
    if !act.is_empty() {
        queue_android_action(&act);
    }
}

#[no_mangle]
pub extern "system" fn Java_com_localflow_app_LocalFlowBridge_nativeOverlayAction(
    mut env: jni::JNIEnv,
    _class: JClass,
    action: JString,
) {
    let act: String = match env.get_string(&action) {
        Ok(s) => s.into(),
        Err(_) => {
            clear_pending_exception(&mut env);
            return;
        }
    };
    if !act.is_empty() {
        push_queue(&PENDING_OVERLAY_ACTION, act);
    }
}

#[no_mangle]
pub extern "system" fn Java_com_localflow_app_LocalFlowBridge_nativePushAudioSamples(
    mut env: jni::JNIEnv,
    _class: JClass,
    samples: jni::sys::jfloatArray,
    len: jni::sys::jint,
) {
    if samples.is_null() || len <= 0 {
        return;
    }
    let count = (len as usize).min(16_384);
    let mut buf = vec![0.0_f32; count];
    let jarr = unsafe { jni::objects::JFloatArray::from_raw(samples) };
    if env.get_float_array_region(&jarr, 0, &mut buf).is_ok() {
        if let Ok(guard) = ANDROID_AUDIO_SINK.get_or_init(|| Mutex::new(None)).lock() {
            if let Some(cb) = guard.as_ref() {
                cb(&buf);
            }
        }
    } else {
        clear_pending_exception(&mut env);
    }
}

#[no_mangle]
pub extern "system" fn Java_com_localflow_app_LocalFlowBridge_nativeUpdateActiveApp(
    mut env: jni::JNIEnv,
    _class: JClass,
    package_name: JString,
    is_sensitive: jni::sys::jboolean,
) {
    let pkg: String = match env.get_string(&package_name) {
        Ok(s) => s.into(),
        Err(_) => {
            clear_pending_exception(&mut env);
            String::new()
        }
    };
    update_android_context_from_jni(&pkg, is_sensitive != 0);
}

#[no_mangle]
pub extern "system" fn Java_com_localflow_app_LocalFlowBridge_nativeTakePendingPaste<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let txt = take_pending_android_paste().unwrap_or_default();
    match env.new_string(txt) {
        Ok(js) => js,
        Err(e) => {
            clear_pending_exception(&mut env);
            tracing::warn!(error = %e, "nativeTakePendingPaste failed to allocate jstring");
            env.new_string("").unwrap_or_else(|_| {
                clear_pending_exception(&mut env);
                JString::from(JObject::null())
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifo_queue_preserves_rapid_events() {
        let q: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
        push_queue(&q, "first".into());
        push_queue(&q, "second".into());
        push_queue(&q, "third".into());
        assert_eq!(pop_queue(&q).as_deref(), Some("first"));
        assert_eq!(pop_queue(&q).as_deref(), Some("second"));
        assert_eq!(pop_queue(&q).as_deref(), Some("third"));
        assert_eq!(pop_queue(&q), None);
    }
}
