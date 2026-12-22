//! Android feature glue behind the Rune shell: settings, session start,
//! model management, history/export helpers, plus the 6.1 diagnostics.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

/// One diagnostics line: a label and either a value or an error.
pub struct Check {
    pub label: &'static str,
    pub value: Result<String>,
}

impl Check {
    fn new(label: &'static str, value: impl FnOnce() -> Result<String>) -> Self {
        Self {
            label,
            value: value(),
        }
    }
}

/// Points storage at the app's private directory before any core call.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn init(files_dir: &Path, _cache_dir: &Path) -> Result<()> {
    let data = files_dir.join("santhra");
    std::fs::create_dir_all(data.join("models"))
        .with_context(|| format!("create {}", data.display()))?;
    santhra_models::set_data_root(data);
    Ok(())
}

pub fn report() -> Vec<Check> {
    #[allow(unused_mut)]
    let mut checks = vec![
        Check::new("Version", || Ok(format!("v{}", env!("CARGO_PKG_VERSION")))),
        Check::new("Data dir", data_dir),
        Check::new("Model catalog", catalog),
        Check::new("Device", device),
        Check::new("Transcript DB", transcript_db),
        Check::new("Audio", audio),
    ];
    #[cfg(target_os = "android")]
    checks.push(Check::new("Audio host (JNI)", || {
        santhra_runtime::audio::probe_host()
    }));
    checks
}

/// Downloads the 212 KB Silero VAD model and runs it, proving HTTPS, SHA256,
/// storage and the native sherpa-onnx runtime all work on device.
pub fn engine_test() -> Result<String> {
    let entry = santhra_models::entry(santhra_models::VAD_MODEL_ID)
        .ok_or_else(|| anyhow!("VAD model missing from the catalog"))?;
    let cancel = std::sync::atomic::AtomicBool::new(false);
    santhra_models::download_all(entry, &cancel, |_| {})?;
    let dir = santhra_models::model_dir(entry.id)?;
    let model = dir.join(entry.files[0].name);
    let mut vad = santhra_runtime::vad::Vad::load(&model, &Default::default())?;
    vad.accept(&vec![0.0f32; santhra_runtime::SAMPLE_RATE as usize]);
    let update = vad.flush();
    #[allow(unused_mut)]
    let mut message = format!(
        "Silero VAD loaded · speaking={} · {} segment(s) ended",
        update.speaking, update.ended
    );
    #[cfg(target_os = "android")]
    {
        message = format!("{message} · CT2: {:?}", translation_smoke()?);
    }
    Ok(message)
}

/// Selects an installed `en→*` CT2 translation model for the smoke test,
/// falling back to the first catalog `en→*` model if none is installed.
fn select_smoke_translation_model_with(
    mut is_installed: impl FnMut(&santhra_models::ModelEntry) -> bool,
) -> Result<&'static santhra_models::ModelEntry> {
    let mut fallback = None;
    for entry in santhra_models::catalog() {
        if entry.kind != santhra_models::ModelKind::Translation
            || !matches!(
                (entry.translation_source, entry.translation_target),
                (Some("en"), Some(_))
            )
        {
            continue;
        }
        if fallback.is_none() {
            fallback = Some(entry);
        }
        if is_installed(entry) {
            return Ok(entry);
        }
    }
    fallback.ok_or_else(|| anyhow!("no en→* translation model in the catalog"))
}

#[cfg(target_os = "android")]
fn select_smoke_translation_model() -> Result<&'static santhra_models::ModelEntry> {
    select_smoke_translation_model_with(|entry| {
        santhra_models::model_dir(entry.id)
            .is_ok_and(|dir| santhra_models::files_present(entry, &dir))
    })
}

/// Runs a smoke translation using an installed `en→*` CT2 model (or downloads
/// the first catalog `en→*` model), proving CTranslate2 runs on device.
#[cfg(target_os = "android")]
fn translation_smoke() -> Result<String> {
    use santhra_runtime::translation::{
        Ct2Provider, LanguagePair, TranslationModelMetadata, TranslationProvider,
        TranslationRequest,
    };

    let entry = select_smoke_translation_model()?;
    let (src, tgt) = match (entry.translation_source, entry.translation_target) {
        (Some(src), Some(tgt)) => (src, tgt),
        _ => bail!("translation model {} missing language pair", entry.id),
    };
    let dir = santhra_models::model_dir(entry.id)?;
    if !santhra_models::files_present(entry, &dir) {
        let cancel = AtomicBool::new(false);
        santhra_models::download::download_all(entry, &cancel, |_| {})?;
    }
    let pair = LanguagePair::new(src, tgt);
    let metadata = TranslationModelMetadata {
        id: entry.id.to_owned(),
        pair: pair.clone(),
        size_bytes: entry.total_bytes(),
        license: entry.license.to_owned(),
        local_path: dir.clone(),
    };
    let mut provider =
        Ct2Provider::new_with_options(metadata, &dir, 1, entry.translation_target_prefix)?;
    let result = provider.translate(&TranslationRequest {
        segment_id: 0,
        pair,
        text: "Good morning, how are you?".into(),
    })?;
    Ok(result.text)
}

fn data_dir() -> Result<String> {
    let root = santhra_models::data_root();
    std::fs::create_dir_all(&root)?;
    let probe = root.join(".write-probe");
    std::fs::write(&probe, b"ok")?;
    std::fs::remove_file(&probe)?;
    Ok(root.display().to_string())
}

fn catalog() -> Result<String> {
    let all = santhra_models::catalog();
    let installed = all
        .iter()
        .filter(|model| {
            santhra_models::model_dir(model.id)
                .is_ok_and(|dir| santhra_models::files_present(model, &dir))
        })
        .count();
    Ok(format!("{} model(s), {installed} installed", all.len()))
}

fn device() -> Result<String> {
    let device = santhra_models::probe();
    let recommended = santhra_models::recommended_model("english", &device)
        .map(|model| model.id.to_owned())
        .unwrap_or_else(|| "none installed".into());
    Ok(format!(
        "{} MB RAM total, {} MB free, {} cores, recommended: {recommended}",
        device.total_ram_mb, device.available_ram_mb, device.logical_cores
    ))
}

fn transcript_db() -> Result<String> {
    let storage = santhra_transcript::Storage::open_default()?;
    let recovered = storage.recover_interrupted()?;
    let sessions = storage.sessions(1)?.len();
    Ok(format!(
        "{} · {recovered} recovered · {sessions} session(s) listed",
        santhra_transcript::db_path().display()
    ))
}

fn audio() -> Result<String> {
    let caps = santhra_runtime::audio::backend().capabilities();
    let sources = santhra_runtime::audio::list_sources();
    let labels = sources
        .iter()
        .map(|source| source.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "{} · default sink {} · mic {} · sources: {labels}",
        caps.platform,
        if caps.default_sink { "yes" } else { "no" },
        if caps.microphone { "yes" } else { "no" },
    ))
}

/// Theme preference for the Android app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiTheme {
    #[default]
    System,
    Light,
    Dark,
}

impl UiTheme {
    pub fn to_color_scheme(self) -> rune::ColorScheme {
        match self {
            UiTheme::System => rune::ColorScheme::System,
            UiTheme::Light => rune::ColorScheme::Light,
            UiTheme::Dark => rune::ColorScheme::Dark,
        }
    }

    pub fn index(self) -> usize {
        match self {
            UiTheme::System => 0,
            UiTheme::Light => 1,
            UiTheme::Dark => 2,
        }
    }

    pub fn from_index(index: usize) -> Self {
        match index {
            1 => UiTheme::Light,
            2 => UiTheme::Dark,
            _ => UiTheme::System,
        }
    }
}

/// Visual surface style for Android's floating caption overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayBackdrop {
    #[default]
    Card,
    TextHighlight,
}

impl OverlayBackdrop {
    pub fn index(self) -> usize {
        match self {
            OverlayBackdrop::Card => 0,
            OverlayBackdrop::TextHighlight => 1,
        }
    }

    pub fn from_index(index: usize) -> Self {
        match index {
            1 => OverlayBackdrop::TextHighlight,
            _ => OverlayBackdrop::Card,
        }
    }

    pub fn as_jni_int(self) -> i32 {
        match self {
            OverlayBackdrop::Card => 0,
            OverlayBackdrop::TextHighlight => 1,
        }
    }
}

pub const OVERLAY_HIGHLIGHT_SWATCHES: [(&str, &str); 8] = [
    ("Black", "#000000"),
    ("Dark", "#101014"),
    ("Navy", "#0B1B33"),
    ("Forest", "#064E3B"),
    ("Maroon", "#7F1D1D"),
    ("Plum", "#3B0764"),
    ("Indigo", "#1E1B4B"),
    ("Amber", "#92400E"),
];

pub const ANDROID_CONFIG_SCHEMA_VERSION: u32 = 1;

fn default_schema_version() -> u32 {
    ANDROID_CONFIG_SCHEMA_VERSION
}

fn default_overlay_highlight_color() -> String {
    "#000000".into()
}

fn default_caption_font_size() -> f32 {
    20.0
}

fn default_overlay_opacity() -> f32 {
    0.80
}

fn default_overlay_max_lines() -> usize {
    2
}

fn default_true() -> bool {
    true
}

/// Settings subset for the Android shell, persisted as TOML under the data root.
#[derive(Clone, Serialize, Deserialize)]
pub struct AndroidSettings {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Spoken language Whisper code (e.g. "en", "id", "ja", "zh").
    pub language: String,
    pub model_id: String,
    pub vad_enabled: bool,
    pub save_transcripts: bool,
    pub translation_enabled: bool,
    #[serde(default)]
    pub target_language: Option<String>,
    #[serde(default)]
    pub ui_theme: UiTheme,
    #[serde(default = "default_caption_font_size")]
    pub caption_font_size: f32,
    #[serde(default = "default_true")]
    pub show_timestamps: bool,
    #[serde(default)]
    pub overlay_enabled: bool,
    #[serde(default = "default_overlay_opacity")]
    pub overlay_opacity: f32,
    #[serde(default = "default_overlay_max_lines")]
    pub overlay_max_lines: usize,
    #[serde(default)]
    pub overlay_touch_through: bool,
    #[serde(default)]
    pub overlay_style: OverlayBackdrop,
    #[serde(default = "default_overlay_highlight_color")]
    pub overlay_highlight_color: String,
}

impl Default for AndroidSettings {
    fn default() -> Self {
        Self {
            schema_version: ANDROID_CONFIG_SCHEMA_VERSION,
            language: "en".into(),
            model_id: "zipformer-en-20m".into(),
            vad_enabled: true,
            save_transcripts: true,
            translation_enabled: false,
            target_language: None,
            ui_theme: UiTheme::System,
            caption_font_size: default_caption_font_size(),
            show_timestamps: true,
            overlay_enabled: false,
            overlay_opacity: default_overlay_opacity(),
            overlay_max_lines: default_overlay_max_lines(),
            overlay_touch_through: false,
            overlay_style: OverlayBackdrop::Card,
            overlay_highlight_color: default_overlay_highlight_color(),
        }
    }
}

impl AndroidSettings {
    pub fn load() -> Self {
        Self::load_from(&settings_path()).unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        match toml::from_str::<Self>(&text) {
            Ok(mut parsed) => {
                parsed.schema_version = ANDROID_CONFIG_SCHEMA_VERSION;
                Some(parsed)
            }
            Err(err) => {
                let backup = path.with_extension("toml.bak");
                let _ = std::fs::copy(path, &backup);
                eprintln!(
                    "warning: failed to parse {} ({err}); backed up to {}",
                    path.display(),
                    backup.display()
                );
                None
            }
        }
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&settings_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        use std::io::Write;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn spoken_language(&self) -> &'static str {
        santhra_models::speech_language_by_whisper_code(&self.language)
            .map(|lang| lang.id)
            .unwrap_or("english")
    }

    pub fn target_code(&self) -> &str {
        if let Some(code) = self.target_language.as_deref()
            && santhra_models::speech_language_by_whisper_code(code).is_some()
        {
            return code;
        }
        if self.language == "en" { "id" } else { "en" }
    }

    pub fn set_target_language(&mut self, code: &str) {
        if santhra_models::speech_language_by_whisper_code(code).is_some() {
            self.target_language = Some(code.to_owned());
        }
    }

    pub fn translation_route(&self) -> Option<santhra_models::TranslationRoute> {
        santhra_models::translation_route(&self.language, self.target_code())
    }

    pub fn required_translation_models(&self) -> Vec<&'static santhra_models::ModelEntry> {
        self.translation_route()
            .map(|r| r.models())
            .unwrap_or_default()
    }

    #[allow(dead_code)]
    pub fn translation_model_id(&self) -> &'static str {
        match self.translation_route() {
            Some(santhra_models::TranslationRoute::Direct(entry)) => entry.id,
            Some(santhra_models::TranslationRoute::Pivot { first, .. }) => first.id,
            None => select_smoke_translation_model_with(|_| false)
                .map(|entry| entry.id)
                .unwrap_or("opus-mt-en-id-ct2-int8"),
        }
    }

    pub fn set_language(&mut self, language: &str) {
        self.language = language.to_owned();
        if let Some(entry) = santhra_models::default_for_id(self.spoken_language()) {
            self.model_id = entry.id.to_owned();
        }
    }

    /// 24-bit `0xRRGGBB` highlight colour for Android's native `CaptionOverlay`.
    pub fn overlay_highlight_rgb(&self) -> i32 {
        let hex = self.overlay_highlight_color.trim().trim_start_matches('#');
        if hex.len() >= 6
            && let Ok(rgb) = u32::from_str_radix(&hex[..6], 16)
        {
            return (rgb & 0x00FF_FFFF) as i32;
        }
        0x000000
    }
}

fn settings_path() -> PathBuf {
    santhra_models::data_root().join("config.toml")
}

/// Kicks off the async host capture preparation (Android only).
pub fn prepare_capture() -> Result<()> {
    #[cfg(target_os = "android")]
    {
        santhra_runtime::audio::prepare_capture()
    }
    #[cfg(not(target_os = "android"))]
    {
        bail!("capture is only available on Android")
    }
}

pub fn session_options(settings: &AndroidSettings) -> Result<santhra_runtime::SessionOptions> {
    let entry = santhra_models::entry(&settings.model_id)
        .ok_or_else(|| anyhow!("unknown model {}", settings.model_id))?;
    let dir = santhra_models::model_dir(entry.id)?;
    if !santhra_models::files_present(entry, &dir) {
        bail!("model {} is not downloaded", entry.id);
    }
    let route = settings.translation_route();
    let translation_ready = translation_model_installed(settings);
    let translation_model_id = match route {
        Some(santhra_models::TranslationRoute::Direct(entry)) if translation_ready => {
            Some(entry.id.to_owned())
        }
        _ => None,
    };
    Ok(santhra_runtime::SessionOptions {
        target: santhra_runtime::Target::Default,
        model_dir: dir,
        model_kind: entry.kind.as_str().to_owned(),
        model_id: entry.id.to_owned(),
        save_transcripts: settings.save_transcripts,
        chunk_ms: 100,
        buffer_ms: 2500,
        // SessionOptions language fields use short Whisper codes (e.g. "en", "id", "ja") like the
        // desktop settings: translation pairs and Whisper both expect codes.
        language: Some(settings.language.clone()),
        detect_language: false,
        detection_window_ms: 0,
        preset: None,
        vad_enabled: settings.vad_enabled,
        vad_threshold: 0.5,
        vad_min_silence_ms: 800,
        threads: 1,
        provider: "cpu".into(),
        max_lines: 16,
        show_partial: true,
        translation_enabled: settings.translation_enabled && translation_ready,
        partial_translation_enabled: false,
        translation_model_id,
        target_language: Some(settings.target_code().to_owned()),
    })
}

pub fn start_session(settings: &AndroidSettings) -> Result<santhra_runtime::Session> {
    santhra_runtime::Session::start(session_options(settings)?)
}

/// One row of the Models screen.
pub struct ModelRow {
    pub id: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    pub bytes: u64,
    pub ram_mb: u32,
    pub installed: bool,
    pub fits: bool,
}

pub fn model_rows(settings: &AndroidSettings) -> Vec<ModelRow> {
    let mut ids: Vec<&'static str> = santhra_models::for_language_id(settings.spoken_language())
        .iter()
        .filter(|entry| entry.category == santhra_models::ModelCategory::Asr)
        .map(|entry| entry.id)
        .collect();
    for extra in [santhra_models::VAD_MODEL_ID].into_iter().chain(
        settings
            .required_translation_models()
            .into_iter()
            .map(|entry| entry.id),
    ) {
        if !ids.contains(&extra) {
            ids.push(extra);
        }
    }
    let budget_mb = santhra_models::probe().model_budget_mb();
    ids.iter()
        .filter_map(|id| santhra_models::entry(id))
        .map(|entry| {
            let installed = santhra_models::model_dir(entry.id)
                .is_ok_and(|dir| santhra_models::files_present(entry, &dir));
            ModelRow {
                id: entry.id,
                label: entry.label,
                category: entry.category.as_str(),
                bytes: entry.total_bytes(),
                ram_mb: entry.ram_mb,
                installed,
                fits: u64::from(entry.ram_mb) <= budget_mb,
            }
        })
        .collect()
}

/// Returns true when download progress crosses a new whole-percent step or completes.
pub(crate) fn should_wake_download(last_pct: &AtomicU32, ratio: f32, force: bool) -> bool {
    let pct = (ratio.clamp(0.0, 1.0) * 100.0).floor() as u32;
    let prev = last_pct.load(Ordering::Relaxed);
    if force || pct != prev {
        last_pct.store(pct, Ordering::Relaxed);
        true
    } else {
        false
    }
}

/// Downloads a model (plus the VAD model alongside ASR models), reporting overall
/// progress as a 0..=1 fraction through `progress` and invoking `on_wake` on >=1% steps or completion.
pub fn download_model(
    id: &str,
    progress: Arc<Mutex<f32>>,
    on_wake: impl Fn() + Send + Sync + 'static,
) -> Result<()> {
    let entry = santhra_models::entry(id).ok_or_else(|| anyhow!("unknown model {id}"))?;
    let cancel = AtomicBool::new(false);
    let downloaded = Arc::new(Mutex::new(0u64));
    let total = entry.total_bytes().max(1);
    let progress_done = progress.clone();
    let downloaded_bytes = downloaded.clone();
    let last_pct = Arc::new(AtomicU32::new(u32::MAX));
    let files: Vec<(&'static str, u64)> = entry.files.iter().map(|f| (f.name, f.bytes)).collect();
    let on_progress = move |event: santhra_models::download::Progress| {
        use santhra_models::download::Progress;
        match event {
            Progress::Bytes { done, .. } => {
                let value = (*downloaded_bytes.lock().unwrap() + done) as f32 / total as f32;
                *progress_done.lock().unwrap() = value;
                if should_wake_download(&last_pct, value, false) {
                    on_wake();
                }
            }
            Progress::Done { file } => {
                if let Some((_, bytes)) = files.iter().find(|(name, _)| *name == file) {
                    *downloaded_bytes.lock().unwrap() += bytes;
                }
                let value = *downloaded_bytes.lock().unwrap() as f32 / total as f32;
                *progress_done.lock().unwrap() = value;
                if should_wake_download(&last_pct, value, true) {
                    on_wake();
                }
            }
            Progress::Start { .. } => {}
        }
    };
    santhra_models::download::download_all(entry, &cancel, on_progress)
}

pub fn delete_model(id: &str) -> Result<()> {
    let dir = santhra_models::model_dir(id)?;
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

/// Memory summary shown on the Models screen.
#[derive(Clone, Copy, Debug)]
pub struct DeviceMemory {
    pub total_mb: u64,
    pub available_mb: u64,
    pub budget_mb: u64,
    pub logical_cores: usize,
}

pub fn device_memory() -> DeviceMemory {
    let probe = santhra_models::probe();
    DeviceMemory {
        total_mb: probe.total_ram_mb,
        available_mb: probe.available_ram_mb,
        budget_mb: probe.model_budget_mb(),
        logical_cores: probe.logical_cores,
    }
}

pub fn active_model_installed(settings: &AndroidSettings) -> bool {
    santhra_models::entry(&settings.model_id).is_some_and(|entry| {
        santhra_models::model_dir(entry.id)
            .is_ok_and(|dir| santhra_models::files_present(entry, &dir))
    })
}

pub fn translation_model_installed(settings: &AndroidSettings) -> bool {
    let required = settings.required_translation_models();
    !required.is_empty()
        && required.iter().all(|entry| {
            santhra_models::model_dir(entry.id)
                .is_ok_and(|dir| santhra_models::files_present(entry, &dir))
        })
}

pub fn search_history(query: &str) -> Result<Vec<santhra_transcript::TranscriptSession>> {
    let storage = santhra_transcript::Storage::open_default()?;
    storage.recover_interrupted()?;
    let trimmed = query.trim();
    if trimmed.is_empty() {
        storage.sessions(50)
    } else {
        storage.find_sessions(&santhra_transcript::SessionQuery {
            search: Some(trimmed.to_owned()),
            limit: 50,
            ..Default::default()
        })
    }
}

pub fn delete_session(id: i64) -> Result<()> {
    let storage = santhra_transcript::Storage::open_default()?;
    storage.delete_session(id)
}

pub fn load_session(
    id: i64,
) -> Result<(
    santhra_transcript::TranscriptSession,
    Vec<santhra_transcript::TranscriptSegment>,
)> {
    let storage = santhra_transcript::Storage::open_default()?;
    let session = storage
        .session(id)?
        .ok_or_else(|| anyhow!("session {id} not found"))?;
    let segments = storage.segments(id)?;
    Ok((session, segments))
}

pub fn export_session(id: i64, format: santhra_transcript::ExportFormat) -> Result<PathBuf> {
    let (session, segments) = load_session(id)?;
    let dir = santhra_models::data_root().join("exports");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("santhra-{id}.{}", format.extension()));
    std::fs::write(
        &path,
        santhra_transcript::export::render(format, &session, &segments),
    )?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_and_language_defaults() {
        let dir = std::env::temp_dir().join("santhra-android-settings-test");
        let path = dir.join("config.toml");
        let settings = AndroidSettings::default();
        settings.save_to(&path).unwrap();
        let loaded = AndroidSettings::load_from(&path).unwrap();
        assert_eq!(loaded.language, "en");
        assert!(loaded.vad_enabled);

        let mut id_settings = loaded;
        id_settings.set_language("id");
        assert_eq!(id_settings.spoken_language(), "indonesia");
        assert_eq!(id_settings.target_code(), "en");
        assert_eq!(id_settings.translation_model_id(), "opus-mt-id-en-ct2-int8");
        assert!(!id_settings.model_id.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_legacy_toml_uses_defaults() {
        let dir = std::env::temp_dir().join("santhra-android-legacy-settings-test");
        let path = dir.join("config.toml");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &path,
            r#"
language = "id"
model_id = "zipformer-en-20m"
vad_enabled = false
save_transcripts = true
translation_enabled = true
"#,
        )
        .unwrap();
        let loaded = AndroidSettings::load_from(&path).unwrap();
        assert_eq!(loaded.language, "id");
        assert!(!loaded.vad_enabled);
        assert!(loaded.translation_enabled);
        assert_eq!(loaded.ui_theme, UiTheme::System);
        assert_eq!(loaded.caption_font_size, 20.0);
        assert!(loaded.show_timestamps);
        assert!(!loaded.overlay_enabled);
        assert_eq!(loaded.overlay_opacity, 0.80);
        assert_eq!(loaded.overlay_max_lines, 2);
        assert!(!loaded.overlay_touch_through);
        assert_eq!(loaded.overlay_style, OverlayBackdrop::Card);
        assert_eq!(loaded.overlay_highlight_color, "#000000");
        assert_eq!(loaded.overlay_highlight_rgb(), 0x000000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn overlay_style_roundtrips_and_maps_to_jni() {
        let dir = std::env::temp_dir().join("santhra-android-overlay-style-test");
        let path = dir.join("config.toml");
        let mut settings = AndroidSettings::default();
        assert_eq!(settings.overlay_style.as_jni_int(), 0);
        settings.overlay_style = OverlayBackdrop::TextHighlight;
        settings.overlay_highlight_color = "#0B1B33".into();
        settings.save_to(&path).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("overlay_style = \"text_highlight\""),
            "{text}"
        );
        assert!(
            text.contains("overlay_highlight_color = \"#0B1B33\""),
            "{text}"
        );

        let loaded = AndroidSettings::load_from(&path).unwrap();
        assert_eq!(loaded.overlay_style, OverlayBackdrop::TextHighlight);
        assert_eq!(loaded.overlay_style.as_jni_int(), 1);
        assert_eq!(loaded.overlay_highlight_color, "#0B1B33");
        assert_eq!(loaded.overlay_highlight_rgb(), 0x0B1B33);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn target_code_defaults_and_custom_override() {
        let dir = std::env::temp_dir().join("santhra-android-target-lang-test");
        let path = dir.join("config.toml");

        let mut settings = AndroidSettings::default();
        assert_eq!(settings.target_code(), "id");
        settings.set_language("id");
        assert_eq!(settings.target_code(), "en");

        settings.set_target_language("invalid");
        assert_eq!(settings.target_code(), "en");

        settings.set_target_language("ja");
        assert_eq!(settings.target_code(), "ja");
        let required_ids: Vec<&str> = settings
            .required_translation_models()
            .into_iter()
            .map(|entry| entry.id)
            .collect();
        let rows: Vec<&str> = model_rows(&settings).into_iter().map(|r| r.id).collect();
        assert!(rows.contains(&santhra_models::VAD_MODEL_ID));
        for id in &required_ids {
            assert!(
                rows.contains(id),
                "missing translation model {id} in {rows:?}"
            );
        }

        // Direct EN->ID route includes opus-mt-en-id-ct2-int8 in model_rows.
        let mut en_id = AndroidSettings::default();
        assert_eq!(en_id.target_code(), "id");
        assert_eq!(
            en_id.translation_route(),
            santhra_models::translation_route("en", "id")
        );
        en_id.set_target_language("id");
        let en_id_rows: Vec<&str> = model_rows(&en_id).into_iter().map(|r| r.id).collect();
        assert!(en_id_rows.contains(&"opus-mt-en-id-ct2-int8"));

        // Same language has no translation route and is not marked installed.
        en_id.set_target_language("en");
        assert!(en_id.translation_route().is_none());
        assert!(!translation_model_installed(&en_id));

        settings.save_to(&path).unwrap();
        let loaded = AndroidSettings::load_from(&path).unwrap();
        assert_eq!(loaded.target_language.as_deref(), Some("ja"));
        assert_eq!(loaded.target_code(), "ja");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spoken_language_supports_all_10_languages_and_pivot_model_rows() {
        let mut settings = AndroidSettings::default();
        settings.set_language("ja");
        assert_eq!(settings.spoken_language(), "japanese");
        assert_eq!(settings.target_code(), "en");
        assert_eq!(
            settings.translation_route(),
            Some(santhra_models::TranslationRoute::Direct(
                santhra_models::entry("opus-mt-ja-en-ct2-int8").unwrap()
            ))
        );

        settings.set_target_language("id");
        assert_eq!(
            settings.translation_route(),
            Some(santhra_models::TranslationRoute::Pivot {
                first: santhra_models::entry("opus-mt-ja-en-ct2-int8").unwrap(),
                second: santhra_models::entry("opus-mt-en-id-ct2-int8").unwrap(),
            })
        );

        let rows: Vec<&str> = model_rows(&settings).into_iter().map(|r| r.id).collect();
        assert!(rows.contains(&"whisper-tiny-multilingual"), "{rows:?}");
        assert!(rows.contains(&santhra_models::VAD_MODEL_ID), "{rows:?}");
        assert!(rows.contains(&"opus-mt-ja-en-ct2-int8"), "{rows:?}");
        assert!(rows.contains(&"opus-mt-en-id-ct2-int8"), "{rows:?}");
    }

    #[test]
    fn select_smoke_translation_model_prefers_installed_en_source_and_falls_back() {
        let installed_en_ja =
            select_smoke_translation_model_with(|e| e.id == "opus-mt-en-ja-ct2-int8").unwrap();
        assert_eq!(installed_en_ja.id, "opus-mt-en-ja-ct2-int8");

        let expected_fallback = santhra_models::catalog()
            .iter()
            .find(|e| {
                e.kind == santhra_models::ModelKind::Translation
                    && matches!(
                        (e.translation_source, e.translation_target),
                        (Some("en"), Some(_))
                    )
            })
            .unwrap();

        let non_en_installed =
            select_smoke_translation_model_with(|e| e.id == "opus-mt-ja-en-ct2-int8").unwrap();
        assert_eq!(non_en_installed.id, expected_fallback.id);

        let none_installed = select_smoke_translation_model_with(|_| false).unwrap();
        assert_eq!(none_installed.id, expected_fallback.id);
    }
}
