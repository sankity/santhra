//! Spoken language identification at session start, on top of sherpa-onnx's Whisper-based LID.

use std::path::Path;

use anyhow::{Context, Result};
use sherpa_onnx::{
    SpokenLanguageIdentification, SpokenLanguageIdentificationConfig,
    SpokenLanguageIdentificationWhisperConfig,
};

/// Detection window in milliseconds.
pub const DEFAULT_WINDOW_MS: u32 = 3_000;
/// Consecutive identical predictions required before a language is accepted. sherpa's LID result
/// carries no confidence, so stability over windows is the only signal.
pub const REQUIRED_MATCHES: usize = 2;
/// Windows evaluated before giving up and keeping the configured model.
pub const MAX_WINDOWS: usize = 6;

/// Below this RMS the window is treated as silence and not voted on. A cheap gate, not a VAD.
const SPEECH_RMS_MIN: f32 = 0.001;

#[derive(Clone, Copy, Debug)]
pub struct DetectOptions {
    pub window_ms: u32,
    pub required_matches: usize,
    pub max_windows: usize,
}

impl Default for DetectOptions {
    fn default() -> Self {
        Self {
            window_ms: DEFAULT_WINDOW_MS,
            required_matches: REQUIRED_MATCHES,
            max_windows: MAX_WINDOWS,
        }
    }
}

/// A loaded Whisper language identifier. Dropped before the ASR model loads so only one large
/// model is resident at a time.
pub struct LanguageId {
    model: SpokenLanguageIdentification,
}

impl LanguageId {
    pub fn load(dir: &Path, threads: i32) -> Result<Self> {
        let encoder = crate::asr::pick_whisper_component(dir, "encoder")?;
        let decoder = crate::asr::pick_whisper_component(dir, "decoder")?;
        let config = SpokenLanguageIdentificationConfig {
            whisper: SpokenLanguageIdentificationWhisperConfig {
                encoder: Some(encoder.display().to_string()),
                decoder: Some(decoder.display().to_string()),
                tail_paddings: 0,
            },
            num_threads: threads.max(1),
            ..Default::default()
        };
        let model = SpokenLanguageIdentification::create(&config)
            .context("sherpa-onnx rejected the language identification model config")?;
        Ok(Self { model })
    }

    /// One Whisper language code (`en`, `zh`, `id`, …) for the window, if the model returns one.
    pub fn detect(&self, samples: &[f32]) -> Option<String> {
        if samples.is_empty() {
            return None;
        }
        let stream = self.model.create_stream();
        stream.accept_waveform(crate::asr::SAMPLE_RATE, samples);
        let code = self
            .model
            .compute(&stream)?
            .lang
            .trim()
            .to_ascii_lowercase();
        (!code.is_empty()).then_some(code)
    }
}

/// Samples in one detection window at the negotiated 16 kHz mono rate.
pub fn window_samples(window_ms: u32) -> usize {
    ((crate::asr::SAMPLE_RATE as u64 * window_ms.max(1) as u64) / 1000).max(1) as usize
}

pub fn has_speech(samples: &[f32]) -> bool {
    if samples.is_empty() {
        return false;
    }
    let mean_square = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
    mean_square.sqrt() >= SPEECH_RMS_MIN
}

/// The last `required` votes, when they all agree. `None` until there are enough.
pub fn stable_code(votes: &[String], required: usize) -> Option<String> {
    let required = required.max(1);
    if votes.len() < required {
        return None;
    }
    let last = votes.last()?;
    let tail = &votes[votes.len() - required..];
    tail.iter().all(|vote| vote == last).then(|| last.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_window_samples() {
        assert_eq!(window_samples(3000), 48_000);
        assert_eq!(window_samples(1000), 16_000);
        assert_eq!(window_samples(0), 16);
    }

    #[test]
    fn requires_consecutive_matches() {
        let vote = |s: &str| s.to_owned();
        assert_eq!(
            stable_code(&[vote("en"), vote("id"), vote("id")], 2).as_deref(),
            Some("id")
        );
        assert_eq!(stable_code(&[vote("en"), vote("id"), vote("en")], 2), None);
        assert_eq!(stable_code(&[vote("id")], 2), None);
        assert_eq!(stable_code(&[], 2), None);
    }

    #[test]
    fn silence_is_not_speech() {
        assert!(!has_speech(&[]));
        assert!(!has_speech(&vec![0.0; 48_000]));
        let tone: Vec<f32> = (0..48_000).map(|i| 0.5 * (i as f32 * 0.1).sin()).collect();
        assert!(has_speech(&tone));
    }

    #[test]
    #[ignore = "needs whisper-tiny-multilingual and a 16 kHz English WAV"]
    fn detects_english_from_model() {
        let path = std::env::var("SANTHRA_LID_WAV").unwrap_or_else(|_| {
            format!(
                "{}/../../models/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17/test_wavs/0.wav",
                env!("CARGO_MANIFEST_DIR")
            )
        });
        let (_, dir) = santhra_models::installed_lid_model().expect("installed LID model");
        let lid = LanguageId::load(&dir, 2).expect("load LID model");
        let wave = sherpa_onnx::Wave::read(&path).expect("read WAV");
        assert_eq!(wave.sample_rate(), crate::asr::SAMPLE_RATE);
        let code = lid.detect(wave.samples()).expect("detect language");
        assert_eq!(code, "en", "detected {code}");
    }
}
