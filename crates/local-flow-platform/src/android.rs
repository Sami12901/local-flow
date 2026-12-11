use crate::{
    classify_app_category, is_sensitive_app_or_title, GlobalInputEvent, MonitorRect, PlatformBridge,
};
use local_flow_core::{ActiveWindowContext, Result};
use std::sync::{Mutex, OnceLock};

static ANDROID_CONTEXT: OnceLock<Mutex<ActiveWindowContext>> = OnceLock::new();
static PENDING_ANDROID_PASTE: OnceLock<Mutex<Option<String>>> = OnceLock::new();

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
        Ok(())
    }

    fn copy_text_to_clipboard(&self, text: &str) -> Result<()> {
        self.paste_text_into_active_app(text, false)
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

/// Update current foreground package/input context from Kotlin `LocalFlowAccessibilityService`.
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

/// Drain pending dictated text queued for Kotlin AccessibilityService / IME insertion.
pub fn take_pending_android_paste() -> Option<String> {
    PENDING_ANDROID_PASTE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|mut g| g.take())
}

#[no_mangle]
pub extern "system" fn Java_com_localflow_app_LocalFlowBridge_nativeUpdateActiveApp(
    mut env: jni::JNIEnv,
    _class: jni::objects::JClass,
    package_name: jni::objects::JString,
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
    _class: jni::objects::JClass<'local>,
) -> jni::objects::JString<'local> {
    let txt = take_pending_android_paste().unwrap_or_default();
    env.new_string(txt).expect("valid jstring")
}
