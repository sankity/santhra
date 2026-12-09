use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rune::{Cx, El, Family, Icon, ScrollSpec, TextEdit, TextStyle, Tx, Waker, col, el, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ColorPicker, ComboboxEvent, ComboboxState, Hsv,
    Kit, Loader, NumberFieldState, ScrollBar, SegmentedControl, Sidebar, SidebarRow,
    SidebarSection, Switch, Toolbar, glyphs, root,
    shell::{PaneState, SplitView},
};
use santhra_runtime::ModelKind;
use santhra_runtime::{Message, Session};
use santhra_transcript::Storage;
use santhra_transcript::{CaptionSnapshot, TranslationStatus};

use crate::history_view::HistoryState;
use crate::settings::CaptionMode;
use crate::settings::Settings;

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
    Failed(String),
}

pub struct Shared {
    pub settings: Mutex<Settings>,
    pub download: Mutex<DownloadStatus>,
    pub download_cancel: Arc<AtomicBool>,
    pub snapshot: Mutex<CaptionSnapshot>,
    pub revision: AtomicUsize,
    pub wakers: Mutex<Vec<(&'static str, Waker)>>,
    pub overlay: Mutex<Option<rune::OverlayHandle<State>>>,
    pub overlay_status: Mutex<crate::overlay::Status>,
    pub targets: Mutex<Option<Vec<santhra_runtime::AudioSourceInfo>>>,
    pub source_notices: Mutex<Vec<String>>,
    pub sources_loading: AtomicBool,
    pub app_handle: Mutex<Option<rune::AppHandle<State>>>,
    pub main_window: Mutex<Option<rune::WindowHandle>>,
    pub tray: Mutex<Option<rune::Tray>>,
    pub tray_available: AtomicBool,
    pub shortcut_error: Mutex<Option<String>>,
    pub model_ok: AtomicBool,
    pub running: AtomicBool,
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
                snapshot: Mutex::new(CaptionSnapshot::default()),
                revision: AtomicUsize::new(0),
                wakers: Mutex::new(Vec::new()),
                overlay: Mutex::new(None),
                overlay_status: Mutex::new(crate::overlay::Status::default()),
                targets: Mutex::new(None),
                source_notices: Mutex::new(Vec::new()),
                sources_loading: AtomicBool::new(false),
                app_handle: Mutex::new(None),
                main_window: Mutex::new(None),
                tray: Mutex::new(None),
                tray_available: AtomicBool::new(false),
                shortcut_error: Mutex::new(None),
                model_ok: AtomicBool::new(model_ok),
                running: AtomicBool::new(false),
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

    pub fn publish(&self) {
        self.revision.fetch_add(1, Ordering::Release);
        *self.repaint_until.lock().unwrap() = Some(Instant::now() + REPAINT_BURST);
        self.wake();
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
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

/// `Family::Named` needs a static string. One small leak per font change is the ceiling.
// ponytail: one leak per font change; intern the names if a long session ever changes fonts thousands of times.
pub fn leaked_family(name: &str) -> &'static str {
    Box::leak(name.to_owned().into_boxed_str())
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
        refresh_sources();
    }
    if section == Section::History {
        s.history.dirty = true;
    }
    s.section = section;
}

pub struct State {
    pub id: &'static str,
    pub section: Section,
    pub pending_model: Option<&'static str>,
    pub seen: usize,
    pub session: Option<Session>,
    pub status: String,
    pub detected_language: Option<String>,
    pub sidebar_pane: PaneState,
    pub auto_sidebar: bool,
    pub last_window_size: [f32; 2],
    pub text_hsv: Hsv,
    pub text_hex: TextEdit,
    pub text_picker_open: bool,
    pub bg_hsv: Hsv,
    pub bg_hex: TextEdit,
    pub bg_picker_open: bool,
    pub font_combo: ComboboxState,
    pub source_combo: ComboboxState,
    pub language_combo: ComboboxState,
    pub model_combo: ComboboxState,
    pub translation_combo: ComboboxState,
    pub target_language_combo: ComboboxState,
    pub threads_field: NumberFieldState,
    pub lines_field: NumberFieldState,
    pub font_field: NumberFieldState,
    pub shortcut_field: TextEdit,
    pub history: HistoryState,
}

impl State {
    pub fn new(id: &'static str) -> Self {
        let settings = Shared::get().settings();
        let text_hsv = Hsv::from_hex(&settings.text_color_hex_no_alpha())
            .unwrap_or_else(|| Hsv::from_hex("#ffffff").unwrap());
        let bg_hsv = Hsv::from_hex(&settings.background_color_hex_no_alpha())
            .unwrap_or_else(|| Hsv::from_hex("#101014").unwrap());
        let mut text_hex = TextEdit::new(text_hsv.hex());
        let mut bg_hex = TextEdit::new(bg_hsv.hex());
        ColorPicker::sync_hex(&mut text_hex, text_hsv);
        ColorPicker::sync_hex(&mut bg_hex, bg_hsv);
        let history = HistoryState {
            range: crate::history_view::date_range_from_name(settings.history_range.as_deref()),
            language: settings.history_language.clone(),
            bookmarks_only: settings.history_bookmarks_only,
            split_ratio: settings.history_split.unwrap_or(0.32),
            ..Default::default()
        };
        State {
            id,
            section: section_from_name(settings.last_section.as_deref()),
            pending_model: None,
            seen: 0,
            session: None,
            status: crate::i18n::t!("idle").into(),
            detected_language: None,
            sidebar_pane: PaneState::new(settings.sidebar_width.unwrap_or(240.0)),
            auto_sidebar: false,
            last_window_size: settings.window_size.unwrap_or([900.0, 600.0]),
            text_hsv,
            text_hex,
            text_picker_open: false,
            bg_hsv,
            bg_hex,
            bg_picker_open: false,
            font_combo: ComboboxState::default(),
            source_combo: ComboboxState::default(),
            language_combo: ComboboxState::default(),
            model_combo: ComboboxState::default(),
            translation_combo: ComboboxState::default(),
            target_language_combo: ComboboxState::default(),
            threads_field: NumberFieldState::new(Some(settings.threads as f64)),
            lines_field: NumberFieldState::new(Some(settings.max_lines as f64)),
            font_field: NumberFieldState::new(Some(settings.font_size as f64)),
            shortcut_field: TextEdit::new(settings.shortcut.clone()),
            history,
        }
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
                    let mut current = Shared::get().snapshot.lock().unwrap();
                    if *current != snapshot {
                        *current = snapshot;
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
                    let source = source_label.clone().unwrap_or_default();
                    let language = code
                        .as_deref()
                        .and_then(santhra_models::speech_language_by_whisper_code)
                        .map(|language| language.label.to_owned())
                        .or_else(|| code.clone());
                    s.detected_language = code.clone();
                    s.status = match (language, note) {
                        (Some(language), None) => {
                            crate::i18n::tf!(
                                "listening_source",
                                &[
                                    ("source", &source),
                                    ("language", &language),
                                    ("matches", &matches)
                                ]
                            )
                        }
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
                    crate::notify::post(crate::notify::Event::SourceLost(label.clone()));
                    s.status = crate::i18n::tf!("fallback_status", &[("label", &label)]);
                }
                Message::Stopped { dropped } => {
                    message_changed = true;
                    s.status = if dropped > 0 {
                        crate::i18n::tf!("idle_dropped", &[("dropped", &dropped)])
                    } else {
                        crate::i18n::t!("idle").into()
                    };
                    s.detected_language = None;
                    s.session = None;
                    s.history.dirty = true;
                    Shared::get().running.store(false, Ordering::Relaxed);
                    crate::tray::refresh();
                }
                Message::Failed(err) => {
                    message_changed = true;
                    crate::notify::post(crate::notify::Event::CaptureFailed(err.clone()));
                    s.status = crate::i18n::tf!("error_status", &[("err", &err)]);
                    s.detected_language = None;
                    s.session = None;
                    Shared::get().running.store(false, Ordering::Relaxed);
                    crate::tray::refresh();
                }
            }
        }
        if s.session.is_some() {
            tx.wake_after(Duration::from_millis(100));
        }
    }
    if message_changed {
        Shared::get().publish();
    }
    let history_loaded = s.section == Section::History && s.history.dirty && {
        crate::history_view::refresh(s);
        true
    };
    let external = seen_revision(s);
    message_changed || history_loaded || external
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
    let changed = seen_revision(s);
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
        *shared.targets.lock().unwrap() = Some(sources);
        *shared.source_notices.lock().unwrap() = notices;
        shared.sources_loading.store(false, Ordering::Release);
        shared.publish();
    });
}

pub fn refresh_model(s: &mut State) {
    let shared = Shared::get();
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
    let kit = Kit::neutral(true);
    let mut overlays = Vec::new();

    let running = s.session.is_some();
    let model_ok = shared.model_ok.load(Ordering::Relaxed);
    let failed = !model_ok || s.status.starts_with("error") || s.status.starts_with("cannot");
    let narrow = cx.layout_with("split", |r| r[2] < 720.0).unwrap_or(false);

    let content = match s.section {
        Section::Captions => captions_body(s, shared, &settings, &kit, narrow),
        Section::History => crate::history_view::history_body(s, &kit, &mut overlays, narrow),
        Section::Recognition => {
            crate::settings_view::recognition_body(s, &settings, &kit, &mut overlays, narrow)
        }
        Section::Appearance => {
            crate::settings_view::appearance_body(s, &settings, &kit, &mut overlays, narrow)
        }
        Section::About => crate::settings_view::about_body(&kit),
    };

    let toolbar = header(s, &kit, running, failed);
    let sidebar_el = sidebar(s, &kit, &settings, model_ok);

    let shell = SplitView::new(content)
        .sidebar(
            &s.sidebar_pane,
            |s: &mut State| &mut s.sidebar_pane,
            sidebar_el,
        )
        .toolbar(toolbar)
        .flat_main(true)
        .titlebar_inset(cx.titlebar_inset())
        .reduced_motion(cx.is_reduced_motion())
        .build(&kit);

    root(shell, overlays).on_layout_tx(|s: &mut State, r, _tx| {
        if r.len() > 3 {
            s.last_window_size = [r[2], r[3]];
        }
        let want_narrow = r[2] < 720.0;
        if want_narrow != s.auto_sidebar {
            s.auto_sidebar = want_narrow;
            s.sidebar_pane.set_open(!want_narrow);
        }
    })
}

fn header(s: &State, kit: &Kit, running: bool, failed: bool) -> Toolbar {
    let status_indicator = if running {
        Loader::new()
            .size(14.0)
            .color(kit.c.success.icon)
            .build(kit)
    } else if failed {
        Badge::new(crate::i18n::t!("error_badge"))
            .variant(BadgeVariant::Neutral)
            .build(kit)
    } else {
        el()
    };
    let status = row().gap(8.0).center_y().child(status_indicator).child(
        text(&s.status)
            .role("status")
            .font(kit.ty.small)
            .color(kit.c.text_muted)
            .shrink()
            .min_w(0.0)
            .truncate(),
    );
    Toolbar::new()
        .leading(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    text(crate::i18n::t!("app_name"))
                        .font(kit.ty.body_medium)
                        .color(kit.c.text_base),
                )
                .child(
                    Button::new(crate::i18n::t!("start"))
                        .variant(ButtonVariant::Contrast)
                        .on_press(start_session)
                        .build(kit),
                )
                .child(
                    Button::new(crate::i18n::t!("stop"))
                        .disabled(!running)
                        .on_press(stop_session)
                        .build(kit),
                ),
        )
        .title(section_title(s.section))
        .trailing(status)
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

fn sidebar(s: &State, kit: &Kit, settings: &Settings, model_ok: bool) -> El {
    let header = Switch::new(settings.overlay_enabled)
        .label(crate::i18n::t!("overlay"))
        .on_toggle(toggle_overlay)
        .build(kit);
    let footer = row()
        .gap(8.0)
        .center_y()
        .child(
            Badge::new(if model_ok {
                crate::i18n::t!("ready_upper")
            } else {
                crate::i18n::t!("not_installed_upper")
            })
            .variant(if model_ok {
                BadgeVariant::Accent
            } else {
                BadgeVariant::Neutral
            })
            .build(kit),
        )
        .child(
            text(format!("v{}", env!("CARGO_PKG_VERSION")))
                .font(kit.ty.small)
                .color(kit.c.text_muted),
        );
    Sidebar::new()
        .label(crate::i18n::t!("app_name"))
        .header(header)
        .section(view_section(s, kit))
        .section(settings_section(s, kit))
        .footer(footer)
        .build(kit)
}

fn view_section(s: &State, kit: &Kit) -> SidebarSection {
    SidebarSection::new(crate::i18n::t!("nav_view"))
        .row(
            SidebarRow::new(crate::i18n::t!("nav_captions"))
                .icon(&glyphs::MIC)
                .selected(s.section == Section::Captions)
                .on_select(|s: &mut State, _: &mut Tx| s.section = Section::Captions)
                .build(kit),
        )
        .row(nav_row(
            crate::i18n::t!("nav_history"),
            &glyphs::FILE_TEXT,
            Section::History,
            s,
            kit,
        ))
}

fn settings_section(s: &State, kit: &Kit) -> SidebarSection {
    SidebarSection::new(crate::i18n::t!("nav_settings"))
        .row(nav_row(
            crate::i18n::t!("nav_recognition"),
            &glyphs::SPARKLE,
            Section::Recognition,
            s,
            kit,
        ))
        .row(nav_row(
            crate::i18n::t!("nav_appearance"),
            &glyphs::EYE,
            Section::Appearance,
            s,
            kit,
        ))
        .row(nav_row(
            crate::i18n::t!("nav_about"),
            &glyphs::FILE_TEXT,
            Section::About,
            s,
            kit,
        ))
}

fn nav_row(label: &str, icon: &'static Icon, section: Section, s: &State, kit: &Kit) -> El {
    SidebarRow::new(label)
        .icon(icon)
        .selected(s.section == section)
        .on_select(move |s: &mut State, tx: &mut Tx| {
            go_to_section(s, section);
            tx.instant();
        })
        .build(kit)
}

fn captions_body(s: &State, shared: &Shared, settings: &Settings, kit: &Kit, narrow: bool) -> El {
    let snapshot = shared.snapshot.lock().unwrap().clone();
    let mut captions = col().min_w(0.0).max_w(920.0).gap(10.0);
    if snapshot.finals.is_empty() && snapshot.partial.is_empty() {
        let model_ok = shared.model_ok.load(Ordering::Relaxed);
        let running = s.session.is_some();
        let (title, hint) = if !model_ok {
            (
                crate::i18n::t!("no_model_title"),
                crate::i18n::t!("no_model_hint"),
            )
        } else if running {
            (
                crate::i18n::t!("listening_title"),
                crate::i18n::t!("no_speech_hint"),
            )
        } else {
            (
                crate::i18n::t!("no_captions_yet"),
                crate::i18n::t!("press_start_hint"),
            )
        };
        let mut empty = col()
            .gap(10.0)
            .items_start()
            .px(24.0)
            .child(text(title).font(kit.ty.body).color(kit.c.text_muted))
            .child(text(hint).font(kit.ty.small).color(kit.c.text_muted));
        if !model_ok {
            empty = empty.child(
                Button::new(crate::i18n::t!("open_recognition"))
                    .variant(ButtonVariant::Contrast)
                    .on_press(|s: &mut State| s.section = Section::Recognition)
                    .build(kit),
            );
        } else if !running {
            empty = empty.child(
                Button::new(crate::i18n::t!("start"))
                    .variant(ButtonVariant::Contrast)
                    .on_press(start_session)
                    .build(kit),
            );
        }
        captions = captions.child(empty);
    } else {
        for line in &snapshot.finals {
            captions = captions.child(caption_line(
                CaptionContent {
                    text: &line.text,
                    translated: line.translated_text.as_deref(),
                    status: line.translation_status,
                    mode: settings.caption_mode,
                    italic: false,
                    start_ms: Some(line.start_ms),
                },
                shared,
                settings,
                narrow,
                kit,
            ));
        }
        if settings.show_partial && !snapshot.partial.is_empty() {
            let partial_status = if snapshot.partial_translation.is_some() {
                TranslationStatus::Completed
            } else if settings.translation_enabled {
                TranslationStatus::Pending
            } else {
                TranslationStatus::NotRequested
            };
            captions = captions.child(caption_line(
                CaptionContent {
                    text: &snapshot.partial,
                    translated: snapshot.partial_translation.as_deref(),
                    status: partial_status,
                    mode: settings.caption_mode,
                    italic: true,
                    start_ms: None,
                },
                shared,
                settings,
                narrow,
                kit,
            ));
        }
    }
    let mode_header = if settings.translation_enabled {
        row()
            .w_full()
            .px(24.0)
            .pt(16.0)
            .pb(4.0)
            .gap(8.0)
            .center_y()
            .child(
                text(crate::i18n::t!("caption_display"))
                    .font(kit.ty.small)
                    .color(kit.c.text_muted),
            )
            .child(
                SegmentedControl::new(
                    &[
                        crate::i18n::t!("mode_original"),
                        crate::i18n::t!("mode_translated"),
                        crate::i18n::t!("mode_both"),
                    ],
                    Some(caption_mode_index(settings.caption_mode)),
                )
                .label(crate::i18n::t!("caption_display"))
                .fit()
                .on_pick(|s: &mut State, index, _| set_caption_mode(s, index))
                .build(kit),
            )
    } else {
        el()
    };

    col()
        .grow(1.0)
        .w_full()
        .min_h(0.0)
        .child(mode_header)
        .child(
            col()
                .key("captions")
                .grow(1.0)
                .w_full()
                .min_h(0.0)
                .pb(24.0)
                .scroll(ScrollSpec { stick_bottom: true })
                .clip_rounded(0.0)
                .child(captions)
                // Wrap last: `.child` after `scroll_bar` would land in the wrapper, not the viewport.
                .scroll_bar(kit),
        )
}

fn caption_mode_index(mode: CaptionMode) -> usize {
    match mode {
        CaptionMode::Original => 0,
        CaptionMode::Translated => 1,
        CaptionMode::Both => 2,
    }
}

fn caption_mode_from_index(index: usize) -> CaptionMode {
    match index {
        1 => CaptionMode::Translated,
        2 => CaptionMode::Both,
        _ => CaptionMode::Original,
    }
}

fn set_caption_mode(_s: &mut State, index: usize) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().caption_mode = caption_mode_from_index(index);
    shared.save_settings();
}

fn format_mmss(ms: u64) -> String {
    let seconds = ms / 1000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn translation_badge(status: TranslationStatus, kit: &Kit) -> Option<El> {
    let (label, variant) = match status {
        TranslationStatus::Pending => (crate::i18n::t!("badge_pending"), BadgeVariant::Neutral),
        TranslationStatus::Completed => (crate::i18n::t!("mode_translated"), BadgeVariant::Accent),
        TranslationStatus::Failed => (crate::i18n::t!("badge_failed"), BadgeVariant::Neutral),
        TranslationStatus::NotRequested => return None,
    };
    Some(Badge::new(label).variant(variant).build(kit))
}

struct CaptionContent<'a> {
    text: &'a str,
    translated: Option<&'a str>,
    status: TranslationStatus,
    mode: CaptionMode,
    italic: bool,
    start_ms: Option<u64>,
}

fn caption_line(
    content: CaptionContent<'_>,
    shared: &Shared,
    settings: &Settings,
    narrow: bool,
    kit: &Kit,
) -> El {
    let mut style = shared.caption_style(content.italic);
    if narrow {
        style.size = style.size.min(24.0);
    }
    let mut translated_style = style;
    translated_style.size = (style.size * 0.85).max(12.0);
    let original = text(content.text.to_owned())
        .wrap_anywhere()
        .shrink()
        .grow(1.0)
        .min_w(0.0)
        .font(style)
        .color(settings.text_color_value());
    let badge = translation_badge(content.status, kit);
    let stamp = content.start_ms.map(|ms| {
        text(format_mmss(ms))
            .font(kit.ty.mono)
            .color(kit.c.text_muted)
            .shrink()
    });
    let with_stamp = |inner: El| match stamp.clone() {
        Some(stamp) => row()
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .items_start()
            .child(stamp)
            .child(inner.grow(1.0).shrink().min_w(0.0)),
        None => inner,
    };
    if !settings.translation_enabled || content.mode == CaptionMode::Original {
        return with_stamp(
            row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .items_start()
                .child(original),
        )
        .px(24.0);
    }
    let line = match content.translated {
        Some(translated) if content.mode == CaptionMode::Both => {
            let mut muted = shared.caption_style(false);
            if narrow {
                muted.size = muted.size.min(24.0);
            }
            muted.size = (muted.size * 0.7).max(12.0);
            let mut block = col().grow(1.0).shrink().min_w(0.0).gap(4.0).child(
                text(content.text.to_owned())
                    .wrap_anywhere()
                    .shrink()
                    .grow(1.0)
                    .min_w(0.0)
                    .font(muted)
                    .color(kit.c.text_muted),
            );
            block = block.child(
                text(translated.to_owned())
                    .wrap_anywhere()
                    .shrink()
                    .grow(1.0)
                    .min_w(0.0)
                    .font(translated_style)
                    .color(settings.text_color_value()),
            );
            match badge {
                Some(badge) => row()
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .items_start()
                    .child(block)
                    .child(badge),
                None => row()
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .items_start()
                    .child(block),
            }
        }
        Some(translated) => {
            let translated_el = text(translated.to_owned())
                .wrap_anywhere()
                .shrink()
                .grow(1.0)
                .min_w(0.0)
                .font(translated_style)
                .color(settings.text_color_value());
            match badge {
                Some(badge) => row()
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .items_start()
                    .child(translated_el)
                    .child(badge),
                None => row()
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .items_start()
                    .child(translated_el),
            }
        }
        None => match badge {
            Some(badge) => row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .items_start()
                .child(original)
                .child(badge),
            None => row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .items_start()
                .child(original),
        },
    };
    with_stamp(line).px(24.0)
}

pub fn start_download(id: &str) {
    let shared = Shared::get();
    let Some(entry) = santhra_models::entry(id) else {
        return;
    };
    shared.download_cancel.store(false, Ordering::Relaxed);
    {
        *shared.download.lock().unwrap() = DownloadStatus::Running {
            id: id.to_owned(),
            file: String::new(),
            done: 0,
            total: entry.total_bytes(),
        };
    }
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
                let settings = shared.settings();
                let ok = model_ready(&settings);
                shared.model_ok.store(ok, Ordering::Relaxed);
                DownloadStatus::Done(entry.id.into())
            }
            Err(_err) if cancel.load(Ordering::Relaxed) => {
                DownloadStatus::Failed("cancelled".into())
            }
            Err(err) => DownloadStatus::Failed(format!("{err:#}")),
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
    *shared.snapshot.lock().unwrap() = CaptionSnapshot {
        partial: String::new(),
        partial_translation: None,
        finals: vec![
            CaptionLine {
                id: 1,
                text: "the first caption line".into(),
                start_ms: 0,
                end_ms: Some(1200),
                status: SegmentStatus::Final,
                confidence: None,
                translated_text: None,
                translation_status: TranslationStatus::NotRequested,
            },
            CaptionLine {
                id: 2,
                text: "AFTER EARLY NIGHTFALL THE YELLOW LAMPS WOULD LIGHT UP HERE AND THERE".into(),
                start_ms: 1200,
                end_ms: Some(4800),
                status: SegmentStatus::Final,
                confidence: None,
                translated_text: None,
                translation_status: TranslationStatus::NotRequested,
            },
        ],
    };
    *shared.font.lock().unwrap() = FontChoice {
        family: Some(leaked_family("DejaVu Serif")),
        size: 32.0,
    };
    shared.revision.fetch_add(1, Ordering::Relaxed);
}

pub fn scene_captions_translated(s: &mut State) {
    scene_captions(s);
    let shared = Shared::get();
    {
        let mut settings = shared.settings.lock().unwrap();
        settings.caption_mode = CaptionMode::Both;
        settings.translation_enabled = true;
    }
    let mut snapshot = shared.snapshot.lock().unwrap();
    snapshot.partial = "another caption line".into();
    snapshot.partial_translation = Some("baris caption lain".into());
    for (index, line) in snapshot.finals.iter_mut().enumerate() {
        line.translated_text = Some(if index == 0 {
            "mereka sudah mengonfirmasi….".into()
        } else {
            "SETELAH gelap awal, lampu kuning akan menyala di sini dan di sana".into()
        });
        line.translation_status = TranslationStatus::Completed;
    }
    shared.revision.fetch_add(1, Ordering::Relaxed);
}

/// Headless tooling scenes: one per section.
pub fn scene_recognition(s: &mut State) {
    s.section = Section::Recognition;
}

/// Headless tooling scene: automatic language detection enabled.
pub fn scene_recognition_auto(s: &mut State) {
    s.section = Section::Recognition;
    Shared::get().settings.lock().unwrap().detect_language = true;
}

/// Headless tooling scene: voice activity detection enabled.
pub fn scene_recognition_vad(s: &mut State) {
    s.section = Section::Recognition;
    Shared::get().settings.lock().unwrap().vad_enabled = true;
}

/// Headless tooling scene: Accurate recognition preset.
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

pub fn scene_about(s: &mut State) {
    s.section = Section::About;
}

pub fn scene_history(s: &mut State) {
    s.section = Section::History;
    s.history.dirty = true;
}

/// Headless tooling scene: open the Font dropdown.
pub fn scene_font_picker(s: &mut State) {
    s.section = Section::Appearance;
    let current = Shared::get().settings().font_family;
    s.font_combo.step(ComboboxEvent::Toggle {
        current: current.as_deref(),
    });
}

/// Headless tooling scene: open the Audio source dropdown.
pub fn scene_source_picker(s: &mut State) {
    s.section = Section::Recognition;
    let current = Shared::get().settings().target;
    s.source_combo.step(ComboboxEvent::Toggle {
        current: current.as_deref(),
    });
}

/// Headless tooling scene: open the Language dropdown.
pub fn scene_language_picker(s: &mut State) {
    s.section = Section::Recognition;
    let current = Shared::get().settings().language;
    s.language_combo.step(ComboboxEvent::Toggle {
        current: current.as_deref(),
    });
}

/// Headless tooling scene: open the Model dropdown.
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
}
