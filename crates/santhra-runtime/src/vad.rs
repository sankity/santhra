//! Silero voice activity detection for the live streaming endpoint.

use std::path::Path;

use anyhow::{Context, Result};
use sherpa_onnx::{SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};

/// Silero VAD expects 512-sample windows at 16 kHz (32 ms).
pub const WINDOW_SAMPLES: usize = 512;
pub const MIN_SPEECH_MS: u32 = 250;
pub const MAX_SPEECH_MS: u32 = 10_000;
const BUFFER_SECONDS: f32 = 15.0;

#[derive(Clone, Copy, Debug)]
pub struct VadOptions {
    pub threshold: f32,
    pub min_silence_ms: u32,
}

impl Default for VadOptions {
    fn default() -> Self {
        Self {
            threshold: 0.5,
            min_silence_ms: 800,
        }
    }
}

impl VadOptions {
    pub fn normalized(mut self) -> Self {
        self.threshold = if self.threshold.is_finite() {
            self.threshold.clamp(0.1, 0.9)
        } else {
            0.5
        };
        self.min_silence_ms = self.min_silence_ms.clamp(300, 2_000);
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VadUpdate {
    pub speaking: bool,
    /// Speech began in this update.
    pub started: bool,
    /// Number of speech segments that ended in this update.
    pub ended: usize,
}

pub struct Vad {
    detector: VoiceActivityDetector,
    remainder: Vec<f32>,
    speaking: bool,
}

impl Vad {
    pub fn load(model: &Path, opts: &VadOptions) -> Result<Self> {
        let opts = opts.normalized();
        let silero_vad = SileroVadModelConfig {
            model: Some(model.display().to_string()),
            threshold: opts.threshold,
            min_silence_duration: opts.min_silence_ms as f32 / 1000.0,
            min_speech_duration: MIN_SPEECH_MS as f32 / 1000.0,
            window_size: WINDOW_SAMPLES as i32,
            max_speech_duration: MAX_SPEECH_MS as f32 / 1000.0,
        };
        let config = VadModelConfig {
            silero_vad,
            ten_vad: Default::default(),
            sample_rate: crate::asr::SAMPLE_RATE,
            num_threads: 1,
            provider: Some("cpu".into()),
            debug: false,
        };
        let detector = VoiceActivityDetector::create(&config, BUFFER_SECONDS)
            .context("sherpa-onnx rejected the VAD model config")?;
        Ok(Self {
            detector,
            remainder: Vec::new(),
            speaking: false,
        })
    }

    /// Feed an arbitrary capture chunk; samples are processed in 512-sample windows.
    pub fn accept(&mut self, samples: &[f32]) -> VadUpdate {
        self.remainder.extend_from_slice(samples);
        let mut update = VadUpdate::default();
        let mut offset = 0;
        while self.remainder.len() - offset >= WINDOW_SAMPLES {
            self.detector
                .accept_waveform(&self.remainder[offset..offset + WINDOW_SAMPLES]);
            offset += WINDOW_SAMPLES;
            self.record(&mut update);
        }
        self.remainder.drain(..offset);
        update
    }

    /// Flush trailing speech at session end. The sub-window remainder is dropped, matching the
    /// upstream example.
    pub fn flush(&mut self) -> VadUpdate {
        let mut update = VadUpdate::default();
        self.remainder.clear();
        self.detector.flush();
        while self.detector.front().is_some() {
            self.detector.pop();
            update.ended += 1;
        }
        self.speaking = self.detector.detected();
        update.speaking = self.speaking;
        update
    }

    fn record(&mut self, update: &mut VadUpdate) {
        let speaking = self.detector.detected();
        update.speaking |= speaking;
        update.started |= speaking && !self.speaking;
        self.speaking = speaking;
        while self.detector.front().is_some() {
            self.detector.pop();
            update.ended += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_clamped() {
        let options = VadOptions {
            threshold: 2.0,
            min_silence_ms: 10,
        }
        .normalized();
        assert_eq!(options.threshold, 0.9);
        assert_eq!(options.min_silence_ms, 300);

        let options = VadOptions {
            threshold: f32::NAN,
            min_silence_ms: 9_000,
        }
        .normalized();
        assert_eq!(options.min_silence_ms, 2_000);
        assert!((0.1..=0.9).contains(&options.threshold));
    }

    #[test]
    #[ignore = "needs silero-vad-int8 and a 16 kHz English WAV"]
    fn detects_speech_and_segments() {
        let (_, dir) = santhra_models::installed_vad_model().expect("installed VAD model");
        let mut vad =
            Vad::load(&dir.join("silero_vad.int8.onnx"), &VadOptions::default()).expect("load VAD");
        let path = std::env::var("SANTHRA_VAD_WAV").unwrap_or_else(|_| {
            format!(
                "{}/../../models/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17/test_wavs/0.wav",
                env!("CARGO_MANIFEST_DIR")
            )
        });
        let wave = sherpa_onnx::Wave::read(&path).expect("read WAV");
        let mut speech = false;
        let mut ended = 0;
        for chunk in wave.samples().chunks(1_600) {
            let update = vad.accept(chunk);
            speech |= update.speaking || update.started;
            ended += update.ended;
        }
        let update = vad.flush();
        ended += update.ended;
        assert!(speech, "no speech detected in {path}");
        assert!(ended >= 1, "no speech segment ended");
    }

    #[test]
    #[ignore = "needs silero-vad-int8"]
    fn silence_has_no_speech() {
        let (_, dir) = santhra_models::installed_vad_model().expect("installed VAD model");
        let mut vad =
            Vad::load(&dir.join("silero_vad.int8.onnx"), &VadOptions::default()).expect("load VAD");
        let update = vad.accept(&vec![0.0; 16_000 * 3]);
        let flushed = vad.flush();
        assert!(!update.speaking && !update.started);
        assert_eq!(update.ended + flushed.ended, 0);
    }
}
