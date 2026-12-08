use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, mpsc};

use anyhow::Result;

use super::{AudioSource, AudioStream, Capture, QUEUE_CHUNKS, SAMPLE_RATE};

/// Wire format handed to ASR: 16 kHz mono f32.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

impl AudioFormat {
    pub const WIRE: AudioFormat = AudioFormat {
        sample_rate: SAMPLE_RATE,
        channels: 1,
    };
}

/// What a backend can do on this machine. Static per backend, not per session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioCapabilities {
    pub platform: &'static str,
    pub default_sink: bool,
    pub sinks: bool,
    pub app_streams: bool,
    pub microphone: bool,
}

/// One selectable capture source, already labelled for the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioSourceInfo {
    pub source: AudioSource,
    pub label: String,
}

pub trait AudioBackend {
    fn capabilities(&self) -> AudioCapabilities;
    fn format(&self) -> AudioFormat {
        AudioFormat::WIRE
    }
    fn sources(&self) -> Vec<AudioSourceInfo>;
    /// Runtime conditions that make `sources()` incomplete (e.g. a missing `pactl`).
    /// Reflects the last `sources()` call.
    fn notices(&self) -> Vec<String> {
        Vec::new()
    }
    fn open(&self, source: &AudioSource, stop: Arc<AtomicBool>) -> Result<AudioStream>;
}

/// Bounded queue shared by every backend: capture must never block on inference.
pub(crate) fn stream() -> (mpsc::SyncSender<Vec<f32>>, AudioStream) {
    let (tx, rx) = mpsc::sync_channel(QUEUE_CHUNKS);
    let capture = Capture {
        rx,
        dropped: Arc::new(AtomicU64::new(0)),
    };
    (tx, capture)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{backend, resolve_target};

    #[test]
    fn capabilities_are_honest() {
        let backend = backend();
        let capabilities = backend.capabilities();
        assert!(!capabilities.platform.is_empty());
        assert!(
            !capabilities.microphone,
            "microphone capture belongs to a later task"
        );
        assert_eq!(backend.format(), AudioFormat::WIRE);
        assert_eq!(backend.format().sample_rate, 16_000);
    }

    #[test]
    fn source_label_pairs_with_target() {
        let sources = vec![
            AudioSourceInfo {
                source: AudioSource::Sink("sink".into()),
                label: "Speakers".into(),
            },
            AudioSourceInfo {
                source: AudioSource::App(7),
                label: "ExampleApp — A tab".into(),
            },
        ];
        assert_eq!(sources[0].source.key().as_deref(), Some("sink"));
        assert_eq!(sources[1].source.key().as_deref(), Some("app:7"));
        assert_eq!(
            resolve_target(AudioSource::App(7), &sources),
            AudioSource::App(7)
        );
        assert_eq!(
            resolve_target(AudioSource::App(9), &sources),
            AudioSource::Default
        );
    }
}
