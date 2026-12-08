use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use jni::objects::{Global, JObject};
use jni::strings::JNIString;
use jni::sys::jint;
use jni::{Env, JValue, JavaVM, jni_sig, jni_str};

use super::convert::{Converter, Kind};
use super::core::{AudioBackend, AudioCapabilities, AudioSourceInfo, stream};
use super::{AudioSource, AudioStream, Target};

/// Host class provided by the Android app shell (Phase 6). It owns the
/// MediaProjection consent flow, the `mediaProjection` foreground service and the
/// `AudioRecord`; the methods are documented in docs/ARCHITECTURE.md.
const HOST_CLASS: &str = "dev/santhra/audio/SystemAudio";
const READY_TIMEOUT: Duration = Duration::from_secs(5);
/// 100 ms at 16 kHz: the same block the capture pipeline feeds to ASR.
const READ_SAMPLES: usize = 1_600;
const RECORD_STATE_INITIALIZED: jint = 1;

pub struct Android;

impl AudioBackend for Android {
    fn capabilities(&self) -> AudioCapabilities {
        AudioCapabilities {
            platform: "android",
            // AudioPlaybackCapture records the system playback mix; there is no
            // output-device selection and no per-app selection.
            default_sink: true,
            sinks: false,
            app_streams: false,
            microphone: false,
        }
    }

    fn sources(&self) -> Vec<AudioSourceInfo> {
        vec![AudioSourceInfo {
            source: Target::Default,
            label: "System playback".into(),
        }]
    }

    fn open(&self, _source: &AudioSource, stop: Arc<AtomicBool>) -> Result<AudioStream> {
        let (tx, capture) = stream();
        let dropped = capture.dropped.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();

        std::thread::Builder::new()
            .name("android-capture".into())
            .spawn(move || {
                if let Err(err) = capture_loop(tx, dropped, stop, ready_tx.clone()) {
                    let _ = ready_tx.send(Err(format!("{err:#}")));
                    eprintln!("android capture ended: {err:#}");
                }
            })?;

        ready_rx
            .recv_timeout(READY_TIMEOUT)
            .map_err(|_| anyhow!("android capture did not start within 5 s"))?
            .map_err(|err| anyhow!("android: {err}"))?;
        Ok(capture)
    }
}

fn capture_loop(
    tx: mpsc::SyncSender<Vec<f32>>,
    dropped: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<(), String>>,
) -> Result<()> {
    let context = ndk_context::android_context();
    let vm = unsafe { JavaVM::from_raw(context.vm().cast()) };
    vm.attach_current_thread(|env| -> Result<()> {
        let record = acquire(env)?;
        let rate = static_int(env, "sampleRate")? as u32;
        let channels = static_int(env, "channelCount")? as u16;
        let state = env
            .call_method(record.as_obj(), jni_str!("getState"), jni_sig!("()I"), &[])?
            .i()
            .map_err(|err| anyhow!("AudioRecord.getState: {err}"))?;
        if state != RECORD_STATE_INITIALIZED {
            let _ = ready.send(Err(format!(
                "AudioRecord is not initialized (state {state})"
            )));
            return Ok(());
        }

        let mut converter = Converter::new(rate, channels, Kind::I16);
        let array = env.new_short_array(READ_SAMPLES)?;
        let mut buffer = vec![0i16; READ_SAMPLES];
        let _ = ready.send(Ok(()));

        let outcome = (|| -> Result<()> {
            while !stop.load(Ordering::Relaxed) {
                let read = match env.call_method(
                    record.as_obj(),
                    jni_str!("read"),
                    jni_sig!("([SII)I"),
                    &[
                        JValue::Object(&array),
                        JValue::Int(0),
                        JValue::Int(READ_SAMPLES as jint),
                    ],
                ) {
                    Ok(value) => value
                        .i()
                        .map_err(|err| anyhow!("AudioRecord.read: {err}"))?,
                    Err(err) => {
                        env.exception_describe();
                        env.exception_clear();
                        bail!("AudioRecord.read failed: {err}");
                    }
                };
                if read < 0 {
                    bail!("AudioRecord.read failed with code {read}");
                }
                if read == 0 {
                    continue;
                }
                let read = read as usize;
                array.get_region(env, 0, &mut buffer[..read])?;
                let bytes: Vec<u8> = buffer[..read]
                    .iter()
                    .flat_map(|sample| sample.to_le_bytes())
                    .collect();
                let samples = converter.push(&bytes);
                if !samples.is_empty() && tx.try_send(samples).is_err() {
                    dropped.fetch_add(1, Ordering::Relaxed);
                }
            }
            Ok(())
        })();

        let class = env.find_class(JNIString::from(HOST_CLASS))?;
        let _ = env.call_static_method(class, jni_str!("release"), jni_sig!("()V"), &[]);
        outcome
    })
}

fn acquire(env: &mut Env) -> Result<Global<JObject<'static>>> {
    let class = env.find_class(JNIString::from(HOST_CLASS))?;
    let record = env
        .call_static_method(
            class,
            jni_str!("acquire"),
            jni_sig!("()Landroid/media/AudioRecord;"),
            &[],
        )?
        .l()
        .map_err(|err| anyhow!("SystemAudio.acquire: {err}"))?;
    if record.is_null() {
        bail!(
            "system audio capture needs RECORD_AUDIO, media projection consent \
             and a running mediaProjection foreground service"
        );
    }
    Ok(env.new_global_ref(record)?)
}

fn static_int(env: &mut Env, name: &str) -> Result<jint> {
    let class = env.find_class(JNIString::from(HOST_CLASS))?;
    env.call_static_method(class, JNIString::from(name), jni_sig!("()I"), &[])?
        .i()
        .map_err(|err| anyhow!("SystemAudio.{name}: {err}"))
}
