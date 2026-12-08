use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE_ACTIVE,
    IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    WAVE_FORMAT_PCM, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::KSDATAFORMAT_SUBTYPE_PCM;
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ,
};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

use super::convert::{Converter, Kind};
use super::core::{AudioBackend, AudioCapabilities, AudioSourceInfo, stream};
use super::{AudioSource, AudioStream, SAMPLE_RATE, Target};

const WAVE_FORMAT_EXTENSIBLE: u32 = 0xFFFE;
const STATE_POLL: Duration = Duration::from_secs(1);
const PACKET_POLL: Duration = Duration::from_millis(10);
/// Consecutive failed polls before the stream is treated as gone (~1 s at `PACKET_POLL`).
const TRANSIENT_FAILURES: u32 = 100;

pub struct Wasapi;

static NOTICE: Mutex<Option<String>> = Mutex::new(None);

impl AudioBackend for Wasapi {
    fn capabilities(&self) -> AudioCapabilities {
        AudioCapabilities {
            platform: "wasapi",
            default_sink: true,
            sinks: true,
            app_streams: false,
            microphone: false,
        }
    }

    fn sources(&self) -> Vec<AudioSourceInfo> {
        init_com();
        let mut sources = Vec::new();
        let collected = (|| -> Result<()> {
            let enumerator = enumerator()?;
            let devices = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
            for index in 0..unsafe { devices.GetCount()? } {
                let Ok(device) = (unsafe { devices.Item(index) }) else {
                    continue;
                };
                let Some(name) = endpoint_id(&device) else {
                    continue;
                };
                let label = friendly_name(&device).unwrap_or_else(|| name.clone());
                sources.push(AudioSourceInfo {
                    source: Target::Sink(name),
                    label,
                });
            }
            Ok(())
        })();
        *NOTICE.lock().unwrap() = collected
            .err()
            .map(|err| format!("wasapi enumeration failed: {err:#}"));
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
            .name("wasapi-capture".into())
            .spawn(move || {
                if let Err(err) = run(tx, dropped, target, stop, Some(ready_tx.clone())) {
                    let _ = ready_tx.send(Err(format!("{err:#}")));
                }
            })?;

        ready_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| anyhow!("wasapi capture did not start within 5 s"))?
            .map_err(|err| anyhow!("wasapi: {err}"))?;
        Ok(capture)
    }
}

fn init_com() {
    unsafe {
        // RPC_E_CHANGED_MODE is fine: the thread already joined an apartment.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { Ok(CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?) }
}

fn endpoint_id(device: &IMMDevice) -> Option<String> {
    unsafe {
        let id = device.GetId().ok()?;
        let text = id.to_string().ok();
        CoTaskMemFree(Some(id.as_ptr() as _));
        text
    }
}

fn friendly_name(device: &IMMDevice) -> Option<String> {
    unsafe {
        let store: IPropertyStore = device.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let name = value.to_string();
        (!name.is_empty()).then_some(name)
    }
}

fn find_device(enumerator: &IMMDeviceEnumerator, id: &str) -> Result<IMMDevice> {
    let devices = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
    for index in 0..unsafe { devices.GetCount()? } {
        let device = unsafe { devices.Item(index)? };
        if endpoint_id(&device).as_deref() == Some(id) {
            return Ok(device);
        }
    }
    bail!("audio output device is not available: {id}")
}

fn default_device(enumerator: &IMMDeviceEnumerator) -> Result<IMMDevice> {
    unsafe { Ok(enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?) }
}

enum Stop {
    User,
    Lost(anyhow::Error),
}

fn run(
    tx: mpsc::SyncSender<Vec<f32>>,
    dropped: Arc<AtomicU64>,
    target: Target,
    stop: Arc<AtomicBool>,
    mut ready: Option<mpsc::Sender<Result<(), String>>>,
) -> Result<()> {
    init_com();
    let enumerator = enumerator()?;
    let device = match &target {
        Target::Sink(id) => find_device(&enumerator, id),
        // WASAPI has no per-application loopback; app targets were resolved to the
        // default sink by `audio::resolve_target`.
        _ => default_device(&enumerator),
    }?;
    match capture(&tx, &dropped, &device, &stop, &mut ready) {
        Ok(Stop::User) => Ok(()),
        Ok(Stop::Lost(err)) => {
            // The session owns recovery: closing the queue makes `capture.rx` end,
            // and `session` reopens or reports the failure.
            eprintln!("audio device lost: {err:#}");
            Ok(())
        }
        Err(err) => Err(err),
    }
}

fn capture(
    tx: &mpsc::SyncSender<Vec<f32>>,
    dropped: &AtomicU64,
    device: &IMMDevice,
    stop: &AtomicBool,
    ready: &mut Option<mpsc::Sender<Result<(), String>>>,
) -> Result<Stop> {
    unsafe {
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let requested = wanted_format();
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;

        let mut reader =
            match client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, &requested, None) {
                Ok(()) => Reader::direct(),
                // Some drivers reject format conversion on a loopback stream: take the mix
                // format and convert it ourselves.
                Err(_) => {
                    let mix = client.GetMixFormat()?;
                    let reader = Reader::from_mix_format(&*mix);
                    let opened = client.Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        AUDCLNT_STREAMFLAGS_LOOPBACK,
                        0,
                        0,
                        mix,
                        None,
                    );
                    CoTaskMemFree(Some(mix as _));
                    opened?;
                    reader?
                }
            };

        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        if let Some(ready) = ready.take() {
            let _ = ready.send(Ok(()));
        }

        let mut last_check = Instant::now();
        let mut failures = 0u32;
        let outcome = loop {
            if stop.load(Ordering::Relaxed) {
                break Stop::User;
            }
            let mut broken = false;
            let mut packet = match capture.GetNextPacketSize() {
                Ok(packet) => packet,
                Err(_) => {
                    broken = true;
                    0
                }
            };
            while packet > 0 {
                let mut data = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                if capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                    .is_err()
                {
                    broken = true;
                    break;
                }
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                let samples = reader.read(data, frames as usize, silent);
                if !samples.is_empty() && tx.try_send(samples).is_err() {
                    dropped.fetch_add(1, Ordering::Relaxed);
                }
                let _ = capture.ReleaseBuffer(frames);
                packet = capture.GetNextPacketSize().unwrap_or(0);
            }
            if broken {
                // One bad packet is transient; a second of them means the stream is gone.
                failures += 1;
                if failures >= TRANSIENT_FAILURES {
                    break Stop::Lost(anyhow!("the capture stream keeps failing"));
                }
            } else {
                failures = 0;
            }
            if last_check.elapsed() >= STATE_POLL {
                last_check = Instant::now();
                if !matches!(device.GetState(), Ok(DEVICE_STATE_ACTIVE)) {
                    break Stop::Lost(anyhow!("output device is no longer active"));
                }
            }
            std::thread::sleep(PACKET_POLL);
        };
        let _ = client.Stop();
        Ok(outcome)
    }
}

fn wanted_format() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: 1,
        nSamplesPerSec: SAMPLE_RATE,
        nAvgBytesPerSec: SAMPLE_RATE * 4,
        nBlockAlign: 4,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

struct Reader {
    converter: Converter,
    block_align: usize,
}

impl Reader {
    fn direct() -> Self {
        Self {
            converter: Converter::new(SAMPLE_RATE, 1, Kind::F32),
            block_align: 4,
        }
    }

    fn from_mix_format(format: &WAVEFORMATEX) -> Result<Self> {
        // WAVEFORMATEX and WAVEFORMATEXTENSIBLE are packed: copy fields before use.
        let raw = unsafe { std::ptr::read_unaligned(format) };
        let tag = raw.wFormatTag as u32;
        let channels = raw.nChannels;
        let rate = raw.nSamplesPerSec;
        let block_align = raw.nBlockAlign;
        let bits = raw.wBitsPerSample;
        let extra = raw.cbSize;
        let kind = if tag == WAVE_FORMAT_IEEE_FLOAT {
            Kind::F32
        } else if tag == WAVE_FORMAT_PCM && bits == 16 {
            Kind::I16
        } else if tag == WAVE_FORMAT_EXTENSIBLE && extra >= 22 {
            let ext = unsafe {
                std::ptr::read_unaligned(
                    format as *const WAVEFORMATEX as *const WAVEFORMATEXTENSIBLE,
                )
            };
            let subformat = ext.SubFormat;
            if subformat == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
                Kind::F32
            } else if subformat == KSDATAFORMAT_SUBTYPE_PCM && bits == 16 {
                Kind::I16
            } else {
                bail!("unsupported mix format: {bits} bit")
            }
        } else {
            bail!("unsupported mix format: tag {tag}, {bits} bit")
        };
        Ok(Self {
            converter: Converter::new(rate, channels, kind),
            block_align: block_align as usize,
        })
    }

    fn read(&mut self, data: *const u8, frames: usize, silent: bool) -> Vec<f32> {
        if silent || data.is_null() {
            return self.converter.push_zeros(frames);
        }
        let bytes = unsafe { std::slice::from_raw_parts(data, frames * self.block_align) };
        self.converter.push(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wanted_format_is_16k_mono_f32() {
        let format = wanted_format();
        let tag = format.wFormatTag as u32;
        let channels = format.nChannels;
        let rate = format.nSamplesPerSec;
        let bits = format.wBitsPerSample;
        let block_align = format.nBlockAlign as u32;
        let bytes_per_sec = format.nAvgBytesPerSec;
        assert_eq!(tag, WAVE_FORMAT_IEEE_FLOAT);
        assert_eq!(channels, 1);
        assert_eq!(rate, SAMPLE_RATE);
        assert_eq!(bits, 32);
        assert_eq!(block_align * rate, bytes_per_sec);
    }

    #[test]
    #[ignore = "needs a Windows machine with an active output device"]
    fn lists_render_endpoints() {
        let sources = super::super::list_sources();
        assert!(!sources.is_empty(), "no render endpoint found");
        assert!(
            sources
                .iter()
                .all(|info| !info.label.is_empty() && matches!(info.source, Target::Sink(_)))
        );
    }
}
