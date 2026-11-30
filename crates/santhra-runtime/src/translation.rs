use std::fmt;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguagePair {
    pub source: String,
    pub target: String,
}

impl LanguagePair {
    pub fn new(source: impl Into<String>, target: impl Into<String>) -> Self {
        Self {
            source: source.into().to_ascii_lowercase(),
            target: target.into().to_ascii_lowercase(),
        }
    }

    pub fn matches_languages(&self, source: &str, target: &str) -> bool {
        self.source == source.to_ascii_lowercase() && self.target == target.to_ascii_lowercase()
    }

    pub fn matches(&self, other: &LanguagePair) -> bool {
        self.matches_languages(&other.source, &other.target)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationRequest {
    pub segment_id: i64,
    pub pair: LanguagePair,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranslationResult {
    pub segment_id: i64,
    pub pair: LanguagePair,
    pub text: String,
    pub model_id: String,
    pub confidence: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationModelMetadata {
    pub id: String,
    pub pair: LanguagePair,
    pub size_bytes: u64,
    pub license: String,
    pub local_path: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslationLifecycle {
    Disabled,
    Loading,
    Ready,
    Failed,
}

impl TranslationLifecycle {
    pub fn can_translate(self) -> bool {
        matches!(self, Self::Ready)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranslationError {
    Disabled,
    UnsupportedPair(LanguagePair),
    ModelNotFound(String),
    InvalidModel(String),
    Backend(String),
}

impl fmt::Display for TranslationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disabled => write!(f, "translation is disabled"),
            Self::UnsupportedPair(pair) => {
                write!(
                    f,
                    "unsupported language pair {}→{}",
                    pair.source, pair.target
                )
            }
            Self::ModelNotFound(id) => write!(f, "translation model {id} is not installed"),
            Self::InvalidModel(id) => write!(f, "translation model {id} is invalid"),
            Self::Backend(message) => write!(f, "translation backend failed: {message}"),
        }
    }
}

impl std::error::Error for TranslationError {}

pub trait TranslationProvider {
    fn metadata(&self) -> &TranslationModelMetadata;

    fn supports(&self, pair: &LanguagePair) -> bool {
        self.metadata().pair.matches(pair)
    }

    fn translate(
        &mut self,
        request: &TranslationRequest,
    ) -> Result<TranslationResult, TranslationError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockProvider {
        metadata: TranslationModelMetadata,
    }

    impl TranslationProvider for MockProvider {
        fn metadata(&self) -> &TranslationModelMetadata {
            &self.metadata
        }

        fn translate(
            &mut self,
            request: &TranslationRequest,
        ) -> Result<TranslationResult, TranslationError> {
            if !self.supports(&request.pair) {
                return Err(TranslationError::UnsupportedPair(request.pair.clone()));
            }
            Ok(TranslationResult {
                segment_id: request.segment_id,
                pair: request.pair.clone(),
                text: format!("translated: {}", request.text),
                model_id: self.metadata.id.clone(),
                confidence: None,
            })
        }
    }

    fn provider() -> MockProvider {
        MockProvider {
            metadata: TranslationModelMetadata {
                id: "opus-mt-en-id-ct2-int8".into(),
                pair: LanguagePair::new("EN", "ID"),
                size_bytes: 74_000_000,
                license: "Apache-2.0".into(),
                local_path: PathBuf::from("/models/opus-mt-en-id"),
            },
        }
    }

    #[test]
    fn language_pair_normalizes_and_matches() {
        let pair = LanguagePair::new("EN", "id");
        assert_eq!(pair.source, "en");
        assert_eq!(pair.target, "id");
        assert!(pair.matches_languages("en", "ID"));
        assert!(!pair.matches_languages("id", "en"));
        assert!(pair.matches(&LanguagePair::new("en", "id")));
    }

    #[test]
    fn lifecycle_only_translates_when_ready() {
        assert!(!TranslationLifecycle::Disabled.can_translate());
        assert!(!TranslationLifecycle::Loading.can_translate());
        assert!(TranslationLifecycle::Ready.can_translate());
        assert!(!TranslationLifecycle::Failed.can_translate());
    }

    #[test]
    fn error_messages_are_readable() {
        assert_eq!(
            TranslationError::UnsupportedPair(LanguagePair::new("fr", "id")).to_string(),
            "unsupported language pair fr→id"
        );
        assert_eq!(
            TranslationError::ModelNotFound("m".into()).to_string(),
            "translation model m is not installed"
        );
        assert!(TranslationError::Disabled.to_string().contains("disabled"));
    }

    #[test]
    fn provider_translates_supported_pairs() {
        let mut provider = provider();
        let request = TranslationRequest {
            segment_id: 42,
            pair: LanguagePair::new("en", "id"),
            text: "hello".into(),
        };
        let result = provider.translate(&request).unwrap();
        assert_eq!(result.segment_id, 42);
        assert_eq!(result.text, "translated: hello");
        assert_eq!(result.model_id, "opus-mt-en-id-ct2-int8");
    }

    #[test]
    fn provider_rejects_unsupported_pairs() {
        let mut provider = provider();
        let request = TranslationRequest {
            segment_id: 7,
            pair: LanguagePair::new("id", "en"),
            text: "halo".into(),
        };
        assert_eq!(
            provider.translate(&request),
            Err(TranslationError::UnsupportedPair(LanguagePair::new(
                "id", "en"
            )))
        );
    }
}
