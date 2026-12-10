#[cfg(target_os = "android")]
pub mod ct2;
pub mod sidecar;

use std::fmt;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};

#[cfg(target_os = "android")]
pub use ct2::Ct2Provider;
pub use sidecar::SidecarProvider;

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

pub const TRANSLATION_QUEUE_CAPACITY: usize = 16;
pub const PARTIAL_DEBOUNCE_MS: u64 = 500;
pub const PARTIAL_MAX_WORDS: usize = 20;

pub const TRANSLATION_CHUNK_WORDS: usize = 20;

pub fn normalize_source_for_mt(text: &str) -> String {
    let letters: Vec<char> = text.chars().filter(|ch| ch.is_alphabetic()).collect();
    if !letters.is_empty()
        && letters.iter().filter(|ch| ch.is_uppercase()).count() * 10 >= letters.len() * 6
    {
        return text.to_lowercase();
    }
    text.to_owned()
}

pub fn split_for_translation(text: &str, max_words: usize) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() <= max_words {
        let trimmed = text.trim();
        return if trimmed.is_empty() {
            Vec::new()
        } else {
            vec![trimmed.to_owned()]
        };
    }
    words
        .chunks(max_words)
        .map(|chunk| chunk.join(" "))
        .collect()
}

pub fn normalize_translation(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    let mut previous: Option<char> = None;
    for ch in text.chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if previous == Some(ch) && ch != '.' && matches!(ch, ',' | ';' | '!' | '?' | ':') {
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
        previous = Some(ch);
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub enum TranslationJob {
    Final {
        segment_id: i64,
        text: String,
        pair: LanguagePair,
    },
    Partial {
        token: u64,
        text: String,
        pair: LanguagePair,
    },
    Shutdown,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TranslationUpdate {
    Final {
        segment_id: i64,
        result: TranslationResult,
    },
    Partial {
        token: u64,
        source: String,
        result: TranslationResult,
    },
    Failed {
        segment_id: Option<i64>,
        message: String,
    },
}

pub struct TranslationQueue {
    jobs: SyncSender<TranslationJob>,
    updates: Receiver<TranslationUpdate>,
    worker: Option<JoinHandle<()>>,
}

struct Batch {
    finals: Vec<TranslationJob>,
    partial: Option<TranslationJob>,
    shutdown: bool,
}

fn collect_ready(first: TranslationJob, rest: impl Iterator<Item = TranslationJob>) -> Batch {
    let mut batch = Batch {
        finals: Vec::new(),
        partial: None,
        shutdown: false,
    };
    for job in std::iter::once(first).chain(rest) {
        match job {
            TranslationJob::Shutdown => {
                batch.shutdown = true;
                break;
            }
            TranslationJob::Final { .. } => batch.finals.push(job),
            TranslationJob::Partial { token, .. } => {
                let newer = match &batch.partial {
                    Some(TranslationJob::Partial { token: older, .. }) => token > *older,
                    _ => true,
                };
                if newer {
                    batch.partial = Some(job);
                }
            }
        }
    }
    batch
}

fn run(
    provider: &mut impl TranslationProvider,
    job: TranslationJob,
    updates: &mpsc::Sender<TranslationUpdate>,
) {
    match job {
        TranslationJob::Shutdown => {}
        TranslationJob::Partial { token, text, pair } => {
            let source = text.clone();
            let request = TranslationRequest {
                segment_id: token as i64,
                pair,
                text,
            };
            match provider.translate(&request) {
                Ok(result) => {
                    let _ = updates.send(TranslationUpdate::Partial {
                        token,
                        source,
                        result,
                    });
                }
                Err(err) => {
                    let _ = updates.send(TranslationUpdate::Failed {
                        segment_id: None,
                        message: err.to_string(),
                    });
                }
            }
        }
        TranslationJob::Final {
            segment_id,
            text,
            pair,
        } => {
            let request = TranslationRequest {
                segment_id,
                pair,
                text,
            };
            match provider.translate(&request) {
                Ok(result) => {
                    let _ = updates.send(TranslationUpdate::Final { segment_id, result });
                }
                Err(err) => {
                    let _ = updates.send(TranslationUpdate::Failed {
                        segment_id: Some(segment_id),
                        message: err.to_string(),
                    });
                }
            }
        }
    }
}

impl TranslationQueue {
    pub fn new<P>(mut provider: P) -> Self
    where
        P: TranslationProvider + Send + 'static,
    {
        let (jobs, incoming) = mpsc::sync_channel(TRANSLATION_QUEUE_CAPACITY);
        let (updates_tx, updates) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut active_partial = 0u64;
            while let Ok(first) = incoming.recv() {
                let mut batch = collect_ready(first, incoming.try_iter());
                for job in batch.finals {
                    run(&mut provider, job, &updates_tx);
                }
                if let Some(TranslationJob::Partial { token, .. }) = &batch.partial {
                    if *token > active_partial {
                        active_partial = *token;
                    } else {
                        batch.partial = None;
                    }
                }
                if let Some(job) = batch.partial {
                    run(&mut provider, job, &updates_tx);
                }
                if batch.shutdown {
                    break;
                }
            }
        });
        Self {
            jobs,
            updates,
            worker: Some(worker),
        }
    }

    pub fn submit(&self, job: TranslationJob) -> Result<(), TrySendError<TranslationJob>> {
        self.jobs.try_send(job)
    }

    pub fn updates(&self) -> &Receiver<TranslationUpdate> {
        &self.updates
    }

    pub fn shutdown(&mut self) {
        let _ = self.jobs.send(TranslationJob::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for TranslationQueue {
    fn drop(&mut self) {
        self.shutdown();
    }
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
    fn normalize_source_lowercases_mostly_uppercase_text() {
        assert_eq!(
            normalize_source_for_mt("THE YELLOW LAMPS WOULD LIGHT UP"),
            "the yellow lamps would light up"
        );
        assert_eq!(
            normalize_source_for_mt("The Yellow Lamps"),
            "The Yellow Lamps"
        );
        assert_eq!(normalize_source_for_mt("123 !?"), "123 !?");
    }

    #[test]
    fn split_for_translation_bounds_chunk_length() {
        assert!(split_for_translation("   ", 30).is_empty());
        assert_eq!(split_for_translation("one two", 30), vec!["one two"]);
        let text = (1..=70)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let chunks = split_for_translation(&text, 30);
        assert_eq!(chunks.len(), 3);
        assert!(
            chunks
                .iter()
                .all(|chunk| chunk.split_whitespace().count() <= 30)
        );
    }

    #[test]
    fn normalize_translation_cleans_spacing_and_duplicate_punctuation() {
        assert_eq!(normalize_translation("  hello   world  "), "hello world");
        assert_eq!(normalize_translation("halo,, dunia"), "halo, dunia");
        assert_eq!(normalize_translation("selesai..."), "selesai...");
        assert_eq!(normalize_translation("a\t\nb"), "a b");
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

    #[test]
    fn queue_translates_final_jobs() {
        let mut queue = TranslationQueue::new(provider());
        queue
            .submit(TranslationJob::Final {
                segment_id: 42,
                text: "hello".into(),
                pair: LanguagePair::new("en", "id"),
            })
            .unwrap();
        let update = queue
            .updates()
            .recv_timeout(std::time::Duration::from_secs(2));
        match update.unwrap() {
            TranslationUpdate::Final { segment_id, result } => {
                assert_eq!(segment_id, 42);
                assert_eq!(result.text, "translated: hello");
            }
            other => panic!("unexpected update: {other:?}"),
        }
        queue.shutdown();
    }

    #[test]
    fn queue_drops_stale_partial_jobs() {
        let mut queue = TranslationQueue::new(provider());
        queue
            .submit(TranslationJob::Partial {
                token: 9,
                text: "new".into(),
                pair: LanguagePair::new("en", "id"),
            })
            .unwrap();
        queue
            .submit(TranslationJob::Partial {
                token: 8,
                text: "old".into(),
                pair: LanguagePair::new("en", "id"),
            })
            .unwrap();
        let first = queue
            .updates()
            .recv_timeout(std::time::Duration::from_secs(2));
        assert!(matches!(
            first,
            Ok(TranslationUpdate::Partial { token: 9, .. })
        ));
        assert!(queue.updates().try_recv().is_err());
        queue.shutdown();
    }

    #[test]
    fn collect_ready_prioritizes_finals_and_keeps_newest_partial() {
        let pair = LanguagePair::new("en", "id");
        let batch = collect_ready(
            TranslationJob::Partial {
                token: 1,
                text: "one".into(),
                pair: pair.clone(),
            },
            vec![
                TranslationJob::Partial {
                    token: 2,
                    text: "two".into(),
                    pair: pair.clone(),
                },
                TranslationJob::Final {
                    segment_id: 5,
                    text: "five".into(),
                    pair: pair.clone(),
                },
                TranslationJob::Partial {
                    token: 3,
                    text: "three".into(),
                    pair,
                },
            ]
            .into_iter(),
        );
        assert_eq!(batch.finals.len(), 1);
        assert!(matches!(
            batch.finals[0],
            TranslationJob::Final { segment_id: 5, .. }
        ));
        assert!(matches!(
            batch.partial,
            Some(TranslationJob::Partial { token: 3, .. })
        ));
        assert!(!batch.shutdown);
    }

    #[test]
    fn collect_ready_stops_at_shutdown_with_earlier_finals_intact() {
        let pair = LanguagePair::new("en", "id");
        let batch = collect_ready(
            TranslationJob::Final {
                segment_id: 1,
                text: "one".into(),
                pair: pair.clone(),
            },
            vec![
                TranslationJob::Shutdown,
                TranslationJob::Final {
                    segment_id: 2,
                    text: "two".into(),
                    pair,
                },
            ]
            .into_iter(),
        );
        assert!(batch.shutdown);
        assert_eq!(batch.finals.len(), 1);
        assert!(batch.partial.is_none());
    }

    #[test]
    fn queue_survives_provider_failures() {
        struct Failing;
        impl TranslationProvider for Failing {
            fn metadata(&self) -> &TranslationModelMetadata {
                unreachable!()
            }
            fn translate(
                &mut self,
                _: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                Err(TranslationError::Backend("boom".into()))
            }
        }
        let mut queue = TranslationQueue::new(Failing);
        queue
            .submit(TranslationJob::Final {
                segment_id: 1,
                text: "a".into(),
                pair: LanguagePair::new("en", "id"),
            })
            .unwrap();
        let failed = queue
            .updates()
            .recv_timeout(std::time::Duration::from_secs(2));
        assert!(matches!(failed, Ok(TranslationUpdate::Failed { .. })));
        queue
            .submit(TranslationJob::Final {
                segment_id: 2,
                text: "b".into(),
                pair: LanguagePair::new("en", "id"),
            })
            .unwrap();
        let second = queue
            .updates()
            .recv_timeout(std::time::Duration::from_secs(2));
        assert!(matches!(second, Ok(TranslationUpdate::Failed { .. })));
        queue.shutdown();
    }

    #[test]
    fn queue_is_bounded() {
        assert_eq!(TRANSLATION_QUEUE_CAPACITY, 16);
    }
}
