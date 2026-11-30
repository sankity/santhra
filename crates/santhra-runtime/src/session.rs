use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::asr::{AsrOptions, ModelFiles, ModelKind, Transcriber};
use crate::audio::{AppStream, Target};
use crate::translation::{
    Ct2Provider, LanguagePair, PARTIAL_DEBOUNCE_MS, TranslationJob, TranslationModelMetadata,
    TranslationQueue, TranslationUpdate,
};
use anyhow::Result;
use santhra_transcript::{CaptionConfig, CaptionSnapshot, Captions, TranslationStatus};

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
    pub threads: i32,
    pub provider: String,
    pub max_lines: usize,
    pub show_partial: bool,
    pub translation_enabled: bool,
    pub translation_model_id: Option<String>,
    pub target_language: Option<String>,
}

pub enum Message {
    Captions(CaptionSnapshot),
    Stopped { dropped: u64 },
    Failed(String),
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
    match Ct2Provider::from_model_dir(metadata, &dir) {
        Ok(provider) => Some((TranslationQueue::new(provider), pair)),
        Err(err) => {
            eprintln!("translation disabled: cannot load {id}: {err:#}");
            None
        }
    }
}

fn drain_translation(queue: &TranslationQueue, captions: &mut Captions) {
    while let Ok(update) = queue.updates().try_recv() {
        match update {
            TranslationUpdate::Final { segment_id, result } => captions.set_translation(
                segment_id as u64,
                result.text,
                TranslationStatus::Completed,
            ),
            TranslationUpdate::Partial { result, .. } => {
                captions.set_partial_translation(Some(result.text))
            }
            TranslationUpdate::Failed {
                segment_id: Some(id),
                ..
            } => captions.set_translation(id as u64, String::new(), TranslationStatus::Failed),
            TranslationUpdate::Failed { .. } => {}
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
        let apps = crate::audio::list_targets().apps;
        let mut target = crate::audio::resolve_target(opts.target.clone(), &apps);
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
        let source_label = label_for(&target, &apps);
        let session_title = source_label.clone();
        let source_id = target.key().unwrap_or_else(|| "default".into());
        let dropped = capture.dropped.clone();
        let (tx, rx) = mpsc::channel();

        let asr = std::thread::Builder::new()
            .name("santhra-asr".into())
            .spawn(move || {
                let asr_opts = asr_options(&opts);
                let kind =
                    ModelKind::parse(&opts.model_kind).unwrap_or(ModelKind::ZipformerTransducer);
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
                let mut last_partial_sent: Option<(Instant, String)> = None;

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
                            if let Some((queue, pair)) = translation.as_ref() {
                                let _ = queue.submit(TranslationJob::Final {
                                    segment_id: caption_id as i64,
                                    text: segment.text.clone(),
                                    pair: pair.clone(),
                                });
                            }
                            if let Some(store) = storage.as_ref()
                                && let Some(id) = session_id
                                && let Err(err) = store.append_final(id, &segment)
                            {
                                eprintln!("transcript write failed: {err:#}");
                            }
                        }
                    }
                    if let Some(text) = changed_partial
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
                            let _ = queue.submit(TranslationJob::Partial {
                                token: partial_token,
                                text: text.clone(),
                                pair: pair.clone(),
                            });
                            last_partial_sent = Some((Instant::now(), text));
                        }
                    }
                    if let Some((queue, _)) = translation.as_ref() {
                        drain_translation(queue, &mut captions);
                    }
                    let _ = tx.send(Message::Captions(captions.snapshot()));
                };
                for chunk in capture.rx.iter() {
                    feed(transcriber.push(&chunk));
                }
                feed(transcriber.finish());
                if let Some((queue, _)) = translation.as_ref() {
                    drain_translation(queue, &mut captions);
                }
                if let Some((queue, _)) = translation.as_mut() {
                    queue.shutdown();
                }
                if let (Some(store), Some(id)) = (storage.as_ref(), session_id)
                    && let Err(err) = store.end_session(id, now_ms())
                {
                    eprintln!("transcript session could not be closed: {err:#}");
                }
                let _ = tx.send(Message::Stopped {
                    dropped: dropped.load(Ordering::Relaxed),
                });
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

fn asr_options(opts: &SessionOptions) -> AsrOptions {
    AsrOptions {
        chunk_ms: opts.chunk_ms,
        threads: opts.threads,
        provider: opts.provider.clone(),
        buffer_ms: opts.buffer_ms,
        language: opts.language.clone(),
    }
}

fn label_for(target: &Target, apps: &[AppStream]) -> String {
    match target {
        Target::Default => "Default sink".into(),
        Target::Sink(name) => name.clone(),
        Target::App(serial) => {
            let label = apps
                .iter()
                .find(|app| app.serial == *serial)
                .map(|app| {
                    if app.title.is_empty() {
                        app.app.clone()
                    } else {
                        format!("{} — {}", app.app, app.title)
                    }
                })
                .unwrap_or_else(|| format!("app:{serial}"));
            if label.chars().count() > 52 {
                format!("{}…", label.chars().take(51).collect::<String>())
            } else {
                label
            }
        }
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
    fn source_label_uses_tab_title_or_sink_name() {
        let apps = vec![AppStream {
            serial: 7,
            app: "ExampleApp".into(),
            title: "A tab".into(),
        }];
        assert_eq!(label_for(&Target::Default, &apps), "Default sink");
        assert_eq!(label_for(&Target::Sink("sink".into()), &apps), "sink");
        assert_eq!(label_for(&Target::App(7), &apps), "ExampleApp — A tab");
        assert_eq!(label_for(&Target::App(9), &apps), "app:9");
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
            threads: 2,
            provider: "cpu".into(),
            max_lines: 2,
            show_partial: true,
            translation_enabled: false,
            translation_model_id: None,
            target_language: None,
        };
        assert_eq!(asr_options(&opts).chunk_ms, 60);
    }
}
