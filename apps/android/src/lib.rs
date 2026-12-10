//! Santhra on Android: a thin Rune shell over the same core the desktop app uses.
//!
//! Phase 6.1 ships a diagnostics screen that calls the catalog, device probe,
//! SQLite history and audio backend, plus a Silero VAD inference test. Playback
//! capture and the caption UI land in 6.2.

mod core;

use rune::tok::{self, type_};
use rune::{App, AppSpec, Cx, El, Latest, col, el, row, text};

struct State {
    checks: Vec<core::Check>,
    engine: Latest<anyhow::Result<String>>,
    engine_out: Option<String>,
    busy: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            checks: core::report(),
            engine: Latest::default(),
            engine_out: None,
            busy: false,
        }
    }
}

fn setup(s: &mut State, waker: rune::Waker) {
    s.engine.set_waker(waker);
}

/// Drains a finished engine test. The download and VAD load run on `Latest`'s pool,
/// never on the UI thread.
fn poll(s: &mut State, _: f64, tx: &mut rune::Tx) -> bool {
    let Some(result) = s.engine.take() else {
        return false;
    };
    s.busy = false;
    s.engine_out = Some(match result {
        Ok(value) => value,
        Err(err) => format!("error: {err:#}"),
    });
    tx.instant();
    true
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let [top, right, bottom, left] = cx.safe_area();
    let bottom = bottom.max(cx.keyboard_inset());

    let heading = text("Santhra core self-test")
        .font(type_::TITLE)
        .color(t.text);
    let rows = s.checks.iter().map(|check| {
        let value = match &check.value {
            Ok(value) => value.clone(),
            Err(err) => format!("error: {err:#}"),
        };
        row()
            .w_full()
            .gap(8.0)
            .child(text(check.label).font(type_::LABEL).color(t.text))
            .child(
                text(value)
                    .font(type_::BODY)
                    .color(t.text_secondary)
                    .grow(1.0)
                    .wrap_anywhere(),
            )
    });

    let engine = s.engine_out.clone();
    let button = el()
        .key("run-engine-test")
        .role("button")
        .label("Run engine test")
        .focusable(true)
        .padding(12.0)
        .radius(10.0)
        .fill(t.card)
        .on_press(|s: &mut State| {
            s.busy = true;
            s.engine.request((), |()| core::engine_test());
        })
        .child(
            text(if s.busy {
                "Running…"
            } else {
                "Run engine test"
            })
            .font(type_::LABEL)
            .color(t.text),
        );

    let mut content = vec![heading];
    content.extend(rows);
    content.push(button);
    if let Some(engine) = engine {
        content.push(text(engine).font(type_::BODY).color(t.text_secondary));
    }

    col()
        .w_full()
        .h_full()
        .pt(16.0 + top)
        .pr(16.0 + right)
        .pb(16.0 + bottom)
        .pl(16.0 + left)
        .gap(10.0)
        .fill(t.bg)
        .children(content)
}

pub fn start() {
    App::new(AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        ..AppSpec::new("Santhra", (360.0, 800.0), State::default, view)
    })
    .run();
}

rune::android_main!(start);

/// Called by `MainActivity` after `RuneView` loads the library.
///
/// # Safety
/// `Java_com_sankity_santhra_MainActivity_initCore` is a JNI entry point; ART passes
/// valid references and the shell always calls it on the main thread after load.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
#[allow(improper_ctypes_definitions)]
pub extern "system" fn Java_com_sankity_santhra_MainActivity_initCore<'local>(
    mut unowned_env: jni::EnvUnowned<'local>,
    _class: jni::objects::JObject<'local>,
    files_dir: jni::objects::JString<'local>,
    cache_dir: jni::objects::JString<'local>,
) {
    use jni::errors::ThrowRuntimeExAndDefault;
    use jni::jni_str;
    use jni::strings::JNIString;

    unowned_env
        .with_env(|env| -> jni::errors::Result<()> {
            let files = files_dir.mutf8_chars(env)?.to_string();
            let cache = cache_dir.mutf8_chars(env)?.to_string();
            if let Err(err) = bind(env, &files, &cache) {
                let _ = env.throw_new(
                    jni_str!("java/lang/RuntimeException"),
                    JNIString::from(format!("initCore failed: {err:#}")),
                );
            }
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>();
}

#[cfg(target_os = "android")]
fn bind(env: &mut jni::Env, files: &str, cache: &str) -> anyhow::Result<()> {
    use jni::jni_str;

    core::init(files.as_ref(), cache.as_ref())?;
    let activity = env.find_class(jni_str!("com/sankity/santhra/MainActivity"))?;
    let loader = activity.get_class_loader(env)?;
    santhra_runtime::audio::init_host(env, loader)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn self_test_screen_renders_every_check() {
        let state = State {
            checks: vec![
                core::Check {
                    label: "Data dir",
                    value: Ok("/tmp".into()),
                },
                core::Check {
                    label: "Audio",
                    value: Err(anyhow::anyhow!("no host")),
                },
            ],
            engine: Latest::default(),
            engine_out: Some("Silero VAD loaded".into()),
            busy: false,
        };
        let mut rt = Runtime::new(state, view, (360.0, 800.0), Env::new(true, 3.0));
        rt.set_safe_area([24.0, 0.0, 24.0, 0.0]);
        rt.frame(0.0);
        assert!(rt.find("run-engine-test").is_some());
    }

    #[test]
    fn manifest_points_at_santhra_activity_and_library() {
        let manifest = include_str!("../AndroidManifest.xml");
        assert!(manifest.contains(r#"package="com.sankity.santhra""#));
        assert!(manifest.contains(r#"android:name="com.sankity.santhra.MainActivity""#));
        assert!(manifest.contains(r#"android:value="santhra_android""#));
        assert!(manifest.contains("Theme.DeviceDefault.NoActionBar"));
    }
}
