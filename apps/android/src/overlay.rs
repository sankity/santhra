//! Rust-to-Kotlin JNI bridge for Android's native `WindowManager` floating caption overlay
//! (`com.sankity.santhra.overlay.CaptionOverlay`), plus pure text formatting helpers.

use anyhow::Result;
use santhra_transcript::CaptionLine;

#[derive(Clone, Debug)]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub struct OverlayStyle {
    pub font_size_sp: f32,
    pub max_lines: usize,
    pub opacity: f32,
    pub touch_through: bool,
    pub dark: bool,
    pub style_mode: i32,
    pub highlight_color_rgb: i32,
    pub waiting_text: String,
}

/// Formats the newest finalized captions plus any active partial into `(primary, secondary, is_partial)`
/// constrained to at most `max_lines` entries (`1..=5`) for auto-sized overlays.
#[allow(dead_code)]
pub fn format_overlay_lines(
    finals: &[CaptionLine],
    partial: &str,
    partial_translation: Option<&str>,
    max_lines: usize,
) -> (String, String, bool) {
    format_overlay_buffer(finals, partial, partial_translation, max_lines.clamp(1, 5))
}

/// Formats up to `max_entries` (`1..=20`) recent caption entries so tall manually-resized
/// overlays have enough text history ready to fill the expanded box.
pub fn format_overlay_buffer(
    finals: &[CaptionLine],
    partial: &str,
    partial_translation: Option<&str>,
    max_entries: usize,
) -> (String, String, bool) {
    let limit = max_entries.clamp(1, 20);
    let partial_trimmed = partial.trim();
    let has_partial = !partial_trimmed.is_empty();
    let keep_finals = limit.saturating_sub(usize::from(has_partial));
    let slice = &finals[finals.len().saturating_sub(keep_finals)..];

    let mut primary_parts: Vec<&str> = Vec::with_capacity(limit);
    let mut secondary_parts: Vec<&str> = Vec::with_capacity(limit);

    for line in slice {
        let text = line.text.trim();
        if !text.is_empty() {
            primary_parts.push(text);
        }
        if let Some(tr) = line.translated_text.as_deref().map(str::trim)
            && !tr.is_empty()
        {
            secondary_parts.push(tr);
        }
    }

    if has_partial {
        primary_parts.push(partial_trimmed);
        if let Some(tr) = partial_translation.map(str::trim)
            && !tr.is_empty()
        {
            secondary_parts.push(tr);
        }
    }

    (
        primary_parts.join("\n"),
        secondary_parts.join("\n"),
        has_partial,
    )
}

#[cfg(target_os = "android")]
mod host {
    use std::sync::{Mutex, OnceLock};

    use anyhow::{Result, anyhow};
    use jni::objects::{Global, JClass, JClassLoader, JObject};
    use jni::refs::LoaderContext;
    use jni::{Env, JValue, JavaVM, jni_sig, jni_str};

    use super::OverlayStyle;

    const OVERLAY_CLASS: &jni::strings::JNIStr =
        jni_str!("com.sankity.santhra.overlay.CaptionOverlay");
    const CONTROL_NOTIF_CLASS: &jni::strings::JNIStr =
        jni_str!("com.sankity.santhra.overlay.ControlNotification");

    struct Host {
        vm: JavaVM,
        loader: Global<JClassLoader<'static>>,
    }

    static HOST: OnceLock<Host> = OnceLock::new();
    static ACTIVITY: Mutex<Option<Global<JObject<'static>>>> = Mutex::new(None);

    pub fn init_host(env: &mut Env, loader: JClassLoader, activity: &JObject) -> Result<()> {
        if HOST.get().is_none() {
            let vm = env.get_java_vm()?;
            let loader = env.new_global_ref(loader)?;
            let _ = HOST.set(Host { vm, loader });
        }
        let activity_ref = env.new_global_ref(activity)?;
        *ACTIVITY.lock().unwrap_or_else(|e| e.into_inner()) = Some(activity_ref);
        Ok(())
    }

    pub fn clear_host_activity(env: &mut Env, activity: &JObject) {
        let mut guard = ACTIVITY.lock().unwrap_or_else(|e| e.into_inner());
        let matches = guard.as_ref().is_some_and(|stored| {
            env.is_same_object(stored.as_obj(), activity)
                .unwrap_or(false)
        });
        if matches {
            *guard = None;
        }
    }

    impl Host {
        fn class<'local>(&self, env: &mut Env<'local>) -> Result<JClass<'local>> {
            LoaderContext::Loader(&self.loader)
                .load_class(env, OVERLAY_CLASS, false)
                .map_err(|err| anyhow!("load {OVERLAY_CLASS}: {err}"))
        }

        fn notif_class<'local>(&self, env: &mut Env<'local>) -> Result<JClass<'local>> {
            LoaderContext::Loader(&self.loader)
                .load_class(env, CONTROL_NOTIF_CLASS, false)
                .map_err(|err| anyhow!("load {CONTROL_NOTIF_CLASS}: {err}"))
        }

        fn active_activity<'local>(&self, env: &mut Env<'local>) -> Result<JObject<'local>> {
            let guard = ACTIVITY.lock().unwrap_or_else(|e| e.into_inner());
            let activity = guard
                .as_ref()
                .ok_or_else(|| anyhow!("android activity is not attached"))?;
            Ok(env.new_local_ref(activity.as_obj())?)
        }

        fn with_env<T>(&self, f: impl FnOnce(&mut Env, &Host) -> Result<T>) -> Result<T> {
            self.vm.attach_current_thread(|env| f(env, self))
        }
    }

    pub fn has_permission() -> bool {
        let Some(host) = HOST.get() else {
            return false;
        };
        host.with_env(|env, host| {
            let class = host.class(env)?;
            let activity = host.active_activity(env)?;
            let granted = env
                .call_static_method(
                    class,
                    jni_str!("hasPermission"),
                    jni_sig!("(Landroid/content/Context;)Z"),
                    &[JValue::Object(&activity)],
                )?
                .z()
                .map_err(|err| anyhow!("CaptionOverlay.hasPermission: {err}"))?;
            Ok(granted)
        })
        .unwrap_or(false)
    }

    pub fn request_permission() -> Result<()> {
        let host = HOST
            .get()
            .ok_or_else(|| anyhow!("android overlay host is not initialized"))?;
        host.with_env(|env, host| {
            let class = host.class(env)?;
            let activity = host.active_activity(env)?;
            env.call_static_method(
                class,
                jni_str!("requestPermission"),
                jni_sig!("(Landroid/app/Activity;)V"),
                &[JValue::Object(&activity)],
            )?;
            Ok(())
        })
    }

    pub fn show(style: &OverlayStyle) -> Result<()> {
        let host = HOST
            .get()
            .ok_or_else(|| anyhow!("android overlay host is not initialized"))?;
        host.with_env(|env, host| {
            let class = host.class(env)?;
            let activity = host.active_activity(env)?;
            let waiting = env.new_string(&style.waiting_text)?;
            env.call_static_method(
                class,
                jni_str!("show"),
                jni_sig!("(Landroid/content/Context;FIFZZIILjava/lang/String;)V"),
                &[
                    JValue::Object(&activity),
                    JValue::Float(style.font_size_sp),
                    JValue::Int(style.max_lines.clamp(1, 5) as i32),
                    JValue::Float(style.opacity),
                    JValue::Bool(style.touch_through),
                    JValue::Bool(style.dark),
                    JValue::Int(style.style_mode),
                    JValue::Int(style.highlight_color_rgb),
                    JValue::Object(&waiting),
                ],
            )?;
            Ok(())
        })
    }

    pub fn update_text(primary: &str, secondary: &str, is_partial: bool) {
        let Some(host) = HOST.get() else {
            return;
        };
        let _ = host.with_env(|env, host| {
            let class = host.class(env)?;
            let p = env.new_string(primary)?;
            let s = env.new_string(secondary)?;
            env.call_static_method(
                class,
                jni_str!("updateText"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;Z)V"),
                &[
                    JValue::Object(&p),
                    JValue::Object(&s),
                    JValue::Bool(is_partial),
                ],
            )?;
            Ok(())
        });
    }

    pub fn sync_style(style: &OverlayStyle) {
        let Some(host) = HOST.get() else {
            return;
        };
        let _ = host.with_env(|env, host| {
            let class = host.class(env)?;
            let activity = host.active_activity(env)?;
            let waiting = env.new_string(&style.waiting_text)?;
            env.call_static_method(
                class,
                jni_str!("syncStyle"),
                jni_sig!("(Landroid/content/Context;FIFZZIILjava/lang/String;)V"),
                &[
                    JValue::Object(&activity),
                    JValue::Float(style.font_size_sp),
                    JValue::Int(style.max_lines.clamp(1, 5) as i32),
                    JValue::Float(style.opacity),
                    JValue::Bool(style.touch_through),
                    JValue::Bool(style.dark),
                    JValue::Int(style.style_mode),
                    JValue::Int(style.highlight_color_rgb),
                    JValue::Object(&waiting),
                ],
            )?;
            Ok(())
        });
    }

    pub fn sync_notification(recording: bool) {
        let Some(host) = HOST.get() else {
            return;
        };
        let _ = host.with_env(|env, host| {
            let class = host.notif_class(env)?;
            let activity = host.active_activity(env)?;
            env.call_static_method(
                class,
                jni_str!("syncState"),
                jni_sig!("(Landroid/content/Context;Z)V"),
                &[JValue::Object(&activity), JValue::Bool(recording)],
            )?;
            Ok(())
        });
    }

    pub fn hide() {
        let Some(host) = HOST.get() else {
            return;
        };
        let _ = host.with_env(|env, host| {
            let class = host.class(env)?;
            env.call_static_method(class, jni_str!("hide"), jni_sig!("()V"), &[])?;
            Ok(())
        });
    }
}

#[cfg(target_os = "android")]
pub use host::{clear_host_activity, init_host, request_permission};

pub fn has_permission() -> bool {
    #[cfg(target_os = "android")]
    {
        host::has_permission()
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

#[cfg(not(target_os = "android"))]
pub fn request_permission() -> Result<()> {
    Ok(())
}

pub fn show(style: &OverlayStyle) -> Result<()> {
    #[cfg(target_os = "android")]
    {
        host::show(style)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = style;
        Ok(())
    }
}

pub fn sync_style(style: &OverlayStyle) {
    #[cfg(target_os = "android")]
    {
        host::sync_style(style);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = style;
    }
}

pub fn sync_notification(recording: bool) {
    #[cfg(target_os = "android")]
    {
        host::sync_notification(recording);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = recording;
    }
}

pub fn update_text(primary: &str, secondary: &str, is_partial: bool) {
    #[cfg(target_os = "android")]
    {
        host::update_text(primary, secondary, is_partial);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (primary, secondary, is_partial);
    }
}

pub fn hide() {
    #[cfg(target_os = "android")]
    {
        host::hide();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use santhra_transcript::{SegmentStatus, TranslationStatus};

    fn line(id: u64, text: &str, tr: Option<&str>) -> CaptionLine {
        CaptionLine {
            id,
            text: text.into(),
            translated_text: tr.map(str::to_owned),
            start_ms: id * 1000,
            end_ms: Some((id + 1) * 1000),
            status: SegmentStatus::Final,
            confidence: None,
            translation_status: if tr.is_some() {
                TranslationStatus::Completed
            } else {
                TranslationStatus::NotRequested
            },
        }
    }

    #[test]
    fn format_overlay_lines_respects_max_lines_and_partial() {
        let finals = vec![
            line(1, "First line", Some("Baris pertama")),
            line(2, "Second line", Some("Baris kedua")),
            line(3, "Third line", Some("Baris ketiga")),
        ];

        let (p, s, is_partial) = format_overlay_lines(&finals, "", None, 2);
        assert!(!is_partial);
        assert_eq!(p, "Second line\nThird line");
        assert_eq!(s, "Baris kedua\nBaris ketiga");

        let (p, s, is_partial) =
            format_overlay_lines(&finals, "Speaking now", Some("Berbicara"), 2);
        assert!(is_partial);
        assert_eq!(p, "Third line\nSpeaking now");
        assert_eq!(s, "Baris ketiga\nBerbicara");

        let (p, s, is_partial) = format_overlay_lines(&finals, "Only live", None, 1);
        assert!(is_partial);
        assert_eq!(p, "Only live");
        assert_eq!(s, "");
    }

    #[test]
    fn format_overlay_buffer_retains_more_entries_for_resized_overlays() {
        let finals: Vec<CaptionLine> = (1..=15)
            .map(|i| line(i, &format!("Line {i}"), None))
            .collect();
        let (p, s, is_partial) = format_overlay_buffer(&finals, "Live 16", None, 12);
        assert!(is_partial);
        assert_eq!(s, "");
        let rendered: Vec<&str> = p.lines().collect();
        assert_eq!(rendered.len(), 12);
        assert_eq!(rendered.first().copied(), Some("Line 5"));
        assert_eq!(rendered.last().copied(), Some("Live 16"));
    }
}
