use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::asr::{AsrOptions, Events, ModelFiles, ModelKind, Transcriber};
use crate::audio::{AudioSourceInfo, Target};
use crate::language_id::{DetectOptions, LanguageId, has_speech, stable_code, window_samples};
use crate::preset::RecognitionPreset;
#[cfg(target_os = "android")]
use crate::translation::Ct2Provider;
#[cfg(not(target_os = "android"))]
use crate::translation::SidecarProvider;
use crate::translation::{
    LanguagePair, PARTIAL_DEBOUNCE_MS, PARTIAL_MAX_WORDS, TranslationJob, TranslationModelMetadata,
    TranslationQueue, TranslationUpdate, normalize_translation,
};
use crate::vad::{Vad, VadOptions};
use anyhow::Result;
use santhra_transcript::{CaptionConfig, CaptionSnapshot, Captions, Storage, TranslationStatus};

/// Recovery attempts for a capture whose source disappeared mid-session.
const RECONNECT_ATTEMPTS: u32 = 2;
const RECONNECT_DELAY: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reconnect {
    /// Reopen the source that was being captured.
    Same,
    /// An app stream vanished: continue on the default sink instead.
    Fallback,
}

/// A disappeared app stream falls back once; anything else is reopened a couple of times
/// before the session reports a clear failure.
fn next_attempt(current: &Target, fell_back: bool, attempts: u32) -> Option<Reconnect> {
    match current {
        Target::App(_) if !fell_back => Some(Reconnect::Fallback),
        _ if attempts < RECONNECT_ATTEMPTS => Some(Reconnect::Same),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct SessionOptions {
    pub target: Target,
    pub model_dir: PathBuf,
    pub model_kind: String,
    pub model_id: String,
    pub save_transcripts: bool,
    pub chunk_ms: u32,
    pub buffer_ms: u32,
    pub language: Option<String>,
    /// Detect the spoken language once at session start and switch to a compatible model.
    pub detect_language: bool,
    /// Detection window in milliseconds.
    pub detection_window_ms: u32,
    /// Preferred model tier for the configured or detected language, when installed.
    pub preset: Option<RecognitionPreset>,
    /// End streaming segments with Silero VAD instead of sherpa's trailing-silence rules.
    pub vad_enabled: bool,
    pub vad_threshold: f32,
    pub vad_min_silence_ms: u32,
    pub threads: i32,
    pub provider: String,
    pub max_lines: usize,
    pub show_partial: bool,
    pub translation_enabled: bool,
    pub partial_translation_enabled: bool,
    pub translation_model_id: Option<String>,
    pub target_language: Option<String>,
}

pub enum Message {
    Captions(CaptionSnapshot),
    /// Result of start-of-session language detection: the code (when one was accepted), the
    /// model actually used, and how many consecutive identical predictions backed the code.
    /// `note` carries a fallback reason.
    Language {
        code: Option<String>,
        model_id: String,
        note: Option<String>,
        matches: u32,
    },
    Stopped {
        dropped: u64,
    },
    Failed(String),
    /// The captured app stream vanished; capture continues on the default sink.
    Fallback {
        label: String,
    },
}

pub struct Session {
    rx: mpsc::Receiver<Message>,
    stop: Arc<AtomicBool>,
    asr: Option<JoinHandle<()>>,
    source_label: String,
    fell_back: bool,
}

fn build_translation(opts: &SessionOptions) -> Option<(TranslationQueue, LanguagePair)> {
    if !opts.translation_enabled {
        return None;
    }
    let id = match opts.translation_model_id.as_deref() {
        Some(id) => id,
        None => {
            eprintln!("translation disabled: no model selected");
            return None;
        }
    };
    let entry = match santhra_models::entry(id) {
        Some(entry) if entry.category == santhra_models::ModelCategory::Translation => entry,
        _ => {
            eprintln!("translation disabled: unknown model {id}");
            return None;
        }
    };
    let source = match opts.language.as_deref() {
        Some(source) => source,
        None => {
            eprintln!("translation disabled: ASR language is unknown");
            return None;
        }
    };
    let target = match opts.target_language.as_deref() {
        Some(target) => target,
        None => {
            eprintln!("translation disabled: target language is unset");
            return None;
        }
    };
    let pair = LanguagePair::new(source, target);
    let source_ok = entry
        .translation_source
        .is_some_and(|value| value.eq_ignore_ascii_case(&pair.source));
    let target_ok = entry
        .translation_target
        .is_some_and(|value| value.eq_ignore_ascii_case(&pair.target));
    if !source_ok || !target_ok {
        eprintln!("translation disabled: {id} does not support {source}→{target}");
        return None;
    }
    let dir = match santhra_models::model_dir(id) {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("translation disabled: {err:#}");
            return None;
        }
    };
    if !santhra_models::files_present(entry, &dir) {
        eprintln!("translation disabled: model {id} is not downloaded");
        return None;
    }
    let metadata = TranslationModelMetadata {
        id: entry.id.to_owned(),
        pair: pair.clone(),
        size_bytes: entry.total_bytes(),
        license: entry.license.to_owned(),
        local_path: dir.clone(),
    };
    #[cfg(target_os = "android")]
    let created = Ct2Provider::new(metadata, &dir);
    #[cfg(not(target_os = "android"))]
    let created = SidecarProvider::new(metadata, &dir, &pair.source, &pair.target);
    match created {
        Ok(provider) => Some((TranslationQueue::new(provider), pair)),
        Err(err) => {
            eprintln!("translation disabled: cannot load {id}: {err:#}");
            None
        }
    }
}

fn drain_translation(
    queue: &TranslationQueue,
    captions: &mut Captions,
    pending_finals: &mut usize,
    partial_in_flight: &mut bool,
    storage: Option<&Storage>,
    segment_ids: &HashMap<u64, i64>,
) {
    while let Ok(update) = queue.updates().try_recv() {
        match update {
            TranslationUpdate::Final { segment_id, result } => {
                *pending_finals = pending_finals.saturating_sub(1);
                let text = normalize_translation(&result.text);
                captions.set_translation(
                    segment_id as u64,
                    text.clone(),
                    TranslationStatus::Completed,
                );
                if let (Some(store), Some(db_id)) = (storage, segment_ids.get(&(segment_id as u64)))
                    && let Err(err) = store.set_segment_translation(*db_id, &text)
                {
                    eprintln!("transcript translation write failed: {err:#}");
                }
            }
            TranslationUpdate::Partial { source, result, .. } => {
                *partial_in_flight = false;
                captions.set_preview(source, normalize_translation(&result.text))
            }
            TranslationUpdate::Failed {
                segment_id: Some(id),
                ..
            } => {
                *pending_finals = pending_finals.saturating_sub(1);
                captions.set_translation(id as u64, String::new(), TranslationStatus::Failed);
            }
            TranslationUpdate::Failed {
                segment_id: None, ..
            } => *partial_in_flight = false,
        }
    }
}

impl Session {
    /// The source actually captured, for display in the UI.
    pub fn source_label(&self) -> &str {
        &self.source_label
    }

    /// True when the requested app stream was gone and the default sink was used instead.
    pub fn fell_back(&self) -> bool {
        self.fell_back
    }

    pub fn start(opts: SessionOptions) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let sources = crate::audio::list_sources();
        let mut target = crate::audio::resolve_target(opts.target.clone(), &sources);
        let mut fell_back = target != opts.target;

        let capture = match crate::audio::spawn(target.clone(), stop.clone()) {
            Ok(capture) => capture,
            // The app stream vanished after resolution: fall back to the default sink.
            Err(_) if matches!(target, Target::App(_)) => {
                fell_back = true;
                target = Target::Default;
                crate::audio::spawn(target.clone(), stop.clone())?
            }
            Err(err) => return Err(err),
        };
        let source_label = label_for(&target, &sources);
        let session_title = source_label.clone();
        let source_id = target.key().unwrap_or_else(|| "default".into());
        let mut dropped = capture.dropped.clone();
        let initial_target = target.clone();
        let initial_fell_back = fell_back;
        let (tx, rx) = mpsc::channel();
        let capture_stop = stop.clone();

        let asr = std::thread::Builder::new()
            .name("santhra-asr".into())
            .spawn(move || {
                let mut opts = opts;
                let mut capture = capture;
                let mut buffered = Vec::new();
                if opts.detect_language {
                    let started = Instant::now();
                    let detection = detect_language(&capture.rx, &opts);
                    buffered = detection.buffered;
                    if let Some((model, dir)) = detection.model {
                        opts.model_id = model.id.to_owned();
                        opts.model_kind = model.kind.as_str().to_owned();
                        opts.model_dir = dir;
                        if let Some(code) = &detection.code {
                            opts.language = Some(code.clone());
                        }
                    }
                    eprintln!(
                        "language detection: {} in {} ms",
                        detection.code.as_deref().unwrap_or("fallback"),
                        started.elapsed().as_millis()
                    );
                    let _ = tx.send(Message::Language {
                        code: detection.code,
                        model_id: opts.model_id.clone(),
                        note: detection.note,
                        matches: detection.matches,
                    });
                }
                let kind =
                    ModelKind::parse(&opts.model_kind).unwrap_or(ModelKind::ZipformerTransducer);
                let mut vad = build_vad(&opts, kind);
                let vad_active = vad.is_some();
                let asr_opts = asr_options(&opts, vad_active);
                let model = match ModelFiles::load_kind(&opts.model_dir, kind) {
                    Ok(model) => model,
                    Err(err) => {
                        let _ = tx.send(Message::Failed(format!("{err:#}")));
                        return;
                    }
                };
                let mut transcriber = match Transcriber::new(&model, &asr_opts) {
                    Ok(transcriber) => transcriber,
                    Err(err) => {
                        let _ = tx.send(Message::Failed(format!("{err:#}")));
                        return;
                    }
                };
                let mut captions = Captions::new(CaptionConfig {
                    max_lines: opts.max_lines,
                    show_partial: opts.show_partial,
                });

                let mut storage = None;
                let mut session_id = None;
                if opts.save_transcripts {
                    match santhra_transcript::Storage::open_default() {
                        Ok(store) => {
                            if let Err(err) = store.recover_interrupted() {
                                eprintln!("transcript recovery failed: {err:#}");
                            }
                            match store.create_session(
                                &session_title,
                                &opts.model_id,
                                &source_id,
                                opts.language.clone(),
                            ) {
                                Ok(session) => {
                                    session_id = Some(session.id);
                                    storage = Some(store);
                                }
                                Err(err) => eprintln!("transcript session not started: {err:#}"),
                            }
                        }
                        Err(err) => eprintln!("transcript database unavailable: {err:#}"),
                    }
                }

                let mut translation = build_translation(&opts);
                let mut partial_token = 0u64;
                let mut pending_finals = 0usize;
                let mut partial_in_flight = false;
                let mut last_final_drop: Option<Instant> = None;
                let mut last_partial_sent: Option<(Instant, String)> = None;

                let mut segment_ids: HashMap<u64, i64> = HashMap::new();
                let mut feed = |events: crate::asr::Events| {
                    let mut changed_partial = None;
                    if let Some(partial) = &events.partial
                        && captions.set_partial(partial).is_some()
                    {
                        changed_partial = Some(partial.trim().to_owned());
                    }
                    for segment in &events.finals {
                        if let Some(santhra_transcript::CaptionEvent::Final {
                            id: caption_id,
                            segment,
                        }) = captions.add_final(segment)
                        {
                            if let Some(preview) = captions.translation_for(caption_id) {
                                captions.set_translation(
                                    caption_id,
                                    preview,
                                    TranslationStatus::Completed,
                                );
                            } else if let Some((queue, pair)) = translation.as_ref() {
                                match queue.submit(TranslationJob::Final {
                                    segment_id: caption_id as i64,
                                    text: segment.text.clone(),
                                    pair: pair.clone(),
                                }) {
                                    Ok(()) => pending_finals += 1,
                                    Err(_) => {
                                        if last_final_drop.is_none_or(|at| {
                                            at.elapsed() >= Duration::from_secs(30)
                                        }) {
                                            eprintln!(
                                                "translation queue full: final kept as source only"
                                            );
                                            last_final_drop = Some(Instant::now());
                                        }
                                    }
                                }
                            }
                            if let (Some(store), Some(id)) = (storage.as_ref(), session_id) {
                                match store.append_final(id, &segment) {
                                    Ok(db_id) => {
                                        segment_ids.insert(caption_id, db_id);
                                    }
                                    Err(err) => {
                                        eprintln!("transcript write failed: {err:#}");
                                    }
                                }
                            }
                        }
                    }
                    if opts.partial_translation_enabled
                        && pending_finals == 0
                        && !partial_in_flight
                        && let Some(text) = changed_partial
                        && text.split_whitespace().count() <= PARTIAL_MAX_WORDS
                        && let Some((queue, pair)) = translation.as_ref()
                    {
                        let changed = last_partial_sent
                            .as_ref()
                            .is_none_or(|(_, previous)| previous != &text);
                        let elapsed = last_partial_sent.as_ref().is_none_or(|(at, _)| {
                            at.elapsed() >= Duration::from_millis(PARTIAL_DEBOUNCE_MS)
                        });
                        if changed && elapsed && !text.is_empty() {
                            partial_token += 1;
                            if queue
                                .submit(TranslationJob::Partial {
                                    token: partial_token,
                                    text: text.clone(),
                                    pair: pair.clone(),
                                })
                                .is_ok()
                            {
                                partial_in_flight = true;
                                last_partial_sent = Some((Instant::now(), text));
                            }
                        }
                    }
                    if let Some((queue, _)) = translation.as_ref() {
                        drain_translation(
                            queue,
                            &mut captions,
                            &mut pending_finals,
                            &mut partial_in_flight,
                            storage.as_ref(),
                            &segment_ids,
                        );
                    }
                    let _ = tx.send(Message::Captions(captions.snapshot()));
                };
                let mut speech_seen = false;
                let mut since_endpoint = 0u64;
                let chunk_samples = crate::asr::SAMPLE_RATE as usize / 10;
                for chunk in buffered.chunks(chunk_samples) {
                    for events in process_chunk(
                        &mut vad,
                        &mut speech_seen,
                        &mut since_endpoint,
                        &mut transcriber,
                        chunk,
                    ) {
                        feed(events);
                    }
                }
                let mut current = initial_target;
                let mut fell_back = initial_fell_back;
                let mut attempts = 0u32;
                let mut failure: Option<String> = None;
                'capture: loop {
                    for chunk in capture.rx.iter() {
                        for events in process_chunk(
                            &mut vad,
                            &mut speech_seen,
                            &mut since_endpoint,
                            &mut transcriber,
                            &chunk,
                        ) {
                            feed(events);
                        }
                    }
                    if capture_stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let mut last_error = String::new();
                    loop {
                        let Some(plan) = next_attempt(&current, fell_back, attempts) else {
                            failure = Some(format!(
                                "audio source lost: {}{last_error}",
                                current.key().unwrap_or_else(|| "default".into())
                            ));
                            break 'capture;
                        };
                        if plan == Reconnect::Fallback {
                            fell_back = true;
                            current = Target::Default;
                        }
                        attempts += 1;
                        std::thread::sleep(RECONNECT_DELAY * attempts);
                        if capture_stop.load(Ordering::Relaxed) {
                            break 'capture;
                        }
                        match crate::audio::backend().open(&current, capture_stop.clone()) {
                            Ok(next) => {
                                dropped = next.dropped.clone();
                                capture = next;
                                attempts = 0;
                                if plan == Reconnect::Fallback {
                                    let _ = tx.send(Message::Fallback {
                                        label: "Default sink".into(),
                                    });
                                }
                                continue 'capture;
                            }
                            Err(err) => last_error = format!(" ({err:#})"),
                        }
                    }
                }
                if let Some(err) = &failure {
                    let _ = tx.send(Message::Failed(err.clone()));
                }
                if let Some(vad) = vad.as_mut() {
                    let update = vad.flush();
                    for _ in 0..update.ended {
                        feed(transcriber.endpoint(speech_seen));
                        speech_seen = false;
                    }
                }
                let mut events = transcriber.finish();
                if vad.is_some() && !speech_seen {
                    events = Events::default();
                }
                feed(events);
                if let Some((queue, _)) = translation.as_mut() {
                    queue.shutdown();
                }
                if let Some((queue, _)) = translation.as_ref() {
                    drain_translation(
                        queue,
                        &mut captions,
                        &mut pending_finals,
                        &mut partial_in_flight,
                        storage.as_ref(),
                        &segment_ids,
                    );
                    let _ = tx.send(Message::Captions(captions.snapshot()));
                }
                if let (Some(store), Some(id)) = (storage.as_ref(), session_id)
                    && let Err(err) = store.end_session(id, now_ms())
                {
                    eprintln!("transcript session could not be closed: {err:#}");
                }
                if failure.is_none() {
                    let _ = tx.send(Message::Stopped {
                        dropped: dropped.load(Ordering::Relaxed),
                    });
                }
            })?;

        Ok(Self {
            rx,
            stop,
            asr: Some(asr),
            source_label,
            fell_back,
        })
    }

    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn try_recv(&self) -> Option<Message> {
        self.rx.try_recv().ok()
    }

    pub fn messages(&self) -> impl Iterator<Item = Message> + '_ {
        self.rx.iter()
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

struct Detection {
    code: Option<String>,
    model: Option<(&'static santhra_models::ModelEntry, PathBuf)>,
    note: Option<String>,
    /// Consecutive identical predictions that made the code stable (0 when inconclusive).
    matches: u32,
    buffered: Vec<f32>,
}

fn matching_run(votes: &[String], code: &str) -> u32 {
    votes
        .iter()
        .rev()
        .take_while(|vote| vote.as_str() == code)
        .count() as u32
}

/// Detect the spoken language from the first few capture windows. The audio consumed here is
/// returned so the recognizer can replay it, keeping session timestamps anchored at zero.
fn detect_language(rx: &mpsc::Receiver<Vec<f32>>, opts: &SessionOptions) -> Detection {
    let detect = DetectOptions {
        window_ms: opts.detection_window_ms,
        ..DetectOptions::default()
    };
    let Some((_entry, lid_dir)) = santhra_models::installed_lid_model() else {
        return Detection {
            code: None,
            model: None,
            note: Some(format!(
                "download {} to detect language",
                santhra_models::LID_MODEL_IDS[0]
            )),
            matches: 0,
            buffered: Vec::new(),
        };
    };
    let lid = match LanguageId::load(&lid_dir, opts.threads) {
        Ok(lid) => lid,
        Err(err) => {
            return Detection {
                code: None,
                model: None,
                note: Some(format!("language detection unavailable: {err:#}")),
                matches: 0,
                buffered: Vec::new(),
            };
        }
    };
    let samples = window_samples(detect.window_ms);
    let mut buffered = Vec::new();
    let mut votes: Vec<String> = Vec::new();
    let mut windows = 0usize;
    let mut code = None;
    let mut matches = 0u32;
    'windows: while windows < detect.max_windows {
        let Ok(chunk) = rx.recv() else {
            break;
        };
        buffered.extend_from_slice(&chunk);
        while windows < detect.max_windows && buffered.len() >= samples * (windows + 1) {
            let start = samples * windows;
            let window = &buffered[start..start + samples];
            windows += 1;
            if !has_speech(window) {
                continue;
            }
            let Some(vote) = lid.detect(window) else {
                continue;
            };
            if santhra_models::speech_language_by_whisper_code(&vote).is_none() {
                continue;
            }
            votes.push(vote);
            if let Some(stable) = stable_code(&votes, detect.required_matches) {
                matches = matching_run(&votes, &stable);
                code = Some(stable);
                break 'windows;
            }
        }
    }
    let tier = code
        .as_deref()
        .and_then(santhra_models::speech_language_by_whisper_code)
        .and_then(|language| {
            opts.preset
                .and_then(|preset| preset.installed_model_for(language.id))
        });
    let model = tier.or_else(|| {
        code.as_deref()
            .and_then(santhra_models::installed_model_for_whisper_code)
    });
    let note = match (&code, &model) {
        (Some(_), Some(_)) => None,
        (Some(code), None) => Some(format!(
            "detected {code}, but no installed model supports it"
        )),
        (None, _) => Some("language detection was inconclusive; using the configured model".into()),
    };
    Detection {
        code,
        model,
        note,
        matches,
        buffered,
    }
}

fn build_vad(opts: &SessionOptions, kind: ModelKind) -> Option<Vad> {
    if !opts.vad_enabled {
        return None;
    }
    if !kind.is_streaming() {
        eprintln!("vad disabled: {} is not a streaming model", kind.as_str());
        return None;
    }
    let Some((entry, dir)) = santhra_models::installed_vad_model() else {
        eprintln!(
            "vad disabled: {} is not downloaded",
            santhra_models::VAD_MODEL_ID
        );
        return None;
    };
    let path = dir.join(entry.files.first()?.name);
    let options = VadOptions {
        threshold: opts.vad_threshold,
        min_silence_ms: opts.vad_min_silence_ms,
    };
    match Vad::load(&path, &options) {
        Ok(vad) => Some(vad),
        Err(err) => {
            eprintln!("vad disabled: {err:#}");
            None
        }
    }
}

/// Feed one capture chunk through VAD and ASR, returning every event the caller must apply.
/// With VAD active, partials before any detected speech are dropped and each completed speech
/// segment finalizes the current ASR stream.
fn process_chunk(
    vad: &mut Option<Vad>,
    speech_seen: &mut bool,
    since_endpoint: &mut u64,
    transcriber: &mut Transcriber,
    chunk: &[f32],
) -> Vec<Events> {
    let mut ended = 0usize;
    if let Some(vad) = vad.as_mut() {
        let update = vad.accept(chunk);
        *speech_seen |= update.speaking;
        ended = update.ended;
    }
    let mut events = transcriber.push(chunk);
    *since_endpoint += chunk.len() as u64;
    if vad.is_some() && !*speech_seen {
        events.partial = None;
    }
    let mut out = vec![events];
    if vad.is_some() {
        // Every segment completed by this update belongs to the same speech state. Capture it
        // once: after the first endpoint the stream is fresh, so later calls finalize nothing.
        let finalize = *speech_seen;
        for _ in 0..ended {
            out.push(transcriber.endpoint(finalize));
            *speech_seen = false;
            *since_endpoint = 0;
        }
        let max_samples = crate::asr::SAMPLE_RATE as u64 * 30;
        if *since_endpoint > max_samples {
            // Safety bound for a stalled VAD: never discard speech that was already detected.
            out.push(transcriber.endpoint(finalize));
            *speech_seen = false;
            *since_endpoint = 0;
        }
    }
    out
}

fn asr_options(opts: &SessionOptions, vad_active: bool) -> AsrOptions {
    let caption_translation = opts.translation_enabled;
    AsrOptions {
        chunk_ms: opts.chunk_ms,
        threads: opts.threads,
        provider: opts.provider.clone(),
        buffer_ms: opts.buffer_ms,
        language: opts.language.clone(),
        rule2_min_trailing_silence: if caption_translation { 0.8 } else { 0.0 },
        rule3_min_utterance_length: if caption_translation { 10.0 } else { 0.0 },
        enable_endpoint: !vad_active,
    }
}

fn label_for(target: &Target, sources: &[AudioSourceInfo]) -> String {
    let label = sources
        .iter()
        .find(|info| &info.source == target)
        .map(|info| info.label.clone())
        .unwrap_or_else(|| match target {
            Target::Default => "Default sink".into(),
            Target::Sink(name) => name.clone(),
            Target::App(serial) => format!("app:{serial}"),
        });
    if matches!(target, Target::App(_)) && label.chars().count() > 52 {
        format!("{}…", label.chars().take(51).collect::<String>())
    } else {
        label
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.asr.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs whisper-tiny-multilingual and a 16 kHz English WAV"]
    fn detects_language_and_returns_buffered_audio() {
        let path = std::env::var("SANTHRA_LID_WAV").unwrap_or_else(|_| {
            format!(
                "{}/../../models/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17/test_wavs/0.wav",
                env!("CARGO_MANIFEST_DIR")
            )
        });
        let wave = sherpa_onnx::Wave::read(&path).expect("read WAV");
        let (tx, rx) = mpsc::channel();
        for chunk in wave.samples().chunks(1_600) {
            tx.send(chunk.to_vec()).expect("send audio");
        }
        drop(tx);
        let opts = SessionOptions {
            target: Target::Default,
            model_dir: PathBuf::from("models"),
            model_kind: "zipformer".into(),
            model_id: "zipformer-en-20m".into(),
            save_transcripts: false,
            chunk_ms: 100,
            buffer_ms: 2500,
            language: None,
            detect_language: true,
            detection_window_ms: 3000,
            preset: None,
            vad_enabled: false,
            vad_threshold: 0.5,
            vad_min_silence_ms: 800,
            threads: 2,
            provider: "cpu".into(),
            max_lines: 2,
            show_partial: true,
            translation_enabled: false,
            partial_translation_enabled: false,
            translation_model_id: None,
            target_language: None,
        };
        let detection = detect_language(&rx, &opts);
        assert_eq!(detection.code.as_deref(), Some("en"));
        assert!(detection.model.is_some());
        assert!(detection.buffered.len() >= 2 * 48_000);
    }

    #[test]
    fn source_label_uses_tab_title_or_sink_name() {
        let sources = vec![AudioSourceInfo {
            source: Target::App(7),
            label: "ExampleApp — A tab".into(),
        }];
        assert_eq!(label_for(&Target::Default, &sources), "Default sink");
        assert_eq!(label_for(&Target::Sink("sink".into()), &sources), "sink");
        assert_eq!(label_for(&Target::App(7), &sources), "ExampleApp — A tab");
        assert_eq!(label_for(&Target::App(9), &sources), "app:9");
    }

    #[test]
    fn drain_translation_normalizes_results_and_releases_pending_final() {
        use crate::translation::{TranslationProvider, TranslationRequest, TranslationResult};

        struct Echo;
        impl TranslationProvider for Echo {
            fn metadata(&self) -> &TranslationModelMetadata {
                unreachable!()
            }
            fn translate(
                &mut self,
                request: &TranslationRequest,
            ) -> Result<TranslationResult, crate::translation::TranslationError> {
                Ok(TranslationResult {
                    segment_id: request.segment_id,
                    pair: request.pair.clone(),
                    text: "  halo,,   dunia  ".into(),
                    model_id: "echo".into(),
                    confidence: None,
                })
            }
        }

        let mut queue = TranslationQueue::new(Echo);
        let pair = LanguagePair::new("en", "id");
        queue
            .submit(TranslationJob::Final {
                segment_id: 1,
                text: "hello world".into(),
                pair: pair.clone(),
            })
            .unwrap();
        queue
            .submit(TranslationJob::Partial {
                token: 2,
                text: "hello".into(),
                pair,
            })
            .unwrap();

        let mut captions = Captions::new(CaptionConfig {
            max_lines: 2,
            show_partial: true,
        });
        captions.add_final(&santhra_transcript::Segment {
            text: "hello world".into(),
            start_ms: 0,
            end_ms: Some(1000),
            status: santhra_transcript::SegmentStatus::Final,
            confidence: None,
        });
        let mut pending_finals = 1;
        let mut partial_in_flight = true;
        for _ in 0..50 {
            drain_translation(
                &queue,
                &mut captions,
                &mut pending_finals,
                &mut partial_in_flight,
                None,
                &HashMap::new(),
            );
            if pending_finals == 0
                && !partial_in_flight
                && captions.snapshot().partial_translation.is_some()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let snapshot = captions.snapshot();
        assert_eq!(pending_finals, 0);
        assert!(!partial_in_flight);
        assert_eq!(
            snapshot.finals[0].translated_text.as_deref(),
            Some("halo, dunia")
        );
        assert_eq!(snapshot.partial_translation.as_deref(), Some("halo, dunia"));
        queue.shutdown();
    }

    #[test]
    fn asr_options_carries_chunk_ms() {
        let opts = SessionOptions {
            target: Target::Default,
            model_dir: PathBuf::from("models"),
            model_kind: "zipformer".into(),
            model_id: "zipformer-en-20m".into(),
            save_transcripts: true,
            chunk_ms: 60,
            buffer_ms: 2500,
            language: None,
            detect_language: false,
            detection_window_ms: 3000,
            preset: None,
            vad_enabled: false,
            vad_threshold: 0.5,
            vad_min_silence_ms: 800,
            threads: 2,
            provider: "cpu".into(),
            max_lines: 2,
            show_partial: true,
            translation_enabled: false,
            partial_translation_enabled: true,
            translation_model_id: None,
            target_language: None,
        };
        assert_eq!(asr_options(&opts, false).chunk_ms, 60);
        assert!(asr_options(&opts, false).enable_endpoint);
        assert!(!asr_options(&opts, true).enable_endpoint);
    }

    #[test]
    fn matching_run_counts_trailing_votes() {
        let votes = |values: &[&str]| values.iter().map(|v| v.to_string()).collect::<Vec<_>>();
        assert_eq!(matching_run(&votes(&["en", "en"]), "en"), 2);
        assert_eq!(matching_run(&votes(&["id", "en", "en"]), "en"), 2);
        assert_eq!(matching_run(&votes(&["en", "id"]), "en"), 0);
    }

    #[test]
    fn app_falls_back_before_retrying() {
        let app = Target::App(7);
        assert_eq!(next_attempt(&app, false, 0), Some(Reconnect::Fallback));
        assert_eq!(
            next_attempt(&Target::Default, true, 0),
            Some(Reconnect::Same)
        );
        assert_eq!(next_attempt(&Target::Default, true, 2), None);
    }

    #[test]
    fn sink_retries_twice_then_gives_up() {
        let sink = Target::Sink("alsa_output.usb".into());
        assert_eq!(next_attempt(&sink, false, 0), Some(Reconnect::Same));
        assert_eq!(next_attempt(&sink, false, 1), Some(Reconnect::Same));
        assert_eq!(next_attempt(&sink, false, 2), None);
    }

    #[test]
    fn fallback_never_repeats() {
        assert_eq!(
            next_attempt(&Target::App(7), true, 0),
            Some(Reconnect::Same)
        );
        assert_eq!(next_attempt(&Target::App(7), true, 2), None);
    }
}
