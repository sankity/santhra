use std::cell::{Cell, RefCell};
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::stream::StreamState;
use serde_json::Value;
use spa::param::audio::{AudioFormat as SpaFormat, AudioInfoRaw};
use spa::param::format::{MediaSubtype, MediaType};
use spa::param::format_utils;

use super::core::{AudioBackend, AudioCapabilities, AudioFormat, AudioSourceInfo, stream};
use super::{AudioSource, AudioStream, SAMPLE_RATE, Target, to_mono};

pub struct PipeWire;

static NOTICE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

impl AudioBackend for PipeWire {
    fn capabilities(&self) -> AudioCapabilities {
        AudioCapabilities {
            platform: "pipewire",
            default_sink: true,
            sinks: true,
            app_streams: true,
            microphone: false,
        }
    }

    fn format(&self) -> AudioFormat {
        AudioFormat::WIRE
    }

    fn sources(&self) -> Vec<AudioSourceInfo> {
        let mut sources = sink_sources();
        let apps = list_apps();
        *NOTICE.lock().unwrap() = apps.as_ref().err().cloned();
        sources.extend(
            apps.unwrap_or_default()
                .into_iter()
                .map(|app| AudioSourceInfo {
                    label: if app.title.is_empty() {
                        app.app
                    } else {
                        format!("{} — {}", app.app, app.title)
                    },
                    source: Target::App(app.serial),
                }),
        );
        sources
    }

    fn notices(&self) -> Vec<String> {
        NOTICE.lock().unwrap().iter().cloned().collect()
    }

    fn open(&self, source: &AudioSource, stop: Arc<AtomicBool>) -> Result<AudioStream> {
        let (tx, capture) = stream();
        let dropped = capture.dropped.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();

        let target = source.clone();
        std::thread::Builder::new()
            .name("pipewire-capture".into())
            .spawn(move || {
                if let Err(err) = run(tx, dropped, target, stop, ready_tx.clone()) {
                    let _ = ready_tx.send(Err(format!("{err:#}")));
                }
            })?;

        ready_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| anyhow!("pipewire capture did not start within 5 s"))?
            .map_err(|err| anyhow!("pipewire: {err}"))?;
        Ok(capture)
    }
}

struct AppStream {
    serial: u32,
    app: String,
    title: String,
}

/// Application streams as seen by pipewire-pulse. `pactl` exposes `media.name`
/// (the tab title) next to `object.serial`; registry globals do not.
fn list_apps() -> Result<Vec<AppStream>, String> {
    let output = Command::new("pactl")
        .args(["-f", "json", "list", "sink-inputs"])
        .output()
        .map_err(|err| pactl_unavailable(&err))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.lines().next().unwrap_or("").trim();
        return Err(if detail.is_empty() {
            format!("pactl list sink-inputs failed: {}", output.status)
        } else {
            format!(
                "pactl list sink-inputs failed: {} ({detail})",
                output.status
            )
        });
    }
    parse_apps(&String::from_utf8_lossy(&output.stdout))
}

fn pactl_unavailable(err: &std::io::Error) -> String {
    format!(
        "pactl unavailable ({err}); application streams are hidden \
         (install pulseaudio-utils or pipewire-pulse)"
    )
}

fn parse_apps(json: &str) -> Result<Vec<AppStream>, String> {
    let items = serde_json::from_str::<Vec<Value>>(json)
        .map_err(|_| "pactl returned unexpected JSON".to_owned())?;
    Ok(items
        .iter()
        .filter_map(|item| {
            let props = item.get("properties");
            let text = |key: &str| -> String {
                props
                    .and_then(|p| p.get(key))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned()
            };
            let serial = text("object.serial").parse::<u32>().ok()?;
            let app = text("application.name");
            let app = if app.is_empty() {
                text("node.name")
            } else {
                app
            };
            if app.is_empty() {
                return None;
            }
            Some(AppStream {
                serial,
                app,
                title: text("media.name"),
            })
        })
        .collect())
}

fn run(
    tx: mpsc::SyncSender<Vec<f32>>,
    dropped: Arc<std::sync::atomic::AtomicU64>,
    target: Target,
    stop: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<(), String>>,
) -> Result<()> {
    pw::init();

    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;

    // A removed target node leaves the capture stream `Paused` rather than failed, so the
    // registry is the signal that the source is gone. App streams also set
    // `node.dont-fallback`, which keeps WirePlumber from silently moving them.
    let watched = Rc::new(Cell::new(None::<u32>));
    let lost = Rc::new(Cell::new(false));
    let presence = {
        let registry = core.get_registry()?;
        let pending = core.sync(0)?;
        let done = Rc::new(Cell::new(false));
        let watch_target = target.clone();
        let watched_global = watched.clone();
        let watched_remove = watched.clone();
        let lost_global = lost.clone();

        let _core_listener = core
            .add_listener_local()
            .done({
                let done = done.clone();
                move |id, seq| {
                    if id == pw::core::PW_ID_CORE && seq == pending {
                        done.set(true);
                    }
                }
            })
            .register();

        let _registry_listener = registry
            .add_listener_local()
            .global(move |global| {
                if watched_global.get().is_some() {
                    return;
                }
                let Some(props) = global.props else { return };
                let matches = match &watch_target {
                    Target::App(serial) => {
                        props
                            .get("object.serial")
                            .and_then(|value| value.parse::<u32>().ok())
                            == Some(*serial)
                    }
                    Target::Sink(name) => props.get(*pw::keys::NODE_NAME) == Some(name.as_str()),
                    Target::Default => false,
                };
                if matches {
                    watched_global.set(Some(global.id));
                }
            })
            .global_remove({
                let watched_global = watched_remove;
                let lost_global = lost_global.clone();
                move |id| {
                    if watched_global.get() == Some(id) {
                        lost_global.set(true);
                    }
                }
            })
            .register();

        while !done.get() {
            mainloop
                .loop_()
                .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(50)));
        }
        (_core_listener, _registry_listener, registry)
    };
    let _presence = presence;

    if !matches!(target, Target::Default) && watched.get().is_none() {
        bail!("audio source not found: {target:?}");
    }

    let stream_error: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Music",
    };
    // App targets need the stream state to report a vanished node: WirePlumber would
    // otherwise silently fall back to the default source (the microphone).
    let state_gated = matches!(target, Target::App(_));
    match &target {
        Target::Default => {
            props.insert(*pw::keys::STREAM_CAPTURE_SINK, "true");
        }
        Target::Sink(name) => {
            props.insert(*pw::keys::STREAM_CAPTURE_SINK, "true");
            props.insert(*pw::keys::TARGET_OBJECT, name.as_str());
        }
        Target::App(serial) => {
            props.insert(*pw::keys::TARGET_OBJECT, serial.to_string());
            // No pipewire-rs constant for this key; set it literally.
            props.insert("node.dont-fallback", "true");
        }
    }

    let stream = pw::stream::StreamBox::new(&core, "santhra-capture", props)?;

    let ready_state = ready.clone();
    let error_state = stream_error.clone();
    let _listener = stream
        .add_local_listener_with_user_data(AudioInfoRaw::default())
        .state_changed(move |_, _, _, new| {
            if let StreamState::Error(msg) = &new {
                *error_state.borrow_mut() = Some(msg.clone());
            }
            if !state_gated {
                return;
            }
            match new {
                StreamState::Paused | StreamState::Streaming => {
                    let _ = ready_state.send(Ok(()));
                }
                StreamState::Error(msg) => {
                    let _ = ready_state.send(Err(msg.clone()));
                }
                _ => {}
            }
        })
        .param_changed(|_, info, id, param| {
            let Some(param) = param else { return };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let Ok((media_type, media_subtype)) = format_utils::parse_format(param) else {
                return;
            };
            if media_type == MediaType::Audio && media_subtype == MediaSubtype::Raw {
                let _ = info.parse(param);
            }
        })
        .process(move |stream, info| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let size = data.chunk().size() as usize;
            let Some(bytes) = data.data() else { return };
            let samples = to_mono(
                &bytes[..size.min(bytes.len())],
                info.channels().max(1) as usize,
            );
            if tx.try_send(samples).is_err() {
                dropped.fetch_add(1, Ordering::Relaxed);
            }
        })
        .register()?;

    let mut audio_info = AudioInfoRaw::new();
    audio_info.set_format(SpaFormat::F32LE);
    audio_info.set_rate(SAMPLE_RATE);
    audio_info.set_channels(1);
    let object = pw::spa::pod::Object {
        type_: pw::spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: pw::spa::param::ParamType::EnumFormat.as_raw(),
        properties: audio_info.into(),
    };
    let values: Vec<u8> = pw::spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &pw::spa::pod::Value::Object(object),
    )
    .expect("serialize audio format")
    .0
    .into_inner();
    let mut params = [spa::pod::Pod::from_bytes(&values).expect("valid audio format pod")];

    stream.connect(
        spa::utils::Direction::Input,
        None,
        pw::stream::StreamFlags::AUTOCONNECT
            | pw::stream::StreamFlags::MAP_BUFFERS
            | pw::stream::StreamFlags::RT_PROCESS,
        &mut params,
    )?;

    if !state_gated {
        ready.send(Ok(())).ok();
    }
    while !stop.load(Ordering::Relaxed) && !lost.get() && stream_error.borrow().is_none() {
        mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(200)));
    }
    if let Some(err) = stream_error.borrow_mut().take() {
        eprintln!("audio stream lost: {err}");
    } else if lost.get() {
        eprintln!("audio source removed: {target:?}");
    }
    Ok(())
}

fn sink_sources() -> Vec<AudioSourceInfo> {
    let Ok(mainloop) = pw::main_loop::MainLoopRc::new(None) else {
        return Vec::new();
    };
    let Ok(context) = pw::context::ContextRc::new(&mainloop, None) else {
        return Vec::new();
    };
    let Ok(core) = context.connect_rc(None) else {
        return Vec::new();
    };
    let Ok(registry) = core.get_registry() else {
        return Vec::new();
    };
    let Ok(pending) = core.sync(0) else {
        return Vec::new();
    };

    let sources = Rc::new(RefCell::new(Vec::new()));
    let done = Rc::new(Cell::new(false));

    let _core_listener = core
        .add_listener_local()
        .done({
            let done = done.clone();
            let mainloop = mainloop.clone();
            move |id, seq| {
                if id == pw::core::PW_ID_CORE && seq == pending {
                    done.set(true);
                    mainloop.quit();
                }
            }
        })
        .register();

    let _registry_listener = registry
        .add_listener_local()
        .global({
            let sources = sources.clone();
            move |global| {
                let Some(props) = global.props else { return };
                if let Some("Audio/Sink") = props.get(*pw::keys::MEDIA_CLASS) {
                    let Some(name) = props.get(*pw::keys::NODE_NAME) else {
                        return;
                    };
                    let description = props
                        .get(*pw::keys::NODE_DESCRIPTION)
                        .or_else(|| props.get(*pw::keys::NODE_NICK))
                        .unwrap_or(name);
                    sources.borrow_mut().push(AudioSourceInfo {
                        source: Target::Sink(name.to_string()),
                        label: description.to_string(),
                    });
                }
            }
        })
        .register();

    mainloop.run();
    let _ = done.get();
    sources.borrow().clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_app_streams_from_pactl() {
        let apps = parse_apps(
            r#"[
              {"index":405,"properties":{"node.name":"app-a","media.name":"audio-a"}},
              {"index":1213,"properties":{"object.serial":"1213","application.name":"ExampleApp","media.name":"Example tab title"}},
              {"index":1288,"properties":{"object.serial":"1288","node.name":"player","media.name":"clip"}}
            ]"#,
        )
        .unwrap();
        assert_eq!(apps.len(), 2, "entries without object.serial are skipped");
        assert_eq!(apps[0].serial, 1213);
        assert_eq!(apps[0].app, "ExampleApp");
        assert_eq!(apps[0].title, "Example tab title");
        assert_eq!(apps[1].app, "player");
    }

    #[test]
    fn parse_apps_reports_bad_json() {
        assert!(parse_apps("nope").is_err());
    }

    #[test]
    fn missing_pactl_is_a_notice() {
        let notice = pactl_unavailable(&std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "missing",
        ));
        assert!(notice.contains("pactl"), "{notice}");
        assert!(notice.contains("application streams"), "{notice}");
    }

    #[test]
    fn pipewire_capabilities() {
        let capabilities = super::super::backend().capabilities();
        assert_eq!(capabilities.platform, "pipewire");
        assert!(capabilities.app_streams);
        assert!(!capabilities.microphone);
    }

    #[test]
    #[ignore = "needs a running PipeWire session"]
    fn lists_sources() {
        let sources = super::super::list_sources();
        assert!(!sources.is_empty(), "no Audio/Sink found");
        assert!(sources.iter().all(|source| !source.label.is_empty()));
    }

    #[test]
    #[ignore = "needs a running PipeWire session"]
    fn missing_app_target_falls_back_to_default_sink() {
        let stop = Arc::new(AtomicBool::new(false));
        let capture = super::super::spawn(Target::App(u32::MAX), stop.clone())
            .expect("fallback to default sink");
        stop.store(true, Ordering::Relaxed);
        drop(capture);
    }

    #[test]
    #[ignore = "needs a running PipeWire session with an app playing audio"]
    fn captures_an_application_stream() {
        let sources = super::super::list_sources();
        let Some(serial) = sources.iter().find_map(|source| match source.source {
            Target::App(serial) => Some(serial),
            _ => None,
        }) else {
            eprintln!("no application stream playing; skipping");
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        let capture =
            super::super::spawn(Target::App(serial), stop.clone()).expect("capture app stream");
        stop.store(true, Ordering::Relaxed);
        drop(capture);
    }

    /// Writes a mono 16-bit WAV of a quiet sine so `pw-play` has something to play.
    fn write_tone(path: &std::path::Path, seconds: u32) {
        let rate = 16_000u32;
        let samples = rate * seconds;
        let mut data = Vec::with_capacity(samples as usize * 2);
        for i in 0..samples {
            let value = (i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin();
            data.extend_from_slice(&((value * 2000.0) as i16).to_le_bytes());
        }
        let mut wav = Vec::with_capacity(44 + data.len());
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);
        std::fs::write(path, wav).expect("write wav");
    }

    #[test]
    #[ignore = "needs a running PipeWire session and pw-play"]
    fn source_removal_ends_capture() {
        let path = std::env::temp_dir().join("santhra-probe-tone.wav");
        write_tone(&path, 30);
        let before: Vec<u32> = super::super::list_sources()
            .into_iter()
            .filter_map(|source| match source.source {
                Target::App(serial) => Some(serial),
                _ => None,
            })
            .collect();
        let mut child = Command::new("pw-play")
            .arg(&path)
            .spawn()
            .expect("spawn pw-play");

        let mut serial = None;
        for _ in 0..50 {
            serial =
                super::super::list_sources()
                    .into_iter()
                    .find_map(|source| match source.source {
                        Target::App(serial) if !before.contains(&serial) => Some(serial),
                        _ => None,
                    });
            if serial.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let serial = serial.expect("pw-play did not appear as a new app stream");

        let stop = Arc::new(AtomicBool::new(false));
        let capture =
            super::super::spawn(Target::App(serial), stop.clone()).expect("capture app stream");
        assert!(
            capture.rx.recv_timeout(Duration::from_secs(5)).is_ok(),
            "no audio arrived from the app stream"
        );

        child.kill().expect("kill pw-play");
        let _ = child.wait();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut ended = false;
        while std::time::Instant::now() < deadline {
            match capture.rx.recv_timeout(Duration::from_millis(500)) {
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    ended = true;
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) | Ok(_) => {}
            }
        }
        stop.store(true, Ordering::Relaxed);
        let _ = std::fs::remove_file(&path);
        assert!(
            ended,
            "capture kept producing audio after the app stream vanished"
        );
    }
}
