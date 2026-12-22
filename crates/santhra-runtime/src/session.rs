use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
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
    LanguagePair, PivotProvider, TranslationCoordinator, TranslationModelMetadata,
    TranslationQueue, TranslationResourceProfile,
};
use crate::vad::{Vad, VadOptions};
use anyhow::Result;
use santhra_transcript::{CaptionConfig, CaptionSnapshot, Captions};

/// Recovery attempts for a capture whose source disappeared mid-session.
const RECONNECT_ATTEMPTS: u32 = 2;
const RECONNECT_DELAY: Duration = Duration::from_millis(500);
const MAX_EARLY_FINALS: usize = 8;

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
    /// Translation was requested but could not start; carries the reason.
    TranslationUnavailable(String),
}

pub struct Session {
    rx: mpsc::Receiver<Message>,
    stop: Arc<AtomicBool>,
    asr: Option<JoinHandle<()>>,
    source_label: String,
    fell_back: bool,
}

fn entry_matches_pair(entry: &santhra_models::ModelEntry, pair: &LanguagePair) -> bool {
    entry.category == santhra_models::ModelCategory::Translation
        && entry
            .translation_source
            .is_some_and(|value| value.eq_ignore_ascii_case(&pair.source))
        && entry
            .translation_target
            .is_some_and(|value| value.eq_ignore_ascii_case(&pair.target))
}

enum ResolvedTranslationRoute {
    Direct(&'static santhra_models::ModelEntry, PathBuf),
    Pivot {
        first: (&'static santhra_models::ModelEntry, PathBuf),
        second: (&'static santhra_models::ModelEntry, PathBuf),
    },
}

fn resolve_translation_route(
    pair: &LanguagePair,
    preferred_id: Option<&str>,
) -> Result<ResolvedTranslationRoute, String> {
    if pair.source.eq_ignore_ascii_case(&pair.target) {
        return Err(format!(
            "source and target language are both {}",
            pair.source
        ));
    }
    if let Some(id) = preferred_id {
        if let Some(entry) = santhra_models::entry(id)
            && entry_matches_pair(entry, pair)
        {
            let dir = santhra_models::model_dir(id).map_err(|err| format!("{err:#}"))?;
            if !santhra_models::files_present(entry, &dir) {
                return Err(format!("model {id} is not downloaded"));
            }
            return Ok(ResolvedTranslationRoute::Direct(entry, dir));
        }
        eprintln!(
            "translation: {id} does not support {}→{}, searching installed models",
            pair.source, pair.target
        );
    }

    for entry in santhra_models::for_category(santhra_models::ModelCategory::Translation) {
        if !entry_matches_pair(entry, pair) {
            continue;
        }
        if let Ok(dir) = santhra_models::model_dir(entry.id)
            && santhra_models::files_present(entry, &dir)
        {
            return Ok(ResolvedTranslationRoute::Direct(entry, dir));
        }
    }

    match santhra_models::translation_route(&pair.source, &pair.target) {
        Some(santhra_models::TranslationRoute::Direct(entry)) => {
            Err(format!("model {} is not downloaded", entry.id))
        }
        Some(santhra_models::TranslationRoute::Pivot { first, second }) => {
            let dir1 = santhra_models::model_dir(first.id).map_err(|err| format!("{err:#}"))?;
            let dir2 = santhra_models::model_dir(second.id).map_err(|err| format!("{err:#}"))?;
            let mut missing = Vec::new();
            if !santhra_models::files_present(first, &dir1) {
                missing.push(first.id);
            }
            if !santhra_models::files_present(second, &dir2) {
                missing.push(second.id);
            }
            if !missing.is_empty() {
                return Err(format!(
                    "pivot translation {}→en→{} requires downloading: {}",
                    pair.source,
                    pair.target,
                    missing.join(", ")
                ));
            }
            Ok(ResolvedTranslationRoute::Pivot {
                first: (first, dir1),
                second: (second, dir2),
            })
        }
        None => Err(format!(
            "no supported model for {}→{}",
            pair.source, pair.target
        )),
    }
}

#[cfg(target_os = "android")]
type DirectProvider = Ct2Provider;
#[cfg(not(target_os = "android"))]
type DirectProvider = SidecarProvider;

fn open_direct_provider(
    entry: &santhra_models::ModelEntry,
    dir: &Path,
    pair: &LanguagePair,
    threads: usize,
) -> Result<DirectProvider, String> {
    let metadata = TranslationModelMetadata {
        id: entry.id.to_owned(),
        pair: pair.clone(),
        size_bytes: entry.total_bytes(),
        license: entry.license.to_owned(),
        local_path: dir.to_path_buf(),
    };
    #[cfg(target_os = "android")]
    let created =
        Ct2Provider::new_with_options(metadata, dir, threads, entry.translation_target_prefix);
    #[cfg(not(target_os = "android"))]
    let created = SidecarProvider::new_with_options(
        metadata,
        dir,
        &pair.source,
        &pair.target,
        threads,
        entry.translation_target_prefix,
    );
    created.map_err(|err| format!("cannot load {}: {err:#}", entry.id))
}

pub fn open_translation_coordinator(
    source: &str,
    target: &str,
    model_id: Option<&str>,
    partial_enabled: bool,
) -> Option<TranslationCoordinator> {
    open_translation_coordinator_with_profile(
        source,
        target,
        model_id,
        partial_enabled,
        TranslationResourceProfile::from_preset(None),
    )
}

fn try_open_translation_coordinator(
    source: &str,
    target: &str,
    model_id: Option<&str>,
    partial_enabled: bool,
    profile: TranslationResourceProfile,
) -> Result<TranslationCoordinator, String> {
    let pair = LanguagePair::new(source, target);
    let threads = profile.threads();
    let queue = match resolve_translation_route(&pair, model_id)? {
        ResolvedTranslationRoute::Direct(entry, dir) => {
            let provider = open_direct_provider(entry, &dir, &pair, threads)?;
            TranslationQueue::new(provider)
        }
        ResolvedTranslationRoute::Pivot {
            first: (e1, d1),
            second: (e2, d2),
        } => {
            let hop1_pair = LanguagePair::new(&pair.source, "en");
            let hop2_pair = LanguagePair::new("en", &pair.target);
            let p1 = open_direct_provider(e1, &d1, &hop1_pair, threads)?;
            let p2 = open_direct_provider(e2, &d2, &hop2_pair, threads)?;
            let license = if e1.license == e2.license {
                e1.license.to_owned()
            } else {
                format!("{} + {}", e1.license, e2.license)
            };
            let metadata = TranslationModelMetadata {
                id: format!("{}+{}", e1.id, e2.id),
                pair: pair.clone(),
                size_bytes: e1.total_bytes() + e2.total_bytes(),
                license,
                local_path: d1,
            };
            eprintln!(
                "translation: using English pivot {}→en→{} ({} + {})",
                pair.source, pair.target, e1.id, e2.id
            );
            TranslationQueue::new(PivotProvider::new(Box::new(p1), Box::new(p2), metadata))
        }
    };
    Ok(TranslationCoordinator::new(queue, pair, partial_enabled))
}

pub fn open_translation_coordinator_with_profile(
    source: &str,
    target: &str,
    model_id: Option<&str>,
    partial_enabled: bool,
    profile: TranslationResourceProfile,
) -> Option<TranslationCoordinator> {
    match try_open_translation_coordinator(source, target, model_id, partial_enabled, profile) {
        Ok(coordinator) => Some(coordinator),
        Err(reason) => {
            eprintln!("translation disabled: {reason}");
            None
        }
    }
}

fn build_translation(opts: &SessionOptions) -> Result<Option<TranslationCoordinator>, String> {
    if !opts.translation_enabled {
        return Ok(None);
    }
    let source = opts
        .language
        .as_deref()
        .ok_or_else(|| "ASR language is unknown".to_owned())?;
    let target = opts
        .target_language
        .as_deref()
        .ok_or_else(|| "target language is unset".to_owned())?;
    try_open_translation_coordinator(
        source,
        target,
        opts.translation_model_id.as_deref(),
        opts.partial_translation_enabled,
        TranslationResourceProfile::from_preset(opts.preset),
    )
    .map(Some)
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
                let mut translation: Option<TranslationCoordinator> = None;
                let mut translation_init: Option<
                    mpsc::Receiver<Result<Option<TranslationCoordinator>, String>>,
                > = if opts.translation_enabled {
                    let tr_opts = opts.clone();
                    let (tr_tx, tr_rx) = mpsc::sync_channel(1);
                    match std::thread::Builder::new()
                        .name("santhra-tr-init".into())
                        .spawn(move || {
                            let _ = tr_tx.send(build_translation(&tr_opts));
                        }) {
                        Ok(_) => Some(tr_rx),
                        Err(err) => {
                            let reason = format!("could not start translation loader: {err}");
                            eprintln!("translation disabled: {reason}");
                            let _ = tx.send(Message::TranslationUnavailable(reason));
                            None
                        }
                    }
                } else {
                    None
                };
                let mut early_finals: VecDeque<(u64, String, Option<i64>)> = VecDeque::new();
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

                let mut segment_ids: HashMap<u64, i64> = HashMap::new();
                let mut feed = |events: crate::asr::Events| {
                    let mut changed = false;
                    let init_result = translation_init.as_ref().map(|rx| rx.try_recv());
                    match init_result {
                        Some(Ok(Ok(Some(mut coordinator)))) => {
                            if let (Some(store), Some(id), Some(tgt)) = (
                                storage.as_ref(),
                                session_id,
                                opts.target_language.as_deref(),
                            ) && let Err(err) = store.set_session_target_language(id, tgt)
                            {
                                eprintln!("transcript target language not saved: {err:#}");
                            }
                            while let Some((cap_id, text, db_id)) = early_finals.pop_front() {
                                coordinator.on_final(
                                    cap_id,
                                    &text,
                                    &mut captions,
                                    storage.as_ref(),
                                    db_id,
                                );
                            }
                            if !captions.partial().is_empty() {
                                coordinator.on_partial(captions.partial());
                            }
                            translation = Some(coordinator);
                            translation_init = None;
                            changed = true;
                        }
                        Some(Ok(Ok(None)) | Err(mpsc::TryRecvError::Disconnected)) => {
                            translation_init = None;
                            early_finals.clear();
                        }
                        Some(Ok(Err(reason))) => {
                            eprintln!("translation disabled: {reason}");
                            let _ = tx.send(Message::TranslationUnavailable(reason));
                            translation_init = None;
                            early_finals.clear();
                        }
                        Some(Err(mpsc::TryRecvError::Empty)) | None => {}
                    }
                    if let Some(partial) = &events.partial
                        && captions.set_partial(partial).is_some()
                    {
                        changed = true;
                        if let Some(coordinator) = translation.as_mut() {
                            coordinator.on_partial(partial);
                        }
                    }
                    for segment in &events.finals {
                        if let Some(santhra_transcript::CaptionEvent::Final {
                            id: caption_id,
                            segment,
                        }) = captions.add_final(segment)
                        {
                            changed = true;
                            let mut db_id = None;
                            if let (Some(store), Some(id)) = (storage.as_ref(), session_id) {
                                match store.append_final(id, &segment) {
                                    Ok(inserted) => {
                                        record_segment_id(
                                            &mut segment_ids,
                                            caption_id,
                                            inserted,
                                            |id| {
                                                translation
                                                    .as_ref()
                                                    .is_some_and(|c| c.is_segment_active(id))
                                            },
                                        );
                                        db_id = Some(inserted);
                                    }
                                    Err(err) => {
                                        eprintln!("transcript write failed: {err:#}");
                                    }
                                }
                            }
                            if let Some(coordinator) = translation.as_mut() {
                                coordinator.on_final(
                                    caption_id,
                                    &segment.text,
                                    &mut captions,
                                    storage.as_ref(),
                                    db_id,
                                );
                            } else if translation_init.is_some() {
                                if early_finals.len() >= MAX_EARLY_FINALS {
                                    early_finals.pop_front();
                                }
                                early_finals.push_back((caption_id, segment.text.clone(), db_id));
                            }
                        }
                    }
                    if let Some(coordinator) = translation.as_mut() {
                        changed |= coordinator.drain(&mut captions, storage.as_ref(), &segment_ids);
                    }
                    if changed {
                        let _ = tx.send(Message::Captions(captions.snapshot()));
                    }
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
                    loop {
                        match capture.rx.recv_timeout(Duration::from_millis(100)) {
                            Ok(chunk) => {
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
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                feed(Events::default());
                                if capture_stop.load(Ordering::Relaxed) {
                                    break;
                                }
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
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
                if translation.is_none()
                    && let Some(rx) = translation_init.take()
                    && let Ok(Ok(Some(mut coordinator))) = rx.try_recv()
                {
                    if let (Some(store), Some(id), Some(tgt)) = (
                        storage.as_ref(),
                        session_id,
                        opts.target_language.as_deref(),
                    ) && let Err(err) = store.set_session_target_language(id, tgt)
                    {
                        eprintln!("transcript target language not saved: {err:#}");
                    }
                    while let Some((cap_id, text, db_id)) = early_finals.pop_front() {
                        coordinator.on_final(cap_id, &text, &mut captions, storage.as_ref(), db_id);
                    }
                    translation = Some(coordinator);
                }
                if let Some(coordinator) = translation.as_mut() {
                    coordinator.shutdown_and_drain(&mut captions, storage.as_ref(), &segment_ids);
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

const MAX_TRACKED_SEGMENT_IDS: u64 = 128;

fn record_segment_id(
    segment_ids: &mut HashMap<u64, i64>,
    caption_id: u64,
    db_id: i64,
    mut is_active: impl FnMut(u64) -> bool,
) {
    segment_ids.insert(caption_id, db_id);
    if segment_ids.len() > MAX_TRACKED_SEGMENT_IDS as usize {
        segment_ids.retain(|id, _| {
            caption_id.saturating_sub(*id) < MAX_TRACKED_SEGMENT_IDS || is_active(*id)
        });
    }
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

        let mut coordinator = TranslationCoordinator::new(
            TranslationQueue::new(Echo),
            LanguagePair::new("en", "id"),
            true,
        );
        let mut captions = Captions::new(CaptionConfig {
            max_lines: 2,
            show_partial: true,
        });
        let Some(santhra_transcript::CaptionEvent::Final { id, segment }) =
            captions.add_final(&santhra_transcript::Segment {
                text: "hello world".into(),
                start_ms: 0,
                end_ms: Some(1000),
                status: santhra_transcript::SegmentStatus::Final,
                confidence: None,
            })
        else {
            panic!("expected final caption");
        };
        coordinator.on_final(id, &segment.text, &mut captions, None, None);

        for _ in 0..50 {
            coordinator.drain(&mut captions, None, &HashMap::new());
            if coordinator.pending_finals() == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        captions.set_partial("hello");
        coordinator.on_partial("hello");
        for _ in 0..50 {
            coordinator.drain(&mut captions, None, &HashMap::new());
            if captions.snapshot().partial_translation.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        let snapshot = captions.snapshot();
        assert_eq!(coordinator.pending_finals(), 0);
        assert_eq!(
            snapshot.finals[0].translated_text.as_deref(),
            Some("halo, dunia")
        );
        assert_eq!(snapshot.partial_translation.as_deref(), Some("halo, dunia"));
        coordinator.shutdown_and_drain(&mut captions, None, &HashMap::new());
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

    #[test]
    fn record_segment_id_keeps_map_bounded_to_recent_window() {
        let mut segment_ids = HashMap::new();
        for caption_id in 0..300u64 {
            record_segment_id(
                &mut segment_ids,
                caption_id,
                caption_id as i64 + 1000,
                |_| false,
            );
        }
        assert!(segment_ids.len() <= MAX_TRACKED_SEGMENT_IDS as usize);
        assert_eq!(segment_ids.len(), MAX_TRACKED_SEGMENT_IDS as usize);
        let cutoff = 300u64 - MAX_TRACKED_SEGMENT_IDS;
        for id in 0..cutoff {
            assert!(
                !segment_ids.contains_key(&id),
                "old id {id} should be pruned"
            );
        }
        for id in cutoff..300u64 {
            assert_eq!(segment_ids.get(&id), Some(&(id as i64 + 1000)));
        }
    }

    #[test]
    fn record_segment_id_retains_active_ids_past_window_and_reclaims_once_inactive() {
        let mut segment_ids = HashMap::new();
        for caption_id in 0..200u64 {
            record_segment_id(
                &mut segment_ids,
                caption_id,
                caption_id as i64 + 2000,
                |id| matches!(id, 1 | 5 | 10),
            );
        }
        assert_eq!(segment_ids.len(), MAX_TRACKED_SEGMENT_IDS as usize + 3);
        let cutoff = 200u64 - MAX_TRACKED_SEGMENT_IDS;
        for id in [1u64, 5, 10] {
            assert_eq!(segment_ids.get(&id), Some(&(id as i64 + 2000)));
        }
        for id in 0..cutoff {
            if !matches!(id, 1 | 5 | 10) {
                assert!(
                    !segment_ids.contains_key(&id),
                    "inactive old id {id} should be pruned"
                );
            }
        }
        for id in cutoff..200u64 {
            assert_eq!(segment_ids.get(&id), Some(&(id as i64 + 2000)));
        }

        // Once inactive, inserting the next caption reclaims the pinned IDs.
        record_segment_id(&mut segment_ids, 200, 2200, |_| false);
        assert_eq!(segment_ids.len(), MAX_TRACKED_SEGMENT_IDS as usize);
        for id in [1u64, 5, 10] {
            assert!(
                !segment_ids.contains_key(&id),
                "reclaimed id {id} should be pruned once inactive"
            );
        }
    }

    #[test]
    fn slow_provider_burst_past_128_captions_persists_in_flight_translations_to_sqlite() {
        use std::sync::{Condvar, Mutex, atomic::AtomicU64};

        use santhra_transcript::{
            CaptionEvent, Segment, SegmentStatus, Storage, TranslationStatus,
        };

        use crate::translation::{
            TranslationError, TranslationProvider, TranslationRequest, TranslationResult,
            TranslationSchedulerConfig,
        };

        struct TempDb {
            dir: PathBuf,
            path: PathBuf,
        }

        impl TempDb {
            fn open() -> (Self, Storage) {
                static COUNTER: AtomicU64 = AtomicU64::new(0);
                let n = COUNTER.fetch_add(1, Ordering::Relaxed);
                let dir = std::env::temp_dir().join(format!(
                    "santhra-session-prune-test-{}-{n}",
                    std::process::id()
                ));
                std::fs::create_dir_all(&dir).expect("create temp dir");
                let path = dir.join("transcripts.db");
                let store = Storage::open(&path).expect("open temp sqlite db");
                (Self { dir, path }, store)
            }
        }

        impl Drop for TempDb {
            fn drop(&mut self) {
                for suffix in ["", "-wal", "-shm"] {
                    let mut p = self.path.as_os_str().to_owned();
                    p.push(suffix);
                    let _ = std::fs::remove_file(p);
                }
                let _ = std::fs::remove_dir_all(&self.dir);
            }
        }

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
                Ok(TranslationResult {
                    segment_id: request.segment_id,
                    pair: request.pair.clone(),
                    text: format!("id:{}", request.text),
                    model_id: "mock-gate".into(),
                    confidence: None,
                })
            }
        }

        let (_tmp, store) = TempDb::open();
        let session = store
            .create_session("prune-regression", "mock-asr", "default", Some("en".into()))
            .unwrap();
        let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let config = TranslationSchedulerConfig {
            max_batch_size: 1,
            max_batch_wait_ms: 0,
            ..TranslationSchedulerConfig::default()
        };
        let queue = TranslationQueue::new_with_config(GatedProvider { gate: gate.clone() }, config);
        let mut coordinator =
            TranslationCoordinator::new(queue, LanguagePair::new("en", "id"), false);
        let mut captions = Captions::new(CaptionConfig {
            max_lines: 200,
            show_partial: false,
        });
        let mut segment_ids = HashMap::new();
        let mut expected = Vec::with_capacity(150);

        for i in 1..=150u64 {
            let text = format!("Gated sentence number {i}.");
            let seg = Segment {
                text: text.clone(),
                start_ms: (i - 1) * 100,
                end_ms: Some(i * 100),
                status: SegmentStatus::Final,
                confidence: None,
            };
            let Some(CaptionEvent::Final {
                id: caption_id,
                segment,
            }) = captions.add_final(&seg)
            else {
                panic!("expected final event for caption {i}");
            };
            let db_id = store.append_final(session.id, &segment).unwrap();
            record_segment_id(&mut segment_ids, caption_id, db_id, |id| {
                coordinator.is_segment_active(id)
            });
            assert!(
                segment_ids.len() <= (MAX_TRACKED_SEGMENT_IDS as usize) + 64,
                "segment_ids exceeded bound during burst at caption {i}: {}",
                segment_ids.len()
            );
            coordinator.on_final(
                caption_id,
                &segment.text,
                &mut captions,
                Some(&store),
                Some(db_id),
            );
            expected.push((caption_id, db_id, text));

            if i == 1 {
                let (lock, cv) = &*gate;
                let state = lock.lock().unwrap();
                let (state, timeout) = cv
                    .wait_timeout_while(state, Duration::from_secs(2), |s| !s.0)
                    .unwrap();
                assert!(
                    !timeout.timed_out() && state.0,
                    "provider never entered gate"
                );
            }
        }

        let first_id = expected[0].0;
        assert!(segment_ids.len() <= (MAX_TRACKED_SEGMENT_IDS as usize) + 64);
        assert!(
            segment_ids.contains_key(&first_id),
            "active in-flight caption {first_id} must not be pruned"
        );
        assert!(
            coordinator.metrics().dropped_finals > 0,
            "burst must overflow deferred buffer"
        );

        {
            let (lock, cv) = &*gate;
            let mut state = lock.lock().unwrap();
            state.1 = true;
            cv.notify_all();
        }

        coordinator.shutdown_and_drain(&mut captions, Some(&store), &segment_ids);
        assert_eq!(coordinator.pending_finals(), 0);

        let rows = store.segments(session.id).unwrap();
        assert_eq!(rows.len(), 150);
        let finals = captions.snapshot().finals;

        for (caption_id, db_id, source_text) in &expected[..4] {
            let row = rows.iter().find(|r| r.id == *db_id).unwrap();
            assert_eq!(
                row.translation_status,
                TranslationStatus::Completed,
                "early caption {caption_id} should complete and persist"
            );
            assert_eq!(
                row.translated_text.as_deref(),
                Some(format!("id:{source_text}").as_str())
            );
        }

        let mut completed = 0usize;
        let mut dropped = 0usize;
        for (caption_id, db_id, source_text) in &expected {
            let line = finals.iter().find(|l| l.id == *caption_id).unwrap();
            let row = rows.iter().find(|r| r.id == *db_id).unwrap();
            assert_eq!(row.source_text, *source_text);
            match line.translation_status {
                TranslationStatus::Completed => {
                    completed += 1;
                    assert_eq!(row.translation_status, TranslationStatus::Completed);
                    assert_eq!(
                        row.translated_text.as_deref(),
                        Some(format!("id:{source_text}").as_str())
                    );
                }
                TranslationStatus::Failed => {
                    dropped += 1;
                    assert_eq!(line.translated_text, None);
                    assert_eq!(row.translated_text, None);
                }
                other => panic!("unexpected terminal status {other:?} for caption {caption_id}"),
            }
        }
        assert!(completed > 0);
        assert!(dropped > 0);
        assert_eq!(completed + dropped, 150);

        let next_caption_id = expected.last().unwrap().0 + 1;
        record_segment_id(&mut segment_ids, next_caption_id, 999_999, |id| {
            coordinator.is_segment_active(id)
        });
        assert!(
            segment_ids.len() <= MAX_TRACKED_SEGMENT_IDS as usize,
            "post-completion prune should reclaim inactive IDs, got {}",
            segment_ids.len()
        );
        for (caption_id, _, _) in &expected[..4] {
            assert!(
                !segment_ids.contains_key(caption_id),
                "inactive early caption {caption_id} should be pruned"
            );
        }
    }

    #[test]
    fn resolve_translation_route_errors_on_same_missing_and_unsupported_pairs() {
        let same = LanguagePair::new("en", "EN");
        assert!(matches!(
            resolve_translation_route(&same, None),
            Err(err) if err == "source and target language are both en"
        ));

        let unsupported = LanguagePair::new("xx", "yy");
        assert!(matches!(
            resolve_translation_route(&unsupported, None),
            Err(err) if err == "no supported model for xx→yy"
        ));

        // Direct model not present in a clean temp data root returns a download error.
        let direct = LanguagePair::new("en", "id");
        let err = resolve_translation_route(&direct, Some("opus-mt-en-id-ct2-int8"));
        if let Err(msg) = err {
            assert_eq!(msg, "model opus-mt-en-id-ct2-int8 is not downloaded");
        }
    }
}
