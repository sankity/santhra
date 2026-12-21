use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use santhra_models::{
    ModelCategory, ModelKind as CatalogKind, default_for_id, entry, model_dir, models_root,
    speech_language, whisper_language_code,
};
use santhra_models::{Progress, download_all};
use santhra_runtime::Target;
use santhra_runtime::{
    AsrOptions, ModelFiles, ModelKind, PresetProfile, RecognitionPreset, Transcriber,
};
use santhra_runtime::{Message, Session, SessionOptions};
use santhra_transcript::{CaptionConfig, CaptionSnapshot, Captions, SegmentStatus};
use serde_json::{Value, json};
use sherpa_onnx::Wave;

const DEFAULT_MODEL_DIR: &str = "models/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17";

#[derive(Parser)]
#[command(
    name = "santhra-cli",
    version,
    about = "Offline live captions for system audio"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    History {
        #[command(subcommand)]
        action: HistoryCommand,
    },
    Export {
        #[arg(long)]
        session: i64,
        #[arg(long, value_parser = ["txt", "md", "json", "srt", "vtt"])]
        format: String,
        #[arg(long)]
        out: PathBuf,
    },
    Models {
        #[command(subcommand)]
        action: ModelsCommand,
    },
    Transcribe {
        wav: PathBuf,
        #[command(flatten)]
        common: Common,
    },
    /// Transcribe a manifest of WAV files with one model load (JSONL output).
    TranscribeBatch {
        #[command(flatten)]
        common: Common,
        #[arg(long, help = "Dataset manifest with samples[].audio_path")]
        manifest: PathBuf,
        #[arg(long, help = "Write JSONL to this file instead of stdout")]
        output: Option<PathBuf>,
        #[arg(
            long,
            default_value_t = 600,
            help = "Batch wall-clock timeout in seconds; 0 disables it"
        )]
        timeout: u64,
    },
    Live {
        #[arg(
            long,
            help = "Sink node name or app:<object.serial>; default is the default sink's audio"
        )]
        target: Option<String>,
        #[arg(long, help = "Do not write the session to the transcript database")]
        no_save: bool,
        #[arg(
            long,
            help = "Detect the spoken language at session start (needs the whisper-tiny-multilingual model)"
        )]
        auto_language: bool,
        #[arg(
            long,
            help = "End streaming segments with Silero VAD (needs the silero-vad-int8 model)"
        )]
        vad: bool,
        #[arg(long, default_value_t = 0.5, help = "VAD speech threshold, 0.1-0.9")]
        vad_threshold: f32,
        #[arg(
            long,
            default_value_t = 800,
            help = "VAD silence in ms before a segment ends"
        )]
        vad_min_silence_ms: u32,
        #[command(flatten)]
        common: Common,
    },
}

#[derive(Subcommand)]
enum HistoryCommand {
    List {
        #[arg(long, default_value_t = 20)]
        limit: u32,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum ModelsCommand {
    List {
        #[arg(long)]
        language: Option<String>,
        #[arg(long, default_value = "asr", help = "asr | translation | vad | all")]
        category: String,
        #[arg(long, help = "Machine-readable output for the evaluation harness")]
        json: bool,
    },
    Download {
        id: String,
    },
    Verify {
        id: String,
    },
    Uninstall {
        id: String,
    },
    Root,
}

#[derive(Args)]
struct Common {
    #[arg(
        long,
        help = "Path to a local ASR model directory (defaults to the installed zipformer-en-20m model)"
    )]
    model_dir: Option<PathBuf>,

    #[arg(
        long,
        default_value = "balanced",
        value_parser = ["fast", "balanced", "accurate"],
        help = "Recognition preset (sets chunk/buffer/threads; picks a matching installed model)"
    )]
    preset: String,

    #[arg(long, help = "Chunk size in ms; defaults to the preset value")]
    chunk_ms: Option<u32>,

    #[arg(long, help = "ASR threads; defaults to the preset value")]
    threads: Option<i32>,

    #[arg(long, default_value = "cpu")]
    provider: String,

    #[arg(
        long,
        help = "Speech language id from Santhra's supported recognition language list"
    )]
    language: Option<String>,

    #[arg(
        long,
        help = "Model id from `models list`; defaults to the legacy --model-dir"
    )]
    model: Option<String>,

    #[arg(
        long,
        help = "Buffer size for offline models, in ms; defaults to the preset value"
    )]
    buffer_ms: Option<u32>,

    #[arg(
        long,
        default_value_t = 2,
        help = "Final caption lines kept in the caption state"
    )]
    max_lines: usize,

    #[arg(long, help = "Only print final segments")]
    no_partial: bool,

    #[arg(
        long,
        help = "Translate finals and partials with a local translation model"
    )]
    translate: bool,

    #[arg(
        long,
        help = "Target language code for translation, e.g. id, en, zh, ja, es, fr, de, hi, pt, ru"
    )]
    target_language: Option<String>,
}

impl Common {
    fn selected(&self) -> Result<Option<&'static santhra_models::ModelEntry>> {
        if let Some(id) = self.language.as_deref()
            && speech_language(id).is_none()
        {
            bail!("unknown language id: {id}");
        }
        if let Some(id) = &self.model {
            let selected = entry(id).with_context(|| format!("unknown model id: {id}"))?;
            if let Some(language) = self.language.as_deref()
                && !santhra_models::matches_language_id(selected, language)
            {
                bail!("model {id} does not support language {language}");
            }
            return Ok(Some(selected));
        }
        if let Some(language) = self.language.as_deref()
            && let Some((model, _)) = self.preset().installed_model_for(language)
        {
            return Ok(Some(model));
        }
        self.language
            .as_deref()
            .map(|id| default_for_id(id).with_context(|| format!("unknown language id: {id}")))
            .transpose()
    }

    fn preset(&self) -> RecognitionPreset {
        RecognitionPreset::parse(&self.preset).unwrap_or(RecognitionPreset::Balanced)
    }

    fn profile(&self) -> PresetProfile {
        let base = self.preset().profile();
        PresetProfile {
            chunk_ms: self.chunk_ms.unwrap_or(base.chunk_ms),
            buffer_ms: self.buffer_ms.unwrap_or(base.buffer_ms),
            threads: self.threads.unwrap_or(base.threads),
        }
    }

    fn model_dir(&self) -> Result<PathBuf> {
        if let Some(dir) = &self.model_dir {
            return Ok(dir.clone());
        }
        match self.selected()? {
            Some(item) => model_dir(item.id),
            None => {
                let installed = model_dir("zipformer-en-20m")?;
                if installed.is_dir() {
                    Ok(installed)
                } else {
                    let legacy = PathBuf::from(DEFAULT_MODEL_DIR);
                    if legacy.is_dir() {
                        Ok(legacy)
                    } else {
                        Ok(installed)
                    }
                }
            }
        }
    }

    fn model_kind(&self) -> ModelKind {
        match self.selected() {
            Ok(Some(item)) => match item.kind {
                CatalogKind::ZipformerTransducer => ModelKind::ZipformerTransducer,
                CatalogKind::ParaformerOnline => ModelKind::ParaformerOnline,
                CatalogKind::ParaformerOffline => ModelKind::ParaformerOffline,
                CatalogKind::WhisperOffline => ModelKind::WhisperOffline,
                CatalogKind::NemoStreamingTransducer => ModelKind::NemoStreamingTransducer,
                CatalogKind::Translation => ModelKind::Translation,
                CatalogKind::Vad => ModelKind::Vad,
            },
            _ => ModelKind::ZipformerTransducer,
        }
    }

    fn whisper_language(&self) -> Option<String> {
        self.language
            .as_deref()
            .and_then(whisper_language_code)
            .or_else(|| {
                let item = self.selected().ok().flatten()?;
                whisper_language_code(item.language.as_str())
            })
            .map(str::to_owned)
    }

    fn translation_model_id(&self, source: &str) -> Option<String> {
        let target = self.target_language.as_deref()?;
        santhra_models::translation_model_for_pair(source, target).map(|model| model.id.to_owned())
    }

    fn note_pivot_route(&self, source: &str, target: &str) {
        if let Some(santhra_models::TranslationRoute::Pivot { first, second }) =
            santhra_models::translation_route(source, target)
        {
            eprintln!(
                "Note: translating {source}→{target} via English pivot ({} + {})",
                first.id, second.id
            );
        }
    }

    fn options(&self) -> AsrOptions {
        let profile = self.profile();
        AsrOptions {
            chunk_ms: profile.chunk_ms,
            threads: profile.threads,
            provider: self.provider.clone(),
            buffer_ms: profile.buffer_ms,
            language: self.whisper_language(),
            ..AsrOptions::default()
        }
    }

    fn captions_for_wav(&self) -> Captions {
        Captions::new(CaptionConfig {
            max_lines: if self.translate {
                usize::MAX
            } else {
                self.max_lines
            },
            show_partial: !self.no_partial,
        })
    }

    fn session_options(
        &self,
        target: Option<String>,
        save: bool,
        detect_language: bool,
    ) -> Result<SessionOptions> {
        let language = self.whisper_language();
        let profile = self.profile();
        let translation_model_id = language
            .as_deref()
            .and_then(|source| self.translation_model_id(source));
        if self.translate
            && let (Some(source), Some(target)) =
                (language.as_deref(), self.target_language.as_deref())
        {
            self.note_pivot_route(source, target);
        }
        Ok(SessionOptions {
            target: Target::from_key(target.as_deref()),
            model_dir: self.model_dir()?,
            model_kind: self.model_kind().as_str().to_owned(),
            model_id: self
                .selected()?
                .map(|item| item.id.to_owned())
                .unwrap_or_else(|| "custom".into()),
            save_transcripts: save,
            chunk_ms: profile.chunk_ms,
            buffer_ms: profile.buffer_ms,
            language,
            detect_language,
            detection_window_ms: santhra_runtime::language_id::DEFAULT_WINDOW_MS,
            preset: Some(self.preset()),
            vad_enabled: false,
            vad_threshold: 0.5,
            vad_min_silence_ms: 800,
            threads: profile.threads,
            provider: self.provider.clone(),
            max_lines: self.max_lines,
            show_partial: !self.no_partial,
            translation_enabled: self.translate,
            partial_translation_enabled: !self.no_partial,
            translation_model_id,
            target_language: self.target_language.clone(),
        })
    }
}

#[derive(Default)]
struct Printer {
    last_final: u64,
    partial: String,
    partial_translation: Option<String>,
    translated: HashSet<u64>,
}

impl Printer {
    fn show(&mut self, snapshot: &CaptionSnapshot) {
        for line in &snapshot.finals {
            if line.id > self.last_final {
                print!("\r\x1b[K");
                println!("[final] {}", line.text);
                self.last_final = line.id;
            }
            if let Some(translated) = &line.translated_text
                && self.translated.insert(line.id)
            {
                print!("\r\x1b[K");
                println!("  → {translated}");
            }
        }
        if snapshot.partial_translation != self.partial_translation {
            match &snapshot.partial_translation {
                Some(text) => {
                    print!("\r\x1b[K  → {text}");
                }
                None => {
                    print!("\r\x1b[K");
                }
            }
            let _ = io::stdout().flush();
            self.partial_translation = snapshot.partial_translation.clone();
        }
        if snapshot.partial != self.partial {
            if snapshot.partial.is_empty() {
                print!("\r\x1b[K");
            } else {
                print!("\r\x1b[K{}", snapshot.partial);
            }
            let _ = io::stdout().flush();
            self.partial = snapshot.partial.clone();
        }
    }
}

fn transcribe_wav(wav: PathBuf, common: Common) -> Result<()> {
    let model = ModelFiles::load_kind(&common.model_dir()?, common.model_kind())?;
    let wave = Wave::read(&wav.display().to_string())
        .with_context(|| format!("cannot read WAV: {}", wav.display()))?;
    let mut captions = common.captions_for_wav();
    let mut printer = Printer::default();
    let mut translation = if common.translate {
        match (common.whisper_language(), common.target_language.as_deref()) {
            (Some(source), Some(target)) => {
                common.note_pivot_route(&source, target);
                santhra_runtime::session::open_translation_coordinator(&source, target, None, false)
            }
            (None, _) => {
                eprintln!("translation disabled: ASR language is unknown");
                None
            }
            (_, None) => {
                eprintln!("translation disabled: target language is unset");
                None
            }
        }
    } else {
        None
    };
    let segment_ids = HashMap::new();
    santhra_runtime::transcribe(&wave, &model, &common.options(), |events| {
        if let Some(partial) = &events.partial {
            captions.set_partial(partial);
        }
        for text in events.finals {
            if let Some(santhra_transcript::CaptionEvent::Final { id, segment }) =
                captions.add_final(&text)
                && let Some(coordinator) = translation.as_mut()
            {
                coordinator.on_final(id, &segment.text, &mut captions, None, None);
            }
        }
        if let Some(coordinator) = translation.as_mut() {
            coordinator.drain(&mut captions, None, &segment_ids);
        }
        printer.show(&captions.snapshot());
    })?;
    if let Some(coordinator) = translation.as_mut() {
        coordinator.shutdown_and_drain(&mut captions, None, &segment_ids);
        printer.show(&captions.snapshot());
    }
    Ok(())
}

fn millis(start: Instant) -> f64 {
    (start.elapsed().as_secs_f64() * 1_000_000.0).round() / 1000.0
}

fn peak_rss_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|line| {
        let rest = line.strip_prefix("VmHWM:")?;
        rest.split_whitespace().next()?.parse().ok()
    })
}

fn emit(sink: &mut dyn Write, value: &Value) -> Result<()> {
    writeln!(sink, "{}", serde_json::to_string(value)?)?;
    sink.flush()?;
    Ok(())
}

struct SampleOutcome {
    status: &'static str,
    finals: Vec<String>,
    segments: Vec<Value>,
    elapsed_ms: Option<f64>,
    partial_count: u64,
    first_partial_ms: Option<f64>,
    final_caption_ms: Option<f64>,
    /// Time spent in `Transcriber::finish()` after the last audio chunk.
    finalize_ms: Option<f64>,
    /// The batch path has no capture queue, so this stays 0; live sessions report drops themselves.
    dropped_chunks: u64,
    error: Option<String>,
}

impl SampleOutcome {
    fn failed(status: &'static str, error: String) -> Self {
        Self {
            status,
            finals: Vec::new(),
            segments: Vec::new(),
            elapsed_ms: None,
            partial_count: 0,
            first_partial_ms: None,
            final_caption_ms: None,
            finalize_ms: None,
            dropped_chunks: 0,
            error: Some(error),
        }
    }
}

fn record_events(outcome: &mut SampleOutcome, start: Instant, events: santhra_runtime::Events) {
    if events
        .partial
        .as_deref()
        .is_some_and(|text| !text.is_empty())
    {
        outcome.partial_count += 1;
        if outcome.first_partial_ms.is_none() {
            outcome.first_partial_ms = Some(millis(start));
        }
    }
    for segment in events.finals {
        outcome.final_caption_ms = Some(millis(start));
        outcome.finals.push(segment.text.clone());
        outcome.segments.push(json!({
            "text": segment.text,
            "start_ms": segment.start_ms,
            "end_ms": segment.end_ms,
            "status": match segment.status {
                SegmentStatus::Final => "final",
                SegmentStatus::Partial => "partial",
            },
            "confidence": segment.confidence,
        }));
    }
}

fn run_sample(transcriber: &mut Transcriber, opts: &AsrOptions, path: &Path) -> SampleOutcome {
    let wave = match Wave::read(&path.display().to_string()) {
        Some(wave) => wave,
        None => {
            return SampleOutcome::failed(
                "audio_error",
                format!("cannot read WAV: {}", path.display()),
            );
        }
    };
    if wave.sample_rate() != santhra_runtime::SAMPLE_RATE {
        return SampleOutcome::failed(
            "audio_error",
            format!(
                "expected {} Hz audio, got {} Hz",
                santhra_runtime::SAMPLE_RATE,
                wave.sample_rate()
            ),
        );
    }

    let start = Instant::now();
    let mut outcome = SampleOutcome {
        status: "success",
        finals: Vec::new(),
        segments: Vec::new(),
        elapsed_ms: None,
        partial_count: 0,
        first_partial_ms: None,
        final_caption_ms: None,
        finalize_ms: None,
        dropped_chunks: 0,
        error: None,
    };
    transcriber.reset();
    let chunk = santhra_runtime::chunk_size(wave.sample_rate(), opts.chunk_ms);
    for part in wave.samples().chunks(chunk) {
        record_events(&mut outcome, start, transcriber.push(part));
    }
    let finish_started = Instant::now();
    let final_events = transcriber.finish();
    outcome.finalize_ms = Some(millis(finish_started));
    record_events(&mut outcome, start, final_events);

    outcome.elapsed_ms = Some(millis(start));
    if outcome.finals.iter().all(|text| text.trim().is_empty()) {
        outcome.status = "empty_transcript";
    }
    outcome
}

fn transcribe_batch(
    common: Common,
    manifest: PathBuf,
    output: Option<PathBuf>,
    timeout: u64,
) -> Result<()> {
    let batch_start = Instant::now();
    let deadline = (timeout > 0).then(|| batch_start + Duration::from_secs(timeout));
    let selected = common.selected()?;
    let model_start = Instant::now();
    let model = ModelFiles::load_kind(&common.model_dir()?, common.model_kind())?;
    let opts = common.options();
    let mut transcriber = Transcriber::new(&model, &opts)?;
    let load_ms = millis(model_start);

    let text = std::fs::read_to_string(&manifest)
        .with_context(|| format!("cannot read manifest {}", manifest.display()))?;
    let document: Value = serde_json::from_str(&text)
        .with_context(|| format!("cannot parse manifest {}", manifest.display()))?;
    let samples = document
        .get("samples")
        .and_then(Value::as_array)
        .context("manifest has no samples array")?;
    let manifest_dir = manifest.parent().unwrap_or_else(|| Path::new("."));

    let model_files: Vec<Value> = selected
        .map(|item| {
            item.files
                .iter()
                .map(|file| json!({"name": file.name, "sha256": file.sha256, "bytes": file.bytes}))
                .collect()
        })
        .unwrap_or_default();

    let mut sink: Box<dyn Write> = match &output {
        Some(path) => {
            Box::new(BufWriter::new(File::create(path).with_context(|| {
                format!("cannot create output file {}", path.display())
            })?))
        }
        None => Box::new(BufWriter::new(io::stdout())),
    };

    emit(
        &mut sink,
        &json!({
            "type": "meta",
            "model_id": selected.map(|item| item.id).unwrap_or("custom"),
            "language": common.language,
            "preset": common.preset().as_str(),
            "kind": common.model_kind().as_str(),
            "load_ms": load_ms,
            "sample_count": samples.len(),
            "model_files": model_files,
            "asr": {
                "chunk_ms": opts.chunk_ms,
                "threads": opts.threads,
                "provider": opts.provider.clone(),
                "buffer_ms": opts.buffer_ms,
                "whisper_language": opts.language.clone(),
            },
        }),
    )?;

    let mut success = 0u64;
    let mut empty = 0u64;
    let mut failed = 0u64;
    let mut timed_out = 0u64;
    for (index, sample) in samples.iter().enumerate() {
        let id = sample
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            timed_out += 1;
            emit(
                &mut sink,
                &json!({
                    "type": "sample",
                    "index": index,
                    "id": id,
                    "status": "timeout",
                    "finals": [],
                    "segments": [],
                    "elapsed_ms": Value::Null,
                    "partial_count": 0,
                    "first_partial_ms": Value::Null,
                    "final_caption_ms": Value::Null,
                    "finalize_ms": Value::Null,
                    "dropped_chunks": 0,
                    "error": format!("batch timeout after {timeout}s"),
                }),
            )?;
            continue;
        }

        let audio = sample
            .get("audio_path")
            .or_else(|| sample.get("wav"))
            .and_then(Value::as_str);
        let outcome = match audio {
            Some(audio) => {
                let path = PathBuf::from(audio);
                let path = if path.is_absolute() {
                    path
                } else {
                    manifest_dir.join(path)
                };
                run_sample(&mut transcriber, &opts, &path)
            }
            None => SampleOutcome::failed("audio_error", "sample has no audio_path".into()),
        };
        match outcome.status {
            "success" => success += 1,
            "empty_transcript" => empty += 1,
            _ => failed += 1,
        }
        emit(
            &mut sink,
            &json!({
                "type": "sample",
                "index": index,
                "id": id,
                "status": outcome.status,
                "finals": outcome.finals,
                "segments": outcome.segments,
                "elapsed_ms": outcome.elapsed_ms,
                "partial_count": outcome.partial_count,
                "first_partial_ms": outcome.first_partial_ms,
                "final_caption_ms": outcome.final_caption_ms,
                "finalize_ms": outcome.finalize_ms,
                "dropped_chunks": outcome.dropped_chunks,
                "error": outcome.error,
            }),
        )?;
    }

    emit(
        &mut sink,
        &json!({
            "type": "summary",
            "attempted": samples.len(),
            "success": success,
            "empty_transcript": empty,
            "failed": failed,
            "timeout": timed_out,
            "peak_rss_kb": peak_rss_kb(),
            "total_elapsed_ms": millis(batch_start),
        }),
    )?;
    Ok(())
}

fn live(
    target: Option<String>,
    save: bool,
    auto_language: bool,
    vad: bool,
    vad_threshold: f32,
    vad_min_silence_ms: u32,
    common: Common,
) -> Result<()> {
    let mut options = common.session_options(target, save, auto_language)?;
    options.vad_enabled = vad;
    options.vad_threshold = vad_threshold;
    options.vad_min_silence_ms = vad_min_silence_ms;
    let session = Session::start(options)?;
    for notice in santhra_runtime::source_notices() {
        eprintln!("audio: {notice}");
    }
    let mut printer = Printer::default();
    for message in session.messages() {
        match message {
            Message::Captions(snapshot) => printer.show(&snapshot),
            Message::Language {
                code,
                model_id,
                note,
                matches,
            } => match (code, note) {
                (Some(code), _) => {
                    eprintln!("language: {code} (stable after {matches} windows, model {model_id})")
                }
                (None, Some(note)) => eprintln!("language detection: {note}"),
                (None, None) => {}
            },
            Message::Fallback { label } => {
                print!("\r\x1b[K");
                eprintln!("source lost, fell back to {label}");
            }
            Message::Stopped { dropped } => {
                print!("\r\x1b[K");
                if dropped > 0 {
                    eprintln!("warning: dropped {dropped} audio chunks (ASR could not keep up)");
                }
            }
            Message::Failed(err) => bail!(err),
            Message::TranslationUnavailable(err) => eprintln!("translation unavailable: {err}"),
        }
    }
    Ok(())
}

fn models_command(action: ModelsCommand) -> Result<()> {
    match action {
        ModelsCommand::Root => println!("{}", models_root().display()),
        ModelsCommand::List {
            language,
            category,
            json,
        } => {
            let filter = language
                .as_deref()
                .map(|id| {
                    speech_language(id)
                        .map(|_| id)
                        .with_context(|| format!("unknown language id: {id}"))
                })
                .transpose()?;
            let category_filter = if category == "all" {
                None
            } else {
                Some(
                    ModelCategory::parse(&category)
                        .with_context(|| format!("unknown model category: {category}"))?,
                )
            };
            let matches_category = |item: &&santhra_models::ModelEntry| {
                category_filter.is_none_or(|value| item.category == value)
            };
            let device = santhra_models::probe();
            let recommended = filter
                .and_then(|id| santhra_models::recommended_model(id, &device))
                .map(|item| item.id);
            if json {
                let default_id = filter.and_then(default_for_id).map(|item| item.id);
                let mut items = Vec::new();
                for item in santhra_models::catalog() {
                    if filter.is_some_and(|id| !santhra_models::matches_language_id(item, id))
                        || !matches_category(&item)
                    {
                        continue;
                    }
                    let installed = model_dir(item.id)
                        .map(|dir| santhra_models::resolve(item, &dir).is_ok())
                        .unwrap_or(false);
                    items.push(json!({
                        "id": item.id,
                        "label": item.label,
                        "category": item.category.as_str(),
                        "language": item.language.as_str(),
                        "source_language": item.translation_source,
                        "target_language": item.translation_target,
                        "kind": item.kind.as_str(),
                        "license": item.license,
                        "source": item.source,
                        "installed": installed,
                        "default": default_id == Some(item.id),
                        "bytes": item.total_bytes(),
                        "ram_mb": item.ram_mb,
                        "fits_device": match santhra_models::fit(item, &device) {
                            santhra_models::Fit::Fits => Some(true),
                            santhra_models::Fit::TooHeavy => Some(false),
                            santhra_models::Fit::Unknown => None,
                        },
                        "recommended": recommended == Some(item.id),
                        "files": item.files.iter().map(|file| json!({
                            "name": file.name,
                            "sha256": file.sha256,
                            "bytes": file.bytes,
                            "kind": match file.kind {
                                santhra_models::FileKind::Weights => "weights",
                                santhra_models::FileKind::Tokenizer => "tokenizer",
                                santhra_models::FileKind::Config => "config",
                            },
                        })).collect::<Vec<_>>(),
                    }));
                }
                println!("{}", serde_json::to_string_pretty(&items)?);
                return Ok(());
            }
            println!(
                "{:<26} {:<12} {:<18} {:>6} {:>6}  status",
                "id", "language", "kind", "RAM MB", "file MB"
            );
            for item in santhra_models::catalog() {
                if filter.is_some_and(|id| !santhra_models::matches_language_id(item, id))
                    || !matches_category(&item)
                {
                    continue;
                }
                let installed = santhra_models::resolve(item, &model_dir(item.id)?).is_ok();
                let recommended_tag = if recommended == Some(item.id) {
                    "  [recommended for this device]"
                } else {
                    ""
                };
                let heavy_tag = match santhra_models::fit(item, &device) {
                    santhra_models::Fit::TooHeavy => "  (needs more than the device budget)",
                    _ => "",
                };
                println!(
                    "{:<26} {:<12} {:<18} {:>6} {:>6}  {}{}{}",
                    item.id,
                    item.language.as_str(),
                    item.kind.as_str(),
                    item.ram_mb,
                    item.total_bytes() / 1_000_000,
                    if installed {
                        "installed"
                    } else {
                        "not downloaded"
                    },
                    recommended_tag,
                    heavy_tag,
                );
            }
        }
        ModelsCommand::Download { id } => {
            let item = entry(&id).with_context(|| format!("unknown model id: {id}"))?;
            let cancel = std::sync::atomic::AtomicBool::new(false);
            download_all(item, &cancel, |progress| match progress {
                Progress::Start { file, bytes } => println!("downloading {file} ({bytes} bytes)"),
                Progress::Bytes { done, total, .. } => {
                    let pct = done.saturating_mul(100).checked_div(total).unwrap_or(0);
                    print!("\r\x1b[K  {pct}% ({done}/{total})");
                    let _ = std::io::stdout().flush();
                }
                Progress::Done { file } => println!("\r\x1b[K  {file}: ok"),
            })?;
            println!("model {id} is ready");
        }
        ModelsCommand::Verify { id } => {
            let item = entry(&id).with_context(|| format!("unknown model id: {id}"))?;
            santhra_models::resolve(item, &model_dir(item.id)?)?;
            println!("model {id} is valid");
        }
        ModelsCommand::Uninstall { id } => {
            entry(&id).with_context(|| format!("unknown model id: {id}"))?;
            santhra_models::uninstall_model(&id)?;
            println!("model {id} uninstalled");
        }
    }
    Ok(())
}

fn history_command(action: HistoryCommand) -> Result<()> {
    match action {
        HistoryCommand::List { limit, json } => {
            let storage = santhra_transcript::Storage::open_default()?;
            let sessions = storage.sessions(limit)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&sessions)?);
            } else {
                for session in sessions {
                    println!(
                        "{}\t{}\t{}",
                        session.id, session.updated_at_ms, session.title
                    );
                }
            }
            Ok(())
        }
    }
}

fn export_command(session_id: i64, format: &str, out: &Path) -> Result<()> {
    let Some(format) = santhra_transcript::ExportFormat::parse(format) else {
        bail!("unknown export format: {format}");
    };
    let storage = santhra_transcript::Storage::open_default()?;
    let session = storage
        .session(session_id)?
        .with_context(|| format!("session {session_id} not found"))?;
    let segments = storage.segments(session_id)?;
    let text = santhra_transcript::render(format, &session, &segments);
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(out, text).with_context(|| format!("write {}", out.display()))?;
    println!("wrote {}", out.display());
    Ok(())
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::History { action } => history_command(action),
        Command::Export {
            session,
            format,
            out,
        } => export_command(session, &format, &out),
        Command::Models { action } => models_command(action),
        Command::Transcribe { wav, common } => transcribe_wav(wav, common),
        Command::TranscribeBatch {
            common,
            manifest,
            output,
            timeout,
        } => transcribe_batch(common, manifest, output, timeout),
        Command::Live {
            target,
            no_save,
            auto_language,
            vad,
            vad_threshold,
            vad_min_silence_ms,
            common,
        } => live(
            target,
            !no_save,
            auto_language,
            vad,
            vad_threshold,
            vad_min_silence_ms,
            common,
        ),
    }
}

fn main() {
    if let Err(err) = run(Cli::parse()) {
        eprintln!("error: {err:#}");
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use santhra_transcript::{CaptionEvent, Segment, TranslationStatus};

    #[test]
    fn captions_for_wav_keeps_all_finals_for_delayed_translations() {
        let common = Common {
            model_dir: None,
            preset: "balanced".into(),
            chunk_ms: None,
            threads: None,
            provider: "cpu".into(),
            language: None,
            model: None,
            buffer_ms: None,
            max_lines: 2,
            no_partial: false,
            translate: true,
            target_language: Some("id".into()),
        };
        let mut captions = common.captions_for_wav();
        let mut ids = Vec::new();
        for i in 0..6 {
            let segment = Segment {
                text: format!("line {i}"),
                start_ms: i * 1000,
                end_ms: Some((i + 1) * 1000),
                status: SegmentStatus::Final,
                confidence: None,
            };
            let Some(CaptionEvent::Final { id, .. }) = captions.add_final(&segment) else {
                panic!("expected final caption event for segment {i}");
            };
            ids.push(id);
        }

        for (i, id) in ids.iter().enumerate() {
            captions.set_translation(*id, format!("baris {i}"), TranslationStatus::Completed);
        }

        let finals = captions.snapshot().finals;
        assert_eq!(finals.len(), 6);
        for (i, line) in finals.iter().enumerate() {
            assert_eq!(line.id, ids[i]);
            assert_eq!(
                line.translated_text.as_deref(),
                Some(format!("baris {i}").as_str())
            );
        }
    }
}
