use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use santhra_runtime::Target;
use serde::{Deserialize, Serialize};

use crate::theme::UiTheme;

/// Permanent config schema version for forward-compatible migrations.
pub const CONFIG_SCHEMA_VERSION: u32 = 1;

fn default_schema_version() -> u32 {
    CONFIG_SCHEMA_VERSION
}

/// Fallback only; the default model is resolved against the data dir so the app works when
/// launched from a `.desktop` file (CWD = `$HOME`).
const LEGACY_MODEL_DIR: &str = "models/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17";

fn default_model_dir() -> String {
    santhra_models::model_dir("zipformer-en-20m")
        .map(|dir| dir.display().to_string())
        .unwrap_or_else(|_| LEGACY_MODEL_DIR.into())
}

pub const BACKGROUND_PRESETS: [(&str, &str); 8] = [
    ("Dark", "#101014E6"),
    ("Black", "#000000E6"),
    ("Charcoal", "#1F1F24E6"),
    ("Slate", "#243244E6"),
    ("Navy", "#0B1B33E6"),
    ("Forest", "#0C2418E6"),
    ("Maroon", "#2A1010E6"),
    ("Plum", "#20102AE6"),
];

pub const HIGHLIGHT_PRESETS: [(&str, &str); 8] = [
    ("Black", "#000000FF"),
    ("Dark", "#101014FF"),
    ("Charcoal", "#1F1F24FF"),
    ("Slate", "#1E293BFF"),
    ("Navy", "#0B1B33FF"),
    ("Forest", "#064E3BFF"),
    ("Maroon", "#7F1D1DFF"),
    ("Amber", "#92400EFF"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptionMode {
    #[default]
    Original,
    Translated,
    Both,
}

/// Where the overlay sits on the selected display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayAnchor {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    #[default]
    BottomCenter,
    BottomRight,
}

/// How many caption lines the overlay shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayLayout {
    #[default]
    Full,
    Compact,
    LastLine,
}

/// Visual surface style of the floating caption overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayStyle {
    #[default]
    Card,
    TextHighlight,
}

/// Glyph shadow strength for overlay captions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayShadow {
    #[default]
    Off,
    Soft,
    Strong,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub model_dir: String,
    pub threads: i32,
    pub max_lines: usize,
    pub show_partial: bool,
    pub caption_mode: CaptionMode,
    pub language: Option<String>,
    pub model_id: Option<String>,
    pub model_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    pub detect_language: bool,
    pub detection_window_ms: u32,
    pub vad_enabled: bool,
    pub vad_threshold: f32,
    pub vad_min_silence_ms: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translation_model_id: Option<String>,
    /// Legacy field kept for one-time migration of pre-stable configs.
    #[serde(default, skip_serializing)]
    pub experimental_translation: Option<bool>,
    pub translation_enabled: bool,
    pub partial_translation_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_language: Option<String>,
    /// Interface language override (`en`/`id`); `None` follows the system language.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_language: Option<String>,
    /// Interface theme preference (`system`/`light`/`dark`).
    pub ui_theme: UiTheme,
    pub chunk_ms: u32,
    pub buffer_ms: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    pub font_size: f32,
    pub text_color: String,
    pub background_color: String,
    pub highlight_color: String,
    pub highlight_opacity: f32,
    pub start_on_launch: bool,
    pub shortcut: String,
    pub overlay_enabled: bool,
    pub overlay_anchor: OverlayAnchor,
    pub overlay_layout: OverlayLayout,
    pub overlay_style: OverlayStyle,
    pub overlay_shadow: OverlayShadow,
    pub overlay_click_through: bool,
    pub overlay_opacity: f32,
    pub overlay_frosted: bool,
    pub overlay_width: f32,
    pub overlay_height: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlay_pos: Option<[f32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlay_display: Option<String>,
    /// UI session state restored on the next launch (captured on quit).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_section: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidebar_width: Option<f32>,
    pub inspector_open: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inspector_width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_size: Option<[f32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history_range: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history_language: Option<String>,
    pub history_bookmarks_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history_split: Option<f32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            target: None,
            model_dir: default_model_dir(),
            language: Some("english".into()),
            model_id: Some("zipformer-en-20m".into()),
            model_kind: Some("zipformer".into()),
            preset: Some("balanced".into()),
            detect_language: false,
            detection_window_ms: 3000,
            vad_enabled: false,
            vad_threshold: 0.5,
            vad_min_silence_ms: 800,
            translation_model_id: None,
            experimental_translation: None,
            translation_enabled: false,
            partial_translation_enabled: true,
            target_language: None,
            ui_language: None,
            ui_theme: UiTheme::System,
            chunk_ms: 100,
            buffer_ms: 2500,
            threads: 2,
            max_lines: 2,
            show_partial: true,
            caption_mode: CaptionMode::Original,
            font_family: None,
            font_size: 32.0,
            text_color: "#FFFFFFFF".into(),
            background_color: "#101014E6".into(),
            highlight_color: "#000000FF".into(),
            highlight_opacity: 0.85,
            start_on_launch: false,
            shortcut: "ctrl+alt+space".into(),
            overlay_enabled: false,
            overlay_anchor: OverlayAnchor::BottomCenter,
            overlay_layout: OverlayLayout::Full,
            overlay_style: OverlayStyle::Card,
            overlay_shadow: OverlayShadow::Off,
            overlay_click_through: false,
            overlay_opacity: 0.85,
            overlay_frosted: true,
            overlay_width: 720.0,
            overlay_height: 180.0,
            overlay_pos: None,
            overlay_display: None,
            last_section: None,
            sidebar_width: None,
            inspector_open: false,
            inspector_width: None,
            window_size: None,
            history_range: None,
            history_language: None,
            history_bookmarks_only: false,
            history_split: None,
        }
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        #[cfg(windows)]
        {
            if let Some(base) = std::env::var_os("APPDATA")
                .or_else(|| std::env::var_os("LOCALAPPDATA"))
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
            {
                return base.join("Santhra").join("config.toml");
            }
        }
        #[cfg(target_os = "macos")]
        {
            if let Some(home) = std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
            {
                return home
                    .join("Library")
                    .join("Application Support")
                    .join("Santhra")
                    .join("config.toml");
            }
        }
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("santhra").join("config.toml")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    pub fn load_from(path: &Path) -> Self {
        let mut settings: Self = match fs::read_to_string(path) {
            Ok(text) => match toml::from_str(&text) {
                Ok(parsed) => parsed,
                Err(err) => {
                    let backup = path.with_extension("toml.bak");
                    let _ = fs::copy(path, &backup);
                    eprintln!(
                        "warning: failed to parse {} ({err}); backed up to {} and reset to defaults",
                        path.display(),
                        backup.display()
                    );
                    Self::default()
                }
            },
            Err(_) => Self::default(),
        };
        settings.schema_version = CONFIG_SCHEMA_VERSION;
        settings.normalize();
        settings
    }

    /// Repair configs written by older builds: unknown language, stale model id, and a
    /// CWD-relative `models/...` directory.
    fn normalize(&mut self) {
        if self
            .translation_model_id
            .as_deref()
            .and_then(santhra_models::entry)
            .is_none_or(|model| model.category != santhra_models::ModelCategory::Translation)
        {
            self.translation_model_id = None;
        }
        if self
            .target_language
            .as_deref()
            .is_some_and(|id| santhra_models::speech_language_by_whisper_code(id).is_none())
        {
            self.target_language = None;
        }
        if self
            .ui_language
            .as_deref()
            .is_some_and(|id| !matches!(id, "en" | "id"))
        {
            self.ui_language = None;
        }
        if self.last_section.as_deref().is_some_and(|id| {
            !matches!(
                id,
                "captions" | "history" | "recognition" | "appearance" | "about"
            )
        }) {
            self.last_section = None;
        }
        if let Some(width) = self.sidebar_width {
            self.sidebar_width = width.is_finite().then_some(width.clamp(160.0, 480.0));
        }
        if let Some([w, h]) = self.window_size {
            self.window_size =
                (w.is_finite() && h.is_finite()).then_some([w.max(640.0), h.max(480.0)]);
        }
        if self
            .history_range
            .as_deref()
            .is_some_and(|id| !matches!(id, "all" | "day" | "week" | "month"))
        {
            self.history_range = None;
        }
        if self
            .history_language
            .as_deref()
            .is_some_and(|id| santhra_models::speech_language(id).is_none())
        {
            self.history_language = None;
        }
        if let Some(split) = self.history_split {
            self.history_split = split.is_finite().then_some(split.clamp(0.15, 0.85));
        }
        if self.experimental_translation == Some(false) {
            self.translation_enabled = false;
        }
        self.experimental_translation = None;
        if self.translation_enabled && self.target_language.is_none() {
            self.translation_enabled = false;
        }
        self.detection_window_ms = self.detection_window_ms.clamp(1_000, 10_000);
        self.vad_threshold = if self.vad_threshold.is_finite() {
            self.vad_threshold.clamp(0.1, 0.9)
        } else {
            0.5
        };
        self.vad_min_silence_ms = self.vad_min_silence_ms.clamp(300, 2_000);
        self.highlight_opacity = if self.highlight_opacity.is_finite() {
            self.highlight_opacity.clamp(0.2, 1.0)
        } else {
            0.85
        };
        self.preset = match self
            .preset
            .as_deref()
            .and_then(santhra_runtime::RecognitionPreset::parse)
        {
            Some(preset) => {
                let profile = preset.profile();
                (self.chunk_ms == profile.chunk_ms
                    && self.buffer_ms == profile.buffer_ms
                    && self.threads == profile.threads)
                    .then(|| preset.as_str().to_owned())
            }
            None => {
                let balanced = santhra_runtime::RecognitionPreset::Balanced.profile();
                (self.chunk_ms == balanced.chunk_ms
                    && self.buffer_ms == balanced.buffer_ms
                    && self.threads == balanced.threads)
                    .then(|| "balanced".to_owned())
            }
        };
        if self
            .language
            .as_deref()
            .is_some_and(|language| santhra_models::speech_language(language).is_none())
        {
            self.language = Some("english".into());
        }

        let language = self.language.clone().unwrap_or_else(|| "english".into());
        let selected = self.model_id.as_deref().and_then(santhra_models::entry);

        if selected.is_some_and(|model| santhra_models::matches_language_id(model, &language)) {
            if let Some(id) = selected.map(|model| model.id)
                && let Ok(dir) = santhra_models::model_dir(id)
            {
                self.model_dir = dir.display().to_string();
            }
        } else if self.model_id.is_some() {
            // Stale or unknown model id: fall back to the default for the selected language.
            if let Some(default) = santhra_models::default_for_id(&language) {
                let dir = santhra_models::model_dir(default.id)
                    .map(|dir| dir.display().to_string())
                    .unwrap_or_else(|_| self.model_dir.clone());
                self.model_id = Some(default.id.into());
                self.model_kind = Some(default.kind.as_str().into());
                self.model_dir = dir;
            }
        } else if Path::new(&self.model_dir).is_relative() {
            // Legacy config with no model id: the old default was relative to the CWD.
            let name = Path::new(&self.model_dir)
                .file_name()
                .map(|name| name.to_owned())
                .unwrap_or_default();
            self.model_dir = santhra_models::models_root()
                .join(name)
                .display()
                .to_string();
        }
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        {
            let mut file =
                File::create(&tmp).with_context(|| format!("cannot create {}", tmp.display()))?;
            file.write_all(text.as_bytes())
                .with_context(|| format!("cannot write {}", tmp.display()))?;
            file.sync_all()
                .with_context(|| format!("cannot sync {}", tmp.display()))?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, path).with_context(|| format!("cannot replace {}", path.display()))
    }

    pub fn effective_translation_enabled(&self) -> bool {
        self.translation_enabled
    }

    pub fn effective_partial_translation_enabled(&self) -> bool {
        self.effective_translation_enabled() && self.partial_translation_enabled
    }

    pub fn session_options(&self) -> santhra_runtime::SessionOptions {
        let selected = self.model_id.as_deref().and_then(santhra_models::entry);
        let model_dir = selected
            .map(|entry| {
                santhra_models::model_dir(entry.id)
                    .unwrap_or_else(|_| PathBuf::from(&self.model_dir))
            })
            .unwrap_or_else(|| PathBuf::from(&self.model_dir));
        let model_kind = selected
            .map(|entry| entry.kind.as_str().to_owned())
            .or_else(|| self.model_kind.clone())
            .unwrap_or_else(|| "zipformer".into());
        let whisper_language = self
            .language
            .as_deref()
            .and_then(santhra_models::whisper_language_code)
            .map(str::to_owned);
        santhra_runtime::SessionOptions {
            target: Target::from_key(self.target.as_deref()),
            model_dir,
            model_kind,
            model_id: selected
                .map(|entry| entry.id.to_owned())
                .unwrap_or_else(|| "custom".into()),
            save_transcripts: true,
            chunk_ms: self.chunk_ms,
            buffer_ms: self.buffer_ms,
            language: whisper_language,
            detect_language: self.detect_language,
            detection_window_ms: self.detection_window_ms,
            preset: self
                .preset
                .as_deref()
                .and_then(santhra_runtime::RecognitionPreset::parse),
            vad_enabled: self.vad_enabled,
            vad_threshold: self.vad_threshold,
            vad_min_silence_ms: self.vad_min_silence_ms,
            threads: self.threads,
            provider: "cpu".into(),
            max_lines: self.max_lines,
            show_partial: self.show_partial,
            translation_enabled: self.effective_translation_enabled(),
            partial_translation_enabled: self.effective_partial_translation_enabled(),
            translation_model_id: self.translation_model_id.clone(),
            target_language: self.target_language.clone(),
        }
    }

    /// The text colour as a linear [`rune::Color`], decoded from the stored `#rrggbb[aa]` hex.
    pub fn text_color_value(&self) -> rune::Color {
        rune::color::hex(&self.text_color).unwrap_or(rune::Color::WHITE)
    }

    /// The background colour with `overlay_opacity` folded into the alpha channel.
    pub fn background_color_value(&self) -> rune::Color {
        let c = rune::color::hex(&self.background_color)
            .unwrap_or_else(|| rune::color::hex(BACKGROUND_PRESETS[0].1).unwrap());
        c.alpha(c.a * self.overlay_opacity.clamp(0.1, 1.0))
    }

    /// The text highlight colour with `highlight_opacity` applied directly as alpha,
    /// independent of the Card overlay opacity.
    pub fn highlight_color_value(&self) -> rune::Color {
        let c = rune::color::hex(&self.highlight_color).unwrap_or(rune::Color::BLACK);
        c.alpha(self.highlight_opacity.clamp(0.2, 1.0))
    }

    pub fn text_color_hex_no_alpha(&self) -> String {
        let raw = self.text_color.trim().trim_start_matches('#');
        format!("#{}", &raw[..raw.len().min(6)])
    }

    pub fn background_color_hex_no_alpha(&self) -> String {
        let raw = self.background_color.trim().trim_start_matches('#');
        format!("#{}", &raw[..raw.len().min(6)])
    }

    pub fn highlight_color_hex_no_alpha(&self) -> String {
        let raw = self.highlight_color.trim().trim_start_matches('#');
        format!("#{}", &raw[..raw.len().min(6)])
    }

    pub fn set_text_color(&mut self, hsv: rune_kit::Hsv) {
        self.text_color = hex_with_alpha(hsv, &self.text_color);
    }

    pub fn set_background_color(&mut self, hsv: rune_kit::Hsv) {
        self.background_color = hex_with_alpha(hsv, &self.background_color);
    }

    pub fn set_highlight_color(&mut self, hsv: rune_kit::Hsv) {
        self.highlight_color = hex_with_alpha(hsv, &self.highlight_color);
    }
}

fn hex_with_alpha(hsv: rune_kit::Hsv, current: &str) -> String {
    let [r, g, b] = hsv.to_srgb8();
    let a = parse_rgba(current)[3];
    format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
}

/// Parse a `#rrggbb` or `#rrggbbaa` hex string into `[r, g, b, a]` bytes (sRGB, 0–255).
pub fn parse_rgba(text: &str) -> [u8; 4] {
    let hex = text.trim().trim_start_matches('#');
    match (u32::from_str_radix(hex, 16), hex.len()) {
        (Ok(value), 6) => [(value >> 16) as u8, (value >> 8) as u8, value as u8, 255],
        (Ok(value), 8) => [
            (value >> 24) as u8,
            (value >> 16) as u8,
            (value >> 8) as u8,
            value as u8,
        ],
        _ => [255, 255, 255, 255],
    }
}

#[cfg(test)]
pub fn to_hex(rgba: [u8; 4]) -> String {
    format!(
        "#{:02X}{:02X}{:02X}{:02X}",
        rgba[0], rgba[1], rgba[2], rgba[3]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_through_file() {
        let dir = std::env::temp_dir().join(format!("santhra-settings-{}", std::process::id()));
        let path = dir.join("config.toml");
        let settings = Settings {
            font_size: 18.0,
            target: Some("sink.name".into()),
            overlay_enabled: true,
            overlay_opacity: 0.5,
            overlay_anchor: OverlayAnchor::TopLeft,
            ..Default::default()
        };
        settings.save_to(&path).expect("save");
        assert_eq!(Settings::load_from(&path), settings);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn session_options_map_target() {
        let mut settings = Settings::default();
        assert_eq!(settings.session_options().target, Target::Default);

        settings.target = Some("app:645".into());
        assert_eq!(settings.session_options().target, Target::App(645));
    }

    #[test]
    fn default_shortcut_parses() {
        let chord = Settings::default().shortcut;
        assert!(chord.parse::<rune::Shortcut>().is_ok(), "{chord}");
    }

    #[test]
    fn session_options_carries_chunk_ms() {
        let settings = Settings {
            chunk_ms: 60,
            ..Default::default()
        };
        assert_eq!(settings.session_options().chunk_ms, 60);
    }

    #[test]
    fn language_detection_defaults_off_and_carries_options() {
        let settings = Settings::default();
        assert!(!settings.detect_language);
        assert_eq!(settings.detection_window_ms, 3000);
        let options = settings.session_options();
        assert!(!options.detect_language);
        assert_eq!(options.detection_window_ms, 3000);

        let settings = Settings {
            detect_language: true,
            detection_window_ms: 5000,
            ..Default::default()
        };
        let options = settings.session_options();
        assert!(options.detect_language);
        assert_eq!(options.detection_window_ms, 5000);
    }

    #[test]
    fn vad_defaults_off_and_carries_options() {
        let settings = Settings::default();
        assert!(!settings.vad_enabled);
        assert_eq!(settings.vad_threshold, 0.5);
        assert_eq!(settings.vad_min_silence_ms, 800);
        let options = settings.session_options();
        assert!(!options.vad_enabled);
        assert_eq!(options.vad_threshold, 0.5);
        assert_eq!(options.vad_min_silence_ms, 800);

        let settings = Settings {
            vad_enabled: true,
            vad_threshold: 0.7,
            vad_min_silence_ms: 1200,
            ..Default::default()
        };
        let options = settings.session_options();
        assert!(options.vad_enabled);
        assert_eq!(options.vad_threshold, 0.7);
        assert_eq!(options.vad_min_silence_ms, 1200);
    }

    #[test]
    fn preset_defaults_balanced_and_carries_options() {
        let settings = Settings::default();
        assert_eq!(settings.preset.as_deref(), Some("balanced"));
        let options = settings.session_options();
        assert_eq!(
            options.preset,
            Some(santhra_runtime::RecognitionPreset::Balanced)
        );

        let settings = Settings {
            preset: Some("fast".into()),
            ..Default::default()
        };
        assert_eq!(
            settings.session_options().preset,
            Some(santhra_runtime::RecognitionPreset::Fast)
        );

        let settings = Settings {
            preset: None,
            ..Default::default()
        };
        assert_eq!(settings.session_options().preset, None);
    }

    #[test]
    fn preset_migrates_from_knobs() {
        let dir = std::env::temp_dir().join(format!("santhra-preset-{}", std::process::id()));
        let path = dir.join("config.toml");
        fs::create_dir_all(&dir).expect("dir");
        fs::write(&path, "threads = 3\n").expect("write custom");
        let settings = Settings::load_from(&path);
        assert_eq!(settings.preset, None);

        fs::write(&path, "threads = 2\nchunk_ms = 100\nbuffer_ms = 2500\n").expect("write default");
        let settings = Settings::load_from(&path);
        assert_eq!(settings.preset.as_deref(), Some("balanced"));

        fs::write(&path, "preset = \"turbo\"\n").expect("write unknown");
        let settings = Settings::load_from(&path);
        assert_eq!(settings.preset.as_deref(), Some("balanced"));

        fs::write(&path, "preset = \"fast\"\n").expect("write stale preset");
        let settings = Settings::load_from(&path);
        assert_eq!(settings.preset, None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn old_config_without_detection_fields_uses_defaults() {
        let dir = std::env::temp_dir().join(format!("santhra-lid-defaults-{}", std::process::id()));
        let path = dir.join("config.toml");
        fs::create_dir_all(&dir).expect("dir");
        fs::write(
            &path,
            r#"language = "english"
model_id = "zipformer-en-20m"
"#,
        )
        .expect("write old settings");
        let settings = Settings::load_from(&path);
        assert!(!settings.detect_language);
        assert_eq!(settings.detection_window_ms, 3000);
        assert!(!settings.vad_enabled);
        assert_eq!(settings.vad_threshold, 0.5);
        assert_eq!(settings.vad_min_silence_ms, 800);
        assert_eq!(settings.preset.as_deref(), Some("balanced"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn translation_enabled_without_experimental_flag_and_migrates_legacy_config() {
        let settings = Settings::default();
        assert!(!settings.translation_enabled);
        assert!(!settings.effective_translation_enabled());
        assert_eq!(settings.experimental_translation, None);

        let settings = Settings {
            translation_enabled: true,
            partial_translation_enabled: true,
            target_language: Some("id".into()),
            ..Default::default()
        };
        assert!(settings.effective_translation_enabled());
        let options = settings.session_options();
        assert!(options.translation_enabled);
        assert!(options.partial_translation_enabled);

        let serialized = toml::to_string_pretty(&settings).expect("serialize settings");
        assert!(!serialized.contains("experimental_translation"));

        let dir = std::env::temp_dir().join(format!(
            "santhra-legacy-translation-migration-{}",
            std::process::id()
        ));
        let path = dir.join("config.toml");
        fs::create_dir_all(&dir).expect("dir");

        fs::write(
            &path,
            r#"experimental_translation = false
translation_enabled = true
target_language = "id"
"#,
        )
        .expect("write legacy disabled config");
        let migrated_off = Settings::load_from(&path);
        assert!(!migrated_off.translation_enabled);
        assert_eq!(migrated_off.experimental_translation, None);

        fs::write(
            &path,
            r#"experimental_translation = true
translation_enabled = true
target_language = "id"
"#,
        )
        .expect("write legacy enabled config");
        let migrated_on = Settings::load_from(&path);
        assert!(migrated_on.translation_enabled);
        assert_eq!(migrated_on.experimental_translation, None);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn effective_translation_flags_respect_all_gates() {
        for tr in [false, true] {
            for partial in [false, true] {
                let settings = Settings {
                    translation_enabled: tr,
                    partial_translation_enabled: partial,
                    ..Default::default()
                };
                let want_tr = tr;
                let want_partial = tr && partial;
                assert_eq!(settings.effective_translation_enabled(), want_tr);
                assert_eq!(
                    settings.effective_partial_translation_enabled(),
                    want_partial
                );
                let options = settings.session_options();
                assert_eq!(options.translation_enabled, want_tr);
                assert_eq!(options.partial_translation_enabled, want_partial);
            }
        }
    }

    #[test]
    fn defaults_save_and_load() {
        let dir = std::env::temp_dir().join(format!("santhra-defaults-{}", std::process::id()));
        let path = dir.join("config.toml");
        let settings = Settings::default();
        settings.save_to(&path).expect("save defaults");
        assert_eq!(Settings::load_from(&path), settings);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn session_options_use_selected_whisper_language_code() {
        let mut settings = Settings {
            language: Some("french".into()),
            model_id: Some("whisper-tiny-multilingual".into()),
            ..Default::default()
        };
        let options = settings.session_options();
        assert_eq!(options.language.as_deref(), Some("fr"));

        settings.language = Some("indonesia".into());
        assert_eq!(settings.session_options().language.as_deref(), Some("id"));

        settings.language = Some("multilingual".into());
        assert_eq!(settings.session_options().language, None);
    }

    #[test]
    fn unsupported_saved_language_falls_back_to_english_and_compatible_model() {
        let dir =
            std::env::temp_dir().join(format!("santhra-language-migration-{}", std::process::id()));
        let path = dir.join("config.toml");
        fs::create_dir_all(&dir).expect("dir");
        fs::write(
            &path,
            r#"language = "faroese"
model_id = "paraformer-zh-offline"
model_kind = "paraformer-offline"
"#,
        )
        .expect("write old settings");

        let settings = Settings::load_from(&path);
        assert_eq!(settings.language.as_deref(), Some("english"));
        assert_eq!(settings.model_id.as_deref(), Some("zipformer-en-20m"));
        assert_eq!(settings.model_kind.as_deref(), Some("zipformer"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_file_falls_back_to_defaults() {
        let dir = std::env::temp_dir().join(format!("santhra-corrupt-{}", std::process::id()));
        let path = dir.join("config.toml");
        fs::create_dir_all(&dir).expect("dir");
        fs::write(&path, "this is [ not toml").expect("write");
        assert_eq!(Settings::load_from(&path), Settings::default());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let settings: Settings =
            toml::from_str("font_size = 20.0\nfuture_key = 1\n").expect("parse");
        assert_eq!(settings.font_size, 20.0);
        assert_eq!(settings.max_lines, Settings::default().max_lines);
    }

    #[test]
    fn overlay_anchor_defaults_and_roundtrips() {
        let settings: Settings = toml::from_str(
            "overlay_anchor = \"top_right\"\noverlay_layout = \"compact\"\noverlay_shadow = \"strong\"\noverlay_height = 260.0\noverlay_pos = [12.0, 340.0]\n",
        )
        .expect("parse");
        assert_eq!(settings.overlay_anchor, OverlayAnchor::TopRight);
        assert_eq!(settings.overlay_layout, OverlayLayout::Compact);
        assert_eq!(settings.overlay_shadow, OverlayShadow::Strong);
        assert_eq!(settings.overlay_height, 260.0);
        assert_eq!(settings.overlay_pos, Some([12.0, 340.0]));
        assert_eq!(
            Settings::default().overlay_anchor,
            OverlayAnchor::BottomCenter
        );
        assert_eq!(Settings::default().overlay_layout, OverlayLayout::Full);
        assert_eq!(Settings::default().overlay_shadow, OverlayShadow::Off);
        assert_eq!(Settings::default().overlay_height, 180.0);
        assert_eq!(Settings::default().overlay_pos, None);

        let text = toml::to_string_pretty(&settings).expect("serialize");
        assert!(text.contains("overlay_anchor = \"top_right\""), "{text}");
        assert!(text.contains("overlay_layout = \"compact\""), "{text}");
        assert!(text.contains("overlay_shadow = \"strong\""), "{text}");
        assert!(text.contains("overlay_height = 260.0"), "{text}");
        assert!(text.contains("overlay_pos"), "{text}");
    }

    #[test]
    fn legacy_overlay_fields_are_dropped() {
        let settings: Settings = toml::from_str(
            "overlay_offset = [10.0, 20.0]\noverlay_always_on_top = false\noverlay_pos = [30.0, 40.0]\noverlay_width = 640.0\n",
        )
        .expect("parse");
        assert_eq!(settings.overlay_width, 640.0);
        assert_eq!(settings.overlay_pos, Some([30.0, 40.0]));

        let text = toml::to_string_pretty(&settings).expect("serialize");
        assert!(!text.contains("overlay_offset"), "{text}");
        assert!(!text.contains("overlay_always_on_top"), "{text}");
    }

    #[test]
    fn ui_language_roundtrips_and_invalid_values_normalize_away() {
        let settings: Settings = toml::from_str("ui_language = \"id\"\n").expect("parse");
        assert_eq!(settings.ui_language.as_deref(), Some("id"));
        let text = toml::to_string_pretty(&settings).expect("serialize");
        assert!(text.contains("ui_language = \"id\""), "{text}");

        let loaded = Settings::load_from(&{
            let dir = std::env::temp_dir().join(format!("santhra-ui-lang-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("mkdir");
            let path = dir.join("config.toml");
            std::fs::write(&path, "ui_language = \"fr\"\n").expect("write");
            path
        });
        assert_eq!(loaded.ui_language, None);
    }

    #[test]
    fn session_fields_roundtrip_and_normalize() {
        let settings: Settings = toml::from_str(
            "last_section = \"history\"\nsidebar_width = 300.0\nwindow_size = [1280.0, 800.0]\nhistory_range = \"week\"\nhistory_language = \"english\"\nhistory_bookmarks_only = true\nhistory_split = 0.4\n",
        )
        .expect("parse");
        assert_eq!(settings.last_section.as_deref(), Some("history"));
        assert_eq!(settings.sidebar_width, Some(300.0));
        assert_eq!(settings.window_size, Some([1280.0, 800.0]));
        assert_eq!(settings.history_range.as_deref(), Some("week"));
        assert_eq!(settings.history_language.as_deref(), Some("english"));
        assert!(settings.history_bookmarks_only);
        assert_eq!(settings.history_split, Some(0.4));

        let text = toml::to_string_pretty(&settings).expect("serialize");
        assert!(text.contains("last_section = \"history\""), "{text}");

        let loaded = Settings::load_from(&{
            let dir = std::env::temp_dir().join(format!("santhra-session-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("mkdir");
            let path = dir.join("config.toml");
            std::fs::write(
                &path,
                "last_section = \"bogus\"\nsidebar_width = 99999.0\nwindow_size = [10.0, 10.0]\nhistory_range = \"year\"\nhistory_language = \"klingon\"\nhistory_split = 5.0\n",
            )
            .expect("write");
            path
        });
        assert_eq!(loaded.last_section, None);
        assert_eq!(loaded.sidebar_width, Some(480.0));
        assert_eq!(loaded.window_size, Some([640.0, 480.0]));
        assert_eq!(loaded.history_range, None);
        assert_eq!(loaded.history_language, None);
        assert_eq!(loaded.history_split, Some(0.85));
    }

    #[test]
    fn background_presets_are_valid_and_include_default() {
        let default = Settings::default();
        assert!(
            BACKGROUND_PRESETS
                .iter()
                .any(|(_, value)| *value == default.background_color)
        );
        for (name, value) in BACKGROUND_PRESETS {
            assert!(
                value.len() == 9 && value.starts_with('#'),
                "{name}: {value}"
            );
            assert_eq!(parse_rgba(value)[3], 0xE6, "{name}");
        }
    }

    #[test]
    fn colour_change_keeps_stored_alpha() {
        let mut settings = Settings::default();
        settings.set_text_color(rune_kit::Hsv::from_hex("#ff0000").unwrap());
        assert_eq!(settings.text_color, "#FF0000FF");

        settings.background_color = "#101014E6".into();
        settings.set_background_color(rune_kit::Hsv::from_hex("#00ff00").unwrap());
        assert_eq!(settings.background_color, "#00FF00E6");
    }

    #[test]
    fn colours_parse_and_format() {
        assert_eq!(parse_rgba("#FF000080"), [255, 0, 0, 128]);
        assert_eq!(parse_rgba("00FF00"), [0, 255, 0, 255]);
        assert_eq!(parse_rgba("oops"), [255, 255, 255, 255]);
        assert_eq!(to_hex([255, 0, 0, 128]), "#FF000080");
    }

    fn write_config(name: &str, body: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("santhra-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("config.toml");
        fs::write(&path, body).expect("write config");
        (dir, path)
    }

    #[test]
    fn valid_language_with_stale_model_id_is_repaired() {
        let (dir, path) = write_config(
            "stale-model",
            r#"language = "english"
model_id = "paraformer-zh-offline"
model_kind = "paraformer-offline"
model_dir = "models/paraformer-zh-offline"
"#,
        );

        let settings = Settings::load_from(&path);
        assert_eq!(settings.language.as_deref(), Some("english"));
        assert_eq!(settings.model_id.as_deref(), Some("zipformer-en-20m"));
        assert_eq!(settings.model_kind.as_deref(), Some("zipformer"));
        assert_eq!(
            settings.model_dir,
            santhra_models::model_dir("zipformer-en-20m")
                .unwrap()
                .display()
                .to_string()
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn default_config_resolves_model_dir_from_data_dir() {
        let dir = std::env::temp_dir().join(format!("santhra-data-dir-{}", std::process::id()));
        let path = dir.join("config.toml");
        let settings = Settings::load_from(&path);

        assert!(Path::new(&settings.model_dir).is_absolute());
        assert_eq!(
            settings.model_dir,
            santhra_models::model_dir("zipformer-en-20m")
                .unwrap()
                .display()
                .to_string()
        );
    }

    #[test]
    fn unknown_model_id_falls_back_to_language_default() {
        let (dir, path) = write_config(
            "unknown-model",
            r#"language = "indonesia"
model_id = "does-not-exist"
"#,
        );

        let settings = Settings::load_from(&path);
        assert_eq!(
            settings.model_id.as_deref(),
            Some("zipformer-multilingual-2025-02-10")
        );
        assert_eq!(settings.model_kind.as_deref(), Some("zipformer"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn legacy_relative_model_dir_is_migrated() {
        let mut settings = Settings {
            model_id: None,
            model_dir: "models/legacy-model".into(),
            ..Default::default()
        };
        settings.normalize();

        assert_eq!(
            settings.model_dir,
            santhra_models::models_root()
                .join("legacy-model")
                .display()
                .to_string()
        );
    }

    #[test]
    fn legacy_absolute_model_dir_is_preserved() {
        let absolute = std::env::temp_dir().join("santhra-legacy-model");
        let mut settings = Settings {
            model_id: None,
            model_dir: absolute.display().to_string(),
            ..Default::default()
        };
        settings.normalize();

        assert_eq!(settings.model_dir, absolute.display().to_string());
    }

    #[test]
    fn ui_theme_and_inspector_defaults_are_backward_compatible() {
        let dir = std::env::temp_dir().join(format!("santhra-ui-compat-{}", std::process::id()));
        let path = dir.join("config.toml");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "font_size = 28.0\n").unwrap();

        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.ui_theme, UiTheme::System);
        assert!(!loaded.inspector_open);
        assert_eq!(loaded.inspector_width, None);
        assert!(loaded.overlay_frosted);
        assert_eq!(loaded.overlay_style, OverlayStyle::Card);
        assert_eq!(loaded.overlay_display, None);
        assert_eq!(loaded.highlight_color, "#000000FF");
        assert!((loaded.highlight_opacity - 0.85).abs() < 1e-6);

        let mut updated = loaded;
        updated.ui_theme = UiTheme::Light;
        updated.inspector_open = true;
        updated.inspector_width = Some(304.0);
        updated.overlay_frosted = false;
        updated.overlay_style = OverlayStyle::TextHighlight;
        updated.overlay_display = Some("DP-1".into());
        updated.overlay_opacity = 0.1;
        updated.highlight_color = "#0B1B33FF".into();
        updated.highlight_opacity = 0.9;
        assert!((updated.highlight_color_value().a - 0.9).abs() < 1e-6);
        updated.save_to(&path).unwrap();

        let reloaded = Settings::load_from(&path);
        assert_eq!(reloaded.ui_theme, UiTheme::Light);
        assert!(reloaded.inspector_open);
        assert_eq!(reloaded.inspector_width, Some(304.0));
        assert!(!reloaded.overlay_frosted);
        assert_eq!(reloaded.overlay_style, OverlayStyle::TextHighlight);
        assert_eq!(reloaded.overlay_display.as_deref(), Some("DP-1"));
        assert_eq!(reloaded.highlight_color, "#0B1B33FF");
        assert!((reloaded.highlight_opacity - 0.9).abs() < 1e-6);
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("overlay_style = \"text_highlight\""),
            "{text}"
        );
        assert!(text.contains("overlay_display = \"DP-1\""), "{text}");
        assert!(text.contains("highlight_color = \"#0B1B33FF\""), "{text}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn normalize_accepts_all_supported_target_languages_and_rejects_unknown() {
        for lang in santhra_models::speech_languages() {
            let Some(code) = lang.whisper_code else {
                continue;
            };
            let mut settings = Settings {
                target_language: Some(code.to_owned()),
                ..Default::default()
            };
            settings.normalize();
            assert_eq!(settings.target_language.as_deref(), Some(code));
        }

        let mut unknown = Settings {
            target_language: Some("xx".into()),
            ..Default::default()
        };
        unknown.normalize();
        assert_eq!(unknown.target_language, None);

        let mut pivot = Settings {
            translation_enabled: true,
            target_language: Some("ja".into()),
            translation_model_id: None,
            ..Default::default()
        };
        pivot.normalize();
        assert!(pivot.translation_enabled);
        assert_eq!(pivot.target_language.as_deref(), Some("ja"));
    }
}
