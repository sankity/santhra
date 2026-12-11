use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use jni::objects::{Global, JClass, JClassLoader, JObject};
use jni::refs::LoaderContext;
use jni::strings::JNIString;
use jni::sys::jint;
use jni::{Env, JValue, JavaVM, jni_sig, jni_str};

use super::convert::{Converter, Kind};
use super::core::{AudioBackend, AudioCapabilities, AudioSourceInfo, stream};
use super::{AudioSource, AudioStream, Target};

/// Host class provided by the Android app shell (Phase 6). It owns the
/// MediaProjection consent flow, the `mediaProjection` foreground service and the
/// `AudioRecord`; the methods are documented in docs/ARCHITECTURE.md.
const HOST_CLASS: &jni::strings::JNIStr = jni_str!("com.sankity.santhra.audio.SystemAudio");
const READY_TIMEOUT: Duration = Duration::from_secs(5);
const RECORD_STATE_INITIALIZED: jint = 1;

/// JVM plus the Activity class loader. Rune's host library never initializes
/// `ndk_context`, and `FindClass` from a Rust thread uses the system loader and
/// cannot see app classes, so the shell registers its loader explicitly.
struct Host {
    vm: JavaVM,
    loader: Global<JClassLoader<'static>>,
    activity: Global<JObject<'static>>,
}

static HOST: OnceLock<Host> = OnceLock::new();

/// Called once by the app shell, from a native method so the Activity class
/// loader and the Activity instance are available.
pub fn init_host(env: &mut Env, loader: JClassLoader, activity: &JObject) -> Result<()> {
    let vm = env.get_java_vm()?;
    let loader = env.new_global_ref(loader)?;
    let activity = env.new_global_ref(activity)?;
    let _ = HOST.set(Host {
        vm,
        loader,
        activity,
    });
    Ok(())
}

impl Host {
    fn class<'local>(&self, env: &mut Env<'local>) -> Result<JClass<'local>> {
        LoaderContext::Loader(&self.loader)
            .load_class(env, HOST_CLASS, false)
            .map_err(|err| anyhow!("load {HOST_CLASS}: {err}"))
    }

    fn with_env<T>(&self, f: impl FnOnce(&mut Env, &Host) -> Result<T>) -> Result<T> {
        self.vm.attach_current_thread(|env| f(env, self))
    }
}

/// Self-test hook: proves a Rust thread can resolve and call the host class.
pub fn probe_host() -> Result<String> {
    let host = HOST
        .get()
        .ok_or_else(|| anyhow!("android audio host is not initialized"))?;
    host.with_env(|env, host| {
        let rate = static_int(env, host, "sampleRate")?;
        let channels = static_int(env, host, "channelCount")?;
        Ok(format!("{rate} Hz, {channels} ch"))
    })
}

/// Starts the async capture preparation on the host (permission + consent +
/// foreground service). Completion arrives via `nativeCaptureState`.
pub fn prepare_capture() -> Result<()> {
    let host = HOST
        .get()
        .ok_or_else(|| anyhow!("android audio host is not initialized"))?;
    host.with_env(|env, host| {
        let class = host.class(env)?;
        env.call_static_method(
            class,
            jni_str!("prepareCapture"),
            jni_sig!("(Landroid/app/Activity;)V"),
            &[JValue::Object(host.activity.as_obj())],
        )?;
        Ok(())
    })
}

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
    let host = HOST
        .get()
        .ok_or_else(|| anyhow!("android audio host is not initialized"))?;
    host.with_env(|env, host| {
        let record = acquire(env, host)?;
        let rate = static_int(env, host, "sampleRate")? as u32;
        let channels = static_int(env, host, "channelCount")? as u16;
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
        // 100 ms of interleaved device samples: the block ASR expects. The record
        // runs at 48 kHz stereo, so this is rate/10 frames, not 1_600 samples.
        let channels = usize::from(channels);
        let read_samples = (rate as usize / 10).max(1) * channels;
        let array = env.new_short_array(read_samples)?;
        let mut buffer = vec![0i16; read_samples];
        let mut mono = Vec::with_capacity(read_samples / channels);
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
                        JValue::Int(read_samples as jint),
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
                mono.clear();
                mono.extend(buffer[..read].chunks_exact(channels).map(|frame| {
                    frame.iter().map(|&s| f32::from(s) / 32768.0).sum::<f32>() / channels as f32
                }));
                let samples = converter.push_mono(&mono);
                if !samples.is_empty() && tx.try_send(samples).is_err() {
                    dropped.fetch_add(1, Ordering::Relaxed);
                }
            }
            Ok(())
        })();

        let class = host.class(env)?;
        let _ = env.call_static_method(class, jni_str!("release"), jni_sig!("()V"), &[]);
        outcome
    })
}

fn acquire(env: &mut Env, host: &Host) -> Result<Global<JObject<'static>>> {
    let class = host.class(env)?;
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

fn static_int(env: &mut Env, host: &Host, name: &str) -> Result<jint> {
    let class = host.class(env)?;
    env.call_static_method(class, JNIString::from(name), jni_sig!("()I"), &[])?
        .i()
        .map_err(|err| anyhow!("SystemAudio.{name}: {err}"))
}
