use std::cell::{Cell, RefCell};
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use anyhow::{Result, anyhow};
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
        sources.extend(list_apps().into_iter().map(|app| AudioSourceInfo {
            label: if app.title.is_empty() {
                app.app
            } else {
                format!("{} — {}", app.app, app.title)
            },
            source: Target::App(app.serial),
        }));
        sources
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
                    let _ = ready_tx.send(Err(err.to_string()));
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
fn list_apps() -> Vec<AppStream> {
    let Ok(output) = Command::new("pactl")
        .args(["-f", "json", "list", "sink-inputs"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_apps(&String::from_utf8_lossy(&output.stdout))
}

fn parse_apps(json: &str) -> Vec<AppStream> {
    let Ok(items) = serde_json::from_str::<Vec<Value>>(json) else {
        return Vec::new();
    };
    items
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
        .collect()
}

fn run(
    tx: mpsc::SyncSender<Vec<f32>>,
    dropped: Arc<std::sync::atomic::AtomicU64>,
    target: Target,
    stop: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<(), String>>,
) -> Result<(), pw::Error> {
    pw::init();

    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;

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
    let _listener = stream
        .add_local_listener_with_user_data(AudioInfoRaw::default())
        .state_changed(move |_, _, _, new| {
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
    while !stop.load(Ordering::Relaxed) {
        mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(200)));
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
        );
        assert_eq!(apps.len(), 2, "entries without object.serial are skipped");
        assert_eq!(apps[0].serial, 1213);
        assert_eq!(apps[0].app, "ExampleApp");
        assert_eq!(apps[0].title, "Example tab title");
        assert_eq!(apps[1].app, "player");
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
}
