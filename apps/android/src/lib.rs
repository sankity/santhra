//! Santhra on Android: a thin Rune shell over the same core the desktop app uses.
//!
//! 6.2 adds playback capture (consent + mediaProjection foreground service on
//! the Kotlin side, `Session` on this side), live captions, model management,
//! history/export and on-device translation. The 6.1 diagnostics live under
//! Settings.

mod core;
mod strings;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rune::tok::{self, type_};
use rune::{App, AppSpec, Cx, El, Latest, col, el, row, text};
use strings::{Lang, t};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Captions,
    Models,
    History,
    Settings,
}

#[derive(Clone, PartialEq)]
enum CaptureState {
    Idle,
    Preparing,
    Starting,
    Recording,
    Stopping,
    Denied(String),
    Failed(String),
}

struct DownloadUi {
    id: String,
    progress: Arc<Mutex<f32>>,
}

#[derive(Clone, Copy, PartialEq)]
enum HistoryState {
    NotLoaded,
    Loading,
    Loaded,
}

struct State {
    screen: Screen,
    settings: core::AndroidSettings,
    capture: CaptureState,
    session: Option<santhra_runtime::Session>,
    starting: Latest<anyhow::Result<santhra_runtime::Session>>,
    partial: String,
    partial_translation: Option<String>,
    finals: Vec<santhra_transcript::CaptionLine>,
    status: Option<String>,
    models: Vec<core::ModelRow>,
    downloading: Option<DownloadUi>,
    download_latest: Latest<anyhow::Result<()>>,
    delete_latest: Latest<anyhow::Result<()>>,
    history: Vec<santhra_transcript::TranscriptSession>,
    history_state: HistoryState,
    history_latest: Latest<anyhow::Result<Vec<santhra_transcript::TranscriptSession>>>,
    open_session: Option<(
        santhra_transcript::TranscriptSession,
        Vec<santhra_transcript::TranscriptSegment>,
        santhra_transcript::ExportFormat,
    )>,
    detail_latest: Latest<
        anyhow::Result<(
            santhra_transcript::TranscriptSession,
            Vec<santhra_transcript::TranscriptSegment>,
        )>,
    >,
    export_latest: Latest<anyhow::Result<std::path::PathBuf>>,
    checks: Vec<core::Check>,
    engine: Latest<anyhow::Result<String>>,
    engine_out: Option<String>,
    busy: bool,
}

impl Default for State {
    fn default() -> Self {
        let settings = core::AndroidSettings::load();
        let models = core::model_rows(&settings);
        Self {
            screen: Screen::Captions,
            settings,
            capture: CaptureState::Idle,
            session: None,
            starting: Latest::default(),
            partial: String::new(),
            partial_translation: None,
            finals: Vec::new(),
            status: None,
            models,
            downloading: None,
            download_latest: Latest::default(),
            delete_latest: Latest::default(),
            history: Vec::new(),
            history_state: HistoryState::NotLoaded,
            history_latest: Latest::default(),
            open_session: None,
            detail_latest: Latest::default(),
            export_latest: Latest::default(),
            checks: core::report(),
            engine: Latest::default(),
            engine_out: None,
            busy: false,
        }
    }
}

static UI_WAKER: OnceLock<Mutex<Option<rune::Waker>>> = OnceLock::new();
static CAPTURE_STATE: OnceLock<Mutex<Option<(i32, String)>>> = OnceLock::new();
static DESTROYED: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "android")]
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

fn setup(s: &mut State, waker: rune::Waker) {
    let slot = UI_WAKER.get_or_init(|| Mutex::new(None));
    *slot.lock().unwrap() = Some(waker.clone());
    s.engine.set_waker(waker.clone());
    s.starting.set_waker(waker.clone());
    s.download_latest.set_waker(waker.clone());
    s.delete_latest.set_waker(waker.clone());
    s.history_latest.set_waker(waker.clone());
    s.detail_latest.set_waker(waker.clone());
    s.export_latest.set_waker(waker);
}

/// Drains session messages, capture callbacks and background results. While a
/// session or download is active it reschedules itself via `wake_after`.
fn poll(s: &mut State, _: f64, tx: &mut rune::Tx) -> bool {
    let mut changed = false;

    if DESTROYED.swap(false, Ordering::Relaxed)
        && let Some(session) = &s.session
    {
        session.request_stop();
        changed = true;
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
                s.session = Some(session);
                CaptureState::Recording
            }
            Err(err) => CaptureState::Failed(format!("{err:#}")),
        };
        changed = true;
    }

    if let Some(result) = s.engine.take() {
        s.busy = false;
        s.engine_out = Some(match result {
            Ok(value) => value,
            Err(err) => format!("error: {err:#}"),
        });
        changed = true;
    }

    if let Some(result) = s.download_latest.take() {
        s.downloading = None;
        if let Err(err) = result {
            s.status = Some(format!("error: {err:#}"));
        }
        s.models = core::model_rows(&s.settings);
        changed = true;
    }

    if let Some(result) = s.delete_latest.take() {
        if let Err(err) = result {
            s.status = Some(format!("error: {err:#}"));
        }
        s.models = core::model_rows(&s.settings);
        changed = true;
    }

    if s.screen == Screen::History && s.history_state == HistoryState::NotLoaded {
        s.history_state = HistoryState::Loading;
        s.history_latest.request((), |()| core::load_history());
        changed = true;
    }

    if let Some(result) = s.history_latest.take() {
        s.history_state = HistoryState::Loaded;
        match result {
            Ok(sessions) => s.history = sessions,
            Err(err) => s.status = Some(format!("error: {err:#}")),
        }
        changed = true;
    }

    if let Some(result) = s.detail_latest.take() {
        match result {
            Ok((session, segments)) => {
                s.open_session = Some((session, segments, santhra_transcript::ExportFormat::Txt));
            }
            Err(err) => s.status = Some(format!("error: {err:#}")),
        }
        changed = true;
    }

    if let Some(result) = s.export_latest.take() {
        s.status = Some(match result {
            Ok(path) => path.display().to_string(),
            Err(err) => format!("error: {err:#}"),
        });
        changed = true;
    }

    let messages: Vec<santhra_runtime::Message> = s
        .session
        .as_ref()
        .map(|session| {
            let mut messages = Vec::new();
            while let Some(message) = session.try_recv() {
                messages.push(message);
            }
            messages
        })
        .unwrap_or_default();
    for message in messages {
        changed = true;
        match message {
            santhra_runtime::Message::Captions(snapshot) => {
                s.partial = snapshot.partial;
                s.partial_translation = snapshot.partial_translation;
                s.finals = snapshot.finals;
            }
            santhra_runtime::Message::Language { code, .. } => {
                if let Some(code) = code {
                    s.status = Some(code);
                }
            }
            santhra_runtime::Message::Stopped { .. } => {
                s.session = None;
                s.capture = CaptureState::Idle;
                s.partial.clear();
                s.partial_translation = None;
                s.finals.clear();
            }
            santhra_runtime::Message::Failed(err) => {
                s.session = None;
                s.capture = CaptureState::Failed(err);
            }
            santhra_runtime::Message::Fallback { label } => {
                s.status = Some(label);
            }
        }
    }

    let busy = s.session.is_some()
        || s.downloading.is_some()
        || matches!(s.capture, CaptureState::Preparing | CaptureState::Starting);
    if busy {
        tx.wake_after(Duration::from_millis(120));
    }
    if changed {
        tx.instant();
    }
    changed
}

fn lang(s: &State) -> Lang {
    Lang::from_code(&s.settings.language)
}

fn screen_captions(s: &State, theme: &tok::Theme) -> El {
    let lang = lang(s);
    let (status_text, button_label) = match &s.capture {
        CaptureState::Idle => (t(lang, "idle").to_owned(), t(lang, "start").to_owned()),
        CaptureState::Preparing => (
            t(lang, "preparing").to_owned(),
            t(lang, "preparing").to_owned(),
        ),
        CaptureState::Starting => (t(lang, "running").to_owned(), t(lang, "running").to_owned()),
        CaptureState::Recording => (
            s.session
                .as_ref()
                .map(|session| format!("{} · {}", t(lang, "recording"), session.source_label()))
                .unwrap_or_else(|| t(lang, "recording").to_owned()),
            t(lang, "stop").to_owned(),
        ),
        CaptureState::Stopping => (t(lang, "running").to_owned(), t(lang, "running").to_owned()),
        CaptureState::Denied(reason) | CaptureState::Failed(reason) => {
            (reason.clone(), t(lang, "start").to_owned())
        }
    };

    let button = el()
        .key("start-stop")
        .role("button")
        .label(button_label.clone())
        .focusable(true)
        .padding(12.0)
        .radius(10.0)
        .fill(theme.card)
        .on_press(|s: &mut State| match s.capture {
            CaptureState::Idle | CaptureState::Denied(_) | CaptureState::Failed(_) => {
                s.capture = CaptureState::Preparing;
                s.status = None;
                if let Err(err) = core::prepare_capture() {
                    s.capture = CaptureState::Failed(format!("{err:#}"));
                }
            }
            CaptureState::Recording | CaptureState::Starting => {
                if let Some(session) = &s.session {
                    session.request_stop();
                }
                s.capture = CaptureState::Stopping;
            }
            _ => {}
        })
        .child(text(button_label).font(type_::LABEL).color(theme.text));

    let mut content = vec![
        text(t(lang, "captions"))
            .font(type_::TITLE)
            .color(theme.text),
        text(status_text)
            .font(type_::BODY)
            .color(theme.text_secondary)
            .wrap_anywhere(),
        button,
    ];

    let start = s.finals.len().saturating_sub(8);
    for line in &s.finals[start..] {
        content.push(
            text(line.text.clone())
                .font(type_::BODY)
                .color(theme.text)
                .wrap_anywhere(),
        );
        if let Some(translated) = &line.translated_text {
            content.push(
                text(translated.clone())
                    .font(type_::BODY)
                    .color(theme.text_secondary)
                    .wrap_anywhere(),
            );
        }
    }

    // The live partial stays pinned below the finals, like a running caption line.
    if !s.partial.is_empty() {
        content.push(
            text(s.partial.clone())
                .font(type_::BODY)
                .color(theme.text)
                .wrap_anywhere(),
        );
    }
    if let Some(translation) = &s.partial_translation {
        content.push(
            text(translation.clone())
                .font(type_::BODY)
                .color(theme.text_secondary)
                .wrap_anywhere(),
        );
    }

    col().w_full().gap(10.0).children(content)
}

fn screen_models(s: &State, theme: &tok::Theme) -> El {
    let lang = lang(s);
    let mut content = vec![text(t(lang, "models")).font(type_::TITLE).color(theme.text)];

    for model in &s.models {
        let is_current = model.id == s.settings.model_id;
        let state = if model.installed {
            t(lang, "installed")
        } else {
            t(lang, "not_installed")
        };
        let mut info = format!(
            "{} · {} MB · RAM {} MB · {state}",
            model.label,
            model.bytes / 1_000_000,
            model.ram_mb
        );
        if is_current {
            info = format!("{info} · {}", t(lang, "current"));
        }
        if !model.fits && !is_current {
            info = format!("{info} · {}", t(lang, "too_large"));
        }
        let mut row_items = vec![
            text(info)
                .font(type_::BODY)
                .color(theme.text_secondary)
                .grow(1.0)
                .wrap_anywhere(),
        ];

        let downloading_this = s
            .downloading
            .as_ref()
            .is_some_and(|download| download.id == model.id);
        if let Some(download) = s.downloading.as_ref().filter(|_| downloading_this) {
            let pct = (*download.progress.lock().unwrap() * 100.0) as u32;
            row_items.push(text(format!("{pct}%")).font(type_::LABEL).color(theme.text));
        } else if model.installed {
            if model.category == "asr" && !is_current {
                let id = model.id.to_owned();
                row_items.push(
                    el().key(format!("use-{}", model.id))
                        .role("button")
                        .label(t(lang, "use"))
                        .focusable(true)
                        .padding(8.0)
                        .radius(8.0)
                        .fill(theme.card)
                        .on_press(move |s: &mut State| {
                            s.settings.model_id = id.clone();
                            if let Err(err) = s.settings.save() {
                                s.status = Some(format!("error: {err:#}"));
                            }
                        })
                        .child(text(t(lang, "use")).font(type_::LABEL).color(theme.text)),
                );
            }
            let id = model.id.to_owned();
            row_items.push(
                el().key(format!("del-{}", model.id))
                    .role("button")
                    .label(t(lang, "delete"))
                    .focusable(true)
                    .padding(8.0)
                    .radius(8.0)
                    .fill(theme.card)
                    .on_press(move |s: &mut State| {
                        let id = id.clone();
                        s.delete_latest.request(id, |id| core::delete_model(&id));
                    })
                    .child(text(t(lang, "delete")).font(type_::LABEL).color(theme.text)),
            );
        } else {
            let id = model.id.to_owned();
            let category = model.category.to_owned();
            row_items.push(
                el().key(format!("dl-{}", model.id))
                    .role("button")
                    .label(t(lang, "download"))
                    .focusable(true)
                    .padding(8.0)
                    .radius(8.0)
                    .fill(theme.card)
                    .on_press(move |s: &mut State| {
                        let progress = Arc::new(Mutex::new(0.0f32));
                        s.downloading = Some(DownloadUi {
                            id: id.clone(),
                            progress: progress.clone(),
                        });
                        let input = (id.clone(), category.clone(), progress);
                        s.download_latest
                            .request(input, |(id, category, progress)| {
                                core::download_model(&id, progress)?;
                                if category == "asr" {
                                    core::download_model(
                                        santhra_models::VAD_MODEL_ID,
                                        Arc::new(Mutex::new(0.0)),
                                    )?;
                                }
                                Ok(())
                            });
                    })
                    .child(
                        text(t(lang, "download"))
                            .font(type_::LABEL)
                            .color(theme.text),
                    ),
            );
        }

        content.push(row().w_full().gap(8.0).children(row_items));
    }

    col().w_full().gap(10.0).children(content)
}

fn screen_history(s: &State, theme: &tok::Theme) -> El {
    let lang = lang(s);
    let mut content = vec![
        text(t(lang, "history"))
            .font(type_::TITLE)
            .color(theme.text),
    ];

    if let Some((session, segments, format)) = &s.open_session {
        let id = session.id;
        let format = *format;
        let next_format = match format {
            santhra_transcript::ExportFormat::Txt => santhra_transcript::ExportFormat::Markdown,
            santhra_transcript::ExportFormat::Markdown => santhra_transcript::ExportFormat::Json,
            santhra_transcript::ExportFormat::Json => santhra_transcript::ExportFormat::Srt,
            santhra_transcript::ExportFormat::Srt => santhra_transcript::ExportFormat::Vtt,
            santhra_transcript::ExportFormat::Vtt => santhra_transcript::ExportFormat::Txt,
        };
        content.push(
            el().key("hist-back")
                .role("button")
                .label(t(lang, "back"))
                .focusable(true)
                .padding(10.0)
                .radius(10.0)
                .fill(theme.card)
                .on_press(|s: &mut State| s.open_session = None)
                .child(text(t(lang, "back")).font(type_::LABEL).color(theme.text)),
        );
        content.push(
            text(session.title.clone())
                .font(type_::LABEL)
                .color(theme.text)
                .wrap_anywhere(),
        );
        content.push(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    el().key("hist-format")
                        .role("button")
                        .label(format.extension())
                        .focusable(true)
                        .padding(10.0)
                        .radius(10.0)
                        .fill(theme.card)
                        .on_press(move |s: &mut State| {
                            if let Some(open) = &mut s.open_session {
                                open.2 = next_format;
                            }
                        })
                        .child(
                            text(format.extension().to_uppercase())
                                .font(type_::LABEL)
                                .color(theme.text),
                        ),
                )
                .child(
                    el().key("hist-export")
                        .role("button")
                        .label(t(lang, "export"))
                        .focusable(true)
                        .padding(10.0)
                        .radius(10.0)
                        .fill(theme.card)
                        .on_press(move |s: &mut State| {
                            s.export_latest.request((id, format), |(id, format)| {
                                core::export_session(id, format)
                            });
                        })
                        .child(text(t(lang, "export")).font(type_::LABEL).color(theme.text)),
                ),
        );
        for segment in segments.iter().take(30) {
            content.push(
                text(segment.source_text.clone())
                    .font(type_::BODY)
                    .color(theme.text)
                    .wrap_anywhere(),
            );
        }
        return col().w_full().gap(10.0).children(content);
    }

    if s.history.is_empty() && s.history_state == HistoryState::Loaded {
        content.push(
            text(t(lang, "no_sessions"))
                .font(type_::BODY)
                .color(theme.text_secondary),
        );
    }
    for session in &s.history {
        let id = session.id;
        let label = format!("{} · {}", session.title, session.model_id);
        content.push(
            el().key(format!("sess-{id}"))
                .role("button")
                .label(label.clone())
                .focusable(true)
                .padding(10.0)
                .radius(10.0)
                .fill(theme.card)
                .on_press(move |s: &mut State| {
                    s.detail_latest.request(id, core::load_session);
                })
                .child(
                    text(label)
                        .font(type_::BODY)
                        .color(theme.text)
                        .wrap_anywhere(),
                ),
        );
    }

    col().w_full().gap(10.0).children(content)
}

fn toggle_row(
    s: &State,
    theme: &tok::Theme,
    label: &str,
    key: &str,
    on: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let lang = lang(s);
    row()
        .w_full()
        .gap(8.0)
        .child(
            text(label.to_owned())
                .font(type_::BODY)
                .color(theme.text)
                .grow(1.0)
                .wrap_anywhere(),
        )
        .child(
            el().key(key.to_owned())
                .role("button")
                .label(label.to_owned())
                .focusable(true)
                .padding(8.0)
                .radius(8.0)
                .fill(theme.card)
                .on_press(on_press)
                .child(
                    text(if on { t(lang, "on") } else { t(lang, "off") })
                        .font(type_::LABEL)
                        .color(theme.text),
                ),
        )
}

fn screen_settings(s: &State, theme: &tok::Theme) -> El {
    let lang = lang(s);
    let mut content = vec![
        text(t(lang, "settings"))
            .font(type_::TITLE)
            .color(theme.text),
    ];

    content.push(
        row()
            .w_full()
            .gap(8.0)
            .child(
                text(t(lang, "language"))
                    .font(type_::BODY)
                    .color(theme.text)
                    .grow(1.0),
            )
            .child(
                el().key("set-language")
                    .role("button")
                    .label(t(lang, "language"))
                    .focusable(true)
                    .padding(8.0)
                    .radius(8.0)
                    .fill(theme.card)
                    .on_press(|s: &mut State| {
                        let next = if s.settings.language == "id" {
                            "en"
                        } else {
                            "id"
                        };
                        s.settings.set_language(next);
                        if let Err(err) = s.settings.save() {
                            s.status = Some(format!("error: {err:#}"));
                        }
                        s.models = core::model_rows(&s.settings);
                    })
                    .child(
                        text(s.settings.language.clone())
                            .font(type_::LABEL)
                            .color(theme.text),
                    ),
            ),
    );
    content.push(
        text(format!("{}: {}", t(lang, "models"), s.settings.model_id))
            .font(type_::BODY)
            .color(theme.text_secondary)
            .wrap_anywhere(),
    );
    content.push(toggle_row(
        s,
        theme,
        t(lang, "vad"),
        "set-vad",
        s.settings.vad_enabled,
        |s| {
            s.settings.vad_enabled = !s.settings.vad_enabled;
            if let Err(err) = s.settings.save() {
                s.status = Some(format!("error: {err:#}"));
            }
        },
    ));
    content.push(toggle_row(
        s,
        theme,
        t(lang, "save_transcripts"),
        "set-save",
        s.settings.save_transcripts,
        |s| {
            s.settings.save_transcripts = !s.settings.save_transcripts;
            if let Err(err) = s.settings.save() {
                s.status = Some(format!("error: {err:#}"));
            }
        },
    ));
    content.push(toggle_row(
        s,
        theme,
        t(lang, "translation"),
        "set-translation",
        s.settings.translation_enabled,
        |s| {
            s.settings.translation_enabled = !s.settings.translation_enabled;
            if let Err(err) = s.settings.save() {
                s.status = Some(format!("error: {err:#}"));
            }
        },
    ));

    content.push(
        text(t(lang, "diagnostics"))
            .font(type_::LABEL)
            .color(theme.text),
    );
    for check in &s.checks {
        let value = match &check.value {
            Ok(value) => value.clone(),
            Err(err) => format!("error: {err:#}"),
        };
        content.push(
            row()
                .w_full()
                .gap(8.0)
                .child(text(check.label).font(type_::LABEL).color(theme.text))
                .child(
                    text(value)
                        .font(type_::BODY)
                        .color(theme.text_secondary)
                        .grow(1.0)
                        .wrap_anywhere(),
                ),
        );
    }

    let engine_label = if s.busy {
        t(lang, "running").to_owned()
    } else {
        t(lang, "run_engine_test").to_owned()
    };
    content.push(
        el().key("run-engine-test")
            .role("button")
            .label(engine_label.clone())
            .focusable(true)
            .padding(12.0)
            .radius(10.0)
            .fill(theme.card)
            .on_press(|s: &mut State| {
                s.busy = true;
                s.engine.request((), |()| core::engine_test());
            })
            .child(text(engine_label).font(type_::LABEL).color(theme.text)),
    );
    if let Some(engine) = &s.engine_out {
        content.push(
            text(engine.clone())
                .font(type_::BODY)
                .color(theme.text_secondary)
                .wrap_anywhere(),
        );
    }

    col().w_full().gap(10.0).children(content)
}

fn tab_button(s: &State, theme: &tok::Theme, screen: Screen, key: &str, label: &str) -> El {
    let lang = lang(s);
    let active = s.screen == screen;
    let mut button = el()
        .key(key.to_owned())
        .role("button")
        .label(t(lang, label))
        .focusable(true)
        .padding(10.0)
        .on_press(move |s: &mut State| s.screen = screen)
        .child(text(t(lang, label)).font(type_::LABEL).color(if active {
            theme.text
        } else {
            theme.text_secondary
        }));
    if active {
        button = button.fill(theme.card).radius(10.0);
    }
    button
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let theme = tok::theme(dark);
    let [top, right, bottom, left] = cx.safe_area();
    let bottom = bottom.max(cx.keyboard_inset());

    let mut content = match s.screen {
        Screen::Captions => screen_captions(s, &theme),
        Screen::Models => screen_models(s, &theme),
        Screen::History => screen_history(s, &theme),
        Screen::Settings => screen_settings(s, &theme),
    };
    if let Some(status) = &s.status {
        content = content.child(
            text(status.clone())
                .font(type_::BODY)
                .color(theme.text_secondary)
                .wrap_anywhere(),
        );
    }

    col()
        .w_full()
        .h_full()
        .pt(16.0 + top)
        .pr(16.0 + right)
        .pb(16.0 + bottom)
        .pl(16.0 + left)
        .gap(10.0)
        .fill(theme.bg)
        .child(content.grow(1.0))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(tab_button(
                    s,
                    &theme,
                    Screen::Captions,
                    "tab-captions",
                    "captions",
                ))
                .child(tab_button(
                    s,
                    &theme,
                    Screen::Models,
                    "tab-models",
                    "models",
                ))
                .child(tab_button(
                    s,
                    &theme,
                    Screen::History,
                    "tab-history",
                    "history",
                ))
                .child(tab_button(
                    s,
                    &theme,
                    Screen::Settings,
                    "tab-settings",
                    "settings",
                )),
        )
}

pub fn start() {
    App::new(AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        ..AppSpec::new("Santhra", (360.0, 800.0), State::default, view)
    })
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
    let loader = activity_class.get_class_loader(env)?;
    santhra_runtime::audio::init_host(env, loader, activity)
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
    _this: jni::objects::JObject<'local>,
) {
    use jni::errors::ThrowRuntimeExAndDefault;

    unowned_env
        .with_env(|_| -> jni::errors::Result<()> {
            DESTROYED.store(true, Ordering::Relaxed);
            wake_ui();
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

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn render(state: State) -> Runtime<State> {
        let mut rt = Runtime::new(state, view, (360.0, 800.0), Env::new(true, 3.0));
        rt.set_safe_area([24.0, 0.0, 24.0, 0.0]);
        rt.frame(0.0);
        rt
    }

    #[test]
    fn captions_screen_renders_start_button() {
        let rt = render(State::default());
        assert!(rt.find("start-stop").is_some());
        assert!(rt.find("tab-models").is_some());
    }

    #[test]
    fn models_and_settings_screens_render() {
        let rt = render(State {
            screen: Screen::Models,
            ..State::default()
        });
        assert!(rt.find("tab-history").is_some());

        let rt = render(State {
            screen: Screen::Settings,
            ..State::default()
        });
        assert!(rt.find("run-engine-test").is_some());
        assert!(rt.find("set-language").is_some());
    }

    #[test]
    fn manifest_declares_capture_host() {
        let manifest = include_str!("../AndroidManifest.xml");
        assert!(manifest.contains(r#"package="com.sankity.santhra""#));
        assert!(manifest.contains(r#"android:name="com.sankity.santhra.MainActivity""#));
        assert!(manifest.contains(r#"android:value="santhra_android""#));
        assert!(manifest.contains("Theme.DeviceDefault.NoActionBar"));
        assert!(manifest.contains("android.permission.RECORD_AUDIO"));
        assert!(manifest.contains("android.permission.FOREGROUND_SERVICE_MEDIA_PROJECTION"));
        assert!(manifest.contains("com.sankity.santhra.audio.CaptureService"));
        assert!(manifest.contains(r#"android:foregroundServiceType="mediaProjection""#));
    }
}
