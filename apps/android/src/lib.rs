//! Santhra on Android: Modern Material 3 + Minimalist Professional Rune shell
//! over the shared Santhra core (`santhra-models`, `santhra-runtime`, `santhra-transcript`).

mod captions_view;
mod core;
mod history_view;
mod models_view;
mod overlay;
mod settings_view;
mod strings;
mod theme;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rune::{App, AppSpec, Cx, El, Latest, TextEdit, col, row};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, Kit, NavigationPage, NavigationStack,
    NavigationStackState, SheetConfig, SheetState, SwipeState, Toast, ToastRegion, root,
};
use strings::{Lang, t};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Screen {
    Captions,
    History,
    Models,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Main,
    SessionDetail(i64),
}

#[derive(Clone, PartialEq)]
pub(crate) enum CaptureState {
    Idle,
    Preparing,
    Starting,
    Recording,
    Stopping,
    Denied(String),
    Failed(String),
}

pub(crate) struct DownloadUi {
    pub id: String,
    pub progress: Arc<Mutex<f32>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HistoryState {
    NotLoaded,
    Loading,
    Loaded,
}

#[derive(Clone, Debug)]
pub(crate) enum ConfirmAction {
    DeleteModel { id: String, label: String },
    DeleteSession { id: i64, title: String },
}

#[derive(Clone, Debug)]
pub(crate) struct AppToast {
    pub id: u64,
    pub title: String,
    pub description: Option<String>,
    pub is_error: bool,
    pub expires_at: f64,
}

/// Background-relayed live session so captions continue updating Android's floating
/// overlay even while `MainActivity` is paused in the background (`RuneView.onPause`).
pub(crate) struct LiveSession {
    source_label: String,
    stop: Arc<AtomicBool>,
    inbox: Arc<Mutex<Vec<santhra_runtime::Message>>>,
}

impl LiveSession {
    fn spawn(session: santhra_runtime::Session) -> Self {
        let source_label = session.source_label().to_owned();
        let stop = Arc::new(AtomicBool::new(false));
        let inbox: Arc<Mutex<Vec<santhra_runtime::Message>>> = Arc::new(Mutex::new(Vec::new()));

        let stop_bg = stop.clone();
        let inbox_bg = inbox.clone();
        let _ = std::thread::Builder::new()
            .name("santhra-android-relay".into())
            .spawn(move || {
                let mut stop_sent = false;
                loop {
                    if !stop_sent
                        && (stop_bg.load(Ordering::Relaxed)
                            || REMOTE_STOP.swap(false, Ordering::Relaxed))
                    {
                        session.request_stop();
                        stop_sent = true;
                    }
                    let mut ended = false;
                    let mut got_any = false;
                    let mut latest_overlay: Option<(String, String, bool)> = None;
                    while let Some(msg) = session.try_recv() {
                        got_any = true;
                        match &msg {
                            santhra_runtime::Message::Captions(snapshot) => {
                                if OVERLAY_LIVE.load(Ordering::Relaxed) {
                                    let max_lines = OVERLAY_MAX_LINES.load(Ordering::Relaxed);
                                    latest_overlay = Some(overlay::format_overlay_buffer(
                                        &snapshot.finals,
                                        &snapshot.partial,
                                        snapshot.partial_translation.as_deref(),
                                        max_lines.max(12),
                                    ));
                                }
                            }
                            santhra_runtime::Message::Stopped { .. }
                            | santhra_runtime::Message::Failed(_) => {
                                ended = true;
                            }
                            santhra_runtime::Message::TranslationUnavailable(_) => {}
                            _ => {}
                        }
                        {
                            let mut queue = inbox_bg.lock().unwrap();
                            if matches!(msg, santhra_runtime::Message::Captions(_)) {
                                // Keep only the latest snapshot so long background sessions stay O(1).
                                queue.retain(|m| {
                                    !matches!(m, santhra_runtime::Message::Captions(_))
                                });
                            }
                            queue.push(msg);
                        }
                    }
                    if let Some((primary, secondary, is_partial)) = latest_overlay {
                        overlay::update_text(&primary, &secondary, is_partial);
                    }
                    if got_any {
                        wake_ui();
                    }
                    if ended {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(35));
                }
            });

        Self {
            source_label,
            stop,
            inbox,
        }
    }

    pub(crate) fn source_label(&self) -> &str {
        &self.source_label
    }

    pub(crate) fn request_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    fn drain(&self) -> Vec<santhra_runtime::Message> {
        std::mem::take(&mut *self.inbox.lock().unwrap())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct OpenSession {
    pub session: santhra_transcript::TranscriptSession,
    pub segments: Vec<santhra_transcript::TranscriptSegment>,
    pub full_text: String,
}

impl OpenSession {
    pub(crate) fn new(
        session: santhra_transcript::TranscriptSession,
        segments: Vec<santhra_transcript::TranscriptSegment>,
    ) -> Self {
        let full_text = segments
            .iter()
            .map(|seg| match &seg.translated_text {
                Some(tr) if !tr.is_empty() => format!("{}\n{}", seg.source_text, tr),
                _ => seg.source_text.clone(),
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        Self {
            session,
            segments,
            full_text,
        }
    }
}

pub(crate) struct State {
    pub screen: Screen,
    pub nav: NavigationStackState<Route>,
    pub settings: core::AndroidSettings,
    pub capture: CaptureState,
    pub session: Option<LiveSession>,
    pub session_started_at: Option<f64>,
    pub last_elapsed_secs: Option<u64>,
    pub clock: f64,
    pub system_dark: bool,
    pub overlay_permission: bool,
    pub overlay_visible: bool,
    pub pending_overlay_show: bool,
    pub starting: Latest<anyhow::Result<santhra_runtime::Session>>,
    pub partial: String,
    pub partial_translation: Option<String>,
    pub finals: Vec<santhra_transcript::CaptionLine>,
    pub cached_finals_text: String,
    pub captions_region: rune::RetainedRegion,
    pub copy_region: rune::RetainedRegion,
    pub active_model_installed: bool,
    pub translation_model_installed: bool,
    pub models: Vec<core::ModelRow>,
    pub device_mem: core::DeviceMemory,
    pub downloading: Option<DownloadUi>,
    pub download_latest: Latest<anyhow::Result<()>>,
    pub delete_latest: Latest<anyhow::Result<()>>,
    pub history: Vec<santhra_transcript::TranscriptSession>,
    pub history_state: HistoryState,
    pub history_latest: Latest<anyhow::Result<Vec<santhra_transcript::TranscriptSession>>>,
    pub history_swipe: SwipeState<i64>,
    pub last_history_query: Option<String>,
    pub search_open: bool,
    pub search_query: TextEdit,
    pub open_session: Option<OpenSession>,
    pub detail_latest: Latest<
        anyhow::Result<(
            santhra_transcript::TranscriptSession,
            Vec<santhra_transcript::TranscriptSegment>,
        )>,
    >,
    pub delete_session_latest: Latest<anyhow::Result<i64>>,
    pub export_target: Option<(i64, String)>,
    pub export_latest: Latest<anyhow::Result<std::path::PathBuf>>,
    pub quick_sheet: SheetState,
    pub export_sheet: SheetState,
    pub confirm_dialog: Option<ConfirmAction>,
    pub toasts: Vec<AppToast>,
    pub next_toast_id: u64,
    pub diagnostics_open: bool,
    pub checks: Vec<core::Check>,
    pub engine: Latest<anyhow::Result<String>>,
    pub engine_out: Option<(bool, String)>,
    pub busy: bool,
}

impl Default for State {
    fn default() -> Self {
        let settings = core::AndroidSettings::load();
        OVERLAY_MAX_LINES.store(settings.overlay_max_lines.clamp(1, 5), Ordering::Relaxed);
        let active_model_installed = core::active_model_installed(&settings);
        let translation_model_installed = core::translation_model_installed(&settings);
        let models = core::model_rows(&settings);
        let device_mem = core::device_memory();
        let overlay_permission = overlay::has_permission();
        Self {
            screen: Screen::Captions,
            nav: NavigationStackState::new(Route::Main),
            settings,
            capture: CaptureState::Idle,
            session: None,
            session_started_at: None,
            last_elapsed_secs: None,
            clock: 0.0,
            system_dark: true,
            overlay_permission,
            overlay_visible: false,
            pending_overlay_show: false,
            starting: Latest::default(),
            partial: String::new(),
            partial_translation: None,
            finals: Vec::new(),
            cached_finals_text: String::new(),
            captions_region: rune::RetainedRegion::new(),
            copy_region: rune::RetainedRegion::new(),
            active_model_installed,
            translation_model_installed,
            models,
            device_mem,
            downloading: None,
            download_latest: Latest::default(),
            delete_latest: Latest::default(),
            history: Vec::new(),
            history_state: HistoryState::NotLoaded,
            history_latest: Latest::default(),
            history_swipe: SwipeState::default(),
            last_history_query: None,
            search_open: false,
            search_query: TextEdit::new(""),
            open_session: None,
            detail_latest: Latest::default(),
            delete_session_latest: Latest::default(),
            export_target: None,
            export_latest: Latest::default(),
            quick_sheet: SheetState::with_config(SheetConfig::default().medium_fraction(0.60)),
            export_sheet: SheetState::with_config(SheetConfig::default().medium_fraction(0.62)),
            confirm_dialog: None,
            toasts: Vec::new(),
            next_toast_id: 1,
            diagnostics_open: false,
            checks: core::report(),
            engine: Latest::default(),
            engine_out: None,
            busy: false,
        }
    }
}

impl State {
    pub(crate) fn refresh_model_presence(&mut self) {
        self.active_model_installed = core::active_model_installed(&self.settings);
        self.translation_model_installed = core::translation_model_installed(&self.settings);
    }

    pub(crate) fn refresh_finals_text(&mut self) {
        self.cached_finals_text.clear();
        for (idx, line) in self.finals.iter().enumerate() {
            if idx > 0 {
                self.cached_finals_text.push_str("\n\n");
            }
            self.cached_finals_text.push_str(&line.text);
            if let Some(tr) = &line.translated_text
                && !tr.is_empty()
            {
                self.cached_finals_text.push('\n');
                self.cached_finals_text.push_str(tr);
            }
        }
    }

    pub(crate) fn select_screen(&mut self, screen: Screen) {
        self.screen = screen;
        if self.nav.can_pop() {
            let _ = self.nav.pop_to_root();
        }
        if screen == Screen::History && self.history_state == HistoryState::NotLoaded {
            self.reload_history();
        }
        if screen == Screen::Models {
            self.models = core::model_rows(&self.settings);
            self.device_mem = core::device_memory();
            self.refresh_model_presence();
        }
    }

    pub(crate) fn set_language(&mut self, code: &str) {
        self.settings.set_language(code);
        let l = lang(self);
        if let Err(err) = self.settings.save() {
            self.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
        }
        self.models = core::model_rows(&self.settings);
        self.refresh_model_presence();
    }

    pub(crate) fn set_target_language(&mut self, code: &str) {
        self.settings.set_target_language(code);
        let l = lang(self);
        if let Err(err) = self.settings.save() {
            self.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
        }
        self.models = core::model_rows(&self.settings);
        self.refresh_model_presence();
    }

    pub(crate) fn reload_history(&mut self) {
        self.history_state = HistoryState::Loading;
        let query = self.search_query.text.clone();
        self.last_history_query = Some(query.trim().to_owned());
        self.history_latest
            .request(query, |q: String| core::search_history(&q));
    }

    pub(crate) fn open_session_detail(&mut self, id: i64) {
        self.open_session = None;
        let _ = self.nav.push_at(Route::SessionDetail(id), self.clock);
        self.detail_latest.request(id, core::load_session);
    }

    pub(crate) fn push_toast(&mut self, title: &str, description: Option<String>, is_error: bool) {
        let id = self.next_toast_id;
        self.next_toast_id = self.next_toast_id.saturating_add(1);
        let ttl = if is_error { 5.5 } else { 3.5 };
        self.toasts.push(AppToast {
            id,
            title: title.to_owned(),
            description,
            is_error,
            expires_at: self.clock + ttl,
        });
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    pub(crate) fn dismiss_toast(&mut self, id: u64) {
        self.toasts.retain(|t| t.id != id);
    }

    pub(crate) fn elapsed_secs(&self) -> u64 {
        self.session_started_at
            .map(|start| (self.clock - start).max(0.0) as u64)
            .unwrap_or(0)
    }

    pub(crate) fn live_transcript_text(&self) -> String {
        if self.partial.is_empty() {
            return self.cached_finals_text.clone();
        }
        let mut out = self.cached_finals_text.clone();
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&self.partial);
        if let Some(tr) = &self.partial_translation
            && !tr.is_empty()
        {
            out.push('\n');
            out.push_str(tr);
        }
        out
    }

    pub(crate) fn resolved_dark(&self) -> bool {
        theme::resolve_dark(self.settings.ui_theme, self.system_dark)
    }

    pub(crate) fn overlay_style(&self) -> overlay::OverlayStyle {
        let l = lang(self);
        overlay::OverlayStyle {
            font_size_sp: self.settings.caption_font_size.clamp(14.0, 32.0),
            max_lines: self.settings.overlay_max_lines.clamp(1, 5),
            opacity: self.settings.overlay_opacity.clamp(0.40, 0.95),
            touch_through: self.settings.overlay_touch_through,
            dark: self.resolved_dark(),
            style_mode: self.settings.overlay_style.as_jni_int(),
            highlight_color_rgb: self.settings.overlay_highlight_rgb(),
            waiting_text: t(l, "overlay_waiting_captions").to_owned(),
        }
    }

    pub(crate) fn sync_overlay_style(&self) {
        OVERLAY_MAX_LINES.store(
            self.settings.overlay_max_lines.clamp(1, 5),
            Ordering::Relaxed,
        );
        overlay::sync_style(&self.overlay_style());
        if self.overlay_visible {
            let (p, s, is_partial) = overlay::format_overlay_buffer(
                &self.finals,
                &self.partial,
                self.partial_translation.as_deref(),
                self.settings.overlay_max_lines.max(12),
            );
            overlay::update_text(&p, &s, is_partial);
        }
    }

    pub(crate) fn request_overlay_permission(&mut self) {
        self.pending_overlay_show = true;
        let l = lang(self);
        if let Err(err) = overlay::request_permission() {
            self.pending_overlay_show = false;
            self.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
        }
    }

    pub(crate) fn show_overlay_if_permitted(&mut self, notify: bool) {
        self.overlay_permission = overlay::has_permission();
        if !self.overlay_permission {
            self.request_overlay_permission();
            return;
        }
        OVERLAY_MAX_LINES.store(
            self.settings.overlay_max_lines.clamp(1, 5),
            Ordering::Relaxed,
        );
        let style = self.overlay_style();
        let l = lang(self);
        match overlay::show(&style) {
            Ok(()) => {
                self.overlay_visible = true;
                self.pending_overlay_show = false;
                OVERLAY_LIVE.store(true, Ordering::Relaxed);
                let (p, s, is_partial) = overlay::format_overlay_buffer(
                    &self.finals,
                    &self.partial,
                    self.partial_translation.as_deref(),
                    self.settings.overlay_max_lines.max(12),
                );
                overlay::update_text(&p, &s, is_partial);
                if notify {
                    self.push_toast(t(l, "overlay_shown"), None, false);
                }
            }
            Err(err) => {
                self.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
            }
        }
    }

    pub(crate) fn hide_overlay(&mut self, notify: bool) {
        self.overlay_visible = false;
        self.pending_overlay_show = false;
        OVERLAY_LIVE.store(false, Ordering::Relaxed);
        overlay::hide();
        if notify {
            let l = lang(self);
            self.push_toast(t(l, "overlay_hidden"), None, false);
        }
    }

    pub(crate) fn toggle_overlay(&mut self) {
        if self.overlay_visible {
            self.hide_overlay(true);
        } else {
            self.show_overlay_if_permitted(true);
        }
    }
}

pub(crate) fn lang(s: &State) -> Lang {
    Lang::from_code(&s.settings.language)
}

pub(crate) fn format_mmss(total_secs: u64) -> String {
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins:02}:{secs:02}")
}

pub(crate) fn format_session_date(created_at_ms: i64) -> String {
    if created_at_ms <= 0 {
        return "—".to_owned();
    }
    let secs = (created_at_ms / 1000) as u64;
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let hours = rem / 3_600;
    let mins = (rem % 3_600) / 60;
    // Civil date from Unix epoch days (Howard Hinnant's algorithm, no chrono dep needed).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    let month = match m {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        _ => "Dec",
    };
    format!("{d:02} {month} {y}, {hours:02}:{mins:02}")
}

static UI_WAKER: OnceLock<Mutex<Option<rune::Waker>>> = OnceLock::new();
static CAPTURE_STATE: OnceLock<Mutex<Option<(i32, String)>>> = OnceLock::new();
static OVERLAY_PERMISSION_EVENT: OnceLock<Mutex<Option<bool>>> = OnceLock::new();
static OVERLAY_ACTION_EVENTS: OnceLock<Mutex<Vec<i32>>> = OnceLock::new();
static OVERLAY_LIVE: AtomicBool = AtomicBool::new(false);
static OVERLAY_MAX_LINES: AtomicUsize = AtomicUsize::new(2);
static REMOTE_STOP: AtomicBool = AtomicBool::new(false);
static REMOTE_START_PREPARING: AtomicBool = AtomicBool::new(false);
static DESTROYED: AtomicBool = AtomicBool::new(false);

fn wake_ui() {
    if let Some(slot) = UI_WAKER.get()
        && let Some(waker) = slot.lock().unwrap().clone()
    {
        waker();
    }
}

fn take_capture_state() -> Option<(i32, String)> {
    CAPTURE_STATE.get()?.lock().unwrap().take()
}

fn take_overlay_permission_event() -> Option<bool> {
    OVERLAY_PERMISSION_EVENT.get()?.lock().unwrap().take()
}

fn drain_overlay_action_events() -> Vec<i32> {
    let Some(slot) = OVERLAY_ACTION_EVENTS.get() else {
        return Vec::new();
    };
    std::mem::take(&mut *slot.lock().unwrap())
}

fn setup(s: &mut State, waker: rune::Waker) {
    let slot = UI_WAKER.get_or_init(|| Mutex::new(None));
    *slot.lock().unwrap() = Some(waker.clone());
    s.engine.set_waker(waker.clone());
    s.starting.set_waker(waker.clone());
    s.download_latest.set_waker(waker.clone());
    s.delete_latest.set_waker(waker.clone());
    s.history_latest.set_waker(waker.clone());
    s.detail_latest.set_waker(waker.clone());
    s.delete_session_latest.set_waker(waker.clone());
    s.export_latest.set_waker(waker);
    overlay::sync_style(&s.overlay_style());
    overlay::sync_notification(false);
}

/// Drains session messages, capture callbacks, navigation timers, toasts, and background results.
fn poll(s: &mut State, now: f64, tx: &mut rune::Tx) -> bool {
    let mut changed = false;
    s.clock = now;

    if s.nav.poll(now) {
        changed = true;
    }

    let prev_toasts = s.toasts.len();
    s.toasts.retain(|t| t.expires_at > now);
    if s.toasts.len() != prev_toasts {
        changed = true;
    }

    if DESTROYED.swap(false, Ordering::Relaxed) {
        if let Some(session) = &s.session {
            session.request_stop();
        }
        s.hide_overlay(false);
        changed = true;
    }

    if REMOTE_START_PREPARING.swap(false, Ordering::Relaxed)
        && matches!(
            s.capture,
            CaptureState::Idle | CaptureState::Denied(_) | CaptureState::Failed(_)
        )
    {
        s.capture = CaptureState::Preparing;
        changed = true;
    }

    if s.session.is_none() {
        REMOTE_STOP.store(false, Ordering::Relaxed);
    }

    if let Some(granted) = take_overlay_permission_event() {
        let was_granted = s.overlay_permission;
        s.overlay_permission = granted;
        if granted && s.pending_overlay_show {
            s.show_overlay_if_permitted(true);
        } else if granted && !was_granted {
            let l = lang(s);
            s.push_toast(t(l, "overlay_permission_granted"), None, false);
        } else if !granted && s.overlay_visible {
            s.hide_overlay(false);
        }
        overlay::sync_style(&s.overlay_style());
        changed = true;
    }

    for event in drain_overlay_action_events() {
        match event {
            1 => {
                // Closed directly from the floating overlay card or notification.
                s.overlay_visible = false;
                OVERLAY_LIVE.store(false, Ordering::Relaxed);
                changed = true;
            }
            2 => {
                // Locked (touch-through enabled) from the floating overlay card or notification.
                s.settings.overlay_touch_through = true;
                let _ = s.settings.save();
                s.sync_overlay_style();
                changed = true;
            }
            3 => {
                // Unlocked (touch-through disabled) from the notification action.
                s.settings.overlay_touch_through = false;
                let _ = s.settings.save();
                s.sync_overlay_style();
                changed = true;
            }
            4 => {
                // Shown from the notification action while in the background.
                s.overlay_visible = true;
                OVERLAY_LIVE.store(true, Ordering::Relaxed);
                let (p, sec, is_partial) = overlay::format_overlay_buffer(
                    &s.finals,
                    &s.partial,
                    s.partial_translation.as_deref(),
                    s.settings.overlay_max_lines.max(12),
                );
                overlay::update_text(&p, &sec, is_partial);
                changed = true;
            }
            _ => {}
        }
    }

    if let Some((code, reason)) = take_capture_state() {
        match code {
            2 if s.capture == CaptureState::Preparing && s.session.is_none() => {
                s.capture = CaptureState::Starting;
                let settings = s.settings.clone();
                s.starting
                    .request(settings, |set| core::start_session(&set));
                changed = true;
            }
            3 => {
                s.capture = CaptureState::Denied(reason);
                changed = true;
            }
            4 | 5 => {
                s.capture = CaptureState::Failed(reason);
                changed = true;
            }
            _ => {}
        }
    }

    if let Some(result) = s.starting.take() {
        s.capture = match result {
            Ok(session) => {
                s.session = Some(LiveSession::spawn(session));
                s.session_started_at = Some(now);
                if s.settings.overlay_enabled && s.overlay_permission && !s.overlay_visible {
                    s.show_overlay_if_permitted(false);
                }
                overlay::sync_notification(true);
                CaptureState::Recording
            }
            Err(err) => CaptureState::Failed(format!("{err:#}")),
        };
        changed = true;
    }

    if let Some(result) = s.engine.take() {
        s.busy = false;
        s.engine_out = Some(match result {
            Ok(value) => (true, value),
            Err(err) => (false, format!("{err:#}")),
        });
        changed = true;
    }

    if let Some(result) = s.download_latest.take() {
        s.downloading = None;
        let l = lang(s);
        match result {
            Ok(()) => s.push_toast(t(l, "model_downloaded"), None, false),
            Err(err) => s.push_toast(t(l, "error"), Some(format!("{err:#}")), true),
        }
        s.models = core::model_rows(&s.settings);
        s.device_mem = core::device_memory();
        s.refresh_model_presence();
        changed = true;
    }

    if let Some(result) = s.delete_latest.take() {
        let l = lang(s);
        match result {
            Ok(()) => s.push_toast(t(l, "model_deleted"), None, false),
            Err(err) => s.push_toast(t(l, "error"), Some(format!("{err:#}")), true),
        }
        s.models = core::model_rows(&s.settings);
        s.device_mem = core::device_memory();
        s.refresh_model_presence();
        changed = true;
    }

    if s.screen == Screen::History && s.history_state == HistoryState::NotLoaded {
        s.reload_history();
        changed = true;
    }

    if let Some(result) = s.history_latest.take() {
        s.history_state = HistoryState::Loaded;
        let l = lang(s);
        match result {
            Ok(sessions) => s.history = sessions,
            Err(err) => s.push_toast(t(l, "error"), Some(format!("{err:#}")), true),
        }
        changed = true;
    }

    if let Some(result) = s.detail_latest.take() {
        let l = lang(s);
        match result {
            Ok((session, segments)) => {
                s.open_session = Some(OpenSession::new(session, segments));
            }
            Err(err) => {
                let _ = s.nav.pop_at(now);
                s.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
            }
        }
        changed = true;
    }

    if let Some(result) = s.delete_session_latest.take() {
        let l = lang(s);
        match result {
            Ok(deleted_id) => {
                s.history.retain(|sess| sess.id != deleted_id);
                if s.open_session
                    .as_ref()
                    .is_some_and(|o| o.session.id == deleted_id)
                {
                    s.open_session = None;
                    let _ = s.nav.pop_to_root_at(now);
                }
                s.push_toast(t(l, "session_deleted"), None, false);
            }
            Err(err) => s.push_toast(t(l, "error"), Some(format!("{err:#}")), true),
        }
        changed = true;
    }

    if let Some(result) = s.export_latest.take() {
        let l = lang(s);
        match result {
            Ok(path) => {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| path.display().to_string());
                s.push_toast(t(l, "exported_to"), Some(name), false);
            }
            Err(err) => s.push_toast(t(l, "error"), Some(format!("{err:#}")), true),
        }
        changed = true;
    }

    let mut caption_changed = false;
    let mut finals_changed = false;
    let mut partial_presence_changed = false;
    let messages: Vec<santhra_runtime::Message> = s
        .session
        .as_ref()
        .map(LiveSession::drain)
        .unwrap_or_default();
    for message in messages {
        match message {
            santhra_runtime::Message::Captions(snapshot) => {
                let prev_partial_empty = s.partial.is_empty();
                let new_partial_empty = snapshot.partial.is_empty();
                let this_finals_changed = s.finals != snapshot.finals;
                let this_partial_changed = s.partial != snapshot.partial
                    || s.partial_translation != snapshot.partial_translation;
                if this_finals_changed {
                    s.finals = snapshot.finals;
                    s.refresh_finals_text();
                    finals_changed = true;
                    caption_changed = true;
                }
                if this_partial_changed {
                    s.partial = snapshot.partial;
                    s.partial_translation = snapshot.partial_translation;
                    if prev_partial_empty != new_partial_empty {
                        partial_presence_changed = true;
                    }
                    caption_changed = true;
                }
            }
            santhra_runtime::Message::Language { code, .. } => {
                changed = true;
                if let Some(code) = code {
                    s.push_toast(&code, None, false);
                }
            }
            santhra_runtime::Message::Stopped { .. } => {
                changed = true;
                s.session = None;
                s.session_started_at = None;
                s.last_elapsed_secs = None;
                s.capture = CaptureState::Idle;
                s.partial.clear();
                s.partial_translation = None;
                s.finals.clear();
                s.refresh_finals_text();
                if s.overlay_visible {
                    overlay::update_text("", "", false);
                }
                overlay::sync_notification(false);
                if s.history_state == HistoryState::Loaded {
                    s.history_state = HistoryState::NotLoaded;
                    s.last_history_query = None;
                }
            }
            santhra_runtime::Message::Failed(err) => {
                changed = true;
                s.session = None;
                s.session_started_at = None;
                s.last_elapsed_secs = None;
                s.capture = CaptureState::Failed(err);
                if s.overlay_visible {
                    overlay::update_text("", "", false);
                }
                overlay::sync_notification(false);
            }
            santhra_runtime::Message::Fallback { label } => {
                changed = true;
                s.push_toast(&label, None, false);
            }
            santhra_runtime::Message::TranslationUnavailable(reason) => {
                changed = true;
                s.push_toast(&reason, None, true);
            }
        }
    }

    if caption_changed {
        tx.follow_edge();
    }

    let recording = s.session.is_some();
    let busy = recording
        || s.downloading.is_some()
        || matches!(s.capture, CaptureState::Preparing | CaptureState::Starting)
        || s.nav.is_transitioning();
    if busy {
        tx.wake_after(Duration::from_millis(if recording { 200 } else { 120 }));
    } else if !s.toasts.is_empty() {
        tx.wake_after(Duration::from_millis(350));
    }

    let elapsed = s.elapsed_secs();
    let timer_changed = s.last_elapsed_secs != Some(elapsed);
    if caption_changed
        && !finals_changed
        && !partial_presence_changed
        && !changed
        && !timer_changed
        && s.screen == Screen::Captions
        && !s.nav.can_pop()
        && s.captions_region.is_mounted()
        && !s.partial.is_empty()
    {
        tx.retained_only(s.captions_region.token());
        if s.copy_region.is_mounted() {
            tx.invalidate_region(s.copy_region.token());
        }
        return true;
    }

    let any_changed = changed || caption_changed;
    if any_changed {
        s.last_elapsed_secs = Some(elapsed);
        tx.instant();
    }
    any_changed
}

fn confirm_dialog(s: &State, kit: &Kit, overlays: &mut Vec<El>) {
    let Some(action) = s.confirm_dialog.clone() else {
        return;
    };
    let l = lang(s);
    let (title, desc) = match &action {
        ConfirmAction::DeleteModel { label, .. } => (
            t(l, "confirm_delete_model_title").to_owned(),
            format!("{label} — {}", t(l, "confirm_delete_model_desc")),
        ),
        ConfirmAction::DeleteSession { title, .. } => (
            t(l, "confirm_delete_session_title").to_owned(),
            format!("{title} — {}", t(l, "confirm_delete_session_desc")),
        ),
    };

    let footer = row()
        .w_full()
        .gap(8.0)
        .child(
            Button::new(t(l, "cancel"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Large)
                .on_press(|s: &mut State| s.confirm_dialog = None)
                .build(kit)
                .key("confirm-cancel")
                .grow(1.0),
        )
        .child(
            Button::new(t(l, "delete"))
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Large)
                .on_press(move |s: &mut State| {
                    s.confirm_dialog = None;
                    match &action {
                        ConfirmAction::DeleteModel { id, .. } => {
                            let id = id.clone();
                            s.delete_latest.request(id, |id| core::delete_model(&id));
                        }
                        ConfirmAction::DeleteSession { id, .. } => {
                            let id = *id;
                            s.delete_session_latest.request(id, move |id| {
                                core::delete_session(id)?;
                                Ok(id)
                            });
                        }
                    }
                })
                .build(kit)
                .key("confirm-delete")
                .grow(1.0),
        );

    Dialog::new("confirm-dialog", title)
        .open(true)
        .description(desc)
        .width(328.0)
        .fit()
        .on_close(|s: &mut State| s.confirm_dialog = None)
        .footer(footer)
        .build(kit, overlays);
}

fn build_toasts(s: &State, safe_bottom: f32, kit: &Kit, overlays: &mut Vec<El>) {
    if s.toasts.is_empty() {
        return;
    }
    let mut region = ToastRegion::new()
        .pin(
            Some(16.0),
            None,
            Some(16.0),
            Some(theme::BOTTOM_NAV_HEIGHT + safe_bottom + 16.0),
        )
        .gap(8.0);
    for item in &s.toasts {
        let id = item.id;
        let mut toast = Toast::new(format!("toast-{id}"), item.title.clone())
            .width(358.0)
            .wrap_title(true)
            .role(if item.is_error { "alert" } else { "status" })
            .on_close(move |s: &mut State| s.dismiss_toast(id));
        if let Some(desc) = &item.description {
            toast = toast.description(desc.clone());
        }
        region = region.toast(toast.build(kit));
    }
    overlays.push(region.build(kit));
}

fn on_memory_warning(s: &mut State, _tx: &mut rune::Tx) -> bool {
    if s.screen != Screen::History && !s.nav.can_pop() && !s.history.is_empty() {
        s.history.clear();
        s.history.shrink_to_fit();
        s.history_state = HistoryState::NotLoaded;
        s.last_history_query = None;
        s.open_session = None;
    }
    if s.session.is_none() {
        s.finals.shrink_to_fit();
        s.partial.shrink_to_fit();
        s.cached_finals_text.shrink_to_fit();
    }
    if s.screen != Screen::Settings || !s.diagnostics_open {
        s.checks.shrink_to_fit();
    }
    false
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = theme::resolve_dark(s.settings.ui_theme, cx.system_dark());
    let kit = theme::kit(dark);
    let [safe_top, safe_right, safe_bottom_raw, safe_left] = cx.safe_area();
    let safe_bottom = safe_bottom_raw.max(cx.keyboard_inset());
    let safe_area = [safe_top, safe_right, safe_bottom, safe_left];
    let l = lang(s);
    let recording = matches!(s.capture, CaptureState::Recording);

    let stack = NavigationStack::new("android-nav", &s.nav)
        .with_cx(cx)
        .pad_bottom_safe_area(false)
        .default_back_label(t(l, "back"))
        .bind(|s: &mut State| &mut s.nav)
        .on_pop(|s: &mut State, popped: &Route, _| {
            if matches!(popped, Route::SessionDetail(_)) {
                s.open_session = None;
            }
        })
        .page(|route| match route {
            Route::Main => {
                let main_tab_body = match s.screen {
                    Screen::Captions => captions_view::captions_screen(s, safe_area, dark, kit),
                    Screen::History => history_view::history_screen(s, cx, safe_area, dark, kit),
                    Screen::Models => models_view::models_screen(s, safe_area, dark, kit),
                    Screen::Settings => settings_view::settings_screen(s, safe_area, dark, kit),
                };
                let bottom_nav =
                    theme::bottom_nav_bar(s.screen, recording, safe_area, l, dark, kit);
                let main_shell = col()
                    .key("main-shell")
                    .w_full()
                    .h_full()
                    .fill(kit.c.page)
                    .child(main_tab_body)
                    .child(bottom_nav);
                NavigationPage::new("main", "", main_shell)
                    .hide_bar(true)
                    .background(kit.c.page)
            }
            Route::SessionDetail(id) => history_view::session_detail_page(s, *id, dark, kit),
        })
        .build(kit);

    let mut overlays = Vec::new();
    captions_view::quick_display_sheet(s, cx, dark, kit, &mut overlays);
    history_view::export_sheet(s, cx, dark, kit, &mut overlays);
    confirm_dialog(s, kit, &mut overlays);
    build_toasts(s, safe_bottom, kit, &mut overlays);

    root(stack, overlays)
}

pub fn start() {
    let initial_theme = core::AndroidSettings::load().ui_theme;
    App::new(AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        fonts: theme::FONTS,
        families: theme::FAMILIES,
        ..AppSpec::new("Santhra", (390.0, 844.0), State::default, view)
    })
    .color_scheme(initial_theme.to_color_scheme())
    .virtual_row_cold_budget(1 << 20, 512)
    .on_memory_warning(on_memory_warning)
    .run();
}

rune::android_main!(start);

/// Called by `MainActivity` after the library loads, before `super.onCreate`.
///
/// # Safety
/// `Java_com_sankity_santhra_MainActivity_initCore` is a JNI entry point; ART passes
/// valid references and the shell always calls it on the main thread after load.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
#[allow(improper_ctypes_definitions)]
pub extern "system" fn Java_com_sankity_santhra_MainActivity_initCore<'local>(
    mut unowned_env: jni::EnvUnowned<'local>,
    this: jni::objects::JObject<'local>,
    files_dir: jni::objects::JString<'local>,
    cache_dir: jni::objects::JString<'local>,
) {
    use jni::errors::ThrowRuntimeExAndDefault;
    use jni::jni_str;
    use jni::strings::JNIString;

    unowned_env
        .with_env(|env| -> jni::errors::Result<()> {
            let files = files_dir.mutf8_chars(env)?.to_string();
            let cache = cache_dir.mutf8_chars(env)?.to_string();
            if let Err(err) = bind(env, &this, &files, &cache) {
                let _ = env.throw_new(
                    jni_str!("java/lang/RuntimeException"),
                    JNIString::from(format!("initCore failed: {err:#}")),
                );
            }
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>();
}

#[cfg(target_os = "android")]
fn bind(
    env: &mut jni::Env,
    activity: &jni::objects::JObject,
    files: &str,
    cache: &str,
) -> anyhow::Result<()> {
    use jni::jni_str;

    core::init(files.as_ref(), cache.as_ref())?;
    let activity_class = env.find_class(jni_str!("com/sankity/santhra/MainActivity"))?;
    let audio_loader = activity_class.get_class_loader(env)?;
    let overlay_loader = activity_class.get_class_loader(env)?;
    santhra_runtime::audio::init_host(env, audio_loader, activity)?;
    overlay::init_host(env, overlay_loader, activity)
}

/// Called from `MainActivity.onDestroy`.
///
/// # Safety
/// JNI entry point; ART passes valid references.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
#[allow(improper_ctypes_definitions)]
pub extern "system" fn Java_com_sankity_santhra_MainActivity_nativeActivityDestroyed<'local>(
    mut unowned_env: jni::EnvUnowned<'local>,
    this: jni::objects::JObject<'local>,
    is_finishing: jni::sys::jboolean,
) {
    use jni::errors::ThrowRuntimeExAndDefault;

    unowned_env
        .with_env(|env| -> jni::errors::Result<()> {
            santhra_runtime::audio::clear_host_activity(env, &this);
            overlay::clear_host_activity(env, &this);
            if is_finishing {
                DESTROYED.store(true, Ordering::Relaxed);
                wake_ui();
            }
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>();
}

/// Called by `SystemAudio` whenever the capture state changes.
///
/// # Safety
/// JNI entry point; ART passes valid references.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
#[allow(improper_ctypes_definitions)]
pub extern "system" fn Java_com_sankity_santhra_audio_SystemAudio_nativeCaptureState<'local>(
    mut unowned_env: jni::EnvUnowned<'local>,
    _class: jni::objects::JObject<'local>,
    state: jni::sys::jint,
    reason: jni::objects::JString<'local>,
) {
    use jni::errors::ThrowRuntimeExAndDefault;

    unowned_env
        .with_env(|env| -> jni::errors::Result<()> {
            let reason = reason
                .mutf8_chars(env)
                .map(|chars| chars.to_string())
                .unwrap_or_default();
            let slot = CAPTURE_STATE.get_or_init(|| Mutex::new(None));
            *slot.lock().unwrap() = Some((state, reason));
            wake_ui();
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>();
}

/// Called by `CaptionOverlay` whenever `SYSTEM_ALERT_WINDOW` permission status is synced.
///
/// # Safety
/// JNI entry point; ART passes valid references.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
#[allow(improper_ctypes_definitions)]
pub extern "system" fn Java_com_sankity_santhra_overlay_CaptionOverlay_nativeOverlayPermission<
    'local,
>(
    mut unowned_env: jni::EnvUnowned<'local>,
    _class: jni::objects::JObject<'local>,
    granted: jni::sys::jboolean,
) {
    use jni::errors::ThrowRuntimeExAndDefault;

    unowned_env
        .with_env(|_| -> jni::errors::Result<()> {
            let slot = OVERLAY_PERMISSION_EVENT.get_or_init(|| Mutex::new(None));
            *slot.lock().unwrap() = Some(granted);
            wake_ui();
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>();
}

/// Called by `CaptionOverlay` when the user taps Close, Lock, or toggles overlay from notification.
///
/// # Safety
/// JNI entry point; ART passes valid references.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
#[allow(improper_ctypes_definitions)]
pub extern "system" fn Java_com_sankity_santhra_overlay_CaptionOverlay_nativeOverlayEvent<
    'local,
>(
    mut unowned_env: jni::EnvUnowned<'local>,
    _class: jni::objects::JObject<'local>,
    event: jni::sys::jint,
) {
    use jni::errors::ThrowRuntimeExAndDefault;

    unowned_env
        .with_env(|_| -> jni::errors::Result<()> {
            let slot = OVERLAY_ACTION_EVENTS.get_or_init(|| Mutex::new(Vec::new()));
            slot.lock().unwrap().push(event);
            wake_ui();
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>();
}

/// Called by `ControlNotification` / `MainActivity` for Start/Stop listening notification controls.
///
/// # Safety
/// JNI entry point; ART passes valid references.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
#[allow(improper_ctypes_definitions)]
pub extern "system" fn Java_com_sankity_santhra_overlay_ControlNotification_nativeControlAction<
    'local,
>(
    mut unowned_env: jni::EnvUnowned<'local>,
    _class: jni::objects::JObject<'local>,
    action: jni::sys::jint,
) {
    use jni::errors::ThrowRuntimeExAndDefault;

    unowned_env
        .with_env(|_| -> jni::errors::Result<()> {
            match action {
                1 => REMOTE_STOP.store(true, Ordering::Relaxed),
                2 => REMOTE_START_PREPARING.store(true, Ordering::Relaxed),
                _ => {}
            }
            wake_ui();
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime, TouchPhase};

    fn render(state: State, dark: bool) -> Runtime<State> {
        let mut rt = Runtime::new(state, view, (390.0, 844.0), Env::new(dark, 3.0));
        rt.set_touch_controls(true);
        rt.set_safe_area([48.0, 0.0, 34.0, 0.0]);
        rt.frame(0.0);
        rt
    }

    #[test]
    fn captions_screen_renders_fab_nav_and_touch_targets() {
        let rt = render(State::default(), true);
        let elements = rt.elements();
        let fab = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("start-stop"))
            .expect("start-stop FAB present");
        assert!(
            fab.rect[3] >= 48.0,
            "Android touch target must be >= 48dp, got {}",
            fab.rect[3]
        );
        assert!(rt.find("top-app-bar").is_some());
        assert!(rt.find("captions-overlay-btn").is_some());
        assert!(rt.find("bottom-nav-bar").is_some());
        assert!(rt.find("captions-scroll").is_some());
        assert!(rt.find("tab-captions").is_some());
        assert!(rt.find("tab-history").is_some());
        assert!(rt.find("tab-models").is_some());
        assert!(rt.find("tab-settings").is_some());

        let tab = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("tab-models"))
            .expect("tab-models present");
        assert!(
            tab.rect[3] >= 48.0,
            "Bottom nav tab touch target must be >= 48dp, got {}",
            tab.rect[3]
        );
    }

    #[test]
    fn quick_display_sheet_opens_and_renders() {
        let mut s = State::default();
        let _ = s.quick_sheet.open();
        let rt = render(s, false);
        assert!(rt.find("quick-timestamps").is_some());
        assert!(rt.find("quick-translation").is_some());
    }

    #[test]
    fn models_and_settings_screens_render_in_light_and_dark() {
        let rt = render(
            State {
                screen: Screen::Models,
                ..State::default()
            },
            true,
        );
        assert!(rt.find("models-scroll").is_some());
        assert!(rt.find("models-lang-toggle").is_some());

        let rt = render(
            State {
                screen: Screen::Settings,
                diagnostics_open: true,
                ..State::default()
            },
            false,
        );
        assert!(rt.find("settings-scroll").is_some());
        assert!(rt.find("set-theme").is_some());
        assert!(rt.find("set-overlay-auto").is_some());
        assert!(rt.find("set-overlay-touch-through").is_some());
        assert!(rt.find("set-overlay-lines").is_some());
        assert!(rt.find("set-language").is_some());
        assert!(rt.find("run-engine-test").is_some());
    }

    #[test]
    fn history_detail_push_and_export_sheet() {
        let session = santhra_transcript::TranscriptSession {
            id: 42,
            title: "Product sync".into(),
            created_at_ms: 1_730_000_000_000,
            updated_at_ms: 1_730_000_120_000,
            ended_at_ms: Some(1_730_000_120_000),
            source_language: Some("en".into()),
            target_language: Some("id".into()),
            model_id: "zipformer-en-20m".into(),
            source_id: "system".into(),
            notes: String::new(),
        };
        let segment = santhra_transcript::TranscriptSegment {
            id: 1,
            session_id: 42,
            source_text: "Welcome to Santhra on Android.".into(),
            translated_text: Some("Selamat datang di Santhra di Android.".into()),
            source_language: Some("en".into()),
            target_language: Some("id".into()),
            start_ms: 3_000,
            end_ms: Some(6_000),
            speaker_id: None,
            status: santhra_transcript::SegmentStatus::Final,
            confidence: None,
            translation_status: santhra_transcript::TranslationStatus::Completed,
            updated_at_ms: 1_730_000_006_000,
            revision: 1,
        };
        let mut s = State {
            screen: Screen::History,
            history_state: HistoryState::Loaded,
            open_session: Some(OpenSession::new(session, vec![segment])),
            export_target: Some((42, "Product sync".into())),
            ..State::default()
        };
        let _ = s.nav.push_at(Route::SessionDetail(42), 0.0);
        s.nav.settle();
        let _ = s.export_sheet.open();

        let rt = render(s, true);
        assert!(rt.find("detail-scroll").is_some());
        assert!(rt.find("hist-export").is_some());
        assert!(rt.find("export-fmt-txt").is_some());
        assert!(rt.find("export-fmt-srt").is_some());
    }

    #[test]
    fn touch_scroll_on_models_does_not_panic() {
        let mut rt = render(
            State {
                screen: Screen::Models,
                ..State::default()
            },
            true,
        );
        rt.touch(1, TouchPhase::Started, 195.0, 500.0, 0.0);
        for i in 1..=5 {
            rt.touch(
                1,
                TouchPhase::Moved,
                195.0,
                500.0 - 28.0 * i as f32,
                i as f64 * 0.01,
            );
        }
        rt.touch(1, TouchPhase::Ended, 195.0, 360.0, 0.06);
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
    }

    #[test]
    fn manifest_declares_capture_host() {
        let manifest = include_str!("../AndroidManifest.xml");
        assert!(manifest.contains(r#"package="com.sankity.santhra""#));
        assert!(manifest.contains(r#"android:minSdkVersion="29""#));
        assert!(manifest.contains(r#"android:name="com.sankity.santhra.MainActivity""#));
        assert!(manifest.contains(r#"android:value="santhra_android""#));
        assert!(manifest.contains("Theme.DeviceDefault.NoActionBar"));
        assert!(manifest.contains("android.permission.RECORD_AUDIO"));
        assert!(manifest.contains("android.permission.FOREGROUND_SERVICE_MEDIA_PROJECTION"));
        assert!(manifest.contains("android.permission.SYSTEM_ALERT_WINDOW"));
        assert!(manifest.contains(r#"android:launchMode="singleTop""#));
        assert!(manifest.contains("com.sankity.santhra.audio.CaptureService"));
        assert!(manifest.contains("com.sankity.santhra.overlay.ControlActionReceiver"));
        assert!(manifest.contains(r#"android:foregroundServiceType="mediaProjection""#));
    }

    #[test]
    #[ignore]
    fn generate_visual_qa_snapshots() {
        let out_dir = std::env::var("SANTHRA_ANDROID_SNAP_DIR")
            .unwrap_or_else(|_| "/tmp/santhra-android-snaps".to_owned());
        std::fs::create_dir_all(&out_dir).expect("create snap dir");

        let snap = |name: &str, theme: &str, make_state: fn() -> State| {
            let path = format!("{out_dir}/{name}.png");
            App::new(AppSpec {
                fonts: theme::FONTS,
                families: theme::FAMILIES,
                ..AppSpec::new("Santhra", (390.0, 844.0), make_state, view)
            })
            .args([
                "--snap".to_owned(),
                path,
                "--size".to_owned(),
                "390x844".to_owned(),
                "--scale".to_owned(),
                "2".to_owned(),
                "--theme".to_owned(),
                theme.to_owned(),
            ])
            .try_run()
            .unwrap_or_else(|e| panic!("snap {name} failed: {e}"));
        };

        snap("android-captions-idle-dark", "dark", State::default);

        snap("android-captions-live-dark", "dark", || {
            let mut s = State {
                capture: CaptureState::Recording,
                clock: 145.0,
                session_started_at: Some(20.0),
                finals: vec![
                    santhra_transcript::CaptionLine {
                        id: 1,
                        text: "Welcome everyone to today's design review for Santhra on Android."
                            .into(),
                        translated_text: Some(
                            "Selamat datang semuanya di tinjauan desain Santhra untuk Android."
                                .into(),
                        ),
                        start_ms: 4_000,
                        end_ms: Some(9_000),
                        status: santhra_transcript::SegmentStatus::Final,
                        confidence: None,
                        translation_status: santhra_transcript::TranslationStatus::Completed,
                    },
                    santhra_transcript::CaptionLine {
                        id: 2,
                        text: "On-device speech recognition keeps latency low and audio private."
                            .into(),
                        translated_text: Some(
                            "Pengenalan suara lokal menjaga latensi rendah dan privasi audio."
                                .into(),
                        ),
                        start_ms: 11_000,
                        end_ms: Some(16_000),
                        status: santhra_transcript::SegmentStatus::Final,
                        confidence: None,
                        translation_status: santhra_transcript::TranslationStatus::Completed,
                    },
                ],
                partial: "Let's check the new Material 3 bottom navigation and sheets…".into(),
                partial_translation: Some(
                    "Mari periksa navigasi bawah Material 3 dan bottom sheet baru…".into(),
                ),
                ..State::default()
            };
            s.settings.translation_enabled = true;
            s.refresh_finals_text();
            s
        });

        snap("android-captions-sheet-light", "light", || {
            let mut s = State::default();
            s.settings.ui_theme = core::UiTheme::Light;
            let _ = s.quick_sheet.open();
            s
        });

        snap("android-history-list-dark", "dark", || {
            let mut s = State {
                screen: Screen::History,
                history_state: HistoryState::Loaded,
                search_open: true,
                history: vec![
                    santhra_transcript::TranscriptSession {
                        id: 1,
                        title: "Weekly Product Standup".into(),
                        created_at_ms: 1_733_900_000_000,
                        updated_at_ms: 1_733_901_200_000,
                        ended_at_ms: Some(1_733_901_200_000),
                        source_language: Some("en".into()),
                        target_language: Some("id".into()),
                        model_id: "zipformer-en-20m".into(),
                        source_id: "system".into(),
                        notes: String::new(),
                    },
                    santhra_transcript::TranscriptSession {
                        id: 2,
                        title: "Podcast — Local AI on Phones".into(),
                        created_at_ms: 1_733_810_000_000,
                        updated_at_ms: 1_733_812_700_000,
                        ended_at_ms: Some(1_733_812_700_000),
                        source_language: Some("en".into()),
                        target_language: None,
                        model_id: "whisper-small-en".into(),
                        source_id: "system".into(),
                        notes: String::new(),
                    },
                ],
                ..State::default()
            };
            s.push_toast("Transcript exported", Some("santhra-1.srt".into()), false);
            s
        });

        snap("android-history-detail-dark", "dark", || {
            let session = santhra_transcript::TranscriptSession {
                id: 1,
                title: "Weekly Product Standup".into(),
                created_at_ms: 1_733_900_000_000,
                updated_at_ms: 1_733_901_200_000,
                ended_at_ms: Some(1_733_901_200_000),
                source_language: Some("en".into()),
                target_language: Some("id".into()),
                model_id: "zipformer-en-20m".into(),
                source_id: "system".into(),
                notes: String::new(),
            };
            let segments = vec![
                santhra_transcript::TranscriptSegment {
                    id: 1,
                    session_id: 1,
                    source_text: "Good morning team, let's walk through the Android release."
                        .into(),
                    translated_text: Some(
                        "Selamat pagi tim, mari kita bahas rilis Android.".into(),
                    ),
                    source_language: Some("en".into()),
                    target_language: Some("id".into()),
                    start_ms: 2_000,
                    end_ms: Some(6_000),
                    speaker_id: None,
                    status: santhra_transcript::SegmentStatus::Final,
                    confidence: None,
                    translation_status: santhra_transcript::TranslationStatus::Completed,
                    updated_at_ms: 1_733_900_006_000,
                    revision: 1,
                },
                santhra_transcript::TranscriptSegment {
                    id: 2,
                    session_id: 1,
                    source_text: "All 4 tabs now scroll smoothly with Material 3 ergonomics."
                        .into(),
                    translated_text: None,
                    source_language: Some("en".into()),
                    target_language: None,
                    start_ms: 8_000,
                    end_ms: Some(13_000),
                    speaker_id: None,
                    status: santhra_transcript::SegmentStatus::Final,
                    confidence: None,
                    translation_status: santhra_transcript::TranslationStatus::NotRequested,
                    updated_at_ms: 1_733_900_013_000,
                    revision: 1,
                },
            ];
            let mut s = State {
                screen: Screen::History,
                history_state: HistoryState::Loaded,
                open_session: Some(OpenSession::new(session, segments)),
                export_target: Some((1, "Weekly Product Standup".into())),
                ..State::default()
            };
            let _ = s.nav.push_at(Route::SessionDetail(1), 0.0);
            s.nav.settle();
            let _ = s.export_sheet.open();
            s
        });

        snap("android-models-dark", "dark", || {
            let mut s = State {
                screen: Screen::Models,
                ..State::default()
            };
            if let Some(target) = s
                .models
                .iter()
                .find(|m| !m.installed)
                .or_else(|| s.models.last())
            {
                s.downloading = Some(DownloadUi {
                    id: target.id.to_owned(),
                    progress: Arc::new(Mutex::new(0.64)),
                });
            }
            s
        });

        snap("android-settings-dark", "dark", || State {
            screen: Screen::Settings,
            diagnostics_open: true,
            ..State::default()
        });

        snap("android-settings-light", "light", || {
            let mut s = State {
                screen: Screen::Settings,
                ..State::default()
            };
            s.settings.ui_theme = core::UiTheme::Light;
            s
        });
    }

    #[test]
    fn live_transcript_text_uses_cached_finals_and_partial() {
        let mut s = State::default();
        assert_eq!(s.live_transcript_text(), "");
        s.finals = vec![
            santhra_transcript::CaptionLine {
                id: 1,
                text: "Hello world".into(),
                translated_text: Some("Halo dunia".into()),
                start_ms: 0,
                end_ms: Some(1_000),
                status: santhra_transcript::SegmentStatus::Final,
                confidence: None,
                translation_status: santhra_transcript::TranslationStatus::Completed,
            },
            santhra_transcript::CaptionLine {
                id: 2,
                text: "Second line".into(),
                translated_text: Some(String::new()),
                start_ms: 1_000,
                end_ms: Some(2_000),
                status: santhra_transcript::SegmentStatus::Final,
                confidence: None,
                translation_status: santhra_transcript::TranslationStatus::NotRequested,
            },
        ];
        s.refresh_finals_text();
        assert_eq!(
            s.live_transcript_text(),
            "Hello world\nHalo dunia\n\nSecond line"
        );

        s.partial = "Typing".into();
        s.partial_translation = Some("Mengetik".into());
        assert_eq!(
            s.live_transcript_text(),
            "Hello world\nHalo dunia\n\nSecond line\n\nTyping\nMengetik"
        );

        s.finals.clear();
        s.partial.clear();
        s.partial_translation = None;
        s.refresh_finals_text();
        assert_eq!(s.live_transcript_text(), "");
    }

    #[test]
    fn captions_screen_renders_retained_partial_and_memoized_finals() {
        let mut s = State {
            capture: CaptureState::Recording,
            clock: 10.0,
            session_started_at: Some(2.0),
            finals: vec![santhra_transcript::CaptionLine {
                id: 1,
                text: "Final line".into(),
                translated_text: Some("Baris akhir".into()),
                start_ms: 1_000,
                end_ms: Some(3_000),
                status: santhra_transcript::SegmentStatus::Final,
                confidence: None,
                translation_status: santhra_transcript::TranslationStatus::Completed,
            }],
            partial: "Streaming words".into(),
            ..State::default()
        };
        s.refresh_finals_text();
        let rt = render(s, true);
        assert!(rt.find("captions-scroll").is_some());
        assert!(rt.find("caption-lines").is_some());
        assert!(rt.find("caption-partial").is_some());
        assert!(rt.find("captions-copy").is_some());
    }

    #[test]
    fn history_list_virtual_rows_renders_swipe_rows() {
        let s = State {
            screen: Screen::History,
            history_state: HistoryState::Loaded,
            history: vec![santhra_transcript::TranscriptSession {
                id: 7,
                title: "Standup".into(),
                created_at_ms: 1_733_900_000_000,
                updated_at_ms: 1_733_900_060_000,
                ended_at_ms: Some(1_733_900_060_000),
                source_language: Some("en".into()),
                target_language: None,
                model_id: "zipformer-en-20m".into(),
                source_id: "system".into(),
                notes: String::new(),
            }],
            ..State::default()
        };
        let rt = render(s, true);
        assert!(rt.find("history-scroll").is_some());
        assert!(rt.find("history-list").is_some());
        assert!(rt.find("sess-7").is_some());
    }

    #[test]
    fn download_wake_throttles_per_percent_and_forces_completion() {
        use std::sync::atomic::AtomicU32;
        let last = AtomicU32::new(u32::MAX);
        assert!(core::should_wake_download(&last, 0.001, false));
        assert!(!core::should_wake_download(&last, 0.009, false));
        assert!(core::should_wake_download(&last, 0.012, false));
        assert!(!core::should_wake_download(&last, 0.019, false));
        assert!(core::should_wake_download(&last, 0.019, true));
    }

    #[test]
    fn memory_warning_drops_offscreen_history() {
        let mut s = State {
            screen: Screen::Captions,
            history_state: HistoryState::Loaded,
            last_history_query: Some("test".into()),
            history: vec![santhra_transcript::TranscriptSession {
                id: 1,
                title: "Cached".into(),
                created_at_ms: 0,
                updated_at_ms: 0,
                ended_at_ms: None,
                source_language: None,
                target_language: None,
                model_id: "m".into(),
                source_id: "system".into(),
                notes: String::new(),
            }],
            ..State::default()
        };
        let mut tx = rune::Tx::default();
        assert!(!on_memory_warning(&mut s, &mut tx));
        assert!(s.history.is_empty());
        assert_eq!(s.history_state, HistoryState::NotLoaded);
        assert!(s.last_history_query.is_none());
    }

    #[test]
    fn refresh_model_presence_updates_cached_booleans() {
        let mut s = State::default();
        s.settings.model_id = "nonexistent-model-id".into();
        s.refresh_model_presence();
        assert!(!s.active_model_installed);
    }
}
