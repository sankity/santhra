//! Android diagnostics behind the Rune shell. Every check calls the real core.

use std::path::Path;

use anyhow::{Context, Result, anyhow};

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
    Ok(format!(
        "Silero VAD loaded · speaking={} · {} segment(s) ended",
        update.speaking, update.ended
    ))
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
