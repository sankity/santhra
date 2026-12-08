use std::path::PathBuf;

use santhra_models::{Language, ModelEntry};

/// One-click recognition profile. Presets only change processing knobs and, when the matching
/// model is already installed, the model tier for the current language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecognitionPreset {
    Fast,
    Balanced,
    Accurate,
}

/// Processing knobs a preset applies. `chunk_ms` is a batch/offline event granularity; the live
/// streaming path feeds capture chunks as they arrive. `buffer_ms` only affects offline models.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresetProfile {
    pub chunk_ms: u32,
    pub buffer_ms: u32,
    pub threads: i32,
}

impl RecognitionPreset {
    pub const ALL: [Self; 3] = [Self::Fast, Self::Balanced, Self::Accurate];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Balanced => "balanced",
            Self::Accurate => "accurate",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Fast => "Fast",
            Self::Balanced => "Balanced",
            Self::Accurate => "Accurate",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|preset| preset.as_str() == value)
    }

    pub fn profile(self) -> PresetProfile {
        match self {
            Self::Fast => PresetProfile {
                chunk_ms: 50,
                buffer_ms: 1000,
                threads: 2,
            },
            Self::Balanced => PresetProfile {
                chunk_ms: 100,
                buffer_ms: 2500,
                threads: 2,
            },
            Self::Accurate => PresetProfile {
                chunk_ms: 200,
                buffer_ms: 4000,
                threads: 4,
            },
        }
    }

    /// Preferred model for a language id (`english`, `indonesia`, ...), installed or not.
    pub fn model_for(self, language_id: &str) -> &'static ModelEntry {
        match self {
            Self::Fast => fast_model(language_id),
            Self::Balanced => balanced_model(language_id),
            Self::Accurate => entry("whisper-small-multilingual"),
        }
    }

    /// The tier model only when it is fully downloaded; otherwise `None` so callers keep the
    /// active model instead of forcing a download.
    pub fn installed_model_for(self, language_id: &str) -> Option<(&'static ModelEntry, PathBuf)> {
        let model = self.model_for(language_id);
        let dir = santhra_models::model_dir(model.id).ok()?;
        santhra_models::files_present(model, &dir).then_some((model, dir))
    }
}

fn entry(id: &str) -> &'static ModelEntry {
    santhra_models::entry(id).expect("preset model is in the catalog")
}

fn fast_model(language_id: &str) -> &'static ModelEntry {
    match language_id {
        "english" => entry("zipformer-en-20m"),
        "chinese" => entry("paraformer-zh-online"),
        _ => {
            let multi = entry("zipformer-multilingual-2025-02-10");
            if santhra_models::matches_language_id(multi, language_id) {
                multi
            } else {
                entry("whisper-tiny-multilingual")
            }
        }
    }
}

fn balanced_model(language_id: &str) -> &'static ModelEntry {
    santhra_models::default_for_id(language_id)
        .unwrap_or_else(|| santhra_models::default_for(Language::Multilingual))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_roundtrip() {
        for preset in RecognitionPreset::ALL {
            assert_eq!(RecognitionPreset::parse(preset.as_str()), Some(preset));
        }
        assert_eq!(RecognitionPreset::parse("turbo"), None);
    }

    #[test]
    fn balanced_keeps_previous_defaults() {
        assert_eq!(
            RecognitionPreset::Balanced.profile(),
            PresetProfile {
                chunk_ms: 100,
                buffer_ms: 2500,
                threads: 2,
            }
        );
        assert_eq!(
            RecognitionPreset::Fast.profile(),
            PresetProfile {
                chunk_ms: 50,
                buffer_ms: 1000,
                threads: 2,
            }
        );
        assert_eq!(
            RecognitionPreset::Accurate.profile(),
            PresetProfile {
                chunk_ms: 200,
                buffer_ms: 4000,
                threads: 4,
            }
        );
    }

    #[test]
    fn fast_prefers_streaming_models() {
        for language in ["english", "chinese", "indonesia", "japanese", "russian"] {
            assert!(
                RecognitionPreset::Fast
                    .model_for(language)
                    .kind
                    .is_streaming(),
                "fast tier for {language} should stream"
            );
        }
        assert_eq!(
            RecognitionPreset::Fast.model_for("english").id,
            "zipformer-en-20m"
        );
        assert_eq!(
            RecognitionPreset::Fast.model_for("chinese").id,
            "paraformer-zh-online"
        );
        assert_eq!(
            RecognitionPreset::Fast.model_for("indonesia").id,
            "zipformer-multilingual-2025-02-10"
        );
        assert_eq!(
            RecognitionPreset::Fast.model_for("japanese").id,
            "zipformer-multilingual-2025-02-10"
        );
        assert_eq!(
            RecognitionPreset::Fast.model_for("spanish").id,
            "whisper-tiny-multilingual"
        );
    }

    #[test]
    fn balanced_and_accurate_tiers() {
        assert_eq!(
            RecognitionPreset::Balanced.model_for("english").id,
            "zipformer-en-20m"
        );
        assert_eq!(
            RecognitionPreset::Balanced.model_for("chinese").id,
            "paraformer-zh-offline"
        );
        assert_eq!(
            RecognitionPreset::Balanced.model_for("indonesia").id,
            "zipformer-multilingual-2025-02-10"
        );
        for language in ["english", "chinese", "indonesia", "spanish", "hindi"] {
            assert_eq!(
                RecognitionPreset::Accurate.model_for(language).id,
                "whisper-small-multilingual"
            );
        }
    }
}
