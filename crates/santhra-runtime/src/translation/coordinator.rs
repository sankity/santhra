use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{TryRecvError, TrySendError};
use std::time::{Duration, Instant};

use santhra_transcript::{Captions, Storage, TranslationStatus};

use super::{
    LanguagePair, PARTIAL_DEBOUNCE_MS, PARTIAL_MAX_WORDS, TRANSLATION_CHUNK_WORDS, TranslationJob,
    TranslationMetricsSnapshot, TranslationQueue, TranslationUpdate,
    is_contextual_continuation_candidate_for_lang, is_incomplete_clause_for_lang,
    join_incomplete_clause, normalize_source_for_mt, normalize_translation,
    split_contextual_translation,
};

pub const PARTIAL_DEBOUNCE_MAX_MS: u64 = 800;
/// Maximum deferred final segments retained when the job queue is full.
///
/// Overload policy: **Drop-Oldest Bounded FIFO**. For live captions, newest
/// utterances are actively read on the overlay while the oldest queued finals
/// have already scrolled off, so evicting the front keeps total buffered finals
/// strictly bounded (`TRANSLATION_QUEUE_CAPACITY + MAX_DEFERRED_FINALS = 48`),
/// preserves FIFO order among retained items, never blocks audio/ASR, marks
/// evicted captions `TranslationStatus::Failed` (source fallback), and records
/// consistent drop metrics.
pub const MAX_DEFERRED_FINALS: usize = 32;

const PARTIAL_LATENCY_THRESHOLD_MS: u64 = 250;
const PARTIAL_LONG_WORDS: usize = 12;
const FINAL_CACHE_CAPACITY: usize = 64;
const DROP_WARN_INTERVAL: Duration = Duration::from_secs(30);
const CONTEXT_WINDOW: Duration = Duration::from_secs(4);
const SHUTDOWN_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

struct IncompleteClause {
    caption_id: u64,
    text: String,
    words: usize,
    at: Instant,
}

struct ContextJoin {
    parent_id: u64,
    parent_source: String,
}

struct PendingFinal {
    cache_key: String,
    raw_source: String,
    context: Option<ContextJoin>,
}

struct DeferredFinal {
    caption_id: u64,
    submit_text: String,
    pending: PendingFinal,
}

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
    last_preview: Option<(String, String)>,
    pending_finals: HashMap<u64, PendingFinal>,
    deferred_finals: VecDeque<DeferredFinal>,
    final_cache: VecDeque<(String, String)>,
    last_incomplete: Option<IncompleteClause>,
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
            last_preview: None,
            pending_finals: HashMap::new(),
            deferred_finals: VecDeque::new(),
            final_cache: VecDeque::new(),
            last_incomplete: None,
            last_final_drop: None,
        }
    }

    pub fn pair(&self) -> &LanguagePair {
        &self.pair
    }

    pub fn pending_finals(&self) -> usize {
        self.pending_finals.len() + self.deferred_finals.len()
    }

    /// Returns true while a caption ID may still receive a final or contextual
    /// translation update (in-flight, deferred, contextual parent, or active
    /// incomplete clause). Used to keep `segment_ids` SQLite mappings alive.
    pub fn is_segment_active(&self, caption_id: u64) -> bool {
        self.pending_finals.contains_key(&caption_id)
            || self.pending_finals.values().any(|pending| {
                pending
                    .context
                    .as_ref()
                    .is_some_and(|ctx| ctx.parent_id == caption_id)
            })
            || self.deferred_finals.iter().any(|deferred| {
                deferred.caption_id == caption_id
                    || deferred
                        .pending
                        .context
                        .as_ref()
                        .is_some_and(|ctx| ctx.parent_id == caption_id)
            })
            || self
                .last_incomplete
                .as_ref()
                .is_some_and(|inc| inc.caption_id == caption_id)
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
        let cache_key = final_cache_key(&self.pair, text);
        // Capture verified preview before invalidate_partial() clears last_preview.
        let promoted = self
            .last_preview
            .take()
            .filter(|(fp, _)| fp == &cache_key)
            .map(|(_, tr)| tr);
        // Invalidate in-flight previews so they cannot resurrect a ghost caption after finalization.
        self.invalidate_partial();
        let child_words = text.split_whitespace().count();

        if let Some(preview) = promoted {
            captions.set_translation(caption_id, preview.clone(), TranslationStatus::Completed);
            self.cache_insert(cache_key, preview.clone());
            persist_translation(storage, db_id, &preview);
            self.update_last_incomplete(caption_id, text, child_words);
            return;
        }

        if self.pending_finals.contains_key(&caption_id)
            || self
                .deferred_finals
                .iter()
                .any(|d| d.caption_id == caption_id)
        {
            return;
        }

        if captions.translation_for(caption_id).is_some() {
            captions.clear_translation(caption_id, TranslationStatus::Pending);
        }

        if let Some(cached) = self.cache_lookup(&cache_key) {
            captions.set_translation(caption_id, cached.clone(), TranslationStatus::Completed);
            persist_translation(storage, db_id, &cached);
            self.update_last_incomplete(caption_id, text, child_words);
            return;
        }

        let parent = self.last_incomplete.take().filter(|p| {
            p.at.elapsed() <= CONTEXT_WINDOW
                && p.words + child_words <= TRANSLATION_CHUNK_WORDS
                && is_contextual_continuation_candidate_for_lang(text, &self.pair.source)
        });

        let (submit_text, context) = match parent {
            Some(p) => (
                join_incomplete_clause(&p.text, text),
                Some(ContextJoin {
                    parent_id: p.caption_id,
                    parent_source: p.text,
                }),
            ),
            None => (text.to_owned(), None),
        };
        let joined = context.is_some();
        let pending = PendingFinal {
            cache_key,
            raw_source: text.to_owned(),
            context,
        };
        if self.enqueue_or_defer_final(caption_id, submit_text, pending, captions)
            && !joined
            && is_incomplete_clause_for_lang(text, &self.pair.source)
        {
            // Only record incomplete clauses after standalone finals to cap chaining at 2 segments.
            self.last_incomplete = Some(IncompleteClause {
                caption_id,
                text: text.trim().to_owned(),
                words: child_words,
                at: Instant::now(),
            });
        }
    }

    pub fn drain(
        &mut self,
        captions: &mut Captions,
        storage: Option<&Storage>,
        segment_ids: &HashMap<u64, i64>,
    ) -> bool {
        let mut changed = false;
        let mut worker_disconnected = false;
        loop {
            let update = match self.queue.updates().try_recv() {
                Ok(update) => update,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    worker_disconnected = true;
                    break;
                }
            };
            match update {
                TranslationUpdate::Final { segment_id, result } => {
                    let id = segment_id as u64;
                    if let Some(pending) = self.pending_finals.remove(&id) {
                        let normalized = normalize_translation(&result.text);
                        if let Some(ctx) = pending.context {
                            if let Some((parent_tr, child_tr)) = split_contextual_translation(
                                &normalized,
                                &ctx.parent_source,
                                &pending.raw_source,
                            ) {
                                let parent_tr =
                                    capitalize_if_all_caps_source(&ctx.parent_source, parent_tr);
                                let child_tr =
                                    capitalize_if_all_caps_source(&pending.raw_source, child_tr);
                                // Drop any still-pending standalone parent job so it cannot overwrite the refined text.
                                self.pending_finals.remove(&ctx.parent_id);
                                captions.set_translation(
                                    ctx.parent_id,
                                    parent_tr.clone(),
                                    TranslationStatus::Completed,
                                );
                                persist_translation(
                                    storage,
                                    segment_ids.get(&ctx.parent_id).copied(),
                                    &parent_tr,
                                );
                                self.cache_insert(pending.cache_key, child_tr.clone());
                                captions.set_translation(
                                    id,
                                    child_tr.clone(),
                                    TranslationStatus::Completed,
                                );
                                persist_translation(
                                    storage,
                                    segment_ids.get(&id).copied(),
                                    &child_tr,
                                );
                                changed = true;
                            } else if let Some(cached) = self.cache_lookup(&pending.cache_key) {
                                captions.set_translation(
                                    id,
                                    cached.clone(),
                                    TranslationStatus::Completed,
                                );
                                persist_translation(
                                    storage,
                                    segment_ids.get(&id).copied(),
                                    &cached,
                                );
                                changed = true;
                            } else {
                                // Resubmit child standalone so S2 completes cleanly without duplicating S1.
                                let prev_dropped = self.queue.metrics().dropped_finals;
                                let enqueued = self.enqueue_or_defer_final(
                                    id,
                                    pending.raw_source.clone(),
                                    PendingFinal {
                                        cache_key: pending.cache_key,
                                        raw_source: pending.raw_source,
                                        context: None,
                                    },
                                    captions,
                                );
                                if !enqueued || self.queue.metrics().dropped_finals != prev_dropped
                                {
                                    changed = true;
                                }
                            }
                        } else {
                            let normalized =
                                capitalize_if_all_caps_source(&pending.raw_source, normalized);
                            self.cache_insert(pending.cache_key, normalized.clone());
                            captions.set_translation(
                                id,
                                normalized.clone(),
                                TranslationStatus::Completed,
                            );
                            persist_translation(
                                storage,
                                segment_ids.get(&id).copied(),
                                &normalized,
                            );
                            changed = true;
                        }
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
                        && is_partial_prefix(&source, captions.partial())
                    {
                        let normalized = capitalize_if_all_caps_source(
                            &source,
                            normalize_translation(&result.text),
                        );
                        if partial_dedup_key(&source) == partial_dedup_key(captions.partial()) {
                            self.last_preview =
                                Some((final_cache_key(&self.pair, &source), normalized.clone()));
                        } else {
                            self.last_preview = None;
                        }
                        captions.set_preview(source, normalized);
                        changed = true;
                    }
                }
                TranslationUpdate::Failed {
                    segment_id: Some(id),
                    ..
                } => {
                    let id = id as u64;
                    if self.pending_finals.remove(&id).is_some() {
                        captions.clear_translation(id, TranslationStatus::Failed);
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
        if worker_disconnected {
            self.in_flight_partial = None;
            if !self.pending_finals.is_empty() || !self.deferred_finals.is_empty() {
                // Pending finals were already handed to the queue worker; only unsubmitted deferred finals increment dropped_finals.
                for (id, _) in self.pending_finals.drain() {
                    captions.clear_translation(id, TranslationStatus::Failed);
                }
                while let Some(deferred) = self.deferred_finals.pop_front() {
                    captions.clear_translation(deferred.caption_id, TranslationStatus::Failed);
                    self.queue.record_dropped_final();
                }
                self.queue.set_deferred_depth(0);
                changed = true;
            }
            return changed;
        }
        changed |= self.flush_deferred_finals(captions);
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
        // Drain updates immediately so a nearly-full bounded channel cannot block the worker.
        self.drain(captions, storage, segment_ids);
        let deadline = Instant::now() + SHUTDOWN_DRAIN_TIMEOUT;
        while self.queue.has_worker()
            && (!self.deferred_finals.is_empty() || !self.pending_finals.is_empty())
            && Instant::now() < deadline
        {
            let prev_deferred = self.deferred_finals.len();
            let prev_pending = self.pending_finals.len();
            let changed = self.drain(captions, storage, segment_ids);
            if !changed
                && self.deferred_finals.len() == prev_deferred
                && self.pending_finals.len() == prev_pending
                && (!self.deferred_finals.is_empty() || !self.pending_finals.is_empty())
            {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        self.queue.shutdown();
        self.drain(captions, storage, segment_ids);
        if !self.deferred_finals.is_empty() {
            while let Some(deferred) = self.deferred_finals.pop_front() {
                captions.clear_translation(deferred.caption_id, TranslationStatus::Failed);
                self.queue.record_dropped_final();
            }
            self.queue.set_deferred_depth(0);
        }
        // Guarantee terminal states even if the queue had no worker or exited with undelivered pending finals.
        for (id, _) in self.pending_finals.drain() {
            captions.clear_translation(id, TranslationStatus::Failed);
        }
    }

    /// Enqueues a final translation job or buffers it under the **Drop-Oldest
    /// Bounded FIFO** overload policy (never blocking audio capture or ASR).
    ///
    /// When the bounded job queue (`16`) is full, finals are appended to the
    /// bounded deferred FIFO (`MAX_DEFERRED_FINALS = 32`, `48` total in flight).
    /// If the deferred buffer is also full, the oldest entry is evicted with
    /// `TranslationStatus::Failed` (keeping source text visible) and counted in
    /// `dropped_finals` so live captions favor actively read utterances over
    /// stale scrolled-off lines.
    fn enqueue_or_defer_final(
        &mut self,
        caption_id: u64,
        submit_text: String,
        pending: PendingFinal,
        captions: &mut Captions,
    ) -> bool {
        if self.pending_finals.contains_key(&caption_id)
            || self
                .deferred_finals
                .iter()
                .any(|d| d.caption_id == caption_id)
        {
            return true;
        }
        self.flush_deferred_finals(captions);
        if self.deferred_finals.is_empty() {
            match self.queue.submit(TranslationJob::Final {
                segment_id: caption_id as i64,
                text: submit_text.clone(),
                pair: self.pair.clone(),
            }) {
                Ok(()) => {
                    self.pending_finals.insert(caption_id, pending);
                    captions.set_translation_status(caption_id, TranslationStatus::Pending);
                    return true;
                }
                Err(TrySendError::Full(_)) => {
                    self.deferred_finals.push_back(DeferredFinal {
                        caption_id,
                        submit_text,
                        pending,
                    });
                    self.queue.record_deferred_final(self.deferred_finals.len());
                    captions.set_translation_status(caption_id, TranslationStatus::Pending);
                    self.warn_final_pressure("translation queue full: deferring final for retry");
                    return true;
                }
                Err(TrySendError::Disconnected(_)) => {
                    captions.clear_translation(caption_id, TranslationStatus::Failed);
                    self.warn_final_pressure(
                        "translation queue disconnected: final kept as source only",
                    );
                    return false;
                }
            }
        }

        // Preserve FIFO ordering while keeping the deferred buffer strictly bounded.
        if self.deferred_finals.len() >= MAX_DEFERRED_FINALS
            && let Some(evicted) = self.deferred_finals.pop_front()
        {
            captions.clear_translation(evicted.caption_id, TranslationStatus::Failed);
            self.queue.record_dropped_final();
            self.queue.set_deferred_depth(self.deferred_finals.len());
            self.warn_final_pressure("translation deferred buffer full: dropped oldest final");
        }
        self.deferred_finals.push_back(DeferredFinal {
            caption_id,
            submit_text,
            pending,
        });
        self.queue.record_deferred_final(self.deferred_finals.len());
        captions.set_translation_status(caption_id, TranslationStatus::Pending);
        true
    }

    fn flush_deferred_finals(&mut self, captions: &mut Captions) -> bool {
        let mut changed = false;
        while let Some(front) = self.deferred_finals.front() {
            match self.queue.submit(TranslationJob::Final {
                segment_id: front.caption_id as i64,
                text: front.submit_text.clone(),
                pair: self.pair.clone(),
            }) {
                Ok(()) => {
                    let deferred = self.deferred_finals.pop_front().expect("checked front");
                    self.queue.set_deferred_depth(self.deferred_finals.len());
                    self.queue.record_retried_final();
                    self.pending_finals
                        .insert(deferred.caption_id, deferred.pending);
                }
                Err(TrySendError::Full(_)) => break,
                Err(TrySendError::Disconnected(_)) => {
                    let deferred = self.deferred_finals.pop_front().expect("checked front");
                    self.queue.set_deferred_depth(self.deferred_finals.len());
                    captions.clear_translation(deferred.caption_id, TranslationStatus::Failed);
                    changed = true;
                }
            }
        }
        changed
    }

    fn warn_final_pressure(&mut self, message: &str) {
        if self
            .last_final_drop
            .is_none_or(|at| at.elapsed() >= DROP_WARN_INTERVAL)
        {
            eprintln!("{message}");
            self.last_final_drop = Some(Instant::now());
        }
    }

    fn invalidate_partial(&mut self) {
        self.next_partial_token += 1;
        self.min_valid_partial_token = self.next_partial_token;
        self.in_flight_partial = None;
        self.deferred_partial = None;
        self.last_partial_sent = None;
        self.last_preview = None;
    }

    fn maybe_dispatch_partial(&mut self) {
        if !self.partial_enabled
            || !self.pending_finals.is_empty()
            || !self.deferred_finals.is_empty()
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

    fn update_last_incomplete(&mut self, caption_id: u64, text: &str, words: usize) {
        if is_incomplete_clause_for_lang(text, &self.pair.source) {
            self.last_incomplete = Some(IncompleteClause {
                caption_id,
                text: text.trim().to_owned(),
                words,
                at: Instant::now(),
            });
        } else {
            self.last_incomplete = None;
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

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{3040}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{AC00}'..='\u{D7AF}'
    )
}

fn is_partial_prefix(translated_source: &str, current_partial: &str) -> bool {
    let src = partial_dedup_key(translated_source);
    let cur = partial_dedup_key(current_partial);
    if src.is_empty() || cur.is_empty() {
        return false;
    }
    if cur == src {
        return true;
    }
    if let Some(rest) = cur.strip_prefix(&src) {
        return rest.starts_with(' ')
            || src.chars().next_back().is_some_and(is_cjk_char)
            || rest.chars().next().is_some_and(is_cjk_char);
    }
    false
}

fn capitalize_if_all_caps_source(raw_source: &str, translated: String) -> String {
    if normalize_source_for_mt(raw_source) == raw_source {
        return translated;
    }
    let Some((idx, ch)) = translated.char_indices().find(|(_, c)| {
        !c.is_whitespace() && !matches!(c, '"' | '\'' | '(' | '[' | '“' | '‘' | '«' | '「')
    }) else {
        return translated;
    };
    if !ch.is_lowercase() {
        return translated;
    }
    let mut out = String::with_capacity(translated.len());
    out.push_str(&translated[..idx]);
    out.extend(ch.to_uppercase());
    out.push_str(&translated[idx + ch.len_utf8()..]);
    out
}

pub(crate) fn partial_dedup_key(text: &str) -> String {
    collapse_lower(text)
        .trim_end_matches([',', '.', '!', '?', ';', ':'])
        .trim_end()
        .to_owned()
}

pub(crate) fn final_cache_key(pair: &LanguagePair, text: &str) -> String {
    let normalized = normalize_source_for_mt(text);
    format!(
        "{}:{}:{}",
        pair.source,
        pair.target,
        collapse_whitespace(&normalized)
    )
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
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);
        let mut captions = captions();

        captions.set_partial("good morning");
        coord.on_partial("good morning");
        let token = match jobs_rx.try_recv().unwrap() {
            TranslationJob::Partial { token, .. } => token,
            other => panic!("expected partial job, got {other:?}"),
        };
        updates_tx
            .send(TranslationUpdate::Partial {
                token,
                source: "good morning".into(),
                result: result(token as i64, "selamat pagi"),
            })
            .unwrap();
        assert!(coord.drain(&mut captions, Some(&storage), &HashMap::new()));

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
    fn matching_preview_is_promoted_and_persisted() {
        let (_tmp, storage) = TempDb::open();
        let session = storage
            .create_session("match-preview", "mock-asr", "default", Some("en".into()))
            .unwrap();
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);
        let mut captions = captions();

        captions.set_partial("Good morning");
        coord.on_partial("Good morning");
        let token = match jobs_rx.try_recv().unwrap() {
            TranslationJob::Partial { token, .. } => token,
            other => panic!("expected partial job, got {other:?}"),
        };
        updates_tx
            .send(TranslationUpdate::Partial {
                token,
                source: "Good morning".into(),
                result: result(token as i64, "  selamat   pagi "),
            })
            .unwrap();
        assert!(coord.drain(&mut captions, Some(&storage), &HashMap::new()));

        // Same normalized source fingerprint (pair + normalize_source_for_mt + collapse_whitespace).
        let (id, seg) = add_final(&mut captions, "Good   morning", 0, 1200);
        let db_id = storage.append_final(session.id, &seg).unwrap();
        coord.on_final(id, &seg.text, &mut captions, Some(&storage), Some(db_id));

        assert!(
            jobs_rx.try_recv().is_err(),
            "must promote without resubmitting"
        );
        assert_eq!(coord.pending_finals(), 0);
        let line = &captions.snapshot().finals[0];
        assert_eq!(line.translated_text.as_deref(), Some("selamat pagi"));
        assert_eq!(line.translation_status, TranslationStatus::Completed);
        let rows = storage.segments(session.id).unwrap();
        assert_eq!(rows[0].translated_text.as_deref(), Some("selamat pagi"));
    }

    #[test]
    fn mismatching_preview_is_not_promoted_and_triggers_final_translation() {
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);
        let mut captions = captions();

        captions.set_partial("hello");
        coord.on_partial("hello");
        let token = match jobs_rx.try_recv().unwrap() {
            TranslationJob::Partial { token, .. } => token,
            other => panic!("expected partial job, got {other:?}"),
        };
        updates_tx
            .send(TranslationUpdate::Partial {
                token,
                source: "hello".into(),
                result: result(token as i64, "halo"),
            })
            .unwrap();
        assert!(coord.drain(&mut captions, None, &HashMap::new()));

        // Even if captions carries a preview for the finalized text without a matching
        // coordinator fingerprint, on_final must clear it and submit a real Final job.
        captions.set_preview("hello world".into(), "halo salah".into());
        let (id, seg) = add_final(&mut captions, "hello world", 0, 1000);
        assert_eq!(captions.translation_for(id).as_deref(), Some("halo salah"));

        coord.on_final(id, &seg.text, &mut captions, None, None);

        let line = &captions.snapshot().finals[0];
        assert_eq!(line.translated_text, None);
        assert_eq!(line.translation_status, TranslationStatus::Pending);
        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final {
                segment_id, text, ..
            } => {
                assert_eq!(segment_id, id as i64);
                assert_eq!(text, "hello world");
            }
            other => panic!("expected final job, got {other:?}"),
        }

        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id as i64,
                result: result(id as i64, "halo dunia"),
            })
            .unwrap();
        assert!(coord.drain(&mut captions, None, &HashMap::new()));
        let line = &captions.snapshot().finals[0];
        assert_eq!(line.translated_text.as_deref(), Some("halo dunia"));
        assert_eq!(line.translation_status, TranslationStatus::Completed);
    }

    #[test]
    fn stale_partial_is_rejected_when_caption_partial_has_advanced() {
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);
        let mut captions = captions();

        captions.set_partial("hello");
        coord.on_partial("hello");
        let token1 = match jobs_rx.try_recv().unwrap() {
            TranslationJob::Partial { token, .. } => token,
            other => panic!("expected partial job, got {other:?}"),
        };

        // ASR revises the prefix while token1 is still in flight; new partial stays deferred.
        captions.set_partial("goodbye world");
        coord.on_partial("goodbye world");
        assert!(jobs_rx.try_recv().is_err());

        updates_tx
            .send(TranslationUpdate::Partial {
                token: token1,
                source: "hello".into(),
                result: result(token1 as i64, "halo"),
            })
            .unwrap();
        assert!(!coord.drain(&mut captions, None, &HashMap::new()));
        assert_eq!(captions.snapshot().partial_translation, None);
        assert_eq!(coord.last_preview, None);
        assert!(coord.in_flight_partial.is_none());
    }

    #[test]
    fn failed_final_clears_translated_text_so_ui_falls_back_to_source() {
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();

        let (id, seg) = add_final(&mut captions, "hello world", 0, 1000);
        coord.on_final(id, &seg.text, &mut captions, None, None);
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { .. })
        ));
        // Seed a prior translation to confirm failure explicitly clears it to None (not Some("")).
        captions.set_translation(id, "stale".into(), TranslationStatus::Pending);

        updates_tx
            .send(TranslationUpdate::Failed {
                segment_id: Some(id as i64),
                message: "timeout".into(),
            })
            .unwrap();
        assert!(coord.drain(&mut captions, None, &HashMap::new()));

        let line = &captions.snapshot().finals[0];
        assert_eq!(line.translated_text, None);
        assert_eq!(line.translation_status, TranslationStatus::Failed);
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

        let (id2, seg2) = add_final(&mut captions, "  Thank   you ", 1500, 2500);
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

    #[test]
    fn incomplete_clause_groups_with_next_final_and_refines_parent_and_sqlite() {
        let (_tmp, storage) = TempDb::open();
        let session = storage
            .create_session("ctx-join", "mock-asr", "default", Some("en".into()))
            .unwrap();
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();
        let mut segment_ids = HashMap::new();

        let (id1, seg1) = add_final(&mut captions, "Because the server crashed", 0, 1000);
        let db1 = storage.append_final(session.id, &seg1).unwrap();
        segment_ids.insert(id1, db1);
        coord.on_final(id1, &seg1.text, &mut captions, Some(&storage), Some(db1));

        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final {
                segment_id, text, ..
            } => {
                assert_eq!(segment_id, id1 as i64);
                assert_eq!(text, "Because the server crashed");
            }
            other => panic!("expected standalone final job for S1, got {other:?}"),
        }

        let (id2, seg2) = add_final(&mut captions, "we restarted the service.", 1000, 2000);
        let db2 = storage.append_final(session.id, &seg2).unwrap();
        segment_ids.insert(id2, db2);
        coord.on_final(id2, &seg2.text, &mut captions, Some(&storage), Some(db2));

        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final {
                segment_id, text, ..
            } => {
                assert_eq!(segment_id, id2 as i64);
                assert_eq!(
                    text,
                    "Because the server crashed, we restarted the service."
                );
            }
            other => panic!("expected joined final job for S2, got {other:?}"),
        }

        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id1 as i64,
                result: result(id1 as i64, "karena server rusak"),
            })
            .unwrap();
        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id2 as i64,
                result: result(
                    id2 as i64,
                    "Karena servernya mati, kami menyalakan layanan.",
                ),
            })
            .unwrap();

        assert!(coord.drain(&mut captions, Some(&storage), &segment_ids));
        assert_eq!(coord.pending_finals(), 0);

        let finals = captions.snapshot().finals;
        assert_eq!(
            finals[0].translated_text.as_deref(),
            Some("Karena servernya mati,")
        );
        assert_eq!(finals[0].translation_status, TranslationStatus::Completed);
        assert_eq!(
            finals[1].translated_text.as_deref(),
            Some("kami menyalakan layanan.")
        );
        assert_eq!(finals[1].translation_status, TranslationStatus::Completed);

        let rows = storage.segments(session.id).unwrap();
        assert_eq!(
            rows[0].translated_text.as_deref(),
            Some("Karena servernya mati,")
        );
        assert_eq!(
            rows[1].translated_text.as_deref(),
            Some("kami menyalakan layanan.")
        );
    }

    #[test]
    fn contextual_join_falls_back_to_standalone_when_output_unsplittable() {
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();

        let (id1, seg1) = add_final(&mut captions, "Because the server crashed", 0, 1000);
        coord.on_final(id1, &seg1.text, &mut captions, None, None);
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { .. })
        ));

        let (id2, seg2) = add_final(&mut captions, "we restarted the service.", 1000, 2000);
        coord.on_final(id2, &seg2.text, &mut captions, None, None);
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { text, .. })
                if text == "Because the server crashed, we restarted the service."
        ));

        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id1 as i64,
                result: result(id1 as i64, "karena server mati"),
            })
            .unwrap();
        // Missing comma/semicolon triggers standalone fallback for S2.
        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id2 as i64,
                result: result(id2 as i64, "karena server mati kami menyalakan layanan"),
            })
            .unwrap();

        assert!(coord.drain(&mut captions, None, &HashMap::new()));
        assert_eq!(coord.pending_finals(), 1);
        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final {
                segment_id, text, ..
            } => {
                assert_eq!(segment_id, id2 as i64);
                assert_eq!(text, "we restarted the service.");
            }
            other => panic!("expected standalone fallback job for S2, got {other:?}"),
        }

        // Parent keeps its standalone translation and is not overwritten.
        assert_eq!(
            captions.snapshot().finals[0].translated_text.as_deref(),
            Some("karena server mati")
        );

        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id2 as i64,
                result: result(id2 as i64, "kami menyalakan layanan."),
            })
            .unwrap();

        assert!(coord.drain(&mut captions, None, &HashMap::new()));
        assert_eq!(coord.pending_finals(), 0);
        let finals = captions.snapshot().finals;
        assert_eq!(
            finals[0].translated_text.as_deref(),
            Some("karena server mati")
        );
        assert_eq!(
            finals[1].translated_text.as_deref(),
            Some("kami menyalakan layanan.")
        );
    }

    #[test]
    fn complete_sentence_does_not_trigger_contextual_join() {
        let (queue, _updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();

        let (id1, seg1) = add_final(&mut captions, "Because the server crashed.", 0, 1000);
        coord.on_final(id1, &seg1.text, &mut captions, None, None);
        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final { text, .. } => assert_eq!(text, "Because the server crashed."),
            other => panic!("expected final job, got {other:?}"),
        }

        let (id2, seg2) = add_final(&mut captions, "We restarted the service.", 1000, 2000);
        coord.on_final(id2, &seg2.text, &mut captions, None, None);
        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final { text, .. } => assert_eq!(text, "We restarted the service."),
            other => panic!("expected standalone final job, got {other:?}"),
        }
    }

    #[test]
    fn contextual_join_does_not_chain_past_two_segments() {
        let (queue, _updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();

        let (id1, seg1) = add_final(&mut captions, "Because the server crashed", 0, 1000);
        coord.on_final(id1, &seg1.text, &mut captions, None, None);
        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final { text, .. } => assert_eq!(text, "Because the server crashed"),
            other => panic!("expected final job 1, got {other:?}"),
        }

        // Second segment is also incomplete and joins with S1.
        let (id2, seg2) = add_final(&mut captions, "while we deployed and", 1000, 2000);
        coord.on_final(id2, &seg2.text, &mut captions, None, None);
        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final { text, .. } => {
                assert_eq!(text, "Because the server crashed, while we deployed and");
            }
            other => panic!("expected joined job 2, got {other:?}"),
        }

        // Third segment must NOT chain onto the already-joined S2.
        let (id3, seg3) = add_final(&mut captions, "alerts started firing.", 2000, 3000);
        coord.on_final(id3, &seg3.text, &mut captions, None, None);
        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final { text, .. } => assert_eq!(text, "alerts started firing."),
            other => panic!("expected standalone job 3, got {other:?}"),
        }
    }

    #[test]
    fn queue_saturation_defers_and_recovers_all_finals_without_loss() {
        use std::sync::{Arc, Condvar, Mutex};

        use crate::translation::{TRANSLATION_QUEUE_CAPACITY, TranslationSchedulerConfig};

        // Block the first worker item until all finals are submitted so saturation is deterministic.
        struct GatedProvider {
            gate: Arc<(Mutex<(bool, bool)>, Condvar)>,
        }

        impl TranslationProvider for GatedProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                unreachable!()
            }

            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                let (lock, cv) = &*self.gate;
                let mut state = lock.lock().unwrap();
                if !state.0 {
                    state.0 = true;
                    cv.notify_all();
                    while !state.1 {
                        state = cv.wait(state).unwrap();
                    }
                }
                drop(state);
                Ok(result(request.segment_id, &format!("id:{}", request.text)))
            }
        }

        let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let config = TranslationSchedulerConfig {
            max_batch_size: 1,
            max_batch_wait_ms: 0,
            ..TranslationSchedulerConfig::default()
        };
        let queue = TranslationQueue::new_with_config(GatedProvider { gate: gate.clone() }, config);
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = Captions::new(CaptionConfig {
            max_lines: 32,
            show_partial: false,
        });

        let total = 24usize;
        assert!(total > TRANSLATION_QUEUE_CAPACITY);
        let mut expected = Vec::with_capacity(total);
        for i in 0..total {
            let text = format!("Sentence number {i}.");
            let (id, seg) = add_final(&mut captions, &text, (i as u64) * 500, (i as u64 + 1) * 500);
            expected.push((id, format!("id:{text}")));
            coord.on_final(id, &seg.text, &mut captions, None, None);
            if i == 0 {
                let (lock, cv) = &*gate;
                let state = lock.lock().unwrap();
                let (state, timeout) = cv
                    .wait_timeout_while(state, Duration::from_secs(2), |s| !s.0)
                    .unwrap();
                assert!(!timeout.timed_out() && state.0);
            }
        }

        assert!(coord.metrics().queue_saturations > 0);
        assert!(!coord.deferred_finals.is_empty());

        {
            let (lock, cv) = &*gate;
            let mut state = lock.lock().unwrap();
            state.1 = true;
            cv.notify_all();
        }

        let deadline = Instant::now() + Duration::from_secs(5);
        while coord.pending_finals() > 0 && Instant::now() < deadline {
            coord.drain(&mut captions, None, &HashMap::new());
            if coord.pending_finals() > 0 {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        assert_eq!(coord.pending_finals(), 0);

        let snap = captions.snapshot();
        assert_eq!(snap.finals.len(), total);
        for (line, (id, tr)) in snap.finals.iter().zip(expected.iter()) {
            assert_eq!(line.id, *id);
            assert_eq!(line.translation_status, TranslationStatus::Completed);
            assert_eq!(line.translated_text.as_deref(), Some(tr.as_str()));
        }

        let metrics = coord.metrics();
        assert!(metrics.queue_saturations > 0);
        assert!(metrics.retried_finals > 0);
        assert_eq!(metrics.dropped_finals, 0);
        assert_eq!(metrics.completed_finals, total as u64);

        coord.shutdown_and_drain(&mut captions, None, &HashMap::new());
    }

    #[test]
    fn deferred_finals_remains_strictly_bounded_past_capacity() {
        use crate::translation::TRANSLATION_QUEUE_CAPACITY;

        let (queue, _updates_tx, _jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let overflow = 4usize;
        let total = TRANSLATION_QUEUE_CAPACITY + MAX_DEFERRED_FINALS + overflow;
        let mut captions = Captions::new(CaptionConfig {
            max_lines: total + 4,
            show_partial: false,
        });

        let mut ids = Vec::with_capacity(total);
        for i in 0..total {
            let text = format!("Paused item {i}.");
            let (id, seg) = add_final(&mut captions, &text, (i as u64) * 100, (i as u64 + 1) * 100);
            ids.push(id);
            coord.on_final(id, &seg.text, &mut captions, None, None);
        }

        assert!(coord.deferred_finals.len() <= MAX_DEFERRED_FINALS);
        assert_eq!(coord.deferred_finals.len(), MAX_DEFERRED_FINALS);
        assert_eq!(coord.metrics().dropped_finals, overflow as u64);
        assert!(coord.metrics().queue_saturations > 0);

        // Oldest deferred entries (right after the 16 queued in the channel) were evicted and marked Failed.
        let snap = captions.snapshot();
        for evicted_id in &ids[TRANSLATION_QUEUE_CAPACITY..TRANSLATION_QUEUE_CAPACITY + overflow] {
            let line = snap.finals.iter().find(|l| l.id == *evicted_id).unwrap();
            assert_eq!(line.translation_status, TranslationStatus::Failed);
            assert_eq!(line.translated_text, None);
        }
    }

    #[test]
    fn shutdown_drains_queued_finals_without_dropping_them() {
        use crate::translation::TranslationSchedulerConfig;

        struct DelayedProvider {
            delay: Duration,
        }

        impl TranslationProvider for DelayedProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                unreachable!()
            }

            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                std::thread::sleep(self.delay);
                Ok(result(request.segment_id, &format!("id:{}", request.text)))
            }
        }

        let config = TranslationSchedulerConfig {
            max_batch_size: 2,
            max_batch_wait_ms: 0,
            ..TranslationSchedulerConfig::default()
        };
        let queue = TranslationQueue::new_with_config(
            DelayedProvider {
                delay: Duration::from_millis(15),
            },
            config,
        );
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = Captions::new(CaptionConfig {
            max_lines: 16,
            show_partial: false,
        });

        let mut expected = Vec::new();
        for i in 0..8usize {
            let text = format!("Shutdown item {i}.");
            let (id, seg) = add_final(&mut captions, &text, (i as u64) * 500, (i as u64 + 1) * 500);
            expected.push((id, format!("id:{text}")));
            coord.on_final(id, &seg.text, &mut captions, None, None);
        }

        coord.shutdown_and_drain(&mut captions, None, &HashMap::new());
        assert_eq!(coord.pending_finals(), 0);

        let snap = captions.snapshot();
        assert_eq!(snap.finals.len(), 8);
        for (line, (id, tr)) in snap.finals.iter().zip(expected.iter()) {
            assert_eq!(line.id, *id);
            assert_eq!(line.translation_status, TranslationStatus::Completed);
            assert_eq!(line.translated_text.as_deref(), Some(tr.as_str()));
        }

        let metrics = coord.metrics();
        assert_eq!(metrics.completed_finals, 8);
        assert_eq!(metrics.dropped_finals, 0);
    }

    #[test]
    fn shutdown_and_drain_completes_contextual_standalone_fallback() {
        use crate::translation::TranslationSchedulerConfig;

        struct UnsplittableJoinProvider;

        impl TranslationProvider for UnsplittableJoinProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                unreachable!()
            }

            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                if request.text.contains(',') {
                    std::thread::sleep(Duration::from_millis(15));
                    // Omit comma/semicolon so split_contextual_translation returns None.
                    Ok(result(
                        request.segment_id,
                        "karena server mati kami menyalakan layanan",
                    ))
                } else {
                    Ok(result(request.segment_id, &format!("id:{}", request.text)))
                }
            }
        }

        let config = TranslationSchedulerConfig {
            max_batch_size: 1,
            max_batch_wait_ms: 0,
            ..TranslationSchedulerConfig::default()
        };
        let queue = TranslationQueue::new_with_config(UnsplittableJoinProvider, config);
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();

        let (id1, seg1) = add_final(&mut captions, "Because the server crashed", 0, 1000);
        coord.on_final(id1, &seg1.text, &mut captions, None, None);

        let (id2, seg2) = add_final(&mut captions, "we restarted the service.", 1000, 2000);
        coord.on_final(id2, &seg2.text, &mut captions, None, None);

        coord.shutdown_and_drain(&mut captions, None, &HashMap::new());
        assert_eq!(coord.pending_finals(), 0);

        let snap = captions.snapshot();
        assert_eq!(snap.finals[0].id, id1);
        assert_eq!(
            snap.finals[0].translation_status,
            TranslationStatus::Completed
        );
        assert_eq!(
            snap.finals[0].translated_text.as_deref(),
            Some("id:Because the server crashed")
        );
        assert_eq!(snap.finals[1].id, id2);
        assert_eq!(
            snap.finals[1].translation_status,
            TranslationStatus::Completed
        );
        assert_eq!(
            snap.finals[1].translated_text.as_deref(),
            Some("id:we restarted the service.")
        );

        let metrics = coord.metrics();
        assert_eq!(metrics.dropped_finals, 0);
        assert_eq!(metrics.failed_finals, 0);
    }

    #[test]
    fn out_of_order_parent_completion_does_not_overwrite_contextual_refinement() {
        let (_tmp, storage) = TempDb::open();
        let session = storage
            .create_session("ooo-ctx", "mock-asr", "default", Some("en".into()))
            .unwrap();
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();
        let mut segment_ids = HashMap::new();

        let (id1, seg1) = add_final(&mut captions, "Because the server crashed", 0, 1000);
        let db1 = storage.append_final(session.id, &seg1).unwrap();
        segment_ids.insert(id1, db1);
        coord.on_final(id1, &seg1.text, &mut captions, Some(&storage), Some(db1));
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { segment_id, text, .. })
                if segment_id == id1 as i64 && text == "Because the server crashed"
        ));

        let (id2, seg2) = add_final(&mut captions, "we restarted the service.", 1000, 2000);
        let db2 = storage.append_final(session.id, &seg2).unwrap();
        segment_ids.insert(id2, db2);
        coord.on_final(id2, &seg2.text, &mut captions, Some(&storage), Some(db2));
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { segment_id, text, .. })
                if segment_id == id2 as i64
                    && text == "Because the server crashed, we restarted the service."
        ));

        // Contextual S2 arrives BEFORE standalone S1.
        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id2 as i64,
                result: result(
                    id2 as i64,
                    "Karena servernya mati, kami menyalakan layanan.",
                ),
            })
            .unwrap();
        assert!(coord.drain(&mut captions, Some(&storage), &segment_ids));

        // Late standalone S1 arrives after refinement.
        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id1 as i64,
                result: result(id1 as i64, "karena server rusak"),
            })
            .unwrap();
        assert!(!coord.drain(&mut captions, Some(&storage), &segment_ids));
        assert_eq!(coord.pending_finals(), 0);

        let finals = captions.snapshot().finals;
        assert_eq!(finals[0].id, id1);
        assert_eq!(
            finals[0].translated_text.as_deref(),
            Some("Karena servernya mati,")
        );
        assert_eq!(finals[0].translation_status, TranslationStatus::Completed);
        assert_eq!(finals[1].id, id2);
        assert_eq!(
            finals[1].translated_text.as_deref(),
            Some("kami menyalakan layanan.")
        );
        assert_eq!(finals[1].translation_status, TranslationStatus::Completed);

        let rows = storage.segments(session.id).unwrap();
        assert_eq!(
            rows[0].translated_text.as_deref(),
            Some("Karena servernya mati,")
        );
        assert_eq!(
            rows[1].translated_text.as_deref(),
            Some("kami menyalakan layanan.")
        );
    }

    #[test]
    fn concurrent_finals_cache_hits_previews_and_sqlite_preserve_exact_ordering() {
        let (_tmp, storage) = TempDb::open();
        let session = storage
            .create_session("ordering", "mock-asr", "default", Some("en".into()))
            .unwrap();
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);
        let mut captions = Captions::new(CaptionConfig {
            max_lines: 16,
            show_partial: true,
        });
        let mut segment_ids = HashMap::new();

        // Dispatch a partial preview that will arrive late after finals complete.
        captions.set_partial("stale preview phrase");
        coord.on_partial("stale preview phrase");
        let stale_token = match jobs_rx.try_recv().unwrap() {
            TranslationJob::Partial { token, .. } => token,
            other => panic!("expected partial job, got {other:?}"),
        };

        // Prime cache with segment 0.
        let (id0, seg0) = add_final(&mut captions, "System is ready.", 0, 500);
        let db0 = storage.append_final(session.id, &seg0).unwrap();
        segment_ids.insert(id0, db0);
        coord.on_final(id0, &seg0.text, &mut captions, Some(&storage), Some(db0));
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { segment_id, .. }) if segment_id == id0 as i64
        ));
        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id0 as i64,
                result: result(id0 as i64, "Sistem siap."),
            })
            .unwrap();
        assert!(coord.drain(&mut captions, Some(&storage), &segment_ids));

        // Enqueue 5 concurrent finals, with segment 3 hitting the cache for "System is ready.".
        let (id1, seg1) = add_final(&mut captions, "First update.", 500, 1000);
        let (id2, seg2) = add_final(&mut captions, "Second update.", 1000, 1500);
        let (id3, seg3) = add_final(&mut captions, "System is ready.", 1500, 2000);
        let (id4, seg4) = add_final(&mut captions, "Fourth update.", 2000, 2500);
        let (id5, seg5) = add_final(&mut captions, "Fifth update.", 2500, 3000);

        for (id, seg) in [
            (id1, &seg1),
            (id2, &seg2),
            (id3, &seg3),
            (id4, &seg4),
            (id5, &seg5),
        ] {
            let db_id = storage.append_final(session.id, seg).unwrap();
            segment_ids.insert(id, db_id);
            coord.on_final(id, &seg.text, &mut captions, Some(&storage), Some(db_id));
        }

        // Complete the 4 queued finals in scrambled/reverse order interleaved with the stale preview.
        for (id, tr) in [
            (id4, "Pembaruan keempat."),
            (id2, "Pembaruan kedua."),
            (id5, "Pembaruan kelima."),
            (id1, "Pembaruan pertama."),
        ] {
            updates_tx
                .send(TranslationUpdate::Final {
                    segment_id: id as i64,
                    result: result(id as i64, tr),
                })
                .unwrap();
        }
        updates_tx
            .send(TranslationUpdate::Partial {
                token: stale_token,
                source: "stale preview phrase".into(),
                result: result(stale_token as i64, "pratinjau basi"),
            })
            .unwrap();

        assert!(coord.drain(&mut captions, Some(&storage), &segment_ids));
        assert_eq!(coord.pending_finals(), 0);

        let expected = [
            (id0, "Sistem siap."),
            (id1, "Pembaruan pertama."),
            (id2, "Pembaruan kedua."),
            (id3, "Sistem siap."),
            (id4, "Pembaruan keempat."),
            (id5, "Pembaruan kelima."),
        ];

        let snap = captions.snapshot();
        assert_eq!(snap.partial_translation, None);
        assert_eq!(snap.finals.len(), expected.len());
        for (line, (id, tr)) in snap.finals.iter().zip(expected.iter()) {
            assert_eq!(line.id, *id);
            assert_eq!(line.translation_status, TranslationStatus::Completed);
            assert_eq!(line.translated_text.as_deref(), Some(*tr));
        }

        let rows = storage.segments(session.id).unwrap();
        assert_eq!(rows.len(), expected.len());
        for (row, (_, tr)) in rows.iter().zip(expected.iter()) {
            assert_eq!(row.translated_text.as_deref(), Some(*tr));
        }
    }

    #[test]
    fn contextual_join_skipped_when_child_has_internal_comma() {
        let (queue, _updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();

        let (id1, seg1) = add_final(&mut captions, "Because the server crashed", 0, 1000);
        coord.on_final(id1, &seg1.text, &mut captions, None, None);
        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final {
                segment_id, text, ..
            } => {
                assert_eq!(segment_id, id1 as i64);
                assert_eq!(text, "Because the server crashed");
            }
            other => panic!("expected standalone parent job, got {other:?}"),
        }

        let (id2, seg2) = add_final(&mut captions, "we paused, then restarted.", 1000, 2000);
        coord.on_final(id2, &seg2.text, &mut captions, None, None);
        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final {
                segment_id, text, ..
            } => {
                assert_eq!(segment_id, id2 as i64);
                assert_eq!(text, "we paused, then restarted.");
            }
            other => panic!("expected standalone child job, got {other:?}"),
        }
    }

    #[test]
    fn shutdown_and_drain_does_not_deadlock_when_updates_buffer_is_nearly_full() {
        use std::sync::mpsc;

        use crate::translation::{
            TRANSLATION_QUEUE_CAPACITY, TRANSLATION_UPDATES_CAPACITY, TranslationSchedulerConfig,
        };

        struct CountingProvider {
            completed_tx: mpsc::Sender<i64>,
        }

        impl TranslationProvider for CountingProvider {
            fn metadata(&self) -> &TranslationModelMetadata {
                unreachable!()
            }

            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, TranslationError> {
                let res = result(request.segment_id, &format!("id:{}", request.text));
                let _ = self.completed_tx.send(request.segment_id);
                Ok(res)
            }
        }

        let (completed_tx, completed_rx) = mpsc::channel();
        let config = TranslationSchedulerConfig {
            max_batch_size: 1,
            max_batch_wait_ms: 0,
            ..TranslationSchedulerConfig::default()
        };
        let queue = TranslationQueue::new_with_config(CountingProvider { completed_tx }, config);
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let prefill = 54usize;
        let in_flight = TRANSLATION_QUEUE_CAPACITY;
        let total = prefill + in_flight;
        assert!(prefill < TRANSLATION_UPDATES_CAPACITY);
        assert!(total > TRANSLATION_UPDATES_CAPACITY);

        let mut captions = Captions::new(CaptionConfig {
            max_lines: total + 4,
            show_partial: false,
        });
        let mut expected = Vec::with_capacity(total);

        for i in 0..prefill {
            let text = format!("Prefill item {i}.");
            let (id, seg) = add_final(&mut captions, &text, (i as u64) * 100, (i as u64 + 1) * 100);
            expected.push((id, format!("id:{text}")));
            coord.on_final(id, &seg.text, &mut captions, None, None);
            // Wait per item so prefill never saturates the 16-slot job queue into deferred_finals.
            completed_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        }

        // Now enqueue 16 more finals without draining `updates`, filling the 64-slot buffer
        // and blocking the worker on updates.send().
        for i in prefill..total {
            let text = format!("Flight item {i}.");
            let (id, seg) = add_final(&mut captions, &text, (i as u64) * 100, (i as u64 + 1) * 100);
            expected.push((id, format!("id:{text}")));
            coord.on_final(id, &seg.text, &mut captions, None, None);
        }
        for _ in prefill..TRANSLATION_UPDATES_CAPACITY {
            completed_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        }

        let (done_tx, done_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            coord.shutdown_and_drain(&mut captions, None, &HashMap::new());
            let _ = done_tx.send((coord.pending_finals(), captions.snapshot(), coord.metrics()));
        });

        let (pending, snap, metrics) = done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("shutdown_and_drain deadlocked with nearly-full updates buffer");
        handle.join().unwrap();

        assert_eq!(pending, 0);
        assert_eq!(snap.finals.len(), total);
        for (line, (id, tr)) in snap.finals.iter().zip(expected.iter()) {
            assert_eq!(line.id, *id);
            assert_eq!(line.translation_status, TranslationStatus::Completed);
            assert_eq!(line.translated_text.as_deref(), Some(tr.as_str()));
        }
        assert_eq!(metrics.completed_finals, total as u64);
        assert_eq!(metrics.dropped_finals, 0);
    }

    #[test]
    fn long_pause_between_incomplete_clause_and_next_final_prevents_join() {
        let (queue, _updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();

        let (id1, seg1) = add_final(&mut captions, "Because the server crashed", 0, 1000);
        coord.on_final(id1, &seg1.text, &mut captions, None, None);
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { segment_id, text, .. })
                if segment_id == id1 as i64 && text == "Because the server crashed"
        ));

        // Simulate a pause longer than CONTEXT_WINDOW (4s).
        coord.last_incomplete.as_mut().unwrap().at =
            Instant::now() - CONTEXT_WINDOW - Duration::from_millis(50);

        let (id2, seg2) = add_final(&mut captions, "we restarted the service.", 6000, 7000);
        coord.on_final(id2, &seg2.text, &mut captions, None, None);
        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final {
                segment_id, text, ..
            } => {
                assert_eq!(segment_id, id2 as i64);
                assert_eq!(text, "we restarted the service.");
            }
            other => panic!("expected standalone child job after long pause, got {other:?}"),
        }
    }

    #[test]
    fn unrelated_question_after_incomplete_clause_is_not_joined() {
        let (queue, _updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();

        let (id1, seg1) = add_final(&mut captions, "Because the server restarted", 0, 1000);
        coord.on_final(id1, &seg1.text, &mut captions, None, None);
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { segment_id, text, .. })
                if segment_id == id1 as i64 && text == "Because the server restarted"
        ));

        let (id2, seg2) = add_final(&mut captions, "Where are the logs?", 1000, 2000);
        coord.on_final(id2, &seg2.text, &mut captions, None, None);
        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final {
                segment_id, text, ..
            } => {
                assert_eq!(segment_id, id2 as i64);
                assert_eq!(text, "Where are the logs?");
            }
            other => panic!("expected standalone question job, got {other:?}"),
        }
    }

    #[test]
    fn deferred_metrics_track_depth_peak_enqueued_retried_and_dropped() {
        use crate::translation::TRANSLATION_QUEUE_CAPACITY;

        let (queue, _updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let overflow = 2usize;
        let total = TRANSLATION_QUEUE_CAPACITY + MAX_DEFERRED_FINALS + overflow;
        let mut captions = Captions::new(CaptionConfig {
            max_lines: total + 4,
            show_partial: false,
        });

        for i in 0..total {
            let text = format!("Deferred metric item {i}.");
            let (id, seg) = add_final(&mut captions, &text, (i as u64) * 100, (i as u64 + 1) * 100);
            coord.on_final(id, &seg.text, &mut captions, None, None);
        }

        let peak_metrics = coord.metrics();
        assert_eq!(
            peak_metrics.deferred_enqueued_finals,
            (MAX_DEFERRED_FINALS + overflow) as u64
        );
        assert_eq!(
            peak_metrics.deferred_queue_depth,
            MAX_DEFERRED_FINALS as u64
        );
        assert_eq!(
            peak_metrics.peak_deferred_queue_depth,
            MAX_DEFERRED_FINALS as u64
        );
        assert_eq!(peak_metrics.dropped_finals, overflow as u64);
        assert_eq!(peak_metrics.retried_finals, 0);

        // Drain the channel in two waves to flush all 32 surviving deferred finals.
        for _ in 0..TRANSLATION_QUEUE_CAPACITY {
            assert!(jobs_rx.try_recv().is_ok());
        }
        coord.drain(&mut captions, None, &HashMap::new());
        let mid_metrics = coord.metrics();
        assert_eq!(
            mid_metrics.retried_finals,
            TRANSLATION_QUEUE_CAPACITY as u64
        );
        assert_eq!(
            mid_metrics.deferred_queue_depth,
            (MAX_DEFERRED_FINALS - TRANSLATION_QUEUE_CAPACITY) as u64
        );
        assert_eq!(
            mid_metrics.peak_deferred_queue_depth,
            MAX_DEFERRED_FINALS as u64
        );

        for _ in 0..TRANSLATION_QUEUE_CAPACITY {
            assert!(jobs_rx.try_recv().is_ok());
        }
        coord.drain(&mut captions, None, &HashMap::new());
        let done_metrics = coord.metrics();
        assert_eq!(done_metrics.retried_finals, MAX_DEFERRED_FINALS as u64);
        assert_eq!(done_metrics.deferred_queue_depth, 0);
        assert_eq!(
            done_metrics.peak_deferred_queue_depth,
            MAX_DEFERRED_FINALS as u64
        );
        assert_eq!(done_metrics.dropped_finals, overflow as u64);
        assert_eq!(
            done_metrics.deferred_enqueued_finals,
            (MAX_DEFERRED_FINALS + overflow) as u64
        );
    }

    #[test]
    fn contextual_fallback_uses_final_cache_without_resubmitting() {
        let (_tmp, storage) = TempDb::open();
        let session = storage
            .create_session("ctx-cache", "mock-asr", "default", Some("en".into()))
            .unwrap();
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();
        let mut segment_ids = HashMap::new();

        let (id1, seg1) = add_final(&mut captions, "Because the server crashed", 0, 1000);
        let db1 = storage.append_final(session.id, &seg1).unwrap();
        segment_ids.insert(id1, db1);
        coord.on_final(id1, &seg1.text, &mut captions, Some(&storage), Some(db1));
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { segment_id, .. }) if segment_id == id1 as i64
        ));

        let (id2, seg2) = add_final(&mut captions, "we restarted the service.", 1000, 2000);
        let db2 = storage.append_final(session.id, &seg2).unwrap();
        segment_ids.insert(id2, db2);
        coord.on_final(id2, &seg2.text, &mut captions, Some(&storage), Some(db2));
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { segment_id, .. }) if segment_id == id2 as i64
        ));

        // Seed cache for child after the contextual join was already dispatched.
        coord.cache_insert(
            final_cache_key(&pair(), &seg2.text),
            "kami memulai ulang layanan.".into(),
        );
        // Send an unsplittable combined translation to trigger standalone fallback.
        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id2 as i64,
                result: result(id2 as i64, "tanpa tanda baca pemisah"),
            })
            .unwrap();

        assert!(coord.drain(&mut captions, Some(&storage), &segment_ids));
        assert!(
            jobs_rx.try_recv().is_err(),
            "cache hit on contextual fallback must not resubmit a job"
        );
        // Only the standalone parent remains pending; child completed from cache.
        assert!(!coord.pending_finals.contains_key(&id2));
        assert_eq!(coord.pending_finals(), 1);

        let line = captions
            .snapshot()
            .finals
            .into_iter()
            .find(|l| l.id == id2)
            .expect("child caption present");
        assert_eq!(line.translation_status, TranslationStatus::Completed);
        assert_eq!(
            line.translated_text.as_deref(),
            Some("kami memulai ulang layanan.")
        );

        let rows = storage.segments(session.id).unwrap();
        assert_eq!(
            rows.iter()
                .find(|r| r.id == db2)
                .and_then(|r| r.translated_text.as_deref()),
            Some("kami memulai ulang layanan.")
        );
    }

    #[test]
    fn shutdown_and_drain_marks_unflushed_deferred_finals_failed() {
        use crate::translation::TRANSLATION_QUEUE_CAPACITY;

        let (queue, _updates_tx, _jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let overflow = 3usize;
        let total = TRANSLATION_QUEUE_CAPACITY + overflow;
        let mut captions = Captions::new(CaptionConfig {
            max_lines: total + 4,
            show_partial: false,
        });

        let mut deferred_ids = Vec::new();
        for i in 0..total {
            let text = format!("Shutdown deferred item {i}.");
            let (id, seg) = add_final(&mut captions, &text, (i as u64) * 100, (i as u64 + 1) * 100);
            coord.on_final(id, &seg.text, &mut captions, None, None);
            if i >= TRANSLATION_QUEUE_CAPACITY {
                deferred_ids.push(id);
            }
        }
        assert_eq!(coord.metrics().deferred_queue_depth, overflow as u64);

        coord.shutdown_and_drain(&mut captions, None, &HashMap::new());

        let metrics = coord.metrics();
        assert_eq!(metrics.deferred_queue_depth, 0);
        assert_eq!(metrics.dropped_finals, overflow as u64);

        let finals = captions.snapshot().finals;
        for id in deferred_ids {
            let line = finals.iter().find(|l| l.id == id).expect("caption present");
            assert_eq!(line.translation_status, TranslationStatus::Failed);
            assert_eq!(line.translated_text, None);
        }
    }

    #[test]
    fn more_than_64_finals_all_complete_without_loss_during_session() {
        use crate::translation::TranslationSchedulerConfig;

        struct EchoProvider {
            metadata: TranslationModelMetadata,
        }

        impl TranslationProvider for EchoProvider {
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
        }

        let total = 80usize;
        let queue = TranslationQueue::new_with_config(
            EchoProvider {
                metadata: TranslationModelMetadata {
                    id: "mock-echo".into(),
                    pair: pair(),
                    size_bytes: 1024,
                    license: "MIT".into(),
                    local_path: PathBuf::from("/tmp/mock-echo"),
                },
            },
            TranslationSchedulerConfig {
                max_batch_size: 4,
                max_batch_wait_ms: 0,
                ..TranslationSchedulerConfig::default()
            },
        );
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = Captions::new(CaptionConfig {
            max_lines: total + 4,
            show_partial: false,
        });
        let segment_ids = HashMap::new();

        let mut submitted = Vec::with_capacity(total);
        for i in 0..total {
            let text = format!("Session sentence {i}.");
            let (id, seg) = add_final(&mut captions, &text, (i as u64) * 100, (i as u64 + 1) * 100);
            coord.on_final(id, &seg.text, &mut captions, None, None);
            submitted.push((id, text));
            if i % 8 == 7 {
                coord.drain(&mut captions, None, &segment_ids);
            }
        }

        coord.shutdown_and_drain(&mut captions, None, &segment_ids);

        assert_eq!(coord.pending_finals(), 0);
        let metrics = coord.metrics();
        assert_eq!(metrics.dropped_finals, 0);
        assert_eq!(metrics.deferred_queue_depth, 0);

        let finals = captions.snapshot().finals;
        assert_eq!(finals.len(), total);
        for (id, text) in submitted {
            let line = finals.iter().find(|l| l.id == id).expect("caption present");
            assert_eq!(line.translation_status, TranslationStatus::Completed);
            assert_eq!(
                line.translated_text.as_deref(),
                Some(format!("id:{text}").as_str())
            );
        }
    }

    #[test]
    fn shutdown_during_batch_inference_with_pending_and_deferred_reaches_terminal_states() {
        use crate::translation::TranslationSchedulerConfig;

        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();

        struct SlowBatchProvider {
            metadata: TranslationModelMetadata,
            release_rx: Option<std::sync::mpsc::Receiver<()>>,
        }

        impl TranslationProvider for SlowBatchProvider {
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
                _options: crate::translation::TranslationDecodeOptions,
            ) -> Vec<Result<TranslationResult, TranslationError>> {
                if let Some(rx) = self.release_rx.take() {
                    let _ = rx.recv();
                }
                std::thread::sleep(Duration::from_millis(5));
                requests.iter().map(|r| self.translate(r)).collect()
            }
        }

        let total = 24usize;
        let queue = TranslationQueue::new_with_config(
            SlowBatchProvider {
                metadata: TranslationModelMetadata {
                    id: "mock-slow".into(),
                    pair: pair(),
                    size_bytes: 1024,
                    license: "MIT".into(),
                    local_path: PathBuf::from("/tmp/mock-slow"),
                },
                release_rx: Some(release_rx),
            },
            TranslationSchedulerConfig {
                max_batch_size: 4,
                max_batch_wait_ms: 0,
                ..TranslationSchedulerConfig::default()
            },
        );
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = Captions::new(CaptionConfig {
            max_lines: total + 4,
            show_partial: false,
        });
        let segment_ids = HashMap::new();

        let mut submitted = Vec::with_capacity(total);
        for i in 0..total {
            let text = format!("Slow batch sentence {i}.");
            let (id, seg) = add_final(&mut captions, &text, (i as u64) * 100, (i as u64 + 1) * 100);
            coord.on_final(id, &seg.text, &mut captions, None, None);
            submitted.push((id, text));
        }

        assert!(!coord.pending_finals.is_empty());
        assert!(!coord.deferred_finals.is_empty());

        drop(release_tx);
        coord.shutdown_and_drain(&mut captions, None, &segment_ids);

        assert_eq!(coord.pending_finals(), 0);
        let metrics = coord.metrics();
        assert_eq!(metrics.deferred_queue_depth, 0);
        assert_eq!(metrics.dropped_finals, 0);

        let finals = captions.snapshot().finals;
        assert_eq!(finals.len(), total);
        for (id, text) in submitted {
            let line = finals.iter().find(|l| l.id == id).expect("caption present");
            assert_eq!(line.translation_status, TranslationStatus::Completed);
            assert_ne!(line.translation_status, TranslationStatus::Pending);
            assert_eq!(
                line.translated_text.as_deref(),
                Some(format!("id:{text}").as_str())
            );
        }
    }

    #[test]
    fn worker_termination_with_undelivered_results_fails_remaining_pending_finals() {
        use crate::translation::TRANSLATION_QUEUE_CAPACITY;

        fn setup_3_pending_2_deferred() -> (
            TranslationCoordinator,
            std::sync::mpsc::SyncSender<TranslationUpdate>,
            std::sync::mpsc::Receiver<TranslationJob>,
            Captions,
            Vec<u64>,
        ) {
            let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
            let mut coord = TranslationCoordinator::new(queue, pair(), false);
            let total = TRANSLATION_QUEUE_CAPACITY + 2;
            let mut captions = Captions::new(CaptionConfig {
                max_lines: total + 4,
                show_partial: false,
            });
            let mut ids = Vec::with_capacity(total);
            for i in 0..total {
                let text = format!("Worker crash item {i}.");
                let (id, seg) =
                    add_final(&mut captions, &text, (i as u64) * 100, (i as u64 + 1) * 100);
                coord.on_final(id, &seg.text, &mut captions, None, None);
                ids.push(id);
            }
            // Complete 13 of 16 pending items while keeping jobs_rx full so the 2 deferred stay deferred.
            for &id in &ids[..TRANSLATION_QUEUE_CAPACITY - 3] {
                updates_tx
                    .send(TranslationUpdate::Final {
                        segment_id: id as i64,
                        result: result(id as i64, &format!("id:{id}")),
                    })
                    .unwrap();
            }
            assert!(coord.drain(&mut captions, None, &HashMap::new()));
            assert_eq!(coord.pending_finals.len(), 3);
            assert_eq!(coord.deferred_finals.len(), 2);
            let remaining = ids[TRANSLATION_QUEUE_CAPACITY - 3..].to_vec();
            (coord, updates_tx, jobs_rx, captions, remaining)
        }

        // Path 1: drain() detects disconnected updates channel and fails all 5 remaining finals.
        let (mut coord, updates_tx, _jobs_rx, mut captions, remaining) =
            setup_3_pending_2_deferred();
        drop(updates_tx);
        assert!(coord.drain(&mut captions, None, &HashMap::new()));
        assert_eq!(coord.pending_finals(), 0);
        assert_eq!(coord.metrics().deferred_queue_depth, 0);
        assert_eq!(coord.metrics().dropped_finals, 2);
        let finals = captions.snapshot().finals;
        for id in remaining {
            let line = finals.iter().find(|l| l.id == id).expect("caption present");
            assert_eq!(line.translation_status, TranslationStatus::Failed);
            assert_eq!(line.translated_text, None);
        }

        // Path 2: shutdown_and_drain() also transitions all 5 remaining finals to Failed.
        let (mut coord, updates_tx, _jobs_rx, mut captions, remaining) =
            setup_3_pending_2_deferred();
        drop(updates_tx);
        coord.shutdown_and_drain(&mut captions, None, &HashMap::new());
        assert_eq!(coord.pending_finals(), 0);
        assert_eq!(coord.metrics().deferred_queue_depth, 0);
        assert_eq!(coord.metrics().dropped_finals, 2);
        let finals = captions.snapshot().finals;
        for id in remaining {
            let line = finals.iter().find(|l| l.id == id).expect("caption present");
            assert_eq!(line.translation_status, TranslationStatus::Failed);
            assert_eq!(line.translated_text, None);
        }
    }

    #[test]
    fn repeated_saturation_and_recovery_preserves_fifo_priority_and_metrics() {
        use crate::translation::TRANSLATION_QUEUE_CAPACITY;

        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);
        let overflow = 5usize;
        let per_wave = TRANSLATION_QUEUE_CAPACITY + MAX_DEFERRED_FINALS + overflow;
        let mut captions = Captions::new(CaptionConfig {
            max_lines: per_wave * 2 + 8,
            show_partial: true,
        });
        let segment_ids = HashMap::new();

        for wave in 0..2usize {
            let mut wave_ids = Vec::with_capacity(per_wave);
            for i in 0..per_wave {
                let ts = ((wave * per_wave + i) as u64) * 100;
                let text = format!("Wave {wave} sentence {i}.");
                let (id, seg) = add_final(&mut captions, &text, ts, ts + 90);
                coord.on_final(id, &seg.text, &mut captions, None, None);
                wave_ids.push(id);
                if i % 5 == 0 {
                    coord.on_partial(&format!("wave {wave} preview {i}"));
                }
            }

            // Oldest deferred entries (16..21) are evicted under Drop-Oldest Bounded FIFO.
            let evicted_ids: Vec<u64> = wave_ids
                [TRANSLATION_QUEUE_CAPACITY..TRANSLATION_QUEUE_CAPACITY + overflow]
                .to_vec();
            let mut expected_fifo: Vec<u64> =
                Vec::with_capacity(TRANSLATION_QUEUE_CAPACITY + MAX_DEFERRED_FINALS);
            expected_fifo.extend_from_slice(&wave_ids[..TRANSLATION_QUEUE_CAPACITY]);
            expected_fifo.extend_from_slice(&wave_ids[TRANSLATION_QUEUE_CAPACITY + overflow..]);

            let snap = captions.snapshot().finals;
            for &id in &evicted_ids {
                let line = snap.iter().find(|l| l.id == id).expect("evicted caption");
                assert_eq!(line.translation_status, TranslationStatus::Failed);
                assert_eq!(line.translated_text, None);
            }

            let mut dispatched_ids = Vec::new();
            while dispatched_ids.len() < expected_fifo.len() {
                let mut popped = 0usize;
                while let Ok(job) = jobs_rx.try_recv() {
                    match job {
                        TranslationJob::Final { segment_id, .. } => {
                            dispatched_ids.push(segment_id as u64);
                            popped += 1;
                        }
                        TranslationJob::Partial { .. } => {
                            panic!("preview must not dispatch while finals are saturated")
                        }
                        TranslationJob::Shutdown => panic!("unexpected shutdown"),
                    }
                }
                assert!(popped > 0, "expected queued finals to drain in wave {wave}");
                coord.drain(&mut captions, None, &segment_ids);
            }

            assert_eq!(dispatched_ids, expected_fifo);
            assert_eq!(coord.metrics().deferred_queue_depth, 0);

            for &id in &dispatched_ids {
                updates_tx
                    .send(TranslationUpdate::Final {
                        segment_id: id as i64,
                        result: result(id as i64, &format!("id:{wave}:{id}")),
                    })
                    .unwrap();
            }
            assert!(coord.drain(&mut captions, None, &segment_ids));
            assert_eq!(coord.pending_finals(), 0);
            assert_eq!(coord.metrics().deferred_queue_depth, 0);

            let snap = captions.snapshot().finals;
            for &id in &wave_ids {
                let line = snap.iter().find(|l| l.id == id).expect("wave caption");
                if evicted_ids.contains(&id) {
                    assert_eq!(line.translation_status, TranslationStatus::Failed);
                    assert_eq!(line.translated_text, None);
                } else {
                    assert_eq!(line.translation_status, TranslationStatus::Completed);
                    assert_eq!(
                        line.translated_text.as_deref(),
                        Some(format!("id:{wave}:{id}").as_str())
                    );
                }
            }

            let metrics = coord.metrics();
            let waves = (wave + 1) as u64;
            assert_eq!(metrics.dropped_finals, waves * overflow as u64);
            assert_eq!(metrics.retried_finals, waves * MAX_DEFERRED_FINALS as u64);
            assert_eq!(
                metrics.deferred_enqueued_finals,
                waves * (MAX_DEFERRED_FINALS + overflow) as u64
            );
            assert_eq!(
                metrics.peak_deferred_queue_depth,
                MAX_DEFERRED_FINALS as u64
            );

            // Clear any idle preview dispatched right after recovery before starting the next burst.
            while let Ok(job) = jobs_rx.try_recv() {
                if let TranslationJob::Partial { token, .. } = job {
                    updates_tx
                        .send(TranslationUpdate::Partial {
                            token,
                            source: "idle".into(),
                            result: result(token as i64, "id:idle"),
                        })
                        .unwrap();
                }
            }
            coord.drain(&mut captions, None, &segment_ids);
        }
    }

    #[test]
    fn final_cache_key_preserves_case_sensitive_terms_and_acronyms() {
        let p = pair();
        for (a, b) in [
            ("March", "march"),
            ("REST API", "rest api"),
            ("US", "us"),
            ("Apple", "apple"),
            ("IT", "it"),
            ("really?", "really!"),
        ] {
            assert_ne!(
                final_cache_key(&p, a),
                final_cache_key(&p, b),
                "expected distinct cache keys for {a:?} vs {b:?}"
            );
        }

        for (a, b) in [
            ("REST   API", "REST API"),
            ("  Good   morning ", "Good morning"),
            ("GOOD MORNING", "good morning"),
            ("HELLO WORLD TODAY", "hello   world   today"),
        ] {
            assert_eq!(
                final_cache_key(&p, a),
                final_cache_key(&p, b),
                "expected identical cache keys for {a:?} vs {b:?}"
            );
        }
    }

    #[test]
    fn final_cache_does_not_collide_between_case_sensitive_finals() {
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mut captions = captions();

        let (id1, seg1) = add_final(&mut captions, "March", 0, 500);
        coord.on_final(id1, &seg1.text, &mut captions, None, None);
        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final {
                segment_id, text, ..
            } => {
                assert_eq!(segment_id, id1 as i64);
                assert_eq!(text, "March");
            }
            other => panic!("expected final job for March, got {other:?}"),
        }
        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id1 as i64,
                result: result(id1 as i64, "Maret"),
            })
            .unwrap();
        assert!(coord.drain(&mut captions, None, &HashMap::new()));

        let (id2, seg2) = add_final(&mut captions, "march", 500, 1000);
        coord.on_final(id2, &seg2.text, &mut captions, None, None);
        match jobs_rx.try_recv().unwrap() {
            TranslationJob::Final {
                segment_id, text, ..
            } => {
                assert_eq!(segment_id, id2 as i64);
                assert_eq!(text, "march");
            }
            other => panic!("expected final job for march, got {other:?}"),
        }
        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id2 as i64,
                result: result(id2 as i64, "Berbaris"),
            })
            .unwrap();
        assert!(coord.drain(&mut captions, None, &HashMap::new()));

        let (id3, seg3) = add_final(&mut captions, "  March  ", 1000, 1500);
        coord.on_final(id3, &seg3.text, &mut captions, None, None);
        assert!(
            jobs_rx.try_recv().is_err(),
            "whitespace-variant repeat of March must hit the cache"
        );

        let finals = captions.snapshot().finals;
        for (id, expected) in [(id1, "Maret"), (id2, "Berbaris"), (id3, "Maret")] {
            let line = finals.iter().find(|l| l.id == id).expect("caption present");
            assert_eq!(line.translation_status, TranslationStatus::Completed);
            assert_eq!(line.translated_text.as_deref(), Some(expected));
        }
    }

    #[test]
    fn is_segment_active_tracks_contextual_parents_in_pending_and_deferred() {
        let (queue, _updates_tx, _jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), false);
        let mk_pending = |parent_id: u64| PendingFinal {
            cache_key: "en:id:child".into(),
            raw_source: "child".into(),
            context: Some(ContextJoin {
                parent_id,
                parent_source: "parent".into(),
            }),
        };

        coord.pending_finals.insert(10, mk_pending(1));
        coord.deferred_finals.push_back(DeferredFinal {
            caption_id: 20,
            submit_text: "parent child".into(),
            pending: mk_pending(2),
        });

        assert!(coord.is_segment_active(1));
        assert!(coord.is_segment_active(10));
        assert!(coord.is_segment_active(2));
        assert!(coord.is_segment_active(20));
        assert!(!coord.is_segment_active(3));
    }

    #[test]
    fn coordinator_applies_source_language_rules_for_contextual_join() {
        let (queue, _updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, LanguagePair::new("de", "en"), false);
        let mut captions = captions();

        // German subordinator triggers contextual join when source == "de".
        let (id1, seg1) = add_final(&mut captions, "weil der Server abgestürzt ist", 0, 1000);
        coord.on_final(id1, &seg1.text, &mut captions, None, None);
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { segment_id, text, .. })
                if segment_id == id1 as i64 && text == "weil der Server abgestürzt ist"
        ));

        let (id2, seg2) = add_final(&mut captions, "haben wir ihn neu gestartet", 1000, 2000);
        coord.on_final(id2, &seg2.text, &mut captions, None, None);
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { segment_id, text, .. })
                if segment_id == id2 as i64
                    && text == "weil der Server abgestürzt ist, haben wir ihn neu gestartet"
        ));

        // Indonesian subordinator must NOT trigger join when source == "de".
        let (id3, seg3) = add_final(&mut captions, "karena hujan turun deras", 2000, 3000);
        coord.on_final(id3, &seg3.text, &mut captions, None, None);
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { segment_id, text, .. })
                if segment_id == id3 as i64 && text == "karena hujan turun deras"
        ));

        let (id4, seg4) = add_final(&mut captions, "wir bleiben heute zu Hause", 3000, 4000);
        coord.on_final(id4, &seg4.text, &mut captions, None, None);
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { segment_id, text, .. })
                if segment_id == id4 as i64 && text == "wir bleiben heute zu Hause"
        ));
    }

    #[test]
    fn partial_preview_accepts_grown_prefix_without_discarding_inference() {
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);
        let mut captions = captions();

        captions.set_partial("on the rust page");
        coord.on_partial("on the rust page");
        let token1 = match jobs_rx.try_recv().unwrap() {
            TranslationJob::Partial { token, .. } => token,
            other => panic!("expected partial job, got {other:?}"),
        };

        // ASR appends more words while token1 is in flight.
        captions.set_partial("on the rust page threw me out");
        coord.on_partial("on the rust page threw me out");
        updates_tx
            .send(TranslationUpdate::Partial {
                token: token1,
                source: "on the rust page".into(),
                result: result(token1 as i64, "pada halaman karat"),
            })
            .unwrap();

        assert!(coord.drain(&mut captions, None, &HashMap::new()));
        assert_eq!(
            captions.snapshot().partial_translation.as_deref(),
            Some("pada halaman karat")
        );
        // Incomplete prefix preview must NOT populate last_preview.
        assert_eq!(coord.last_preview, None);

        // Finalizing with the longer utterance must still submit a real Final job.
        let (id, seg) = add_final(&mut captions, "on the rust page threw me out", 0, 1000);
        coord.on_final(id, &seg.text, &mut captions, None, None);
        let mut saw_final = false;
        while let Ok(job) = jobs_rx.try_recv() {
            if let TranslationJob::Final {
                segment_id, text, ..
            } = job
            {
                assert_eq!(segment_id, id as i64);
                assert_eq!(text, "on the rust page threw me out");
                saw_final = true;
            }
        }
        assert!(
            saw_final,
            "prefix preview must not skip final translation job"
        );

        // A completely different prefix must still be rejected.
        let (queue2, updates_tx2, jobs_rx2) = TranslationQueue::test_channel();
        let mut coord2 = TranslationCoordinator::new(queue2, pair(), true);
        let mut captions2 = self::captions();
        captions2.set_partial("on the rust page");
        coord2.on_partial("on the rust page");
        let token2 = match jobs_rx2.try_recv().unwrap() {
            TranslationJob::Partial { token, .. } => token,
            other => panic!("expected partial job, got {other:?}"),
        };
        captions2.set_partial("something else entirely");
        updates_tx2
            .send(TranslationUpdate::Partial {
                token: token2,
                source: "on the rust page".into(),
                result: result(token2 as i64, "pada halaman karat"),
            })
            .unwrap();
        assert!(!coord2.drain(&mut captions2, None, &HashMap::new()));
        assert_eq!(captions2.snapshot().partial_translation, None);
    }

    #[test]
    fn all_caps_asr_source_capitalizes_first_letter_of_translation() {
        let (queue, updates_tx, jobs_rx) = TranslationQueue::test_channel();
        let mut coord = TranslationCoordinator::new(queue, pair(), true);
        let mut captions = captions();

        // ALL-CAPS source triggers sentence-case capitalization on final translation.
        let (id1, seg1) = add_final(&mut captions, "ON THE RUST PAGE THREW ME OUT", 0, 1000);
        coord.on_final(id1, &seg1.text, &mut captions, None, None);
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { segment_id, .. }) if segment_id == id1 as i64
        ));
        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id1 as i64,
                result: result(id1 as i64, "pada halaman karat..."),
            })
            .unwrap();
        assert!(coord.drain(&mut captions, None, &HashMap::new()));
        let line1 = captions
            .snapshot()
            .finals
            .into_iter()
            .find(|l| l.id == id1)
            .expect("line1 present");
        assert_eq!(
            line1.translated_text.as_deref(),
            Some("Pada halaman karat...")
        );

        // Mixed-case source leaves translation unchanged.
        let (id2, seg2) = add_final(&mut captions, "hello world", 1000, 2000);
        coord.on_final(id2, &seg2.text, &mut captions, None, None);
        assert!(matches!(
            jobs_rx.try_recv(),
            Ok(TranslationJob::Final { segment_id, .. }) if segment_id == id2 as i64
        ));
        updates_tx
            .send(TranslationUpdate::Final {
                segment_id: id2 as i64,
                result: result(id2 as i64, "halo dunia"),
            })
            .unwrap();
        assert!(coord.drain(&mut captions, None, &HashMap::new()));
        let line2 = captions
            .snapshot()
            .finals
            .into_iter()
            .find(|l| l.id == id2)
            .expect("line2 present");
        assert_eq!(line2.translated_text.as_deref(), Some("halo dunia"));
    }
}
