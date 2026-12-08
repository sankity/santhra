use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::{Result, bail};

use super::core::{AudioBackend, AudioCapabilities, AudioFormat, AudioSourceInfo};
use super::{AudioSource, AudioStream};

pub struct Unsupported;

impl AudioBackend for Unsupported {
    fn capabilities(&self) -> AudioCapabilities {
        AudioCapabilities {
            platform: std::env::consts::OS,
            default_sink: false,
            sinks: false,
            app_streams: false,
            microphone: false,
        }
    }

    fn format(&self) -> AudioFormat {
        AudioFormat::WIRE
    }

    fn sources(&self) -> Vec<AudioSourceInfo> {
        Vec::new()
    }

    fn open(&self, source: &AudioSource, _stop: Arc<AtomicBool>) -> Result<AudioStream> {
        bail!("audio capture is not implemented on this platform (requested {source:?})")
    }
}
