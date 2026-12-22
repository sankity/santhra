use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::{
    TranslationDecodeOptions, TranslationJob, TranslationProvider, TranslationRequest,
    TranslationUpdate,
};

pub const TRANSLATION_QUEUE_CAPACITY: usize = 16;
pub const TRANSLATION_UPDATES_CAPACITY: usize = 64;
pub const DEFAULT_MAX_BATCH_SIZE: usize = 4;
pub const DEFAULT_MAX_BATCH_WAIT_MS: u64 = 25;
const PARTIAL_HEADROOM_SLOTS: usize = 4;
const LATENCY_RING_CAPACITY: usize = 128;
const SHUTDOWN_UPDATE_RETRY_WINDOW: Duration = Duration::from_millis(50);
const SHUTDOWN_UPDATE_RETRY_STEP: Duration = Duration::from_millis(2);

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
    pub deferred_enqueued_finals: u64,
    pub deferred_queue_depth: u64,
    pub peak_deferred_queue_depth: u64,
    pub submitted_partials: u64,
    pub completed_partials: u64,
    pub dropped_stale_partials: u64,
    pub batches_executed: u64,
    pub total_batched_items: u64,
    pub batch_size_histogram: [u64; 5],
    pub total_inference_ms: u64,
    pub total_queue_wait_ms: u64,
    pub queue_wait_p50_ms: u64,
    pub queue_wait_p95_ms: u64,
    pub inference_p50_ms: u64,
    pub inference_p95_ms: u64,
    pub e2e_p50_ms: u64,
    pub e2e_p95_ms: u64,
}

struct LatencyRing {
    samples: [u64; LATENCY_RING_CAPACITY],
    len: usize,
    cursor: usize,
}

impl Default for LatencyRing {
    fn default() -> Self {
        Self {
            samples: [0; LATENCY_RING_CAPACITY],
            len: 0,
            cursor: 0,
        }
    }
}

impl LatencyRing {
    fn push(&mut self, value: u64) {
        self.samples[self.cursor] = value;
        self.cursor = (self.cursor + 1) % LATENCY_RING_CAPACITY;
        if self.len < LATENCY_RING_CAPACITY {
            self.len += 1;
        }
    }

    fn percentiles(&self) -> (u64, u64) {
        if self.len == 0 {
            return (0, 0);
        }
        let mut buf = [0u64; LATENCY_RING_CAPACITY];
        buf[..self.len].copy_from_slice(&self.samples[..self.len]);
        let slice = &mut buf[..self.len];
        slice.sort_unstable();
        let p50_idx = (self.len * 50).div_ceil(100).saturating_sub(1);
        let p95_idx = (self.len * 95).div_ceil(100).saturating_sub(1);
        (slice[p50_idx], slice[p95_idx])
    }
}

#[derive(Default)]
struct LatencyStats {
    queue_wait: LatencyRing,
    inference: LatencyRing,
    e2e: LatencyRing,
}

#[derive(Default)]
struct TranslationMetrics {
    submitted_finals: AtomicU64,
    completed_finals: AtomicU64,
    failed_finals: AtomicU64,
    dropped_finals: AtomicU64,
    queue_saturations: AtomicU64,
    retried_finals: AtomicU64,
    deferred_enqueued_finals: AtomicU64,
    deferred_queue_depth: AtomicU64,
    peak_deferred_queue_depth: AtomicU64,
    submitted_partials: AtomicU64,
    completed_partials: AtomicU64,
    dropped_stale_partials: AtomicU64,
    batches_executed: AtomicU64,
    total_batched_items: AtomicU64,
    batch_size_histogram: [AtomicU64; 5],
    total_inference_ms: AtomicU64,
    total_queue_wait_ms: AtomicU64,
    latency: Mutex<LatencyStats>,
}

impl TranslationMetrics {
    fn snapshot(&self) -> TranslationMetricsSnapshot {
        let (
            queue_wait_p50_ms,
            queue_wait_p95_ms,
            inference_p50_ms,
            inference_p95_ms,
            e2e_p50_ms,
            e2e_p95_ms,
        ) = match self.latency.lock() {
            Ok(latency) => {
                let (qw50, qw95) = latency.queue_wait.percentiles();
                let (inf50, inf95) = latency.inference.percentiles();
                let (e2e50, e2e95) = latency.e2e.percentiles();
                (qw50, qw95, inf50, inf95, e2e50, e2e95)
            }
            Err(_) => (0, 0, 0, 0, 0, 0),
        };
        TranslationMetricsSnapshot {
            submitted_finals: self.submitted_finals.load(Ordering::Relaxed),
            completed_finals: self.completed_finals.load(Ordering::Relaxed),
            failed_finals: self.failed_finals.load(Ordering::Relaxed),
            dropped_finals: self.dropped_finals.load(Ordering::Relaxed),
            queue_saturations: self.queue_saturations.load(Ordering::Relaxed),
            retried_finals: self.retried_finals.load(Ordering::Relaxed),
            deferred_enqueued_finals: self.deferred_enqueued_finals.load(Ordering::Relaxed),
            deferred_queue_depth: self.deferred_queue_depth.load(Ordering::Relaxed),
            peak_deferred_queue_depth: self.peak_deferred_queue_depth.load(Ordering::Relaxed),
            submitted_partials: self.submitted_partials.load(Ordering::Relaxed),
            completed_partials: self.completed_partials.load(Ordering::Relaxed),
            dropped_stale_partials: self.dropped_stale_partials.load(Ordering::Relaxed),
            batches_executed: self.batches_executed.load(Ordering::Relaxed),
            total_batched_items: self.total_batched_items.load(Ordering::Relaxed),
            batch_size_histogram: std::array::from_fn(|i| {
                self.batch_size_histogram[i].load(Ordering::Relaxed)
            }),
            total_inference_ms: self.total_inference_ms.load(Ordering::Relaxed),
            total_queue_wait_ms: self.total_queue_wait_ms.load(Ordering::Relaxed),
            queue_wait_p50_ms,
            queue_wait_p95_ms,
            inference_p50_ms,
            inference_p95_ms,
            e2e_p50_ms,
            e2e_p95_ms,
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
    queued_jobs: Arc<AtomicUsize>,
    metrics: Arc<TranslationMetrics>,
}

fn send_final_update(
    updates: &SyncSender<TranslationUpdate>,
    mut update: TranslationUpdate,
    non_blocking: bool,
) -> bool {
    if !non_blocking {
        return updates.send(update).is_ok();
    }
    let deadline = Instant::now() + SHUTDOWN_UPDATE_RETRY_WINDOW;
    loop {
        match updates.try_send(update) {
            Ok(()) => return true,
            Err(TrySendError::Disconnected(_)) => return false,
            Err(TrySendError::Full(returned)) => {
                if Instant::now() >= deadline {
                    return false;
                }
                update = returned;
                thread::sleep(SHUTDOWN_UPDATE_RETRY_STEP);
            }
        }
    }
}

fn execute_final_chunk(
    provider: &mut impl TranslationProvider,
    chunk: Vec<QueuedJob>,
    options: TranslationDecodeOptions,
    updates: &SyncSender<TranslationUpdate>,
    metrics: &TranslationMetrics,
    non_blocking_updates: bool,
    shutdown_flag: &AtomicBool,
) -> bool {
    let mut requests = Vec::with_capacity(chunk.len());
    let mut enqueued_times = Vec::with_capacity(chunk.len());
    let mut wait_samples = Vec::with_capacity(chunk.len());
    let mut queue_wait_ms = 0u64;
    for queued in chunk {
        if let TranslationJob::Final {
            segment_id,
            text,
            pair,
        } = queued.job
        {
            let wait = queued.enqueued_at.elapsed().as_millis() as u64;
            queue_wait_ms += wait;
            wait_samples.push(wait);
            enqueued_times.push(queued.enqueued_at);
            requests.push(TranslationRequest {
                segment_id,
                pair,
                text,
            });
        }
    }
    if requests.is_empty() {
        return true;
    }

    metrics
        .total_queue_wait_ms
        .fetch_add(queue_wait_ms, Ordering::Relaxed);

    let started = Instant::now();
    let results = provider.translate_batch_with_options(&requests, options);
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let e2e_done = Instant::now();

    metrics.batches_executed.fetch_add(1, Ordering::Relaxed);
    metrics
        .total_batched_items
        .fetch_add(requests.len() as u64, Ordering::Relaxed);
    metrics
        .total_inference_ms
        .fetch_add(elapsed_ms, Ordering::Relaxed);
    metrics.batch_size_histogram[requests.len().saturating_sub(1).min(4)]
        .fetch_add(1, Ordering::Relaxed);
    if let Ok(mut latency) = metrics.latency.lock() {
        latency.inference.push(elapsed_ms);
        for wait in wait_samples {
            latency.queue_wait.push(wait);
        }
        for enqueued_at in enqueued_times {
            let e2e = e2e_done.saturating_duration_since(enqueued_at).as_millis() as u64;
            latency.e2e.push(e2e);
        }
    }

    let total_requests = requests.len();
    let mut results = results.into_iter();
    for (idx, request) in requests.into_iter().enumerate() {
        let segment_id = request.segment_id;
        let non_blocking = non_blocking_updates || shutdown_flag.load(Ordering::Acquire);
        let (update, ok) = match results.next() {
            Some(Ok(result)) => (TranslationUpdate::Final { segment_id, result }, true),
            Some(Err(err)) => (
                TranslationUpdate::Failed {
                    segment_id: Some(segment_id),
                    message: err.to_string(),
                },
                false,
            ),
            None => (
                TranslationUpdate::Failed {
                    segment_id: Some(segment_id),
                    message: "translation backend returned no result".into(),
                },
                false,
            ),
        };
        if !send_final_update(updates, update, non_blocking) && non_blocking {
            metrics
                .dropped_finals
                .fetch_add((total_requests - idx) as u64, Ordering::Relaxed);
            return false;
        }
        if ok {
            metrics.completed_finals.fetch_add(1, Ordering::Relaxed);
        } else {
            metrics.failed_finals.fetch_add(1, Ordering::Relaxed);
        }
    }
    true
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
        let queued_jobs = Arc::new(AtomicUsize::new(0));
        let metrics = Arc::new(TranslationMetrics::default());

        let worker_shutdown = shutdown_flag.clone();
        let worker_queued_jobs = queued_jobs.clone();
        let worker_metrics = metrics.clone();
        let max_batch_size = config.max_batch_size.max(1);
        let max_batch_wait = Duration::from_millis(config.max_batch_wait_ms);

        let worker = thread::spawn(move || {
            let mut active_partial = 0u64;
            let mut pending_next: VecDeque<QueuedJob> = VecDeque::new();
            loop {
                let first = match pending_next.pop_front() {
                    Some(queued) => queued,
                    None => match incoming.recv() {
                        Ok(queued) => {
                            worker_queued_jobs.fetch_sub(1, Ordering::Relaxed);
                            queued
                        }
                        Err(_) => break,
                    },
                };
                let mut batch = collect_ready_queued(first, std::iter::empty());
                while !batch.shutdown {
                    let Some(queued) = pending_next.pop_front() else {
                        break;
                    };
                    push_job(&mut batch, queued);
                }
                if !batch.shutdown {
                    for queued in incoming.try_iter() {
                        worker_queued_jobs.fetch_sub(1, Ordering::Relaxed);
                        push_job(&mut batch, queued);
                        if batch.shutdown {
                            break;
                        }
                    }
                }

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
                            Ok(queued) => {
                                worker_queued_jobs.fetch_sub(1, Ordering::Relaxed);
                                push_job(&mut batch, queued);
                            }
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

                let had_finals = !batch.finals.is_empty();
                let mut updates_blocked = false;
                let mut finals = batch.finals.into_iter();
                loop {
                    let chunk: Vec<QueuedJob> = finals.by_ref().take(max_batch_size).collect();
                    if chunk.is_empty() {
                        break;
                    }
                    if !execute_final_chunk(
                        &mut provider,
                        chunk,
                        config.final_options,
                        &updates_tx,
                        &worker_metrics,
                        batch.shutdown,
                        &worker_shutdown,
                    ) {
                        updates_blocked = true;
                        break;
                    }
                }

                if !updates_blocked
                    && !batch.shutdown
                    && !worker_shutdown.load(Ordering::Acquire)
                    && let Some(partial) = batch.partial
                {
                    let mut preempted = false;
                    if had_finals {
                        let old_token = match &partial.job {
                            TranslationJob::Partial { token, .. } => *token,
                            _ => 0,
                        };
                        for queued in incoming.try_iter() {
                            worker_queued_jobs.fetch_sub(1, Ordering::Relaxed);
                            pending_next.push_back(queued);
                        }
                        if pending_next.iter().any(|queued| {
                            matches!(
                                queued.job,
                                TranslationJob::Final { .. } | TranslationJob::Shutdown
                            ) || matches!(
                                queued.job,
                                TranslationJob::Partial { token, .. } if token > old_token
                            )
                        }) {
                            worker_metrics
                                .dropped_stale_partials
                                .fetch_add(1, Ordering::Relaxed);
                            preempted = true;
                        }
                    }
                    if !preempted && let TranslationJob::Partial { token, .. } = &partial.job {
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
                }

                if batch.shutdown || worker_shutdown.load(Ordering::Acquire) {
                    if updates_blocked {
                        let undelivered = finals
                            .chain(pending_next.drain(..))
                            .chain(incoming.try_iter().inspect(|_| {
                                worker_queued_jobs.fetch_sub(1, Ordering::Relaxed);
                            }))
                            .filter(|queued| matches!(queued.job, TranslationJob::Final { .. }))
                            .count() as u64;
                        if undelivered > 0 {
                            worker_metrics
                                .dropped_finals
                                .fetch_add(undelivered, Ordering::Relaxed);
                        }
                    } else {
                        // Drain any already-queued finals before exiting; skip partials and shutdown sentinels.
                        let mut remaining = pending_next
                            .drain(..)
                            .chain(incoming.try_iter().inspect(|_| {
                                worker_queued_jobs.fetch_sub(1, Ordering::Relaxed);
                            }))
                            .filter(|queued| matches!(queued.job, TranslationJob::Final { .. }));
                        loop {
                            let chunk: Vec<QueuedJob> =
                                remaining.by_ref().take(max_batch_size).collect();
                            if chunk.is_empty() {
                                break;
                            }
                            if !execute_final_chunk(
                                &mut provider,
                                chunk,
                                config.final_options,
                                &updates_tx,
                                &worker_metrics,
                                true,
                                &worker_shutdown,
                            ) {
                                let undelivered = remaining.count() as u64;
                                if undelivered > 0 {
                                    worker_metrics
                                        .dropped_finals
                                        .fetch_add(undelivered, Ordering::Relaxed);
                                }
                                break;
                            }
                        }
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
            queued_jobs,
            metrics,
        }
    }

    pub fn submit(&self, job: TranslationJob) -> Result<(), TrySendError<TranslationJob>> {
        let is_final = matches!(job, TranslationJob::Final { .. });
        let is_partial = matches!(job, TranslationJob::Partial { .. });
        let scheduled = matches!(&self.jobs, JobSink::Scheduled(_));

        // Reserve slot count before try_send so worker pops never underflow and previews never enter the last 4 slots.
        if scheduled {
            if is_partial {
                let mut cur = self.queued_jobs.load(Ordering::Relaxed);
                loop {
                    if cur >= TRANSLATION_QUEUE_CAPACITY - PARTIAL_HEADROOM_SLOTS {
                        self.metrics
                            .dropped_stale_partials
                            .fetch_add(1, Ordering::Relaxed);
                        return Err(TrySendError::Full(job));
                    }
                    match self.queued_jobs.compare_exchange_weak(
                        cur,
                        cur + 1,
                        Ordering::Relaxed,
                        Ordering::Relaxed,
                    ) {
                        Ok(_) => break,
                        Err(actual) => cur = actual,
                    }
                }
            } else {
                self.queued_jobs.fetch_add(1, Ordering::Relaxed);
            }
        }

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

        if scheduled && res.is_err() {
            self.queued_jobs.fetch_sub(1, Ordering::Relaxed);
        }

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
                } else if is_partial {
                    self.metrics
                        .dropped_stale_partials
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

    pub fn record_deferred_final(&self, new_depth: usize) {
        let depth = new_depth as u64;
        self.metrics
            .deferred_enqueued_finals
            .fetch_add(1, Ordering::Relaxed);
        self.metrics
            .deferred_queue_depth
            .store(depth, Ordering::Relaxed);
        self.metrics
            .peak_deferred_queue_depth
            .fetch_max(depth, Ordering::Relaxed);
    }

    pub fn set_deferred_depth(&self, depth: usize) {
        self.metrics
            .deferred_queue_depth
            .store(depth as u64, Ordering::Relaxed);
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
                    self.queued_jobs.fetch_add(1, Ordering::Relaxed);
                    if tx
                        .try_send(QueuedJob {
                            job: TranslationJob::Shutdown,
                            enqueued_at: Instant::now(),
                        })
                        .is_err()
                    {
                        self.queued_jobs.fetch_sub(1, Ordering::Relaxed);
                    }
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
            queued_jobs: Arc::new(AtomicUsize::new(0)),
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
            queue.queued_jobs.fetch_add(1, Ordering::Relaxed);
            if tx
                .try_send(QueuedJob {
                    job: TranslationJob::Shutdown,
                    enqueued_at: Instant::now(),
                })
                .is_err()
            {
                queue.queued_jobs.fetch_sub(1, Ordering::Relaxed);
            }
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

    #[test]
    fn partial_traffic_cannot_starve_or_saturate_final_headroom() {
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
            max_batch_size: 1,
            max_batch_wait_ms: 0,
            ..TranslationSchedulerConfig::default()
        };
        let mut queue = TranslationQueue::new_with_config(provider, config);
        let pair = LanguagePair::new("en", "id");

        // Occupy the worker so queued jobs accumulate in the channel.
        queue
            .submit(TranslationJob::Final {
                segment_id: 0,
                text: "blocker".into(),
                pair: pair.clone(),
            })
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let partial_limit = TRANSLATION_QUEUE_CAPACITY - PARTIAL_HEADROOM_SLOTS;
        for i in 1..=partial_limit {
            queue
                .submit(TranslationJob::Partial {
                    token: i as u64,
                    text: format!("p-{i}"),
                    pair: pair.clone(),
                })
                .unwrap();
        }
        for i in 1..=PARTIAL_HEADROOM_SLOTS {
            assert!(matches!(
                queue.submit(TranslationJob::Partial {
                    token: (partial_limit + i) as u64,
                    text: format!("overflow-p-{i}"),
                    pair: pair.clone(),
                }),
                Err(TrySendError::Full(_))
            ));
        }

        // The reserved headroom slots must still accept finals immediately.
        for i in 1..=PARTIAL_HEADROOM_SLOTS {
            queue
                .submit(TranslationJob::Final {
                    segment_id: i as i64,
                    text: format!("f-{i}"),
                    pair: pair.clone(),
                })
                .unwrap();
        }

        let metrics_before = queue.metrics();
        assert_eq!(metrics_before.submitted_partials, partial_limit as u64);
        assert_eq!(
            metrics_before.dropped_stale_partials,
            PARTIAL_HEADROOM_SLOTS as u64
        );
        assert_eq!(metrics_before.queue_saturations, 0);

        {
            let (lock, cvar) = &*gate;
            let mut open = lock.lock().unwrap();
            *open = true;
            cvar.notify_all();
        }
        queue.shutdown();
        let metrics_after = queue.metrics();
        assert_eq!(
            metrics_after.completed_finals,
            1 + PARTIAL_HEADROOM_SLOTS as u64
        );
    }

    #[test]
    fn newly_arrived_final_preempts_queued_partial_after_final_batch() {
        struct BatchPreemptProvider {
            metadata: TranslationModelMetadata,
            blocker_tx: Option<mpsc::Sender<()>>,
            final1_tx: Option<mpsc::Sender<()>>,
            gate_blocker: Arc<(Mutex<bool>, Condvar)>,
            gate_final1: Arc<(Mutex<bool>, Condvar)>,
            order: Arc<Mutex<Vec<String>>>,
        }

        impl TranslationProvider for BatchPreemptProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                &self.metadata
            }

            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                self.order.lock().unwrap().push(request.text.clone());
                if request.text == "blocker"
                    && let Some(tx) = self.blocker_tx.take()
                {
                    let _ = tx.send(());
                    let (lock, cvar) = &*self.gate_blocker;
                    let mut open = lock.lock().unwrap();
                    while !*open {
                        open = cvar.wait(open).unwrap();
                    }
                } else if request.text == "final-1"
                    && let Some(tx) = self.final1_tx.take()
                {
                    let _ = tx.send(());
                    let (lock, cvar) = &*self.gate_final1;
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

        let (blocker_tx, blocker_rx) = mpsc::channel();
        let (final1_tx, final1_rx) = mpsc::channel();
        let gate_blocker = Arc::new((Mutex::new(false), Condvar::new()));
        let gate_final1 = Arc::new((Mutex::new(false), Condvar::new()));
        let order = Arc::new(Mutex::new(Vec::new()));
        let provider = BatchPreemptProvider {
            metadata: test_metadata(),
            blocker_tx: Some(blocker_tx),
            final1_tx: Some(final1_tx),
            gate_blocker: gate_blocker.clone(),
            gate_final1: gate_final1.clone(),
            order: order.clone(),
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
                text: "blocker".into(),
                pair: pair.clone(),
            })
            .unwrap();
        blocker_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        // Coalesced into the next batch: final-1 + partial-1.
        queue
            .submit(TranslationJob::Final {
                segment_id: 1,
                text: "final-1".into(),
                pair: pair.clone(),
            })
            .unwrap();
        queue
            .submit(TranslationJob::Partial {
                token: 1,
                text: "partial-1".into(),
                pair: pair.clone(),
            })
            .unwrap();

        {
            let (lock, cvar) = &*gate_blocker;
            let mut open = lock.lock().unwrap();
            *open = true;
            cvar.notify_all();
        }
        final1_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        // Arrive during final-1 execution: must preempt partial-1.
        queue
            .submit(TranslationJob::Final {
                segment_id: 2,
                text: "final-2".into(),
                pair,
            })
            .unwrap();
        {
            let (lock, cvar) = &*gate_final1;
            let mut open = lock.lock().unwrap();
            *open = true;
            cvar.notify_all();
        }

        let mut got = Vec::new();
        for _ in 0..3 {
            match queue
                .updates()
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
            {
                TranslationUpdate::Final { segment_id, .. } => got.push(segment_id),
                other => {
                    panic!("unexpected update (partial should have been preempted): {other:?}")
                }
            }
        }
        assert_eq!(got, vec![0, 1, 2]);
        assert_eq!(
            *order.lock().unwrap(),
            vec!["blocker", "final-1", "final-2"]
        );
        let metrics = queue.metrics();
        assert_eq!(metrics.completed_partials, 0);
        assert_eq!(metrics.dropped_stale_partials, 1);
        queue.shutdown();
    }

    #[test]
    fn metrics_record_batch_histogram_and_latency_percentiles() {
        struct DelayProvider {
            metadata: TranslationModelMetadata,
            delay: Duration,
        }

        impl TranslationProvider for DelayProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                &self.metadata
            }

            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                std::thread::sleep(self.delay);
                Ok(TranslationResult {
                    segment_id: request.segment_id,
                    pair: request.pair.clone(),
                    text: format!("id:{}", request.text),
                    model_id: self.metadata.id.clone(),
                    confidence: None,
                })
            }
        }

        let config = TranslationSchedulerConfig {
            max_batch_size: 4,
            max_batch_wait_ms: 80,
            ..TranslationSchedulerConfig::default()
        };
        let mut queue = TranslationQueue::new_with_config(
            DelayProvider {
                metadata: test_metadata(),
                delay: Duration::from_millis(5),
            },
            config,
        );
        let pair = LanguagePair::new("en", "id");

        // Submit a batch of 3 finals.
        for i in 0..3 {
            queue
                .submit(TranslationJob::Final {
                    segment_id: i,
                    text: format!("b3-{i}"),
                    pair: pair.clone(),
                })
                .unwrap();
        }
        for _ in 0..3 {
            queue
                .updates()
                .recv_timeout(Duration::from_secs(2))
                .unwrap();
        }

        // Submit a single final.
        queue
            .submit(TranslationJob::Final {
                segment_id: 10,
                text: "b1".into(),
                pair,
            })
            .unwrap();
        queue
            .updates()
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        queue.shutdown();

        let metrics = queue.metrics();
        assert_eq!(metrics.batches_executed, 2);
        assert_eq!(metrics.total_batched_items, 4);
        assert_eq!(metrics.batch_size_histogram, [1, 0, 1, 0, 0]);
        assert!(metrics.queue_wait_p95_ms >= metrics.queue_wait_p50_ms);
        assert!(metrics.inference_p95_ms >= metrics.inference_p50_ms);
        assert!(metrics.e2e_p95_ms >= metrics.e2e_p50_ms);
        assert!(metrics.inference_p50_ms >= 5);
        assert!(metrics.e2e_p95_ms >= metrics.inference_p50_ms);
    }

    #[test]
    fn newer_partial_preempts_stale_partial_after_final_batch() {
        struct TwoGateProvider {
            metadata: TranslationModelMetadata,
            calls: Arc<Mutex<Vec<String>>>,
            started0_tx: Option<mpsc::Sender<()>>,
            gate0: Arc<(Mutex<bool>, Condvar)>,
            started1_tx: Option<mpsc::Sender<()>>,
            gate1: Arc<(Mutex<bool>, Condvar)>,
        }

        impl TranslationProvider for TwoGateProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                &self.metadata
            }

            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                self.calls.lock().unwrap().push(request.text.clone());
                if request.text == "final-0"
                    && let Some(tx) = self.started0_tx.take()
                {
                    let _ = tx.send(());
                    let (lock, cvar) = &*self.gate0;
                    let mut open = lock.lock().unwrap();
                    while !*open {
                        open = cvar.wait(open).unwrap();
                    }
                } else if request.text == "final-1"
                    && let Some(tx) = self.started1_tx.take()
                {
                    let _ = tx.send(());
                    let (lock, cvar) = &*self.gate1;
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

        let calls = Arc::new(Mutex::new(Vec::new()));
        let (started0_tx, started0_rx) = mpsc::channel();
        let (started1_tx, started1_rx) = mpsc::channel();
        let gate0 = Arc::new((Mutex::new(false), Condvar::new()));
        let gate1 = Arc::new((Mutex::new(false), Condvar::new()));
        let provider = TwoGateProvider {
            metadata: test_metadata(),
            calls: calls.clone(),
            started0_tx: Some(started0_tx),
            gate0: gate0.clone(),
            started1_tx: Some(started1_tx),
            gate1: gate1.clone(),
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
                text: "final-0".into(),
                pair: pair.clone(),
            })
            .unwrap();
        started0_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        // Queue Final(1) and Partial(1) together so the next batch holds both.
        queue
            .submit(TranslationJob::Final {
                segment_id: 1,
                text: "final-1".into(),
                pair: pair.clone(),
            })
            .unwrap();
        queue
            .submit(TranslationJob::Partial {
                token: 1,
                text: "partial-1".into(),
                pair: pair.clone(),
            })
            .unwrap();

        {
            let (lock, cvar) = &*gate0;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        started1_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        // While Final(1) executes, enqueue a newer Partial(2) with no Final(2).
        queue
            .submit(TranslationJob::Partial {
                token: 2,
                text: "partial-2".into(),
                pair,
            })
            .unwrap();
        {
            let (lock, cvar) = &*gate1;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }

        let mut got_finals = Vec::new();
        let mut got_partials = Vec::new();
        for _ in 0..3 {
            match queue
                .updates()
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
            {
                TranslationUpdate::Final { segment_id, result } => {
                    got_finals.push((segment_id, result.text));
                }
                TranslationUpdate::Partial { token, result, .. } => {
                    got_partials.push((token, result.text));
                }
                other => panic!("unexpected update: {other:?}"),
            }
        }
        queue.shutdown();

        assert_eq!(
            got_finals,
            vec![(0, "id:final-0".to_owned()), (1, "id:final-1".to_owned())]
        );
        assert_eq!(got_partials, vec![(2, "id:partial-2".to_owned())]);

        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.as_slice(), &["final-0", "final-1", "partial-2"]);
        drop(recorded);

        assert!(queue.metrics().dropped_stale_partials >= 1);
    }

    #[test]
    fn shutdown_does_not_deadlock_when_updates_channel_is_saturated() {
        struct GatedFinalProvider {
            metadata: TranslationModelMetadata,
            gate_on: i64,
            started_tx: Option<mpsc::Sender<()>>,
            gate: Arc<(Mutex<bool>, Condvar)>,
        }

        impl TranslationProvider for GatedFinalProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                &self.metadata
            }

            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                if request.segment_id == self.gate_on
                    && let Some(tx) = self.started_tx.take()
                {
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
        let provider = GatedFinalProvider {
            metadata: test_metadata(),
            gate_on: TRANSLATION_UPDATES_CAPACITY as i64,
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

        // Saturate the entire bounded updates channel without draining it.
        let deadline = Instant::now() + Duration::from_secs(2);
        for i in 0..TRANSLATION_UPDATES_CAPACITY as i64 {
            let mut job = TranslationJob::Final {
                segment_id: i,
                text: format!("fill-{i}"),
                pair: pair.clone(),
            };
            while let Err(TrySendError::Full(returned)) = queue.submit(job) {
                assert!(Instant::now() < deadline, "timed out submitting fill-{i}");
                std::thread::yield_now();
                job = returned;
            }
        }
        while queue.metrics().completed_finals < TRANSLATION_UPDATES_CAPACITY as u64 {
            assert!(Instant::now() < deadline, "timed out filling updates");
            std::thread::yield_now();
        }

        // Hold the next final in the provider while queueing 4 more finals behind it.
        let base = TRANSLATION_UPDATES_CAPACITY as i64;
        queue
            .submit(TranslationJob::Final {
                segment_id: base,
                text: format!("overflow-{base}"),
                pair: pair.clone(),
            })
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        for i in 1..=4 {
            queue
                .submit(TranslationJob::Final {
                    segment_id: base + i,
                    text: format!("overflow-{}", base + i),
                    pair: pair.clone(),
                })
                .unwrap();
        }

        let shutdown_flag = queue.shutdown_flag.clone();
        let opener = std::thread::spawn(move || {
            while !shutdown_flag.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            let (lock, cvar) = &*gate;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        });

        let (done_tx, done_rx) = mpsc::channel();
        let shutdown_thread = std::thread::spawn(move || {
            queue.shutdown();
            let _ = done_tx.send(queue.metrics());
        });

        let metrics = done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("queue.shutdown() deadlocked when updates channel was saturated");
        opener.join().unwrap();
        shutdown_thread.join().unwrap();
        assert_eq!(
            metrics.completed_finals,
            TRANSLATION_UPDATES_CAPACITY as u64
        );
    }

    #[test]
    fn shutdown_preserves_computed_batch_when_updates_frees_within_retry_window() {
        struct GatedComputedProvider {
            metadata: TranslationModelMetadata,
            gate_on: i64,
            started_tx: Option<mpsc::Sender<()>>,
            gate: Arc<(Mutex<bool>, Condvar)>,
            computed: Arc<AtomicBool>,
        }

        impl TranslationProvider for GatedComputedProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                &self.metadata
            }

            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                if request.segment_id == self.gate_on
                    && let Some(tx) = self.started_tx.take()
                {
                    let _ = tx.send(());
                    let (lock, cvar) = &*self.gate;
                    let mut open = lock.lock().unwrap();
                    while !*open {
                        open = cvar.wait(open).unwrap();
                    }
                    self.computed.store(true, Ordering::Release);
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
        let computed = Arc::new(AtomicBool::new(false));
        let base = TRANSLATION_UPDATES_CAPACITY as i64;
        let provider = GatedComputedProvider {
            metadata: test_metadata(),
            gate_on: base,
            started_tx: Some(started_tx),
            gate: gate.clone(),
            computed: computed.clone(),
        };
        let config = TranslationSchedulerConfig {
            max_batch_size: 1,
            max_batch_wait_ms: 0,
            ..TranslationSchedulerConfig::default()
        };
        let mut queue = TranslationQueue::new_with_config(provider, config);
        let pair = LanguagePair::new("en", "id");

        let deadline = Instant::now() + Duration::from_secs(2);
        for i in 0..base {
            let mut job = TranslationJob::Final {
                segment_id: i,
                text: format!("fill-{i}"),
                pair: pair.clone(),
            };
            while let Err(TrySendError::Full(returned)) = queue.submit(job) {
                assert!(Instant::now() < deadline, "timed out submitting fill-{i}");
                std::thread::yield_now();
                job = returned;
            }
        }
        while queue.metrics().completed_finals < TRANSLATION_UPDATES_CAPACITY as u64 {
            assert!(Instant::now() < deadline, "timed out filling updates");
            std::thread::yield_now();
        }

        queue
            .submit(TranslationJob::Final {
                segment_id: base,
                text: format!("final-{base}"),
                pair,
            })
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        // Trigger shutdown mode before releasing the gate so delivery uses the bounded retry window.
        queue.shutdown_flag.store(true, Ordering::Release);
        {
            let (lock, cvar) = &*gate;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        while !computed.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "timed out waiting for compute");
            std::thread::yield_now();
        }
        // Free one slot after ~10ms, well inside SHUTDOWN_UPDATE_RETRY_WINDOW (50ms).
        thread::sleep(Duration::from_millis(10));

        let mut received_ids = Vec::new();
        for _ in 0..=TRANSLATION_UPDATES_CAPACITY {
            match queue
                .updates()
                .recv_timeout(Duration::from_secs(2))
                .expect("expected delivered final update")
            {
                TranslationUpdate::Final { segment_id, .. } => received_ids.push(segment_id),
                other => panic!("unexpected update: {other:?}"),
            }
        }

        queue.shutdown();
        let metrics = queue.metrics();
        assert!(received_ids.contains(&base), "computed final was dropped");
        assert_eq!(received_ids.len(), TRANSLATION_UPDATES_CAPACITY + 1);
        assert_eq!(
            metrics.completed_finals,
            (TRANSLATION_UPDATES_CAPACITY + 1) as u64
        );
        assert_eq!(metrics.dropped_finals, 0);
    }

    #[test]
    fn shutdown_counts_undelivered_finals_when_updates_remains_saturated() {
        struct GatedFinalProvider {
            metadata: TranslationModelMetadata,
            gate_on: i64,
            started_tx: Option<mpsc::Sender<()>>,
            gate: Arc<(Mutex<bool>, Condvar)>,
        }

        impl TranslationProvider for GatedFinalProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                &self.metadata
            }

            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                if request.segment_id == self.gate_on
                    && let Some(tx) = self.started_tx.take()
                {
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
        let base = TRANSLATION_UPDATES_CAPACITY as i64;
        let queued_behind = 4i64;
        let provider = GatedFinalProvider {
            metadata: test_metadata(),
            gate_on: base,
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

        let deadline = Instant::now() + Duration::from_secs(2);
        for i in 0..base {
            let mut job = TranslationJob::Final {
                segment_id: i,
                text: format!("fill-{i}"),
                pair: pair.clone(),
            };
            while let Err(TrySendError::Full(returned)) = queue.submit(job) {
                assert!(Instant::now() < deadline, "timed out submitting fill-{i}");
                std::thread::yield_now();
                job = returned;
            }
        }
        while queue.metrics().completed_finals < TRANSLATION_UPDATES_CAPACITY as u64 {
            assert!(Instant::now() < deadline, "timed out filling updates");
            std::thread::yield_now();
        }

        queue
            .submit(TranslationJob::Final {
                segment_id: base,
                text: format!("overflow-{base}"),
                pair: pair.clone(),
            })
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        for i in 1..=queued_behind {
            queue
                .submit(TranslationJob::Final {
                    segment_id: base + i,
                    text: format!("overflow-{}", base + i),
                    pair: pair.clone(),
                })
                .unwrap();
        }

        let shutdown_flag = queue.shutdown_flag.clone();
        let opener = thread::spawn(move || {
            while !shutdown_flag.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            let (lock, cvar) = &*gate;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        });

        let (done_tx, done_rx) = mpsc::channel();
        let shutdown_thread = thread::spawn(move || {
            queue.shutdown();
            let _ = done_tx.send(queue.metrics());
        });

        let metrics = done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("queue.shutdown() deadlocked when updates remained saturated");
        opener.join().unwrap();
        shutdown_thread.join().unwrap();

        let unsent_count = (1 + queued_behind) as u64;
        assert_eq!(
            metrics.completed_finals,
            TRANSLATION_UPDATES_CAPACITY as u64
        );
        assert_eq!(metrics.dropped_finals, unsent_count);
    }
}
