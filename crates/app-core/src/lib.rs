use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use audio_linux::{AppStream, Target};
use caption_core::{CaptionConfig, CaptionSnapshot, Captions};
use speech_sherpa::{AsrOptions, ModelFiles, ModelKind, Transcriber};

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
        let apps = audio_linux::list_targets().apps;
        let mut target = audio_linux::resolve_target(opts.target.clone(), &apps);
        let mut fell_back = target != opts.target;

        let capture = match audio_linux::spawn(target.clone(), stop.clone()) {
            Ok(capture) => capture,
            // The app stream vanished after resolution: fall back to the default sink.
            Err(_) if matches!(target, Target::App(_)) => {
                fell_back = true;
                target = Target::Default;
                audio_linux::spawn(target.clone(), stop.clone())?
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

                // A database failure must never stop captioning.
                let mut storage = None;
                let mut session_id = None;
                if opts.save_transcripts {
                    match santhra_storage::Storage::open_default() {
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

                let mut feed = |events: speech_sherpa::Events| {
                    if let Some(partial) = &events.partial {
                        captions.set_partial(partial);
                    }
                    for segment in &events.finals {
                        if let Some(caption_core::CaptionEvent::Final { segment, .. }) =
                            captions.add_final(segment)
                            && let Some(store) = storage.as_ref()
                            && let Some(id) = session_id
                            && let Err(err) = store.append_final(id, &segment)
                        {
                            eprintln!("transcript write failed: {err:#}");
                        }
                    }
                    let _ = tx.send(Message::Captions(captions.snapshot()));
                };
                for chunk in capture.rx.iter() {
                    feed(transcriber.push(&chunk));
                }
                feed(transcriber.finish());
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
        };
        assert_eq!(asr_options(&opts).chunk_ms, 60);
    }
}
