use crate::{
    classify_app_category, is_sensitive_app_or_title, GlobalInputEvent, MonitorRect, PlatformBridge,
};
use jni::objects::{JClass, JObject, JString, JValue};
use local_flow_core::{ActiveWindowContext, AndroidPermissionStatus, LocalFlowError, Result};
use std::sync::{Mutex, OnceLock};

static ANDROID_CONTEXT: OnceLock<Mutex<ActiveWindowContext>> = OnceLock::new();
static PENDING_ANDROID_PASTE: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static PENDING_ANDROID_ACTION: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static PENDING_OVERLAY_ACTION: OnceLock<Mutex<Option<String>>> = OnceLock::new();
type AudioSink = Box<dyn Fn(&[f32]) + Send + Sync>;
static ANDROID_AUDIO_SINK: OnceLock<Mutex<Option<AudioSink>>> = OnceLock::new();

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
        if let Ok(mut guard) = PENDING_ANDROID_PASTE
            .get_or_init(|| Mutex::new(None))
            .lock()
        {
            *guard = Some(text.to_string());
        }
        let _ = copy_text_via_jni(text);
        Ok(())
    }

    fn copy_text_to_clipboard(&self, text: &str) -> Result<()> {
        if let Ok(mut guard) = PENDING_ANDROID_PASTE
            .get_or_init(|| Mutex::new(None))
            .lock()
        {
            *guard = Some(text.to_string());
        }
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
    let app_obj = unsafe { JObject::from_raw(ctx.context().cast()) };
    let cl_val = env
        .call_method(&app_obj, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
        .and_then(|v| v.l())
        .map_err(|e| LocalFlowError::Platform(format!("getClassLoader failed: {e}")))?;
    let cls_name = env
        .new_string("com.localflow.app.LocalFlowBridge")
        .map_err(|e| LocalFlowError::Platform(e.to_string()))?;
    let cls_obj = env
        .call_method(
            &cl_val,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&cls_name)],
        )
        .and_then(|v| v.l())
        .map_err(|e| LocalFlowError::Platform(format!("loadClass failed: {e}")))?;
    let bridge_cls = JClass::from(cls_obj);
    f(&mut env, &bridge_cls).map_err(|e| LocalFlowError::Platform(format!("JNI call failed: {e}")))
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
        Ok(json) => serde_json::from_str(&json).unwrap_or(AndroidPermissionStatus {
            is_android: true,
            mic: false,
            notifications: false,
            overlay: false,
        }),
        Err(_) => AndroidPermissionStatus {
            is_android: true,
            mic: false,
            notifications: false,
            overlay: false,
        },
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
    PENDING_OVERLAY_ACTION
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|mut g| g.take())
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

/// Drain pending dictated text queued for Kotlin IME insertion.
pub fn take_pending_android_paste() -> Option<String> {
    PENDING_ANDROID_PASTE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|mut g| g.take())
}

/// Queue a UI action dispatched from Android native overlay/notification intents.
pub fn queue_android_action(action: &str) {
    if let Ok(mut guard) = PENDING_ANDROID_ACTION
        .get_or_init(|| Mutex::new(None))
        .lock()
    {
        *guard = Some(action.to_string());
    }
}

/// Drain pending Android UI action once handled by the WebView hub.
pub fn take_pending_android_action() -> Option<String> {
    PENDING_ANDROID_ACTION
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|mut g| g.take())
}

#[no_mangle]
pub extern "system" fn Java_com_localflow_app_LocalFlowBridge_nativeQueueAction(
    mut env: jni::JNIEnv,
    _class: JClass,
    action: JString,
) {
    let act: String = env
        .get_string(&action)
        .map(|s| s.into())
        .unwrap_or_default();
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
    let act: String = env
        .get_string(&action)
        .map(|s| s.into())
        .unwrap_or_default();
    if !act.is_empty() {
        if let Ok(mut guard) = PENDING_OVERLAY_ACTION
            .get_or_init(|| Mutex::new(None))
            .lock()
        {
            *guard = Some(act);
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_localflow_app_LocalFlowBridge_nativePushAudioSamples(
    env: jni::JNIEnv,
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
    }
}

#[no_mangle]
pub extern "system" fn Java_com_localflow_app_LocalFlowBridge_nativeUpdateActiveApp(
    mut env: jni::JNIEnv,
    _class: JClass,
    package_name: JString,
    is_sensitive: jni::sys::jboolean,
) {
    let pkg: String = env
        .get_string(&package_name)
        .map(|s| s.into())
        .unwrap_or_default();
    update_android_context_from_jni(&pkg, is_sensitive != 0);
}

#[no_mangle]
pub extern "system" fn Java_com_localflow_app_LocalFlowBridge_nativeTakePendingPaste<'local>(
    env: jni::JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    let txt = take_pending_android_paste().unwrap_or_default();
    env.new_string(txt).expect("valid jstring")
}
