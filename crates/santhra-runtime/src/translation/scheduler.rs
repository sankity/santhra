use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::{
    TranslationDecodeOptions, TranslationJob, TranslationProvider, TranslationRequest,
    TranslationUpdate,
};

pub const TRANSLATION_QUEUE_CAPACITY: usize = 16;
pub const TRANSLATION_UPDATES_CAPACITY: usize = 64;
pub const DEFAULT_MAX_BATCH_SIZE: usize = 4;
pub const DEFAULT_MAX_BATCH_WAIT_MS: u64 = 50;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TranslationSchedulerConfig {
    pub max_batch_size: usize,
    pub max_batch_wait_ms: u64,
    pub final_options: TranslationDecodeOptions,
    pub preview_options: TranslationDecodeOptions,
}

impl Default for TranslationSchedulerConfig {
    fn default() -> Self {
        Self {
            max_batch_size: DEFAULT_MAX_BATCH_SIZE,
            max_batch_wait_ms: DEFAULT_MAX_BATCH_WAIT_MS,
            final_options: TranslationDecodeOptions::final_default(),
            preview_options: TranslationDecodeOptions::preview(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TranslationMetricsSnapshot {
    pub submitted_finals: u64,
    pub completed_finals: u64,
    pub failed_finals: u64,
    pub dropped_finals: u64,
    pub queue_saturations: u64,
    pub retried_finals: u64,
    pub submitted_partials: u64,
    pub completed_partials: u64,
    pub dropped_stale_partials: u64,
    pub batches_executed: u64,
    pub total_batched_items: u64,
    pub total_inference_ms: u64,
    pub total_queue_wait_ms: u64,
}

#[derive(Default)]
struct TranslationMetrics {
    submitted_finals: AtomicU64,
    completed_finals: AtomicU64,
    failed_finals: AtomicU64,
    dropped_finals: AtomicU64,
    queue_saturations: AtomicU64,
    retried_finals: AtomicU64,
    submitted_partials: AtomicU64,
    completed_partials: AtomicU64,
    dropped_stale_partials: AtomicU64,
    batches_executed: AtomicU64,
    total_batched_items: AtomicU64,
    total_inference_ms: AtomicU64,
    total_queue_wait_ms: AtomicU64,
}

impl TranslationMetrics {
    fn snapshot(&self) -> TranslationMetricsSnapshot {
        TranslationMetricsSnapshot {
            submitted_finals: self.submitted_finals.load(Ordering::Relaxed),
            completed_finals: self.completed_finals.load(Ordering::Relaxed),
            failed_finals: self.failed_finals.load(Ordering::Relaxed),
            dropped_finals: self.dropped_finals.load(Ordering::Relaxed),
            queue_saturations: self.queue_saturations.load(Ordering::Relaxed),
            retried_finals: self.retried_finals.load(Ordering::Relaxed),
            submitted_partials: self.submitted_partials.load(Ordering::Relaxed),
            completed_partials: self.completed_partials.load(Ordering::Relaxed),
            dropped_stale_partials: self.dropped_stale_partials.load(Ordering::Relaxed),
            batches_executed: self.batches_executed.load(Ordering::Relaxed),
            total_batched_items: self.total_batched_items.load(Ordering::Relaxed),
            total_inference_ms: self.total_inference_ms.load(Ordering::Relaxed),
            total_queue_wait_ms: self.total_queue_wait_ms.load(Ordering::Relaxed),
        }
    }
}

struct QueuedJob {
    job: TranslationJob,
    enqueued_at: Instant,
}

struct QueuedBatch {
    finals: Vec<QueuedJob>,
    partial: Option<QueuedJob>,
    shutdown: bool,
    dropped_stale_partials: u64,
}

fn push_job(batch: &mut QueuedBatch, queued: QueuedJob) {
    match queued.job {
        TranslationJob::Shutdown => {
            batch.shutdown = true;
        }
        TranslationJob::Final { .. } => batch.finals.push(queued),
        TranslationJob::Partial { token, .. } => {
            let newer = match batch.partial.as_ref().map(|item| &item.job) {
                Some(TranslationJob::Partial { token: older, .. }) => token > *older,
                _ => true,
            };
            if newer {
                if batch.partial.is_some() {
                    batch.dropped_stale_partials += 1;
                }
                batch.partial = Some(queued);
            } else {
                batch.dropped_stale_partials += 1;
            }
        }
    }
}

fn collect_ready_queued(first: QueuedJob, rest: impl Iterator<Item = QueuedJob>) -> QueuedBatch {
    let mut batch = QueuedBatch {
        finals: Vec::new(),
        partial: None,
        shutdown: false,
        dropped_stale_partials: 0,
    };
    for queued in std::iter::once(first).chain(rest) {
        push_job(&mut batch, queued);
        if batch.shutdown {
            break;
        }
    }
    batch
}

#[cfg(test)]
pub(super) struct Batch {
    pub finals: Vec<TranslationJob>,
    pub partial: Option<TranslationJob>,
    pub shutdown: bool,
}

#[cfg(test)]
pub(super) fn collect_ready(
    first: TranslationJob,
    rest: impl Iterator<Item = TranslationJob>,
) -> Batch {
    let now = Instant::now();
    let queued = collect_ready_queued(
        QueuedJob {
            job: first,
            enqueued_at: now,
        },
        rest.map(|job| QueuedJob {
            job,
            enqueued_at: now,
        }),
    );
    Batch {
        finals: queued.finals.into_iter().map(|item| item.job).collect(),
        partial: queued.partial.map(|item| item.job),
        shutdown: queued.shutdown,
    }
}

enum JobSink {
    Scheduled(SyncSender<QueuedJob>),
    #[cfg(test)]
    Raw(SyncSender<TranslationJob>),
}

pub struct TranslationQueue {
    jobs: JobSink,
    updates: Receiver<TranslationUpdate>,
    worker: Option<JoinHandle<()>>,
    shutdown_flag: Arc<AtomicBool>,
    metrics: Arc<TranslationMetrics>,
}

fn execute_final_chunk(
    provider: &mut impl TranslationProvider,
    chunk: Vec<QueuedJob>,
    options: TranslationDecodeOptions,
    updates: &SyncSender<TranslationUpdate>,
    metrics: &TranslationMetrics,
) {
    let mut requests = Vec::with_capacity(chunk.len());
    let mut queue_wait_ms = 0u64;
    for queued in chunk {
        if let TranslationJob::Final {
            segment_id,
            text,
            pair,
        } = queued.job
        {
            queue_wait_ms += queued.enqueued_at.elapsed().as_millis() as u64;
            requests.push(TranslationRequest {
                segment_id,
                pair,
                text,
            });
        }
    }
    if requests.is_empty() {
        return;
    }

    metrics
        .total_queue_wait_ms
        .fetch_add(queue_wait_ms, Ordering::Relaxed);

    let started = Instant::now();
    let results = provider.translate_batch_with_options(&requests, options);
    let elapsed_ms = started.elapsed().as_millis() as u64;

    metrics.batches_executed.fetch_add(1, Ordering::Relaxed);
    metrics
        .total_batched_items
        .fetch_add(requests.len() as u64, Ordering::Relaxed);
    metrics
        .total_inference_ms
        .fetch_add(elapsed_ms, Ordering::Relaxed);

    let mut results = results.into_iter();
    for request in requests {
        let segment_id = request.segment_id;
        match results.next() {
            Some(Ok(result)) => {
                metrics.completed_finals.fetch_add(1, Ordering::Relaxed);
                let _ = updates.send(TranslationUpdate::Final { segment_id, result });
            }
            Some(Err(err)) => {
                metrics.failed_finals.fetch_add(1, Ordering::Relaxed);
                let _ = updates.send(TranslationUpdate::Failed {
                    segment_id: Some(segment_id),
                    message: err.to_string(),
                });
            }
            None => {
                metrics.failed_finals.fetch_add(1, Ordering::Relaxed);
                let _ = updates.send(TranslationUpdate::Failed {
                    segment_id: Some(segment_id),
                    message: "translation backend returned no result".into(),
                });
            }
        }
    }
}

fn execute_partial(
    provider: &mut impl TranslationProvider,
    queued: QueuedJob,
    options: TranslationDecodeOptions,
    updates: &SyncSender<TranslationUpdate>,
    metrics: &TranslationMetrics,
) {
    let TranslationJob::Partial { token, text, pair } = queued.job else {
        return;
    };
    let source = text.clone();
    let request = TranslationRequest {
        segment_id: token as i64,
        pair,
        text,
    };
    let started = Instant::now();
    let mut results =
        provider.translate_batch_with_options(std::slice::from_ref(&request), options);
    let elapsed_ms = started.elapsed().as_millis() as u64;
    metrics
        .total_inference_ms
        .fetch_add(elapsed_ms, Ordering::Relaxed);

    match results.drain(..).next() {
        Some(Ok(result)) => {
            if updates
                .try_send(TranslationUpdate::Partial {
                    token,
                    source,
                    result,
                })
                .is_ok()
            {
                metrics.completed_partials.fetch_add(1, Ordering::Relaxed);
            }
        }
        Some(Err(err)) => {
            let _ = updates.try_send(TranslationUpdate::Failed {
                segment_id: None,
                message: err.to_string(),
            });
        }
        None => {
            let _ = updates.try_send(TranslationUpdate::Failed {
                segment_id: None,
                message: "translation backend returned no result".into(),
            });
        }
    }
}

impl TranslationQueue {
    pub fn new<P>(provider: P) -> Self
    where
        P: TranslationProvider + Send + 'static,
    {
        Self::new_with_config(provider, TranslationSchedulerConfig::default())
    }

    pub fn new_with_config<P>(mut provider: P, config: TranslationSchedulerConfig) -> Self
    where
        P: TranslationProvider + Send + 'static,
    {
        let (jobs, incoming) = mpsc::sync_channel::<QueuedJob>(TRANSLATION_QUEUE_CAPACITY);
        let (updates_tx, updates) = mpsc::sync_channel(TRANSLATION_UPDATES_CAPACITY);
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let metrics = Arc::new(TranslationMetrics::default());

        let worker_shutdown = shutdown_flag.clone();
        let worker_metrics = metrics.clone();
        let max_batch_size = config.max_batch_size.max(1);
        let max_batch_wait = Duration::from_millis(config.max_batch_wait_ms);

        let worker = thread::spawn(move || {
            let mut active_partial = 0u64;
            while let Ok(first) = incoming.recv() {
                let mut batch = collect_ready_queued(first, incoming.try_iter());

                if !batch.shutdown
                    && !worker_shutdown.load(Ordering::Acquire)
                    && !batch.finals.is_empty()
                    && batch.finals.len() < max_batch_size
                    && !max_batch_wait.is_zero()
                {
                    let deadline = Instant::now() + max_batch_wait;
                    while batch.finals.len() < max_batch_size
                        && !batch.shutdown
                        && !worker_shutdown.load(Ordering::Acquire)
                    {
                        let Some(remaining) = deadline.checked_duration_since(Instant::now())
                        else {
                            break;
                        };
                        if remaining.is_zero() {
                            break;
                        }
                        match incoming.recv_timeout(remaining) {
                            Ok(queued) => push_job(&mut batch, queued),
                            Err(mpsc::RecvTimeoutError::Timeout) => break,
                            Err(mpsc::RecvTimeoutError::Disconnected) => {
                                batch.shutdown = true;
                                break;
                            }
                        }
                    }
                }

                if batch.dropped_stale_partials > 0 {
                    worker_metrics
                        .dropped_stale_partials
                        .fetch_add(batch.dropped_stale_partials, Ordering::Relaxed);
                }

                let mut finals = batch.finals.into_iter();
                loop {
                    let chunk: Vec<QueuedJob> = finals.by_ref().take(max_batch_size).collect();
                    if chunk.is_empty() {
                        break;
                    }
                    execute_final_chunk(
                        &mut provider,
                        chunk,
                        config.final_options,
                        &updates_tx,
                        &worker_metrics,
                    );
                }

                if !batch.shutdown
                    && !worker_shutdown.load(Ordering::Acquire)
                    && let Some(partial) = batch.partial
                    && let TranslationJob::Partial { token, .. } = &partial.job
                {
                    if *token > active_partial {
                        active_partial = *token;
                        execute_partial(
                            &mut provider,
                            partial,
                            config.preview_options,
                            &updates_tx,
                            &worker_metrics,
                        );
                    } else {
                        worker_metrics
                            .dropped_stale_partials
                            .fetch_add(1, Ordering::Relaxed);
                    }
                }

                if batch.shutdown || worker_shutdown.load(Ordering::Acquire) {
                    // Drain any already-queued finals before exiting; skip partials and shutdown sentinels.
                    let mut remaining = incoming
                        .try_iter()
                        .filter(|queued| matches!(queued.job, TranslationJob::Final { .. }));
                    loop {
                        let chunk: Vec<QueuedJob> =
                            remaining.by_ref().take(max_batch_size).collect();
                        if chunk.is_empty() {
                            break;
                        }
                        execute_final_chunk(
                            &mut provider,
                            chunk,
                            config.final_options,
                            &updates_tx,
                            &worker_metrics,
                        );
                    }
                    break;
                }
            }
        });

        Self {
            jobs: JobSink::Scheduled(jobs),
            updates,
            worker: Some(worker),
            shutdown_flag,
            metrics,
        }
    }

    pub fn submit(&self, job: TranslationJob) -> Result<(), TrySendError<TranslationJob>> {
        let is_final = matches!(job, TranslationJob::Final { .. });
        let is_partial = matches!(job, TranslationJob::Partial { .. });

        let res = match &self.jobs {
            JobSink::Scheduled(tx) => tx
                .try_send(QueuedJob {
                    job,
                    enqueued_at: Instant::now(),
                })
                .map_err(|err| match err {
                    TrySendError::Full(queued) => TrySendError::Full(queued.job),
                    TrySendError::Disconnected(queued) => TrySendError::Disconnected(queued.job),
                }),
            #[cfg(test)]
            JobSink::Raw(tx) => tx.try_send(job),
        };

        match &res {
            Ok(()) => {
                if is_final {
                    self.metrics
                        .submitted_finals
                        .fetch_add(1, Ordering::Relaxed);
                } else if is_partial {
                    self.metrics
                        .submitted_partials
                        .fetch_add(1, Ordering::Relaxed);
                }
            }
            Err(TrySendError::Full(_)) => {
                if is_final {
                    self.metrics
                        .queue_saturations
                        .fetch_add(1, Ordering::Relaxed);
                }
            }
            Err(TrySendError::Disconnected(_)) => {
                if is_final {
                    self.metrics.dropped_finals.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        res
    }

    pub fn record_retried_final(&self) {
        self.metrics.retried_finals.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_dropped_final(&self) {
        self.metrics.dropped_finals.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn has_worker(&self) -> bool {
        self.worker.is_some()
    }

    pub fn updates(&self) -> &Receiver<TranslationUpdate> {
        &self.updates
    }

    pub fn metrics(&self) -> TranslationMetricsSnapshot {
        self.metrics.snapshot()
    }

    pub fn shutdown(&mut self) {
        self.shutdown_flag.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            match &self.jobs {
                JobSink::Scheduled(tx) => {
                    let _ = tx.try_send(QueuedJob {
                        job: TranslationJob::Shutdown,
                        enqueued_at: Instant::now(),
                    });
                }
                #[cfg(test)]
                JobSink::Raw(_) => {}
            }
            let _ = worker.join();
        }
    }

    #[cfg(test)]
    pub(crate) fn test_channel() -> (
        Self,
        SyncSender<TranslationUpdate>,
        Receiver<TranslationJob>,
    ) {
        let (jobs_tx, jobs_rx) = mpsc::sync_channel(TRANSLATION_QUEUE_CAPACITY);
        let (updates_tx, updates_rx) = mpsc::sync_channel(TRANSLATION_UPDATES_CAPACITY);
        let queue = Self {
            jobs: JobSink::Raw(jobs_tx),
            updates: updates_rx,
            worker: None,
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            metrics: Arc::new(TranslationMetrics::default()),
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
    use std::path::PathBuf;
    use std::sync::{Condvar, Mutex};

    use super::*;
    use crate::translation::{
        LanguagePair, TranslationError, TranslationModelMetadata, TranslationResult,
    };

    fn test_metadata() -> TranslationModelMetadata {
        TranslationModelMetadata {
            id: "mock-mt".into(),
            pair: LanguagePair::new("en", "id"),
            size_bytes: 1024,
            license: "MIT".into(),
            local_path: PathBuf::from("/tmp/mock-mt"),
        }
    }

    type RecordedCalls = Arc<Mutex<Vec<(Vec<i64>, TranslationDecodeOptions)>>>;

    struct RecordingProvider {
        metadata: TranslationModelMetadata,
        calls: RecordedCalls,
    }

    impl TranslationProvider for RecordingProvider {
        fn metadata(&self) -> &TranslationModelMetadata {
            &self.metadata
        }

        fn translate(
            &mut self,
            request: &TranslationRequest,
        ) -> Result<TranslationResult, TranslationError> {
            Ok(TranslationResult {
                segment_id: request.segment_id,
                pair: request.pair.clone(),
                text: format!("id:{}", request.text),
                model_id: self.metadata.id.clone(),
                confidence: None,
            })
        }

        fn translate_batch_with_options(
            &mut self,
            requests: &[TranslationRequest],
            options: TranslationDecodeOptions,
        ) -> Vec<Result<TranslationResult, TranslationError>> {
            self.calls
                .lock()
                .unwrap()
                .push((requests.iter().map(|r| r.segment_id).collect(), options));
            requests.iter().map(|r| self.translate(r)).collect()
        }
    }

    #[test]
    fn dynamic_batching_coalesces_concurrent_finals_into_single_provider_batch() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let provider = RecordingProvider {
            metadata: test_metadata(),
            calls: calls.clone(),
        };
        let config = TranslationSchedulerConfig {
            max_batch_size: 4,
            max_batch_wait_ms: 120,
            ..TranslationSchedulerConfig::default()
        };
        let mut queue = TranslationQueue::new_with_config(provider, config);
        let pair = LanguagePair::new("en", "id");

        for (id, text) in [(10, "first"), (20, "second"), (30, "third")] {
            queue
                .submit(TranslationJob::Final {
                    segment_id: id,
                    text: text.into(),
                    pair: pair.clone(),
                })
                .unwrap();
        }

        let mut got = Vec::new();
        for _ in 0..3 {
            match queue
                .updates()
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
            {
                TranslationUpdate::Final { segment_id, result } => {
                    got.push((segment_id, result.text));
                }
                other => panic!("unexpected update: {other:?}"),
            }
        }
        assert_eq!(
            got,
            vec![
                (10, "id:first".to_owned()),
                (20, "id:second".to_owned()),
                (30, "id:third".to_owned()),
            ]
        );

        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].0, vec![10, 20, 30]);
        drop(recorded);

        let metrics = queue.metrics();
        assert_eq!(metrics.batches_executed, 1);
        assert_eq!(metrics.total_batched_items, 3);
        assert_eq!(metrics.submitted_finals, 3);
        assert_eq!(metrics.completed_finals, 3);
        assert_eq!(metrics.failed_finals, 0);
        queue.shutdown();
    }

    #[test]
    fn finals_use_final_decode_options_and_partials_use_preview_options() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let provider = RecordingProvider {
            metadata: test_metadata(),
            calls: calls.clone(),
        };
        let final_options = TranslationDecodeOptions {
            beam_size: 4,
            no_repeat_ngram_size: 3,
            repetition_penalty: 1.1,
        };
        let preview_options = TranslationDecodeOptions {
            beam_size: 1,
            no_repeat_ngram_size: 0,
            repetition_penalty: 1.0,
        };
        let config = TranslationSchedulerConfig {
            max_batch_size: 2,
            max_batch_wait_ms: 0,
            final_options,
            preview_options,
        };
        let mut queue = TranslationQueue::new_with_config(provider, config);
        let pair = LanguagePair::new("en", "id");

        queue
            .submit(TranslationJob::Final {
                segment_id: 1,
                text: "hello".into(),
                pair: pair.clone(),
            })
            .unwrap();
        assert!(matches!(
            queue.updates().recv_timeout(Duration::from_secs(2)),
            Ok(TranslationUpdate::Final { segment_id: 1, .. })
        ));

        queue
            .submit(TranslationJob::Partial {
                token: 7,
                text: "hi".into(),
                pair,
            })
            .unwrap();
        assert!(matches!(
            queue.updates().recv_timeout(Duration::from_secs(2)),
            Ok(TranslationUpdate::Partial { token: 7, .. })
        ));

        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0].1, final_options);
        assert_eq!(recorded[1].1, preview_options);
        drop(recorded);
        queue.shutdown();
    }

    #[test]
    fn shutdown_does_not_block_even_when_job_queue_is_full() {
        struct GatedProvider {
            metadata: TranslationModelMetadata,
            started_tx: Option<mpsc::Sender<()>>,
            gate: Arc<(Mutex<bool>, Condvar)>,
        }

        impl TranslationProvider for GatedProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                &self.metadata
            }

            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                if let Some(tx) = self.started_tx.take() {
                    let _ = tx.send(());
                    let (lock, cvar) = &*self.gate;
                    let mut open = lock.lock().unwrap();
                    while !*open {
                        open = cvar.wait(open).unwrap();
                    }
                }
                Ok(TranslationResult {
                    segment_id: request.segment_id,
                    pair: request.pair.clone(),
                    text: request.text.clone(),
                    model_id: self.metadata.id.clone(),
                    confidence: None,
                })
            }
        }

        let (started_tx, started_rx) = mpsc::channel();
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let provider = GatedProvider {
            metadata: test_metadata(),
            started_tx: Some(started_tx),
            gate: gate.clone(),
        };
        let config = TranslationSchedulerConfig {
            max_batch_size: 1,
            max_batch_wait_ms: 0,
            ..TranslationSchedulerConfig::default()
        };
        let mut queue = TranslationQueue::new_with_config(provider, config);
        let pair = LanguagePair::new("en", "id");

        queue
            .submit(TranslationJob::Final {
                segment_id: 0,
                text: "blocking".into(),
                pair: pair.clone(),
            })
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        for i in 1..=TRANSLATION_QUEUE_CAPACITY {
            queue
                .submit(TranslationJob::Final {
                    segment_id: i as i64,
                    text: format!("queued-{i}"),
                    pair: pair.clone(),
                })
                .unwrap();
        }
        assert!(matches!(
            queue.submit(TranslationJob::Final {
                segment_id: 99,
                text: "overflow".into(),
                pair,
            }),
            Err(TrySendError::Full(_))
        ));
        assert_eq!(queue.metrics().queue_saturations, 1);
        assert_eq!(queue.metrics().dropped_finals, 0);

        let (done_tx, done_rx) = mpsc::channel();
        let shutdown_thread = thread::spawn(move || {
            queue.shutdown();
            let _ = done_tx.send(());
        });

        thread::sleep(Duration::from_millis(20));
        {
            let (lock, cvar) = &*gate;
            let mut open = lock.lock().unwrap();
            *open = true;
            cvar.notify_all();
        }

        done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("shutdown hung with full job queue");
        shutdown_thread.join().unwrap();
    }

    #[test]
    fn updates_channel_is_bounded() {
        assert_eq!(TRANSLATION_UPDATES_CAPACITY, 64);

        struct NotifyProvider {
            metadata: TranslationModelMetadata,
            done_tx: mpsc::Sender<TranslationRequest>,
        }

        impl TranslationProvider for NotifyProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                &self.metadata
            }

            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                let res = TranslationResult {
                    segment_id: request.segment_id,
                    pair: request.pair.clone(),
                    text: request.text.clone(),
                    model_id: self.metadata.id.clone(),
                    confidence: None,
                };
                let _ = self.done_tx.send(request.clone());
                Ok(res)
            }
        }

        let (done_tx, done_rx) = mpsc::channel();
        let provider = NotifyProvider {
            metadata: test_metadata(),
            done_tx,
        };
        let config = TranslationSchedulerConfig {
            max_batch_size: 1,
            max_batch_wait_ms: 0,
            ..TranslationSchedulerConfig::default()
        };
        let mut queue = TranslationQueue::new_with_config(provider, config);
        let pair = LanguagePair::new("en", "id");

        for i in 0..TRANSLATION_UPDATES_CAPACITY {
            queue
                .submit(TranslationJob::Final {
                    segment_id: i as i64,
                    text: format!("f-{i}"),
                    pair: pair.clone(),
                })
                .unwrap();
            done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        }

        // Updates channel is full; previews must be dropped via try_send without stalling.
        queue
            .submit(TranslationJob::Partial {
                token: 1,
                text: "p-1".into(),
                pair: pair.clone(),
            })
            .unwrap();
        let first = done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(first.text, "p-1");

        queue
            .submit(TranslationJob::Partial {
                token: 2,
                text: "p-2".into(),
                pair,
            })
            .unwrap();
        let second = done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(second.text, "p-2");

        let mut drained = 0usize;
        while queue.updates().try_recv().is_ok() {
            drained += 1;
        }
        assert_eq!(drained, TRANSLATION_UPDATES_CAPACITY);
        queue.shutdown();
    }

    #[test]
    fn metrics_track_finals_partials_and_stale_drops() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let provider = RecordingProvider {
            metadata: test_metadata(),
            calls,
        };
        let config = TranslationSchedulerConfig {
            max_batch_size: 4,
            max_batch_wait_ms: 0,
            ..TranslationSchedulerConfig::default()
        };
        let mut queue = TranslationQueue::new_with_config(provider, config);
        let pair = LanguagePair::new("en", "id");

        queue
            .submit(TranslationJob::Final {
                segment_id: 1,
                text: "ok".into(),
                pair: pair.clone(),
            })
            .unwrap();
        assert!(matches!(
            queue.updates().recv_timeout(Duration::from_secs(2)),
            Ok(TranslationUpdate::Final { segment_id: 1, .. })
        ));

        queue
            .submit(TranslationJob::Partial {
                token: 10,
                text: "newer".into(),
                pair: pair.clone(),
            })
            .unwrap();
        assert!(matches!(
            queue.updates().recv_timeout(Duration::from_secs(2)),
            Ok(TranslationUpdate::Partial { token: 10, .. })
        ));

        queue
            .submit(TranslationJob::Partial {
                token: 9,
                text: "stale".into(),
                pair: pair.clone(),
            })
            .unwrap();
        queue
            .submit(TranslationJob::Partial {
                token: 11,
                text: "newest".into(),
                pair,
            })
            .unwrap();
        assert!(matches!(
            queue.updates().recv_timeout(Duration::from_secs(2)),
            Ok(TranslationUpdate::Partial { token: 11, .. })
        ));
        queue.shutdown();

        let metrics = queue.metrics();
        assert_eq!(metrics.submitted_finals, 1);
        assert_eq!(metrics.completed_finals, 1);
        assert_eq!(metrics.failed_finals, 0);
        assert_eq!(metrics.dropped_finals, 0);
        assert_eq!(metrics.submitted_partials, 3);
        assert_eq!(metrics.completed_partials, 2);
        assert_eq!(metrics.dropped_stale_partials, 1);
        assert_eq!(metrics.batches_executed, 1);
        assert_eq!(metrics.total_batched_items, 1);
    }

    #[test]
    fn worker_shutdown_drains_already_queued_finals() {
        struct GatedProvider {
            metadata: TranslationModelMetadata,
            started_tx: Option<mpsc::Sender<()>>,
            gate: Arc<(Mutex<bool>, Condvar)>,
        }

        impl TranslationProvider for GatedProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                &self.metadata
            }

            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                if let Some(tx) = self.started_tx.take() {
                    let _ = tx.send(());
                    let (lock, cvar) = &*self.gate;
                    let mut open = lock.lock().unwrap();
                    while !*open {
                        open = cvar.wait(open).unwrap();
                    }
                }
                Ok(TranslationResult {
                    segment_id: request.segment_id,
                    pair: request.pair.clone(),
                    text: format!("id:{}", request.text),
                    model_id: self.metadata.id.clone(),
                    confidence: None,
                })
            }
        }

        let (started_tx, started_rx) = mpsc::channel();
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let provider = GatedProvider {
            metadata: test_metadata(),
            started_tx: Some(started_tx),
            gate: gate.clone(),
        };
        let config = TranslationSchedulerConfig {
            max_batch_size: 2,
            max_batch_wait_ms: 0,
            ..TranslationSchedulerConfig::default()
        };
        let mut queue = TranslationQueue::new_with_config(provider, config);
        let pair = LanguagePair::new("en", "id");

        queue
            .submit(TranslationJob::Final {
                segment_id: 0,
                text: "seg-0".into(),
                pair: pair.clone(),
            })
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        for i in 1..=6 {
            queue
                .submit(TranslationJob::Final {
                    segment_id: i,
                    text: format!("seg-{i}"),
                    pair: pair.clone(),
                })
                .unwrap();
        }
        queue
            .submit(TranslationJob::Partial {
                token: 1,
                text: "skip-me".into(),
                pair,
            })
            .unwrap();

        let shutdown_flag = queue.shutdown_flag.clone();
        let worker = queue.worker.take().unwrap();
        shutdown_flag.store(true, Ordering::Release);
        if let JobSink::Scheduled(tx) = &queue.jobs {
            let _ = tx.try_send(QueuedJob {
                job: TranslationJob::Shutdown,
                enqueued_at: Instant::now(),
            });
        }
        {
            let (lock, cvar) = &*gate;
            let mut open = lock.lock().unwrap();
            *open = true;
            cvar.notify_all();
        }
        worker.join().unwrap();

        let mut completed = Vec::new();
        while let Ok(update) = queue.updates().try_recv() {
            match update {
                TranslationUpdate::Final { segment_id, result } => {
                    completed.push((segment_id, result.text));
                }
                TranslationUpdate::Partial { .. } => {
                    panic!("partial must be skipped during shutdown drain");
                }
                TranslationUpdate::Failed { message, .. } => {
                    panic!("unexpected failure during shutdown drain: {message}");
                }
            }
        }
        completed.sort_by_key(|(id, _)| *id);
        let expected: Vec<(i64, String)> = (0..=6).map(|i| (i, format!("id:seg-{i}"))).collect();
        assert_eq!(completed, expected);

        let metrics = queue.metrics();
        assert_eq!(metrics.completed_finals, 7);
        assert_eq!(metrics.dropped_finals, 0);
        assert_eq!(metrics.completed_partials, 0);
    }
}
