use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use santhra_transcript::{Captions, Storage, TranslationStatus};

use super::{
    LanguagePair, PARTIAL_DEBOUNCE_MS, PARTIAL_MAX_WORDS, TranslationJob,
    TranslationMetricsSnapshot, TranslationQueue, TranslationUpdate, normalize_translation,
};

pub const PARTIAL_DEBOUNCE_MAX_MS: u64 = 800;

const PARTIAL_LATENCY_THRESHOLD_MS: u64 = 250;
const PARTIAL_LONG_WORDS: usize = 12;
const FINAL_CACHE_CAPACITY: usize = 64;
const DROP_WARN_INTERVAL: Duration = Duration::from_secs(30);

pub struct TranslationCoordinator {
    queue: TranslationQueue,
    pair: LanguagePair,
    partial_enabled: bool,
    next_partial_token: u64,
    min_valid_partial_token: u64,
    in_flight_partial: Option<(u64, Instant)>,
    last_partial_sent: Option<(Instant, String)>,
    last_partial_latency_ms: u64,
    deferred_partial: Option<String>,
    pending_finals: HashMap<u64, String>,
    final_cache: VecDeque<(String, String)>,
    last_final_drop: Option<Instant>,
}

impl TranslationCoordinator {
    pub fn new(queue: TranslationQueue, pair: LanguagePair, partial_enabled: bool) -> Self {
        Self {
            queue,
            pair,
            partial_enabled,
            next_partial_token: 0,
            min_valid_partial_token: 0,
            in_flight_partial: None,
            last_partial_sent: None,
            last_partial_latency_ms: 0,
            deferred_partial: None,
            pending_finals: HashMap::new(),
            final_cache: VecDeque::new(),
            last_final_drop: None,
        }
    }

    pub fn pair(&self) -> &LanguagePair {
        &self.pair
    }

    pub fn pending_finals(&self) -> usize {
        self.pending_finals.len()
    }

    pub fn metrics(&self) -> TranslationMetricsSnapshot {
        self.queue.metrics()
    }

    pub fn on_partial(&mut self, text: &str) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            self.invalidate_partial();
            return;
        }
        self.deferred_partial = Some(trimmed.to_owned());
        self.maybe_dispatch_partial();
    }

    pub fn on_final(
        &mut self,
        caption_id: u64,
        text: &str,
        captions: &mut Captions,
        storage: Option<&Storage>,
        db_id: Option<i64>,
    ) {
        // Invalidate in-flight previews so they cannot resurrect a ghost caption after finalization.
        self.invalidate_partial();
        let cache_key = final_cache_key(&self.pair, text);

        if let Some(preview) = captions.translation_for(caption_id) {
            captions.set_translation(caption_id, preview.clone(), TranslationStatus::Completed);
            self.cache_insert(cache_key, preview.clone());
            persist_translation(storage, db_id, &preview);
            return;
        }

        if let Some(cached) = self.cache_lookup(&cache_key) {
            captions.set_translation(caption_id, cached.clone(), TranslationStatus::Completed);
            persist_translation(storage, db_id, &cached);
            return;
        }

        if self.pending_finals.contains_key(&caption_id) {
            return;
        }

        match self.queue.submit(TranslationJob::Final {
            segment_id: caption_id as i64,
            text: text.to_owned(),
            pair: self.pair.clone(),
        }) {
            Ok(()) => {
                self.pending_finals.insert(caption_id, cache_key);
                captions.set_translation_status(caption_id, TranslationStatus::Pending);
            }
            Err(_) => {
                captions.set_translation_status(caption_id, TranslationStatus::Failed);
                if self
                    .last_final_drop
                    .is_none_or(|at| at.elapsed() >= DROP_WARN_INTERVAL)
                {
                    eprintln!("translation queue full: final kept as source only");
                    self.last_final_drop = Some(Instant::now());
                }
            }
        }
    }

    pub fn drain(
        &mut self,
        captions: &mut Captions,
        storage: Option<&Storage>,
        segment_ids: &HashMap<u64, i64>,
    ) -> bool {
        let mut changed = false;
        while let Ok(update) = self.queue.updates().try_recv() {
            match update {
                TranslationUpdate::Final { segment_id, result } => {
                    let id = segment_id as u64;
                    if let Some(cache_key) = self.pending_finals.remove(&id) {
                        let text = normalize_translation(&result.text);
                        self.cache_insert(cache_key, text.clone());
                        captions.set_translation(id, text.clone(), TranslationStatus::Completed);
                        persist_translation(storage, segment_ids.get(&id).copied(), &text);
                        changed = true;
                    }
                }
                TranslationUpdate::Partial {
                    token,
                    source,
                    result,
                } => {
                    if let Some((active, at)) = self.in_flight_partial
                        && active == token
                    {
                        self.last_partial_latency_ms = at.elapsed().as_millis() as u64;
                        self.in_flight_partial = None;
                    }
                    if token >= self.min_valid_partial_token
                        && token == self.next_partial_token
                        && !captions.partial().is_empty()
                    {
                        captions.set_preview(source, normalize_translation(&result.text));
                        changed = true;
                    }
                }
                TranslationUpdate::Failed {
                    segment_id: Some(id),
                    ..
                } => {
                    let id = id as u64;
                    if self.pending_finals.remove(&id).is_some() {
                        captions.set_translation(id, String::new(), TranslationStatus::Failed);
                        changed = true;
                    }
                }
                TranslationUpdate::Failed {
                    segment_id: None, ..
                } => {
                    self.in_flight_partial = None;
                }
            }
        }
        self.maybe_dispatch_partial();
        changed
    }

    pub fn shutdown_and_drain(
        &mut self,
        captions: &mut Captions,
        storage: Option<&Storage>,
        segment_ids: &HashMap<u64, i64>,
    ) {
        self.partial_enabled = false;
        self.invalidate_partial();
        self.queue.shutdown();
        self.drain(captions, storage, segment_ids);
    }

    fn invalidate_partial(&mut self) {
        self.next_partial_token += 1;
        self.min_valid_partial_token = self.next_partial_token;
        self.in_flight_partial = None;
        self.deferred_partial = None;
        self.last_partial_sent = None;
    }

    fn maybe_dispatch_partial(&mut self) {
        if !self.partial_enabled
            || !self.pending_finals.is_empty()
            || self.in_flight_partial.is_some()
        {
            return;
        }
        let Some(text) = self.deferred_partial.clone() else {
            return;
        };
        let words = text.split_whitespace().count();
        if text.is_empty() || words > PARTIAL_MAX_WORDS {
            return;
        }
        let key = partial_dedup_key(&text);
        if self
            .last_partial_sent
            .as_ref()
            .is_some_and(|(_, previous)| previous == &key)
        {
            self.deferred_partial = None;
            return;
        }
        let debounce =
            Duration::from_millis(partial_debounce_ms(self.last_partial_latency_ms, words));
        if self
            .last_partial_sent
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() < debounce)
        {
            return;
        }
        let token = self.next_partial_token + 1;
        if self
            .queue
            .submit(TranslationJob::Partial {
                token,
                text,
                pair: self.pair.clone(),
            })
            .is_ok()
        {
            let now = Instant::now();
            self.next_partial_token = token;
            self.in_flight_partial = Some((token, now));
            self.last_partial_sent = Some((now, key));
            self.deferred_partial = None;
        }
    }

    fn cache_lookup(&mut self, key: &str) -> Option<String> {
        let pos = self.final_cache.iter().position(|(k, _)| k == key)?;
        let entry = self.final_cache.remove(pos)?;
        let value = entry.1.clone();
        self.final_cache.push_back(entry);
        Some(value)
    }

    fn cache_insert(&mut self, key: String, value: String) {
        if let Some(pos) = self.final_cache.iter().position(|(k, _)| k == &key) {
            self.final_cache.remove(pos);
        }
        while self.final_cache.len() >= FINAL_CACHE_CAPACITY {
            self.final_cache.pop_front();
        }
        self.final_cache.push_back((key, value));
    }
}

fn partial_debounce_ms(last_latency_ms: u64, words: usize) -> u64 {
    if last_latency_ms > PARTIAL_LATENCY_THRESHOLD_MS || words > PARTIAL_LONG_WORDS {
        PARTIAL_DEBOUNCE_MAX_MS
    } else {
        PARTIAL_DEBOUNCE_MS
    }
}

fn collapse_lower(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().flat_map(char::to_lowercase));
    }
    out
}

pub(crate) fn partial_dedup_key(text: &str) -> String {
    collapse_lower(text)
        .trim_end_matches([',', '.', '!', '?', ';', ':'])
        .trim_end()
        .to_owned()
}

pub(crate) fn final_cache_key(pair: &LanguagePair, text: &str) -> String {
    format!("{}:{}:{}", pair.source, pair.target, collapse_lower(text))
}

fn persist_translation(storage: Option<&Storage>, db_id: Option<i64>, text: &str) {
    if let (Some(store), Some(id)) = (storage, db_id)
        && let Err(err) = store.set_segment_translation(id, text)
    {
        eprintln!("transcript translation write failed: {err:#}");
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use santhra_transcript::{CaptionConfig, CaptionEvent, Segment, SegmentStatus};

    use super::*;
    use crate::translation::{
        TranslationError, TranslationModelMetadata, TranslationProvider, TranslationRequest,
        TranslationResult,
    };

    fn pair() -> LanguagePair {
        LanguagePair::new("en", "id")
    }

    fn captions() -> Captions {
        Captions::new(CaptionConfig {
            max_lines: 4,
            show_partial: true,
        })
    }

    fn segment(text: &str, start_ms: u64, end_ms: u64) -> Segment {
        Segment {
            text: text.into(),
            start_ms,
            end_ms: Some(end_ms),
            status: SegmentStatus::Final,
            confidence: None,
        }
    }

    fn result(segment_id: i64, text: &str) -> TranslationResult {
        TranslationResult {
            segment_id,
            pair: pair(),
            text: text.into(),
            model_id: "mock".into(),
            confidence: None,
        }
    }

    fn add_final(
        captions: &mut Captions,
        text: &str,
        start_ms: u64,
        end_ms: u64,
    ) -> (u64, Segment) {
        match captions.add_final(&segment(text, start_ms, end_ms)) {
            Some(CaptionEvent::Final { id, segment }) => (id, segment),
            other => panic!("expected final event, got {other:?}"),
        }
    }

    struct TempDb {
        path: PathBuf,
    }

    impl TempDb {
        fn open() -> (Self, Storage) {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "santhra-coordinator-test-{}-{n}.db",
                std::process::id()
            ));
            let storage = Storage::open(&path).expect("open temp sqlite db");
            (Self { path }, storage)
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            for suffix in ["", "-wal", "-shm"] {
                let mut p = self.path.as_os_str().to_owned();
                p.push(suffix);
                let _ = std::fs::remove_file(p);
            }
        }
    }

    #[test]
    fn stale_partial_cannot_overwrite_finalized_caption() {
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);
        let mut captions = captions();

        captions.set_partial("hello");
        coord.on_partial("hello");
        let token = match jobs_rx.try_recv().unwrap() {
            TranslationJob::Partial { token, .. } => token,
            other => panic!("expected partial job, got {other:?}"),
        };

        let (id, seg) = add_final(&mut captions, "hello world", 0, 1000);
        coord.on_final(id, &seg.text, &mut captions, None, None);

        updates_tx
            .send(TranslationUpdate::Partial {
                token,
                source: "hello".into(),
                result: result(token as i64, "halo"),
            })
            .unwrap();
        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id as i64,
                result: result(id as i64, "halo dunia"),
            })
            .unwrap();

        assert!(coord.drain(&mut captions, None, &HashMap::new()));
        let snap = captions.snapshot();
        assert_eq!(snap.partial_translation, None);
        assert_eq!(
            snap.finals[0].translated_text.as_deref(),
            Some("halo dunia")
        );
        assert_eq!(
            snap.finals[0].translation_status,
            TranslationStatus::Completed
        );
    }

    #[test]
    fn out_of_order_partial_tokens_drop_older_result() {
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);
        let mut captions = captions();

        captions.set_partial("hello");
        coord.on_partial("hello");
        let token1 = match jobs_rx.try_recv().unwrap() {
            TranslationJob::Partial { token, .. } => token,
            other => panic!("expected partial job, got {other:?}"),
        };

        // Backdate last_partial_sent so the second partial dispatches without sleeping.
        coord.in_flight_partial = None;
        coord.last_partial_sent = Some((
            Instant::now() - Duration::from_secs(1),
            partial_dedup_key("hello"),
        ));
        captions.set_partial("hello world");
        coord.on_partial("hello world");
        let token2 = match jobs_rx.try_recv().unwrap() {
            TranslationJob::Partial { token, .. } => token,
            other => panic!("expected partial job, got {other:?}"),
        };
        assert!(token2 > token1);

        updates_tx
            .send(TranslationUpdate::Partial {
                token: token2,
                source: "hello world".into(),
                result: result(token2 as i64, "halo dunia"),
            })
            .unwrap();
        updates_tx
            .send(TranslationUpdate::Partial {
                token: token1,
                source: "hello".into(),
                result: result(token1 as i64, "halo lama"),
            })
            .unwrap();

        coord.drain(&mut captions, None, &HashMap::new());
        assert_eq!(
            captions.snapshot().partial_translation.as_deref(),
            Some("halo dunia")
        );
    }

    #[test]
    fn promoted_preview_persists_to_sqlite_storage() {
        let (_tmp, storage) = TempDb::open();
        let session = storage
            .create_session("test", "mock-asr", "default", Some("en".into()))
            .unwrap();
        let (queue, _updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);
        let mut captions = captions();

        captions.set_partial("good morning");
        captions.set_preview("good morning".into(), "selamat pagi".into());
        let (id, seg) = add_final(&mut captions, "good morning", 0, 1200);
        let db_id = storage.append_final(session.id, &seg).unwrap();

        coord.on_final(id, &seg.text, &mut captions, Some(&storage), Some(db_id));

        assert!(
            jobs_rx.try_recv().is_err(),
            "promoted preview must not resubmit final"
        );
        assert_eq!(coord.pending_finals(), 0);
        assert_eq!(
            captions.snapshot().finals[0].translation_status,
            TranslationStatus::Completed
        );
        let rows = storage.segments(session.id).unwrap();
        assert_eq!(rows[0].translated_text.as_deref(), Some("selamat pagi"));
    }

    #[test]
    fn final_cache_deduplicates_repeated_phrases_and_preserves_segment_ids() {
        use std::sync::{Arc, atomic::AtomicUsize};

        struct CountingProvider {
            calls: Arc<AtomicUsize>,
        }
        impl TranslationProvider for CountingProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                unreachable!()
            }
            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                Ok(result(request.segment_id, "terima kasih"))
            }
        }

        let (_tmp, storage) = TempDb::open();
        let session = storage
            .create_session("cache", "mock-asr", "default", Some("en".into()))
            .unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let queue = TranslationQueue::new(CountingProvider {
            calls: calls.clone(),
        });
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();
        let mut segment_ids = HashMap::new();

        let (id1, seg1) = add_final(&mut captions, "Thank you", 0, 1000);
        let db1 = storage.append_final(session.id, &seg1).unwrap();
        segment_ids.insert(id1, db1);
        coord.on_final(id1, &seg1.text, &mut captions, Some(&storage), Some(db1));

        for _ in 0..100 {
            coord.drain(&mut captions, Some(&storage), &segment_ids);
            if coord.pending_finals() == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let (id2, seg2) = add_final(&mut captions, "  thank   you ", 1500, 2500);
        let db2 = storage.append_final(session.id, &seg2).unwrap();
        segment_ids.insert(id2, db2);
        coord.on_final(id2, &seg2.text, &mut captions, Some(&storage), Some(db2));

        assert_eq!(coord.pending_finals(), 0);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let snap = captions.snapshot();
        assert_eq!(
            snap.finals[0].translated_text.as_deref(),
            Some("terima kasih")
        );
        assert_eq!(
            snap.finals[0].translation_status,
            TranslationStatus::Completed
        );
        assert_eq!(
            snap.finals[1].translated_text.as_deref(),
            Some("terima kasih")
        );
        assert_eq!(
            snap.finals[1].translation_status,
            TranslationStatus::Completed
        );

        let rows = storage.segments(session.id).unwrap();
        assert_eq!(rows[0].translated_text.as_deref(), Some("terima kasih"));
        assert_eq!(rows[1].translated_text.as_deref(), Some("terima kasih"));

        // Punctuation differences must not collide in the final cache.
        assert_ne!(
            final_cache_key(&pair(), "really?"),
            final_cache_key(&pair(), "really!")
        );
        coord.shutdown_and_drain(&mut captions, Some(&storage), &segment_ids);
    }

    #[test]
    fn duplicate_final_for_same_segment_is_ignored() {
        let (queue, _updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();

        let (id, seg) = add_final(&mut captions, "hello", 0, 500);
        coord.on_final(id, &seg.text, &mut captions, None, None);
        coord.on_final(id, &seg.text, &mut captions, None, None);

        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { .. })
        ));
        assert!(jobs_rx.try_recv().is_err());
        assert_eq!(coord.pending_finals(), 1);
    }

    #[test]
    fn out_of_order_final_completions_map_to_correct_segments() {
        let (queue, updates_tx, _jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();

        let (id1, seg1) = add_final(&mut captions, "first", 0, 500);
        let (id2, seg2) = add_final(&mut captions, "second", 500, 1000);
        coord.on_final(id1, &seg1.text, &mut captions, None, None);
        coord.on_final(id2, &seg2.text, &mut captions, None, None);

        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id2 as i64,
                result: result(id2 as i64, "kedua"),
            })
            .unwrap();
        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id1 as i64,
                result: result(id1 as i64, "pertama"),
            })
            .unwrap();

        assert!(coord.drain(&mut captions, None, &HashMap::new()));
        let finals = captions.snapshot().finals;
        assert_eq!(finals[0].id, id1);
        assert_eq!(finals[0].translated_text.as_deref(), Some("pertama"));
        assert_eq!(finals[1].id, id2);
        assert_eq!(finals[1].translated_text.as_deref(), Some("kedua"));
        assert_eq!(coord.pending_finals(), 0);
    }

    #[test]
    fn partial_dedup_ignores_case_and_trailing_punctuation_jitter() {
        let (queue, _updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);

        coord.on_partial("Hello   world");
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Partial { .. })
        ));

        coord.in_flight_partial = None;
        coord.on_partial("hello world,");
        assert!(jobs_rx.try_recv().is_err());

        coord.on_partial("HELLO WORLD?!");
        assert!(jobs_rx.try_recv().is_err());

        assert_eq!(partial_dedup_key("Hello,   world...!"), "hello, world");
    }

    #[test]
    fn adaptive_debounce_scales_with_latency_and_length() {
        assert_eq!(partial_debounce_ms(0, 4), PARTIAL_DEBOUNCE_MS);
        assert_eq!(partial_debounce_ms(250, 12), PARTIAL_DEBOUNCE_MS);
        assert_eq!(partial_debounce_ms(251, 4), PARTIAL_DEBOUNCE_MAX_MS);
        assert_eq!(partial_debounce_ms(0, 13), PARTIAL_DEBOUNCE_MAX_MS);

        let (queue, _updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);
        coord.on_partial("one");
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Partial { .. })
        ));

        // Simulate high previous latency and elapsed between base and max debounce.
        coord.in_flight_partial = None;
        coord.last_partial_latency_ms = 400;
        coord.last_partial_sent = Some((
            Instant::now() - Duration::from_millis(PARTIAL_DEBOUNCE_MS + 50),
            partial_dedup_key("one"),
        ));
        coord.on_partial("one two");
        assert!(
            jobs_rx.try_recv().is_err(),
            "must wait for max debounce when latency is high"
        );
        coord.last_partial_sent = Some((
            Instant::now() - Duration::from_millis(PARTIAL_DEBOUNCE_MAX_MS + 50),
            partial_dedup_key("one"),
        ));
        coord.drain(&mut captions(), None, &HashMap::new());
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Partial { .. })
        ));
    }

    #[test]
    fn provider_failure_marks_final_failed_and_releases_partial_in_flight() {
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);
        let mut captions = captions();

        let (id, seg) = add_final(&mut captions, "boom", 0, 500);
        coord.on_final(id, &seg.text, &mut captions, None, None);
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { .. })
        ));
        assert_eq!(
            captions.snapshot().finals[0].translation_status,
            TranslationStatus::Pending
        );

        updates_tx
            .send(TranslationUpdate::Failed {
                segment_id: Some(id as i64),
                message: "backend error".into(),
            })
            .unwrap();
        assert!(coord.drain(&mut captions, None, &HashMap::new()));
        assert_eq!(coord.pending_finals(), 0);
        assert_eq!(
            captions.snapshot().finals[0].translation_status,
            TranslationStatus::Failed
        );

        captions.set_partial("retry me");
        coord.on_partial("retry me");
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Partial { .. })
        ));
        assert!(coord.in_flight_partial.is_some());

        updates_tx
            .send(TranslationUpdate::Failed {
                segment_id: None,
                message: "partial failed".into(),
            })
            .unwrap();
        coord.drain(&mut captions, None, &HashMap::new());
        assert!(coord.in_flight_partial.is_none());
    }
}
