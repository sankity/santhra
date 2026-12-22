use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rune::{Cx, El, Family, Icon, TextEdit, TextStyle, Tx, Waker, el, icon, row, text};
use rune_kit::shell::{
    self, PaneState, RowStatus, Sidebar, SidebarPeek, SidebarRow, SidebarSection, SidebarToggle,
    SplitView, Toolbar,
};
use rune_kit::{
    Badge, BadgeVariant, ColorPicker, ComboboxEvent, ComboboxState, ControlSize, CopyButtonState,
    Hsv, IconButton, IconButtonVariant, Kit, ListRow, Loader, NumberFieldState,
    ShortcutRecorderState, Toast, ToastRegion, root,
};
use santhra_runtime::ModelKind;
use santhra_runtime::{Message, Session};
use santhra_transcript::{CaptionSnapshot, Storage, TranscriptSession};

use crate::history_view::HistoryState;
use crate::settings::{CaptionMode, Settings};
use crate::theme::{self, UiTheme, icons};

pub struct FontChoice {
    pub family: Option<&'static str>,
    pub size: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadStatus {
    Idle,
    Running {
        id: String,
        file: String,
        done: u64,
        total: u64,
    },
    Done(String),
    Failed {
        id: String,
        error: String,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdvancedDisclosure {
    pub model_details: bool,
    pub vad: bool,
    pub performance: bool,
    pub experimental: bool,
    pub licences: bool,
}

#[derive(Default)]
pub struct ModelPresenceCache {
    files: HashMap<&'static str, bool>,
    lid: Option<Option<&'static santhra_models::ModelEntry>>,
    preset_installed: HashMap<(&'static str, String), bool>,
}

pub struct Shared {
    pub settings: Mutex<Settings>,
    pub download: Mutex<DownloadStatus>,
    pub download_cancel: Arc<AtomicBool>,
    pub snapshot: Mutex<Arc<CaptionSnapshot>>,
    pub snapshot_revision: AtomicUsize,
    pub revision: AtomicUsize,
    pub overlay_revision: AtomicUsize,
    pub wakers: Mutex<Vec<(&'static str, Waker)>>,
    pub overlay: Mutex<Option<rune::OverlayHandle<State>>>,
    pub overlay_status: Mutex<crate::overlay::Status>,
    pub displays: Mutex<Vec<rune::Display>>,
    pub displays_refreshed_at: Mutex<Option<Instant>>,
    pub overlay_area: Mutex<Option<(f32, f32)>>,
    pub model_presence: Mutex<ModelPresenceCache>,
    pub device_resources: OnceLock<santhra_models::DeviceResources>,
    pub targets: Mutex<Option<Arc<Vec<santhra_runtime::AudioSourceInfo>>>>,
    pub source_notices: Mutex<Vec<String>>,
    pub sources_loading: AtomicBool,
    pub app_handle: Mutex<Option<rune::AppHandle<State>>>,
    pub main_window: Mutex<Option<rune::WindowHandle>>,
    pub tray: Mutex<Option<rune::Tray>>,
    pub tray_available: AtomicBool,
    pub shortcut_error: Mutex<Option<String>>,
    pub model_ok: AtomicBool,
    pub translation_unavailable: AtomicBool,
    pub running: AtomicBool,
    pub dark: AtomicBool,
    pub font: Mutex<FontChoice>,
    pub repaint_until: Mutex<Option<Instant>>,
    pub history_db: Mutex<Option<Storage>>,
}

impl Shared {
    pub fn get() -> &'static Self {
        static SHARED: OnceLock<Shared> = OnceLock::new();
        SHARED.get_or_init(|| {
            let mut settings = Settings::load();
            let login = rune::login_item::status();
            if login.is_supported() {
                settings.start_on_launch = login.is_enabled();
            }
            let font = Mutex::new(FontChoice {
                family: settings.font_family.as_deref().map(leaked_family),
                size: settings.font_size,
            });
            let model_ok = model_ready(&settings);
            Shared {
                settings: Mutex::new(settings),
                download: Mutex::new(DownloadStatus::Idle),
                download_cancel: Arc::new(AtomicBool::new(false)),
                snapshot: Mutex::new(Arc::new(CaptionSnapshot::default())),
                snapshot_revision: AtomicUsize::new(0),
                revision: AtomicUsize::new(0),
                overlay_revision: AtomicUsize::new(0),
                wakers: Mutex::new(Vec::new()),
                overlay: Mutex::new(None),
                overlay_status: Mutex::new(crate::overlay::Status::default()),
                displays: Mutex::new(Vec::new()),
                displays_refreshed_at: Mutex::new(None),
                overlay_area: Mutex::new(None),
                model_presence: Mutex::new(ModelPresenceCache::default()),
                device_resources: OnceLock::new(),
                targets: Mutex::new(None),
                source_notices: Mutex::new(Vec::new()),
                sources_loading: AtomicBool::new(false),
                app_handle: Mutex::new(None),
                main_window: Mutex::new(None),
                tray: Mutex::new(None),
                tray_available: AtomicBool::new(false),
                shortcut_error: Mutex::new(None),
                model_ok: AtomicBool::new(model_ok),
                translation_unavailable: AtomicBool::new(false),
                running: AtomicBool::new(false),
                dark: AtomicBool::new(true),
                repaint_until: Mutex::new(None),
                history_db: Mutex::new(None),
                font,
            }
        })
    }

    pub fn apply_settings(&self) {
        let settings = self.settings();
        let ok = model_ready(&settings);
        self.model_ok.store(ok, Ordering::Relaxed);
        let _ = settings.save();
        *self.font.lock().unwrap() = FontChoice {
            family: settings.font_family.as_deref().map(leaked_family),
            size: settings.font_size,
        };
        crate::apply_overlay_options();
        crate::set_overlay_enabled(settings.overlay_enabled);
        self.publish();
    }

    /// Persist the current settings and repaint. Used by live settings edits.
    pub fn save_settings(&self) {
        let settings = self.settings();
        let ok = model_ready(&settings);
        self.model_ok.store(ok, Ordering::Relaxed);
        let _ = settings.save();
        self.publish();
    }

    pub fn wake(&self) {
        for (_, waker) in self.wakers.lock().unwrap().iter() {
            waker();
        }
    }

    pub fn wake_overlay(&self) {
        for (id, waker) in self.wakers.lock().unwrap().iter() {
            if *id == "overlay" {
                waker();
            }
        }
    }

    pub fn publish(&self) {
        self.revision.fetch_add(1, Ordering::Release);
        *self.repaint_until.lock().unwrap() = Some(Instant::now() + REPAINT_BURST);
        self.wake();
    }

    /// Repaints only the floating overlay without waking or rebuilding the main window.
    pub fn publish_overlay(&self) {
        self.overlay_revision.fetch_add(1, Ordering::Release);
        self.wake_overlay();
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    /// Cheap O(1) snapshot handle clone.
    pub fn snapshot(&self) -> Arc<CaptionSnapshot> {
        self.snapshot.lock().unwrap().clone()
    }

    pub fn snapshot_revision(&self) -> usize {
        self.snapshot_revision.load(Ordering::Acquire)
    }

    /// Cheap O(1) audio source list handle clone.
    pub fn targets(&self) -> Option<Arc<Vec<santhra_runtime::AudioSourceInfo>>> {
        self.targets.lock().unwrap().clone()
    }

    pub fn set_displays(&self, displays: Vec<rune::Display>) {
        if !displays.is_empty() {
            *self.displays.lock().unwrap() = displays;
            *self.displays_refreshed_at.lock().unwrap() = Some(Instant::now());
        }
    }

    /// Cached display list (populated in `run_windows`, refreshed on demand — never per frame).
    pub fn displays(&self) -> Vec<rune::Display> {
        let cached = self.displays.lock().unwrap().clone();
        if !cached.is_empty() {
            return cached;
        }
        let queried = rune::displays();
        if !queried.is_empty() {
            *self.displays.lock().unwrap() = queried.clone();
            *self.displays_refreshed_at.lock().unwrap() = Some(Instant::now());
        }
        queried
    }

    /// Re-queries connected displays from Rune and updates the cache. Call on discrete events
    /// (window open, drag start), never on every frame.
    pub fn refresh_displays(&self) -> Vec<rune::Display> {
        let queried = rune::displays();
        if !queried.is_empty() {
            *self.displays.lock().unwrap() = queried.clone();
            *self.displays_refreshed_at.lock().unwrap() = Some(Instant::now());
            return queried;
        }
        self.displays.lock().unwrap().clone()
    }

    /// Returns cached displays when freshly queried within `max_age`, avoiding repeated Wayland
    /// `wl_output` roundtrips when dragging the overlay repeatedly.
    pub fn refresh_displays_if_stale(&self, max_age: Duration) -> Vec<rune::Display> {
        let fresh = self
            .displays_refreshed_at
            .lock()
            .unwrap()
            .is_some_and(|at| at.elapsed() < max_age);
        if fresh {
            let cached = self.displays.lock().unwrap().clone();
            if !cached.is_empty() {
                return cached;
            }
        }
        self.refresh_displays()
    }

    /// Cached device RAM/CPU probe (read once per process instead of every UI frame).
    pub fn device_resources(&self) -> santhra_models::DeviceResources {
        *self.device_resources.get_or_init(santhra_models::probe)
    }

    /// Cached `files_present` check for a model entry, invalidated on downloads, uninstalls,
    /// refreshes, or entering Recognition settings.
    pub fn is_model_installed(&self, entry: &'static santhra_models::ModelEntry) -> bool {
        if let Some(&installed) = self.model_presence.lock().unwrap().files.get(entry.id) {
            return installed;
        }
        let installed = santhra_models::model_dir(entry.id)
            .map(|dir| santhra_models::files_present(entry, &dir))
            .unwrap_or(false);
        self.model_presence
            .lock()
            .unwrap()
            .files
            .insert(entry.id, installed);
        installed
    }

    /// Cached installed LID model check.
    pub fn installed_lid_model(&self) -> Option<&'static santhra_models::ModelEntry> {
        if let Some(cached) = self.model_presence.lock().unwrap().lid {
            return cached;
        }
        let found = santhra_models::installed_lid_model().map(|(model, _)| model);
        self.model_presence.lock().unwrap().lid = Some(found);
        found
    }

    /// Cached check for whether a recognition preset has an installed model for `language`.
    pub fn is_preset_installed(
        &self,
        preset: santhra_runtime::RecognitionPreset,
        language: &str,
    ) -> bool {
        let key = (preset.as_str(), language.to_owned());
        if let Some(&installed) = self
            .model_presence
            .lock()
            .unwrap()
            .preset_installed
            .get(&key)
        {
            return installed;
        }
        let installed = preset.installed_model_for(language).is_some();
        self.model_presence
            .lock()
            .unwrap()
            .preset_installed
            .insert(key, installed);
        installed
    }

    pub fn invalidate_model_presence(&self) {
        let mut cache = self.model_presence.lock().unwrap();
        cache.files.clear();
        cache.lid = None;
        cache.preset_installed.clear();
    }

    pub fn overlay_area(&self) -> Option<(f32, f32)> {
        *self.overlay_area.lock().unwrap()
    }

    pub fn set_overlay_area(&self, area: (f32, f32)) {
        if area.0.is_finite() && area.1.is_finite() && area.0 > 1.0 && area.1 > 1.0 {
            *self.overlay_area.lock().unwrap() = Some(area);
        }
    }

    pub fn caption_style(&self, italic: bool) -> TextStyle {
        let font = self.font.lock().unwrap();
        let family = match font.family {
            Some(name) => Family::Named(name),
            None => Family::Sans,
        };
        let mut style = TextStyle::new(font.size, 500.0).family(family);
        if italic {
            style = style.italic();
        }
        style
    }
}

const REPAINT_BURST: Duration = Duration::from_millis(500);

/// Interns font family names for `Family::Named` so repeated switches never leak duplicates.
pub fn leaked_family(name: &str) -> &'static str {
    static INTERNER: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let mut map = INTERNER
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap();
    if let Some(&interned) = map.get(name) {
        return interned;
    }
    let leaked: &'static str = Box::leak(name.to_owned().into_boxed_str());
    map.insert(name.to_owned(), leaked);
    leaked
}

pub fn with_history<T>(f: impl FnOnce(&Storage) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let mut db = Shared::get().history_db.lock().unwrap();
    if db.is_none() {
        *db = Some(Storage::open_default()?);
    }
    f(db.as_ref().expect("database just opened"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Captions,
    History,
    Recognition,
    Appearance,
    About,
}

/// Section shortcut digits (Ctrl+1..5), in sidebar order.
pub fn section_for_number(digit: char) -> Option<Section> {
    match digit {
        '1' => Some(Section::Captions),
        '2' => Some(Section::History),
        '3' => Some(Section::Recognition),
        '4' => Some(Section::Appearance),
        '5' => Some(Section::About),
        _ => None,
    }
}

pub fn section_name(section: Section) -> &'static str {
    match section {
        Section::Captions => "captions",
        Section::History => "history",
        Section::Recognition => "recognition",
        Section::Appearance => "appearance",
        Section::About => "about",
    }
}

pub fn section_from_name(name: Option<&str>) -> Section {
    match name {
        Some("history") => Section::History,
        Some("recognition") => Section::Recognition,
        Some("appearance") => Section::Appearance,
        Some("about") => Section::About,
        _ => Section::Captions,
    }
}

/// Switches section, refreshing the data that section loads on open.
pub fn go_to_section(s: &mut State, section: Section) {
    if section == Section::Recognition {
        Shared::get().invalidate_model_presence();
        refresh_sources();
    }
    if section == Section::History {
        s.history.dirty = true;
    }
    s.section = section;
}

pub type FontFamiliesCache = Option<(usize, Vec<(&'static str, String)>)>;

pub struct State {
    pub id: &'static str,
    pub section: Section,
    pub pending_model: Option<&'static str>,
    pub seen: usize,
    pub seen_overlay: usize,
    pub session: Option<Session>,
    pub session_started_at: Option<Instant>,
    pub status: String,
    pub detected_language: Option<String>,
    pub translation_error: Option<String>,
    pub sidebar_pane: PaneState,
    pub inspector_pane: PaneState,
    pub auto_sidebar: bool,
    pub last_window_size: [f32; 2],
    pub recent_sessions: Vec<TranscriptSession>,
    pub recent_dirty: bool,
    pub source_popover_open: bool,
    pub text_hsv: Hsv,
    pub text_hex: TextEdit,
    pub text_picker_open: bool,
    pub bg_hsv: Hsv,
    pub bg_hex: TextEdit,
    pub bg_picker_open: bool,
    pub highlight_hsv: Hsv,
    pub highlight_hex: TextEdit,
    pub highlight_picker_open: bool,
    pub font_combo: ComboboxState,
    pub source_combo: ComboboxState,
    pub inspector_source_combo: ComboboxState,
    pub language_combo: ComboboxState,
    pub model_combo: ComboboxState,
    pub translation_combo: ComboboxState,
    pub target_language_combo: ComboboxState,
    pub threads_field: NumberFieldState,
    pub lines_field: NumberFieldState,
    pub font_field: NumberFieldState,
    pub shortcut_recorder: ShortcutRecorderState,
    pub advanced: AdvancedDisclosure,
    pub copy_captions_state: CopyButtonState,
    pub copy_transcript_state: CopyButtonState,
    pub copy_config_state: CopyButtonState,
    pub captions_region: rune::RetainedRegion,
    pub copy_region: rune::RetainedRegion,
    pub captions_text_cache: Mutex<(usize, String)>,
    pub font_families_cache: Mutex<FontFamiliesCache>,
    pub toast: Option<(u64, String, String)>,
    pub toast_seq: u64,
    pub history: HistoryState,
}

impl State {
    pub fn new(id: &'static str) -> Self {
        let settings = Shared::get().settings();
        let text_hsv = Hsv::from_hex(&settings.text_color_hex_no_alpha())
            .unwrap_or_else(|| Hsv::from_hex("#ffffff").unwrap());
        let bg_hsv = Hsv::from_hex(&settings.background_color_hex_no_alpha())
            .unwrap_or_else(|| Hsv::from_hex("#101014").unwrap());
        let highlight_hsv = Hsv::from_hex(&settings.highlight_color_hex_no_alpha())
            .unwrap_or_else(|| Hsv::from_hex("#000000").unwrap());
        let mut text_hex = TextEdit::new(text_hsv.hex());
        let mut bg_hex = TextEdit::new(bg_hsv.hex());
        let mut highlight_hex = TextEdit::new(highlight_hsv.hex());
        ColorPicker::sync_hex(&mut text_hex, text_hsv);
        ColorPicker::sync_hex(&mut bg_hex, bg_hsv);
        ColorPicker::sync_hex(&mut highlight_hex, highlight_hsv);
        let history = HistoryState {
            range: crate::history_view::date_range_from_name(settings.history_range.as_deref()),
            language: settings.history_language.clone(),
            bookmarks_only: settings.history_bookmarks_only,
            split_ratio: settings.history_split.unwrap_or(0.36).max(0.34),
            ..Default::default()
        };
        let mut inspector_pane =
            PaneState::new(settings.inspector_width.unwrap_or(308.0)).range(284.0, 400.0);
        if !settings.inspector_open {
            inspector_pane = inspector_pane.collapsed();
        }
        let shortcut_recorder =
            ShortcutRecorderState::new(settings.shortcut.parse::<rune::Shortcut>().ok());
        State {
            id,
            section: section_from_name(settings.last_section.as_deref()),
            pending_model: None,
            seen: 0,
            seen_overlay: 0,
            session: None,
            session_started_at: None,
            status: crate::i18n::t!("idle").into(),
            detected_language: None,
            translation_error: None,
            sidebar_pane: PaneState::new(settings.sidebar_width.unwrap_or(244.0))
                .range(196.0, 340.0),
            inspector_pane,
            auto_sidebar: false,
            last_window_size: settings.window_size.unwrap_or([1040.0, 680.0]),
            recent_sessions: Vec::new(),
            recent_dirty: id == "main",
            source_popover_open: false,
            text_hsv,
            text_hex,
            text_picker_open: false,
            bg_hsv,
            bg_hex,
            bg_picker_open: false,
            highlight_hsv,
            highlight_hex,
            highlight_picker_open: false,
            font_combo: ComboboxState::default(),
            source_combo: ComboboxState::default(),
            inspector_source_combo: ComboboxState::default(),
            language_combo: ComboboxState::default(),
            model_combo: ComboboxState::default(),
            translation_combo: ComboboxState::default(),
            target_language_combo: ComboboxState::default(),
            threads_field: NumberFieldState::new(Some(settings.threads as f64)),
            lines_field: NumberFieldState::new(Some(settings.max_lines as f64)),
            font_field: NumberFieldState::new(Some(settings.font_size as f64)),
            shortcut_recorder,
            advanced: AdvancedDisclosure {
                vad: settings.vad_enabled,
                experimental: settings.experimental_translation,
                ..Default::default()
            },
            copy_captions_state: CopyButtonState::new(),
            copy_transcript_state: CopyButtonState::new(),
            copy_config_state: CopyButtonState::new(),
            captions_region: rune::RetainedRegion::new(),
            copy_region: rune::RetainedRegion::new(),
            captions_text_cache: Mutex::new((usize::MAX, String::new())),
            font_families_cache: Mutex::new(None),
            toast: None,
            toast_seq: 0,
            history,
        }
    }

    pub fn push_toast(&mut self, title: impl Into<String>, desc: impl Into<String>) {
        self.toast_seq = self.toast_seq.wrapping_add(1);
        self.toast = Some((self.toast_seq, title.into(), desc.into()));
    }
}

pub fn model_ready(settings: &Settings) -> bool {
    let legacy = std::path::Path::new(&settings.model_dir);
    match settings.model_id.as_deref().and_then(santhra_models::entry) {
        Some(entry) => {
            santhra_models::model_dir(entry.id)
                .map(|dir| santhra_models::files_present(entry, &dir))
                .unwrap_or(false)
                || santhra_runtime::ModelFiles::load_kind(legacy, model_kind(entry.kind)).is_ok()
        }
        None => santhra_runtime::ModelFiles::load(legacy).is_ok(),
    }
}

fn model_kind(kind: santhra_models::ModelKind) -> ModelKind {
    match kind {
        santhra_models::ModelKind::ZipformerTransducer => ModelKind::ZipformerTransducer,
        santhra_models::ModelKind::ParaformerOnline => ModelKind::ParaformerOnline,
        santhra_models::ModelKind::ParaformerOffline => ModelKind::ParaformerOffline,
        santhra_models::ModelKind::WhisperOffline => ModelKind::WhisperOffline,
        santhra_models::ModelKind::NemoStreamingTransducer => ModelKind::NemoStreamingTransducer,
        santhra_models::ModelKind::Translation => ModelKind::Translation,
        santhra_models::ModelKind::Vad => ModelKind::Vad,
    }
}

pub fn setup(s: &mut State, waker: Waker) {
    let shared = Shared::get();
    let mut wakers = shared.wakers.lock().unwrap();
    if !wakers.iter().any(|(id, _)| *id == s.id) {
        wakers.push((s.id, waker));
    }
}

fn seen_revision(s: &mut State) -> bool {
    let revision = Shared::get().revision.load(Ordering::Acquire);
    let changed = revision != s.seen;
    s.seen = revision;
    changed
}

fn seen_overlay_revision(s: &mut State) -> bool {
    let shared = Shared::get();
    let revision = shared.revision.load(Ordering::Acquire);
    let overlay_rev = shared.overlay_revision.load(Ordering::Acquire);
    let changed = revision != s.seen || overlay_rev != s.seen_overlay;
    s.seen = revision;
    s.seen_overlay = overlay_rev;
    changed
}

fn refresh_recent_sessions(s: &mut State) {
    s.recent_dirty = false;
    if rune::is_headless() {
        return;
    }
    if let Ok(list) = with_history(|db| db.sessions(6)) {
        s.recent_sessions = list;
    }
}

pub fn poll_main(s: &mut State, _: f64, tx: &mut rune::Tx) -> bool {
    let shared = Shared::get();
    if let Some(handle) = shared.app_handle.lock().unwrap().clone() {
        let errors = handle.take_shortcut_errors();
        if !errors.is_empty() {
            let message = errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ");
            *shared.shortcut_error.lock().unwrap() = Some(message);
        }
    }
    let mut message_changed = false;
    let mut caption_changed = false;
    let mut only_partial_caption = true;
    let source_label = s
        .session
        .as_ref()
        .map(|session| session.source_label().to_owned());
    if let Some(session) = &s.session {
        let mut messages = Vec::new();
        while let Some(message) = session.try_recv() {
            messages.push(message);
        }
        for message in messages {
            match message {
                Message::Captions(snapshot) => {
                    let mut current = shared.snapshot.lock().unwrap();
                    if **current != snapshot {
                        let same_finals = current.finals == snapshot.finals;
                        let same_partial_presence =
                            current.partial.is_empty() == snapshot.partial.is_empty();
                        let same_has_text = (!current.finals.is_empty()
                            || !current.partial.is_empty())
                            == (!snapshot.finals.is_empty() || !snapshot.partial.is_empty());
                        if !same_finals || !same_partial_presence || !same_has_text {
                            only_partial_caption = false;
                        }
                        *current = Arc::new(snapshot);
                        shared.snapshot_revision.fetch_add(1, Ordering::Release);
                        caption_changed = true;
                        message_changed = true;
                    }
                }
                Message::Language {
                    code,
                    note,
                    model_id: _,
                    matches,
                } => {
                    message_changed = true;
                    only_partial_caption = false;
                    let source = source_label.clone().unwrap_or_default();
                    let language = code
                        .as_deref()
                        .and_then(santhra_models::speech_language_by_whisper_code)
                        .map(|language| language.label.to_owned())
                        .or_else(|| code.clone());
                    s.detected_language = code.clone();
                    s.status = match (language, note) {
                        (Some(language), None) => crate::i18n::tf!(
                            "listening_source",
                            &[
                                ("source", &source),
                                ("language", &language),
                                ("matches", &matches)
                            ]
                        ),
                        (Some(language), Some(note)) => crate::i18n::tf!(
                            "listening_source_note",
                            &[
                                ("source", &source),
                                ("language", &language),
                                ("matches", &matches),
                                ("note", &note),
                            ]
                        ),
                        (None, Some(note)) => crate::i18n::tf!(
                            "listening_source_note_only",
                            &[("source", &source), ("note", &note)]
                        ),
                        (None, None) => {
                            crate::i18n::tf!("listening_source_only", &[("source", &source)])
                        }
                    };
                }
                Message::Fallback { label } => {
                    message_changed = true;
                    only_partial_caption = false;
                    crate::notify::post(crate::notify::Event::SourceLost(label.clone()));
                    s.status = crate::i18n::tf!("fallback_status", &[("label", &label)]);
                }
                Message::TranslationUnavailable(err) => {
                    message_changed = true;
                    only_partial_caption = false;
                    s.translation_error = Some(err);
                    shared
                        .translation_unavailable
                        .store(true, Ordering::Relaxed);
                }
                Message::Stopped { dropped } => {
                    message_changed = true;
                    only_partial_caption = false;
                    s.status = if dropped > 0 {
                        crate::i18n::tf!("idle_dropped", &[("dropped", &dropped)])
                    } else {
                        crate::i18n::t!("idle").into()
                    };
                    s.detected_language = None;
                    s.translation_error = None;
                    s.session = None;
                    s.session_started_at = None;
                    s.history.dirty = true;
                    s.recent_dirty = true;
                    shared
                        .translation_unavailable
                        .store(false, Ordering::Relaxed);
                    Shared::get().running.store(false, Ordering::Relaxed);
                    crate::tray::refresh();
                }
                Message::Failed(err) => {
                    message_changed = true;
                    only_partial_caption = false;
                    crate::notify::post(crate::notify::Event::CaptureFailed(err.clone()));
                    s.status = crate::i18n::tf!("error_status", &[("err", &err)]);
                    s.detected_language = None;
                    s.translation_error = None;
                    s.session = None;
                    s.session_started_at = None;
                    shared
                        .translation_unavailable
                        .store(false, Ordering::Relaxed);
                    Shared::get().running.store(false, Ordering::Relaxed);
                    crate::tray::refresh();
                }
            }
        }
        if s.session.is_some() {
            tx.wake_after(Duration::from_millis(100));
        }
    }
    if caption_changed {
        tx.follow_edge();
    }
    let now = tx.clock();
    let copy_changed = s.copy_captions_state.poll(now)
        | s.copy_transcript_state.poll(now)
        | s.copy_config_state.poll(now);
    let recent_loaded = s.recent_dirty && {
        refresh_recent_sessions(s);
        true
    };
    let history_loaded = s.section == Section::History && s.history.dirty && {
        crate::history_view::refresh(s);
        s.recent_dirty = true;
        true
    };
    let external = seen_revision(s);
    if caption_changed
        && only_partial_caption
        && !copy_changed
        && !recent_loaded
        && !history_loaded
        && !external
        && s.section == Section::Captions
        && s.captions_region.is_mounted()
    {
        // Keep the overlay awake without bumping `revision` to trigger a redundant full main rebuild.
        *shared.repaint_until.lock().unwrap() = Some(Instant::now() + REPAINT_BURST);
        shared.publish_overlay();
        tx.retained_only(s.captions_region.token());
        if s.copy_region.is_mounted() {
            tx.invalidate_region(s.copy_region.token());
        }
        return true;
    }
    if message_changed {
        shared.publish();
    }
    message_changed || copy_changed || recent_loaded || history_loaded || external
}

pub fn poll_readonly(s: &mut State, _: f64, tx: &mut rune::Tx) -> bool {
    let shared = Shared::get();
    let repainting = {
        let mut until = shared.repaint_until.lock().unwrap();
        match *until {
            Some(deadline) if Instant::now() < deadline => true,
            Some(_) => {
                *until = None;
                false
            }
            None => false,
        }
    };
    if repainting || shared.running.load(Ordering::Relaxed) {
        tx.wake_after(Duration::from_millis(100));
    }
    let changed = seen_overlay_revision(s);
    if changed {
        tx.instant();
    }
    changed
}

pub fn start_session(s: &mut State) {
    if s.session.is_some() {
        return;
    }
    let settings = Shared::get().settings();
    if let Err(err) = settings.save() {
        s.status = crate::i18n::tf!("cannot_save_status", &[("err", &format!("{err:#}"))]);
    }
    s.translation_error = None;
    Shared::get()
        .translation_unavailable
        .store(false, Ordering::Relaxed);
    match Session::start(settings.session_options()) {
        Ok(session) => {
            let label = session.source_label().to_owned();
            let note = if session.fell_back() {
                crate::i18n::t!("source_not_found_suffix")
            } else {
                ""
            };
            let detecting = if settings.detect_language {
                crate::i18n::t!("detecting_suffix")
            } else {
                ""
            };
            let vad_missing =
                settings.vad_enabled && santhra_models::installed_vad_model().is_none();
            let vad = if vad_missing {
                crate::i18n::t!("vad_unavailable_suffix")
            } else {
                ""
            };
            s.status = crate::i18n::tf!(
                "listening_label_suffixes",
                &[
                    ("label", &label),
                    ("suffixes", &format!("{note}{detecting}{vad}"))
                ]
            );
            s.detected_language = None;
            s.session = Some(session);
            s.session_started_at = Some(Instant::now());
            Shared::get().running.store(true, Ordering::Relaxed);
            crate::tray::refresh();
        }
        Err(err) => {
            s.status = crate::i18n::tf!("cannot_start_status", &[("err", &format!("{err:#}"))]);
            Shared::get().running.store(false, Ordering::Relaxed);
        }
    }
    Shared::get().wake();
}

/// Re-apply the saved source by restarting the session. `Session::drop` stops capture
/// and joins the ASR thread, so the old stream is gone before the new one starts.
pub fn restart_session(s: &mut State) {
    drop(s.session.take());
    s.session_started_at = None;
    start_session(s);
}

pub fn stop_session(s: &mut State) {
    if let Some(session) = &s.session {
        session.request_stop();
        s.status = crate::i18n::t!("stopping").into();
        Shared::get().wake();
    }
}

pub fn toggle_listening(s: &mut State) {
    if s.session.is_some() {
        stop_session(s);
    } else {
        start_session(s);
    }
}

pub fn toggle_overlay(s: &mut State) {
    let enabled = !Shared::get().settings().overlay_enabled;
    crate::set_overlay_enabled(enabled);
    crate::tray::refresh();
    let _ = s;
}

pub fn refresh_sources() {
    let shared = Shared::get();
    if shared.sources_loading.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(move || {
        let sources = santhra_runtime::list_sources();
        let notices = santhra_runtime::source_notices();
        *shared.targets.lock().unwrap() = Some(Arc::new(sources));
        *shared.source_notices.lock().unwrap() = notices;
        shared.sources_loading.store(false, Ordering::Release);
        shared.publish();
    });
}

pub fn refresh_model(s: &mut State) {
    let shared = Shared::get();
    shared.invalidate_model_presence();
    let settings = shared.settings();
    let ok = model_ready(&settings);
    shared.model_ok.store(ok, Ordering::Relaxed);
    refresh_sources();
    shared.publish();
    let _ = s;
}

pub fn view_main(s: &State, cx: &mut Cx<State>) -> El {
    let shared = Shared::get();
    let settings = shared.settings();
    let dark = theme::resolve_dark(settings.ui_theme, cx.system_dark());
    shared.dark.store(dark, Ordering::Relaxed);
    let kit = theme::kit(dark);
    let mut overlays = Vec::new();

    let running = s.session.is_some();
    let model_ok = shared.model_ok.load(Ordering::Relaxed);
    let failed = !model_ok || s.status.starts_with("error") || s.status.starts_with("cannot");
    let narrow = cx.layout_with("split", |r| r[2] < 760.0).unwrap_or(false);
    let stage_w = cx
        .layout_with("captions-workspace", |r| r[2])
        .unwrap_or(900.0);
    let compact_stage = narrow || s.inspector_pane.is_open();
    let tight_dock = compact_stage || stage_w < 740.0;
    let compact_dock = narrow || (s.inspector_pane.is_open() && stage_w < 540.0);

    let content = match s.section {
        Section::Captions => crate::captions_view::captions_body(
            s,
            shared,
            &settings,
            kit,
            &mut overlays,
            narrow,
            compact_dock,
            tight_dock,
            dark,
        ),
        Section::History => crate::history_view::history_body(s, kit, &mut overlays, narrow),
        Section::Recognition => {
            crate::settings_view::recognition_body(s, &settings, kit, &mut overlays, narrow, dark)
        }
        Section::Appearance => {
            crate::settings_view::appearance_body(s, &settings, kit, &mut overlays, narrow, dark)
        }
        Section::About => crate::settings_view::about_body(s, kit, dark),
    };

    let has_inspector = matches!(s.section, Section::Captions | Section::History);
    let toolbar = header(
        s,
        &settings,
        kit,
        running,
        failed,
        has_inspector,
        narrow,
        dark,
    );
    let sidebar_el = sidebar(s, kit, &settings, running, model_ok, dark);

    let mut split = SplitView::new(content)
        .sidebar(
            &s.sidebar_pane,
            |s: &mut State| &mut s.sidebar_pane,
            sidebar_el,
        )
        .sidebar_toggle(SidebarToggle::new().in_header().unread(running))
        .sidebar_peek(SidebarPeek::default())
        .toolbar(toolbar)
        .toolbar_in_panel()
        .titlebar_inset(cx.titlebar_inset())
        .reduced_motion(cx.is_reduced_motion());

    if has_inspector {
        let inspector_el = match s.section {
            Section::Captions => {
                crate::captions_view::live_inspector(s, shared, &settings, kit, &mut overlays, dark)
            }
            Section::History => crate::history_view::history_inspector(s, kit),
            _ => el(),
        };
        split = split.inspector(
            &s.inspector_pane,
            |s: &mut State| &mut s.inspector_pane,
            inspector_el,
        );
    }

    if let Some((id, title, desc)) = &s.toast {
        overlays.push(
            ToastRegion::new()
                .toast(
                    Toast::new(format!("app-toast-{id}"), title.clone())
                        .description(desc.clone())
                        .on_close(|s: &mut State| s.toast = None)
                        .build(kit),
                )
                .build(kit),
        );
    }

    root(split.build(kit), overlays).on_layout_tx(|s: &mut State, r, _tx| {
        if r.len() > 3 {
            s.last_window_size = [r[2], r[3]];
        }
        let want_narrow = r[2] < 760.0;
        if want_narrow != s.auto_sidebar {
            s.auto_sidebar = want_narrow;
            s.sidebar_pane.set_open(!want_narrow);
            if want_narrow {
                s.inspector_pane.set_open(false);
            }
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn header(
    s: &State,
    settings: &Settings,
    kit: &Kit,
    running: bool,
    failed: bool,
    has_inspector: bool,
    narrow: bool,
    dark: bool,
) -> Toolbar {
    let status_pill = if running {
        Badge::new(&s.status)
            .role(Some("status"))
            .a11y_children(false)
            .truncate()
            .colors(theme::live_accent(dark).alpha(0.12), kit.c.text_base, None)
            .leading(
                Loader::new()
                    .size(12.0)
                    .color(theme::live_accent(dark))
                    .build(kit),
            )
            .build(kit)
            .max_w(if narrow { 140.0 } else { 280.0 })
    } else if failed {
        row()
            .gap(6.0)
            .center_y()
            .child(
                Badge::new(crate::i18n::t!("error_badge"))
                    .variant(BadgeVariant::Neutral)
                    .build(kit),
            )
            .child(
                text(&s.status)
                    .role("status")
                    .font(kit.ty.small)
                    .color(kit.c.text_muted)
                    .max_w(if narrow { 120.0 } else { 240.0 })
                    .truncate(),
            )
    } else if !narrow {
        text(&s.status)
            .role("status")
            .font(kit.ty.small)
            .color(kit.c.text_faint)
            .max_w(220.0)
            .truncate()
    } else {
        el()
    };

    let overlay_btn = IconButton::new(&icons::OVERLAY_PIP)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .pressed(settings.overlay_enabled)
        .label(crate::i18n::t!("show_overlay"))
        .help(crate::i18n::t!("show_overlay"))
        .shortcut("Ctrl+Alt+O")
        .on_press(toggle_overlay)
        .build(kit)
        .key("toolbar-overlay");

    let mut trailing = row()
        .gap(6.0)
        .center_y()
        .child(status_pill)
        .child(overlay_btn);

    if has_inspector {
        let inspector_btn = IconButton::new(&shell::INSPECTOR)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Regular)
            .pressed(s.inspector_pane.is_open())
            .label(crate::i18n::t!("inspector_toggle"))
            .help(crate::i18n::t!("inspector_toggle"))
            .shortcut("Ctrl+Shift+I")
            .on_press(|s: &mut State| s.inspector_pane.toggle())
            .build(kit)
            .key("toolbar-inspector");
        trailing = trailing.child(inspector_btn);
    }

    Toolbar::new()
        .leading(
            text(section_title(s.section))
                .font(kit.ty.ui_medium)
                .color(kit.c.text_base),
        )
        .trailing(trailing)
}

fn section_title(section: Section) -> &'static str {
    match section {
        Section::Captions => crate::i18n::t!("nav_captions"),
        Section::History => crate::i18n::t!("nav_history"),
        Section::Recognition => crate::i18n::t!("nav_recognition"),
        Section::Appearance => crate::i18n::t!("nav_appearance"),
        Section::About => crate::i18n::t!("nav_about"),
    }
}

fn sidebar(
    s: &State,
    kit: &Kit,
    settings: &Settings,
    running: bool,
    model_ok: bool,
    dark: bool,
) -> El {
    let brand_header = row()
        .w_full()
        .px(8.0)
        .py(4.0)
        .gap(8.0)
        .center_y()
        .child(
            row()
                .size(22.0, 22.0)
                .radius(6.0)
                .center()
                .fill(kit.c.layer_02)
                .border(1.0, kit.c.border_muted)
                .child(icon(&icons::BRAND_MARK, 13.0).color(if running {
                    theme::live_accent(dark)
                } else {
                    kit.c.icon_base
                })),
        )
        .child(
            text(crate::i18n::t!("app_name"))
                .font(kit.ty.body_medium)
                .color(kit.c.text_base),
        );

    let model_name = settings
        .model_id
        .as_deref()
        .and_then(santhra_models::entry)
        .map(|item| item.label)
        .unwrap_or(crate::i18n::t!("not_installed"));

    let status_dot = el().size(7.0, 7.0).radius(3.5).fill(if model_ok {
        theme::live_accent(dark)
    } else {
        theme::warn_accent(dark)
    });

    let footer = ListRow::new(model_name)
        .control_size(ControlSize::Small)
        .leading(status_dot)
        .trailing_accessory(
            Badge::new(if model_ok {
                crate::i18n::t!("ready_upper")
            } else {
                crate::i18n::t!("not_installed_upper")
            })
            .variant(if model_ok {
                BadgeVariant::Subtle
            } else {
                BadgeVariant::Neutral
            })
            .build(kit),
        )
        .on_press(|s: &mut State, tx: &mut Tx| {
            go_to_section(s, Section::Recognition);
            tx.instant();
        })
        .build(kit)
        .fill(kit.c.layer_01)
        .border(1.0, kit.c.border_muted);

    let mut sb = Sidebar::new()
        .label(crate::i18n::t!("app_name"))
        .header_padding(0.0, 8.0)
        .row_gap(2.0)
        .header(brand_header)
        .section(workspace_section(s, kit, running));

    if !s.recent_sessions.is_empty() {
        sb = sb.section(recent_section(s, kit));
    }

    sb.section(settings_section(s, kit))
        .footer(footer)
        .build(kit)
}

fn workspace_section(s: &State, kit: &Kit, running: bool) -> SidebarSection {
    let mut captions_row = SidebarRow::new(crate::i18n::t!("nav_captions"))
        .icon(&icons::LIVE_WAVE)
        .detail("Ctrl+1")
        .selected(s.section == Section::Captions)
        .on_select(|s: &mut State, tx: &mut Tx| {
            go_to_section(s, Section::Captions);
            tx.instant();
        });
    if running {
        captions_row = captions_row.status(RowStatus::Busy);
    }

    SidebarSection::new(crate::i18n::t!("nav_view"))
        .row(captions_row.build(kit).key("nav-captions"))
        .row(
            nav_row(
                crate::i18n::t!("nav_history"),
                &icons::HISTORY_CLOCK,
                "Ctrl+2",
                Section::History,
                s,
                kit,
            )
            .key("nav-history"),
        )
}

fn recent_section(s: &State, kit: &Kit) -> SidebarSection {
    let mut section = SidebarSection::new(crate::i18n::t!("recent_sessions"));
    for session in &s.recent_sessions {
        let id = session.id;
        let title = if session.title.trim().is_empty() {
            crate::i18n::t!("untitled_session").to_owned()
        } else {
            session.title.clone()
        };
        let active = s.section == Section::History
            && s.history
                .open
                .as_ref()
                .is_some_and(|open| open.session.id == id);
        let subtitle = crate::history_view::ago(session.updated_at_ms);
        section = section.row(
            SidebarRow::new(title)
                .subtitle(subtitle)
                .selected(active)
                .on_select(move |s: &mut State, tx: &mut Tx| {
                    crate::history_view::open_session_from_sidebar(s, id);
                    tx.instant();
                })
                .build(kit)
                .key(format!("recent-{id}")),
        );
    }
    section
}

fn settings_section(s: &State, kit: &Kit) -> SidebarSection {
    SidebarSection::new(crate::i18n::t!("nav_settings"))
        .row(
            nav_row(
                crate::i18n::t!("nav_recognition"),
                &icons::SLIDERS_AUDIO,
                "Ctrl+3",
                Section::Recognition,
                s,
                kit,
            )
            .key("nav-recognition"),
        )
        .row(
            nav_row(
                crate::i18n::t!("nav_appearance"),
                &icons::PALETTE,
                "Ctrl+4",
                Section::Appearance,
                s,
                kit,
            )
            .key("nav-appearance"),
        )
        .row(
            nav_row(
                crate::i18n::t!("nav_about"),
                &icons::INFO_CIRCLE,
                "Ctrl+5",
                Section::About,
                s,
                kit,
            )
            .key("nav-about"),
        )
}

fn nav_row(
    label: &str,
    icon: &'static Icon,
    shortcut: &'static str,
    section: Section,
    s: &State,
    kit: &Kit,
) -> El {
    SidebarRow::new(label)
        .icon(icon)
        .detail(shortcut)
        .selected(s.section == section)
        .on_select(move |s: &mut State, tx: &mut Tx| {
            go_to_section(s, section);
            tx.instant();
        })
        .build(kit)
}

pub fn caption_mode_index(mode: CaptionMode) -> usize {
    match mode {
        CaptionMode::Original => 0,
        CaptionMode::Translated => 1,
        CaptionMode::Both => 2,
    }
}

pub fn caption_mode_from_index(index: usize) -> CaptionMode {
    match index {
        1 => CaptionMode::Translated,
        2 => CaptionMode::Both,
        _ => CaptionMode::Original,
    }
}

pub fn set_caption_mode(_s: &mut State, index: usize) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().caption_mode = caption_mode_from_index(index);
    shared.save_settings();
}

pub fn format_mmss(ms: u64) -> String {
    let seconds = ms / 1000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn begin_download_status(slot: &mut DownloadStatus, id: &str, total: u64) -> bool {
    if matches!(slot, DownloadStatus::Running { .. }) {
        return false;
    }
    *slot = DownloadStatus::Running {
        id: id.to_owned(),
        file: String::new(),
        done: 0,
        total,
    };
    true
}

pub fn start_download(id: &str) {
    let shared = Shared::get();
    let Some(entry) = santhra_models::entry(id) else {
        return;
    };
    {
        let mut guard = shared.download.lock().unwrap();
        if !begin_download_status(&mut guard, id, entry.total_bytes()) {
            return;
        }
    }
    shared.download_cancel.store(false, Ordering::Relaxed);
    shared.publish();
    let cancel = shared.download_cancel.clone();
    std::thread::spawn(move || {
        let result = santhra_models::download_all(entry, &cancel, |progress| {
            use santhra_models::Progress;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let status = match progress {
                Progress::Start { file, bytes } => DownloadStatus::Running {
                    id: entry.id.into(),
                    file: file.into(),
                    done: 0,
                    total: bytes,
                },
                Progress::Bytes { file, done, total } => DownloadStatus::Running {
                    id: entry.id.into(),
                    file: file.into(),
                    done,
                    total,
                },
                Progress::Done { .. } => return,
            };
            *shared.download.lock().unwrap() = status;
            shared.publish();
        });
        let status = match result {
            Ok(()) => {
                shared.invalidate_model_presence();
                let settings = shared.settings();
                let ok = model_ready(&settings);
                shared.model_ok.store(ok, Ordering::Relaxed);
                DownloadStatus::Done(entry.id.into())
            }
            Err(_err) if cancel.load(Ordering::Relaxed) => DownloadStatus::Failed {
                id: entry.id.into(),
                error: "cancelled".into(),
            },
            Err(err) => DownloadStatus::Failed {
                id: entry.id.into(),
                error: format!("{err:#}"),
            },
        };
        let event = crate::notify::event_for_download(&status);
        *shared.download.lock().unwrap() = status;
        if let Some(event) = event {
            crate::notify::post(event);
        }
        shared.publish();
    });
}

pub fn cancel_download() {
    Shared::get().download_cancel.store(true, Ordering::Relaxed);
}

pub fn use_model(id: &str) {
    let Some(entry) = santhra_models::entry(id) else {
        return;
    };
    let shared = Shared::get();
    {
        let mut settings = shared.settings.lock().unwrap();
        settings.model_id = Some(id.to_owned());
        settings.model_kind = Some(entry.kind.as_str().to_owned());
        settings.model_dir = santhra_models::model_dir(id)
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| settings.model_dir.clone());
        let language = settings.language.as_deref().unwrap_or("english");
        if !santhra_models::matches_language_id(entry, language) {
            settings.language = Some(entry.language.as_str().to_owned());
        }
    }
    shared.apply_settings();
}

pub fn on_close(s: &State) {
    let shared = Shared::get();
    let handle = shared.overlay.lock().unwrap().clone();
    if let Some(handle) = handle {
        handle.close();
    }
    {
        let mut settings = shared.settings.lock().unwrap();
        settings.last_section = Some(section_name(s.section).to_owned());
        settings.sidebar_width = Some(s.sidebar_pane.width());
        settings.inspector_open = s.inspector_pane.is_open();
        settings.inspector_width = Some(s.inspector_pane.width());
        settings.window_size = Some(s.last_window_size);
        settings.history_range =
            Some(crate::history_view::date_range_name(s.history.range).to_owned());
        settings.history_language = s.history.language.clone();
        settings.history_bookmarks_only = s.history.bookmarks_only;
        settings.history_split = Some(s.history.split_ratio);
    }
    let settings = shared.settings();
    let _ = settings.save();
}

/// Headless tooling scene: caption text without a running audio/ASR session.
pub fn scene_captions(s: &mut State) {
    use santhra_transcript::{CaptionLine, SegmentStatus, TranslationStatus};

    s.section = Section::Captions;
    let shared = Shared::get();
    *shared.snapshot.lock().unwrap() = Arc::new(CaptionSnapshot {
        partial: "listening to the live stream right now…".into(),
        partial_translation: None,
        finals: vec![
            CaptionLine {
                id: 1,
                text: "Welcome to Santhra — offline live captions for system audio.".into(),
                start_ms: 0,
                end_ms: Some(2400),
                status: SegmentStatus::Final,
                confidence: None,
                translated_text: None,
                translation_status: TranslationStatus::NotRequested,
            },
            CaptionLine {
                id: 2,
                text: "After early nightfall the yellow lamps would light up here and there along the quiet street.".into(),
                start_ms: 2400,
                end_ms: Some(6800),
                status: SegmentStatus::Final,
                confidence: None,
                translated_text: None,
                translation_status: TranslationStatus::NotRequested,
            },
        ],
    });
    shared.snapshot_revision.fetch_add(1, Ordering::Release);
    *shared.font.lock().unwrap() = FontChoice {
        family: None,
        size: 28.0,
    };
    shared.revision.fetch_add(1, Ordering::Relaxed);
}

pub fn scene_captions_light(s: &mut State) {
    scene_captions(s);
    Shared::get().settings.lock().unwrap().ui_theme = UiTheme::Light;
}

pub fn scene_captions_inspector(s: &mut State) {
    scene_captions(s);
    s.inspector_pane.set_open(true);
}

pub fn scene_captions_translated(s: &mut State) {
    use santhra_transcript::TranslationStatus;

    scene_captions(s);
    let shared = Shared::get();
    {
        let mut settings = shared.settings.lock().unwrap();
        settings.experimental_translation = true;
        settings.caption_mode = CaptionMode::Both;
        settings.translation_enabled = true;
    }
    let mut snapshot = (*shared.snapshot()).clone();
    snapshot.partial = "another caption line arriving live".into();
    snapshot.partial_translation = Some("baris caption lain masuk secara langsung".into());
    for (index, line) in snapshot.finals.iter_mut().enumerate() {
        line.translated_text = Some(if index == 0 {
            "Selamat datang di Santhra — caption langsung offline untuk audio sistem.".into()
        } else {
            "Setelah gelap awal, lampu kuning menyala di sana-sini sepanjang jalan yang tenang."
                .into()
        });
        line.translation_status = TranslationStatus::Completed;
    }
    *shared.snapshot.lock().unwrap() = Arc::new(snapshot);
    shared.snapshot_revision.fetch_add(1, Ordering::Release);
    shared.revision.fetch_add(1, Ordering::Relaxed);
}

pub fn scene_recognition(s: &mut State) {
    s.section = Section::Recognition;
}

pub fn scene_recognition_auto(s: &mut State) {
    s.section = Section::Recognition;
    Shared::get().settings.lock().unwrap().detect_language = true;
}

pub fn scene_recognition_vad(s: &mut State) {
    s.section = Section::Recognition;
    Shared::get().settings.lock().unwrap().vad_enabled = true;
    s.advanced.vad = true;
}

pub fn scene_recognition_accurate(s: &mut State) {
    s.section = Section::Recognition;
    let mut settings = Shared::get().settings.lock().unwrap();
    settings.preset = Some("accurate".into());
    let profile = santhra_runtime::RecognitionPreset::Accurate.profile();
    settings.chunk_ms = profile.chunk_ms;
    settings.buffer_ms = profile.buffer_ms;
    settings.threads = profile.threads;
}

pub fn scene_appearance(s: &mut State) {
    s.section = Section::Appearance;
}

pub fn scene_appearance_light(s: &mut State) {
    s.section = Section::Appearance;
    Shared::get().settings.lock().unwrap().ui_theme = UiTheme::Light;
}

pub fn scene_about(s: &mut State) {
    s.section = Section::About;
}

pub fn scene_history(s: &mut State) {
    s.section = Section::History;
    s.history.dirty = true;
}

pub fn scene_history_open(s: &mut State) {
    crate::history_view::seed_demo_transcript(s);
}

pub fn scene_font_picker(s: &mut State) {
    s.section = Section::Appearance;
    let current = Shared::get().settings().font_family;
    s.font_combo.step(ComboboxEvent::Toggle {
        current: current.as_deref(),
    });
}

pub fn scene_source_picker(s: &mut State) {
    s.section = Section::Recognition;
    let current = Shared::get().settings().target;
    s.source_combo.step(ComboboxEvent::Toggle {
        current: current.as_deref(),
    });
}

pub fn scene_language_picker(s: &mut State) {
    s.section = Section::Recognition;
    let current = Shared::get().settings().language;
    s.language_combo.step(ComboboxEvent::Toggle {
        current: current.as_deref(),
    });
}

pub fn scene_model_picker(s: &mut State) {
    s.section = Section::Recognition;
    let current = s
        .pending_model
        .map(str::to_owned)
        .or_else(|| Shared::get().settings().model_id);
    s.model_combo.step(ComboboxEvent::Toggle {
        current: current.as_deref(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_formats_as_minutes_and_seconds() {
        assert_eq!(format_mmss(0), "00:00");
        assert_eq!(format_mmss(59_999), "00:59");
        assert_eq!(format_mmss(83_000), "01:23");
        assert_eq!(format_mmss(3_600_000), "60:00");
    }

    #[test]
    fn begin_download_status_rejects_concurrent_download() {
        let mut slot = DownloadStatus::Idle;
        assert!(begin_download_status(&mut slot, "a", 100));
        assert!(!begin_download_status(&mut slot, "b", 200));
        assert!(matches!(
            slot,
            DownloadStatus::Running { ref id, total: 100, .. } if id == "a"
        ));

        slot = DownloadStatus::Done("a".into());
        assert!(begin_download_status(&mut slot, "b", 200));

        slot = DownloadStatus::Failed {
            id: "b".into(),
            error: "boom".into(),
        };
        assert!(begin_download_status(&mut slot, "c", 300));
    }

    #[test]
    fn section_names_roundtrip() {
        for section in [
            Section::Captions,
            Section::History,
            Section::Recognition,
            Section::Appearance,
            Section::About,
        ] {
            assert_eq!(section_from_name(Some(section_name(section))), section);
        }
        assert_eq!(section_from_name(None), Section::Captions);
        assert_eq!(section_from_name(Some("bogus")), Section::Captions);
    }

    #[test]
    fn section_shortcut_digits_map_in_sidebar_order() {
        assert_eq!(section_for_number('1'), Some(Section::Captions));
        assert_eq!(section_for_number('2'), Some(Section::History));
        assert_eq!(section_for_number('3'), Some(Section::Recognition));
        assert_eq!(section_for_number('4'), Some(Section::Appearance));
        assert_eq!(section_for_number('5'), Some(Section::About));
        assert_eq!(section_for_number('0'), None);
        assert_eq!(section_for_number('6'), None);
    }

    #[test]
    fn caption_mode_index_roundtrips() {
        for (index, mode) in [
            (0, CaptionMode::Original),
            (1, CaptionMode::Translated),
            (2, CaptionMode::Both),
        ] {
            assert_eq!(caption_mode_from_index(index), mode);
            assert_eq!(caption_mode_index(mode), index);
        }
        assert_eq!(caption_mode_from_index(99), CaptionMode::Original);
    }

    #[test]
    fn leaked_family_interns_identical_names() {
        let a = leaked_family("SanthraTestFont-Regular");
        let b = leaked_family("SanthraTestFont-Regular");
        let c = leaked_family("SanthraTestFont-Bold");
        assert!(std::ptr::eq(a, b));
        assert!(!std::ptr::eq(a, c));
        assert_eq!(a, "SanthraTestFont-Regular");
        assert_eq!(c, "SanthraTestFont-Bold");
    }
}
