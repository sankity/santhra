use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Result;

use super::core::{AudioBackend, AudioCapabilities, AudioFormat, AudioSourceInfo, stream};
use super::{AudioSource, AudioStream, SAMPLE_RATE};

/// Second consumer of the trait: proves `open()` delivers the wire format without a
/// real audio server running.
pub struct Fake;

const CHUNK_MS: u64 = 100;

impl AudioBackend for Fake {
    fn capabilities(&self) -> AudioCapabilities {
        AudioCapabilities {
            platform: "fake",
            default_sink: true,
            sinks: true,
            app_streams: false,
            microphone: false,
        }
    }

    fn format(&self) -> AudioFormat {
        AudioFormat::WIRE
    }

    fn sources(&self) -> Vec<AudioSourceInfo> {
        vec![AudioSourceInfo {
            source: AudioSource::Default,
            label: "Default sink".into(),
        }]
    }

    fn open(&self, _source: &AudioSource, stop: Arc<AtomicBool>) -> Result<AudioStream> {
        let (tx, capture) = stream();
        let chunk = vec![0.25f32; (SAMPLE_RATE as u64 * CHUNK_MS / 1000) as usize];
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if tx.try_send(chunk.clone()).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(CHUNK_MS));
            }
        });
        Ok(capture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_backend_delivers_frames() {
        let backend = Fake;
        assert_eq!(backend.capabilities().platform, "fake");
        assert_eq!(backend.format(), AudioFormat::WIRE);
        assert_eq!(backend.sources().len(), 1);

        let stop = Arc::new(AtomicBool::new(false));
        let capture = backend
            .open(&AudioSource::Default, stop.clone())
            .expect("fake backend opens");
        let chunk = capture
            .rx
            .recv_timeout(Duration::from_secs(1))
            .expect("a chunk is delivered");
        assert_eq!(chunk.len(), (SAMPLE_RATE as u64 * CHUNK_MS / 1000) as usize);
        assert_eq!(capture.dropped.load(Ordering::Relaxed), 0);
        stop.store(true, Ordering::Relaxed);
    }
}
