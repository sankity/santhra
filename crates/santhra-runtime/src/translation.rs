pub mod coordinator;
#[cfg(target_os = "android")]
pub mod ct2;
pub mod segmenter;
pub mod sidecar;

use std::fmt;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};

pub use coordinator::{PARTIAL_DEBOUNCE_MAX_MS, TranslationCoordinator};
#[cfg(target_os = "android")]
pub use ct2::Ct2Provider;
pub use segmenter::{
    TRANSLATION_CHUNK_WORDS, normalize_source_for_mt, normalize_translation,
    segment_for_translation, split_for_translation,
};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslationResourceProfile {
    Low,
    Balanced,
    Performance,
}

impl TranslationResourceProfile {
    pub fn threads(self) -> usize {
        match self {
            Self::Low => 1,
            Self::Balanced => 2,
            Self::Performance => std::thread::available_parallelism()
                .map(|n| (n.get() / 2).clamp(2, 4))
                .unwrap_or(2),
        }
    }

    pub fn from_preset(preset: Option<crate::preset::RecognitionPreset>) -> Self {
        match preset {
            Some(crate::preset::RecognitionPreset::Fast) => Self::Low,
            Some(crate::preset::RecognitionPreset::Balanced) => Self::Balanced,
            Some(crate::preset::RecognitionPreset::Accurate) => Self::Performance,
            #[cfg(target_os = "android")]
            None => Self::Low,
            #[cfg(not(target_os = "android"))]
            None => Self::Balanced,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TranslationDecodeOptions {
    pub beam_size: usize,
    pub no_repeat_ngram_size: usize,
    pub repetition_penalty: f32,
}

impl Default for TranslationDecodeOptions {
    fn default() -> Self {
        Self::preview()
    }
}

impl TranslationDecodeOptions {
    pub fn preview() -> Self {
        Self {
            beam_size: 1,
            no_repeat_ngram_size: 0,
            repetition_penalty: 1.0,
        }
    }

    pub fn final_default() -> Self {
        Self {
            beam_size: 2,
            no_repeat_ngram_size: 3,
            repetition_penalty: 1.05,
        }
    }
}

pub trait TranslationProvider {
    fn metadata(&self) -> &TranslationModelMetadata;

    fn supports(&self, pair: &LanguagePair) -> bool {
        self.metadata().pair.matches(pair)
    }

    fn translate(
        &mut self,
        request: &TranslationRequest,
    ) -> Result<TranslationResult, TranslationError>;

    fn translate_batch(
        &mut self,
        requests: &[TranslationRequest],
    ) -> Vec<Result<TranslationResult, TranslationError>> {
        requests.iter().map(|req| self.translate(req)).collect()
    }

    fn translate_batch_with_options(
        &mut self,
        requests: &[TranslationRequest],
        _options: TranslationDecodeOptions,
    ) -> Vec<Result<TranslationResult, TranslationError>> {
        self.translate_batch(requests)
    }
}

pub(crate) struct PreparedTranslationBatch {
    pub chunks: Vec<String>,
    slots: Vec<PreparedSlot>,
}

enum PreparedSlot {
    Err(TranslationError),
    Chunks { start: usize, len: usize },
}

impl PreparedTranslationBatch {
    pub(crate) fn prepare(
        requests: &[TranslationRequest],
        mut supports: impl FnMut(&LanguagePair) -> bool,
    ) -> Self {
        let mut chunks = Vec::new();
        let mut slots = Vec::with_capacity(requests.len());
        for request in requests {
            if !supports(&request.pair) {
                slots.push(PreparedSlot::Err(TranslationError::UnsupportedPair(
                    request.pair.clone(),
                )));
                continue;
            }
            let normalized = normalize_source_for_mt(&request.text);
            let start = chunks.len();
            chunks.extend(segment_for_translation(&normalized));
            slots.push(PreparedSlot::Chunks {
                start,
                len: chunks.len() - start,
            });
        }
        Self { chunks, slots }
    }

    pub(crate) fn reassemble(
        self,
        requests: &[TranslationRequest],
        model_id: &str,
        translated_chunks: Result<Vec<String>, TranslationError>,
    ) -> Vec<Result<TranslationResult, TranslationError>> {
        let translated = match translated_chunks {
            Ok(items) => {
                if items.len() != self.chunks.len() {
                    Err(TranslationError::Backend(format!(
                        "translation batch size mismatch: expected {}, got {}",
                        self.chunks.len(),
                        items.len()
                    )))
                } else {
                    Ok(items)
                }
            }
            Err(err) => Err(err),
        };
        self.slots
            .into_iter()
            .zip(requests)
            .map(|(slot, request)| match slot {
                PreparedSlot::Err(err) => Err(err),
                PreparedSlot::Chunks { len: 0, .. } => Ok(TranslationResult {
                    segment_id: request.segment_id,
                    pair: request.pair.clone(),
                    text: String::new(),
                    model_id: model_id.to_owned(),
                    confidence: None,
                }),
                PreparedSlot::Chunks { start, len } => match &translated {
                    Ok(items) => Ok(TranslationResult {
                        segment_id: request.segment_id,
                        pair: request.pair.clone(),
                        text: items[start..start + len].join(" "),
                        model_id: model_id.to_owned(),
                        confidence: None,
                    }),
                    Err(err) => Err(err.clone()),
                },
            })
            .collect()
    }
}

pub const TRANSLATION_QUEUE_CAPACITY: usize = 16;
pub const PARTIAL_DEBOUNCE_MS: u64 = 500;
pub const PARTIAL_MAX_WORDS: usize = 20;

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
        if let Some(worker) = self.worker.take() {
            let _ = self.jobs.send(TranslationJob::Shutdown);
            let _ = worker.join();
        }
    }

    #[cfg(test)]
    pub(crate) fn test_channel() -> (
        Self,
        mpsc::Sender<TranslationUpdate>,
        Receiver<TranslationJob>,
    ) {
        let (jobs_tx, jobs_rx) = mpsc::sync_channel(TRANSLATION_QUEUE_CAPACITY);
        let (updates_tx, updates_rx) = mpsc::channel();
        let queue = Self {
            jobs: jobs_tx,
            updates: updates_rx,
            worker: None,
        };
        (queue, updates_tx, jobs_rx)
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

    #[test]
    fn resource_profile_threads_and_presets() {
        use crate::preset::RecognitionPreset;

        assert_eq!(TranslationResourceProfile::Low.threads(), 1);
        assert_eq!(TranslationResourceProfile::Balanced.threads(), 2);
        let perf = TranslationResourceProfile::Performance.threads();
        assert!((2..=4).contains(&perf));

        assert_eq!(
            TranslationResourceProfile::from_preset(Some(RecognitionPreset::Fast)),
            TranslationResourceProfile::Low
        );
        assert_eq!(
            TranslationResourceProfile::from_preset(Some(RecognitionPreset::Balanced)),
            TranslationResourceProfile::Balanced
        );
        assert_eq!(
            TranslationResourceProfile::from_preset(Some(RecognitionPreset::Accurate)),
            TranslationResourceProfile::Performance
        );
        #[cfg(target_os = "android")]
        assert_eq!(
            TranslationResourceProfile::from_preset(None),
            TranslationResourceProfile::Low
        );
        #[cfg(not(target_os = "android"))]
        assert_eq!(
            TranslationResourceProfile::from_preset(None),
            TranslationResourceProfile::Balanced
        );

        assert_eq!(
            TranslationDecodeOptions::default(),
            TranslationDecodeOptions::preview()
        );
        assert_eq!(
            TranslationDecodeOptions::final_default(),
            TranslationDecodeOptions {
                beam_size: 2,
                no_repeat_ngram_size: 3,
                repetition_penalty: 1.05,
            }
        );
    }

    #[test]
    fn prepared_batch_flattens_and_reassembles_mixed_requests() {
        let supported = LanguagePair::new("en", "id");
        let unsupported = LanguagePair::new("fr", "id");
        let requests = vec![
            TranslationRequest {
                segment_id: 1,
                pair: supported.clone(),
                text: "HELLO WORLD. SECOND SENTENCE!".into(),
            },
            TranslationRequest {
                segment_id: 2,
                pair: supported.clone(),
                text: "   ".into(),
            },
            TranslationRequest {
                segment_id: 3,
                pair: unsupported.clone(),
                text: "bonjour".into(),
            },
            TranslationRequest {
                segment_id: 4,
                pair: supported.clone(),
                text: "Final line.".into(),
            },
        ];
        let batch = PreparedTranslationBatch::prepare(&requests, |pair| pair.matches(&supported));
        assert_eq!(
            batch.chunks,
            vec!["hello world.", "second sentence!", "Final line."]
        );
        let mapped = batch
            .chunks
            .iter()
            .map(|c| format!("ID[{c}]"))
            .collect::<Vec<_>>();
        let out = batch.reassemble(&requests, "model-x", Ok(mapped));
        assert_eq!(out.len(), 4);
        assert_eq!(
            out[0].as_ref().unwrap().text,
            "ID[hello world.] ID[second sentence!]"
        );
        assert_eq!(out[0].as_ref().unwrap().segment_id, 1);
        assert_eq!(out[1].as_ref().unwrap().text, "");
        assert_eq!(out[1].as_ref().unwrap().segment_id, 2);
        assert_eq!(out[2], Err(TranslationError::UnsupportedPair(unsupported)));
        assert_eq!(out[3].as_ref().unwrap().text, "ID[Final line.]");
        assert_eq!(out[3].as_ref().unwrap().segment_id, 4);
    }
}
