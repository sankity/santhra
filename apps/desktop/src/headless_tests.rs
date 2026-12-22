use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use rune::{Env, Runtime};
use santhra_transcript::{
    CaptionLine, CaptionSnapshot, Segment, SegmentStatus, Storage, TranslationStatus,
};

use crate::app::{self, DownloadStatus, FontChoice, Section, Shared, State};
use crate::history_view;
use crate::i18n;
use crate::overlay;
use crate::settings::{CaptionMode, Settings};

static UI_TEST_LOCK: Mutex<()> = Mutex::new(());
static TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

const FRAME_DT: f64 = 1.0 / 60.0;
const CONFIG_ENV: &str = if cfg!(windows) {
    "APPDATA"
} else {
    "XDG_CONFIG_HOME"
};

struct TestGuard<'a> {
    tmp_dir: PathBuf,
    prev_config_env: Option<OsString>,
    // Kept last so cleanup and env restoration finish before releasing UI_TEST_LOCK.
    _lock: MutexGuard<'a, ()>,
}

impl Drop for TestGuard<'_> {
    fn drop(&mut self) {
        let shared = Shared::get();
        *shared.history_db.lock().unwrap() = None;
        *shared.snapshot.lock().unwrap() = Arc::new(CaptionSnapshot::default());
        shared.snapshot_revision.fetch_add(1, Ordering::Release);
        shared
            .translation_unavailable
            .store(false, Ordering::Relaxed);
        shared.running.store(false, Ordering::Relaxed);
        *shared.download.lock().unwrap() = DownloadStatus::Idle;
        *shared.overlay_area.lock().unwrap() = None;

        // shortcut: restores CONFIG_ENV under UI_TEST_LOCK because Settings::save() has no
        // injectable path; replace with a Shared config-path override if tests race with env reads.
        // SAFETY: serialized with other headless UI tests by UI_TEST_LOCK.
        unsafe {
            match &self.prev_config_env {
                Some(val) => std::env::set_var(CONFIG_ENV, val),
                None => std::env::remove_var(CONFIG_ENV),
            }
        }
        let _ = std::fs::remove_dir_all(&self.tmp_dir);
    }
}

fn reset_shared_for_test() -> TestGuard<'static> {
    let lock = UI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_dir = std::env::temp_dir().join(format!(
        "santhra-desktop-headless-{}-{seq}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let config_dir = tmp_dir.join("config");
    std::fs::create_dir_all(&config_dir).expect("create temp config dir");

    let prev_config_env = std::env::var_os(CONFIG_ENV);
    // shortcut: redirects CONFIG_ENV under UI_TEST_LOCK before Shared::get() so clicks that
    // call save_settings() never touch the user's real config.toml.
    // SAFETY: serialized with other headless UI tests by UI_TEST_LOCK.
    unsafe {
        std::env::set_var(CONFIG_ENV, &config_dir);
    }

    let settings = Settings {
        ui_language: Some("en".into()),
        ..Settings::default()
    };
    let shared = Shared::get();
    *shared.font.lock().unwrap() = FontChoice {
        family: None,
        size: settings.font_size,
    };
    *shared.settings.lock().unwrap() = settings;
    i18n::I18N.set_locale(i18n::negotiate_locale(Some("en")));
    shared.dark.store(true, Ordering::Relaxed);
    shared.model_ok.store(false, Ordering::Relaxed);
    shared
        .translation_unavailable
        .store(false, Ordering::Relaxed);
    shared.running.store(false, Ordering::Relaxed);
    *shared.download.lock().unwrap() = DownloadStatus::Idle;
    *shared.snapshot.lock().unwrap() = Arc::new(CaptionSnapshot::default());
    shared.snapshot_revision.fetch_add(1, Ordering::Release);
    shared.revision.fetch_add(1, Ordering::Relaxed);
    *shared.overlay_area.lock().unwrap() = None;
    let db = Storage::open(&tmp_dir.join("transcripts.db")).expect("open temp history db");
    *shared.history_db.lock().unwrap() = Some(db);

    TestGuard {
        tmp_dir,
        prev_config_env,
        _lock: lock,
    }
}

fn new_main_runtime() -> Runtime<State> {
    let mut rt = Runtime::new(
        State::new("main"),
        app::view_main,
        (1280.0, 800.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    rt
}

fn rect_of<S>(rt: &Runtime<S>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|el| el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element {key:?} not found"))
        .rect
}

fn click_at<S>(rt: &mut Runtime<S>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(FRAME_DT);
}

fn click_center<S>(rt: &mut Runtime<S>, key: &str) {
    let [x, y, w, h] = rect_of(rt, key);
    click_at(rt, x + w * 0.5, y + h * 0.5);
}

fn bump_snapshot(snapshot: CaptionSnapshot) {
    let shared = Shared::get();
    *shared.snapshot.lock().unwrap() = Arc::new(snapshot);
    shared.snapshot_revision.fetch_add(1, Ordering::Release);
    shared.revision.fetch_add(1, Ordering::Relaxed);
}

fn sample_translated_snapshot() -> CaptionSnapshot {
    CaptionSnapshot {
        partial: "another caption line arriving live".into(),
        partial_translation: Some("baris caption lain masuk secara langsung".into()),
        finals: vec![
            CaptionLine {
                id: 1,
                text: "Welcome to Santhra offline live captions.".into(),
                start_ms: 0,
                end_ms: Some(2400),
                status: SegmentStatus::Final,
                confidence: None,
                translated_text: Some("Selamat datang di Santhra caption langsung offline.".into()),
                translation_status: TranslationStatus::Completed,
            },
            CaptionLine {
                id: 2,
                text: "Translations stay local on your machine.".into(),
                start_ms: 2400,
                end_ms: Some(5200),
                status: SegmentStatus::Final,
                confidence: None,
                translated_text: Some("Terjemahan tetap lokal di perangkat Anda.".into()),
                translation_status: TranslationStatus::Completed,
            },
        ],
    }
}

#[test]
fn navigation_and_toolbar_toggles_work_headlessly() {
    let _guard = reset_shared_for_test();
    let mut rt = new_main_runtime();
    assert!(rt.find("captions-workspace").is_some());

    click_center(&mut rt, "nav-recognition");
    assert_eq!(rt.state.section, Section::Recognition);
    assert!(rt.find("live-translation-card").is_some());
    assert!(rt.find("toggle-enable-translation").is_some());

    click_center(&mut rt, "nav-appearance");
    assert_eq!(rt.state.section, Section::Appearance);
    assert!(rt.find("settings-body").is_some());

    click_center(&mut rt, "nav-about");
    assert_eq!(rt.state.section, Section::About);
    assert!(rt.find("about-info").is_some());

    click_center(&mut rt, "nav-history");
    assert_eq!(rt.state.section, Section::History);
    assert!(rt.find("history-list-pane").is_some() || rt.find("history-body").is_some());

    click_center(&mut rt, "nav-captions");
    assert_eq!(rt.state.section, Section::Captions);
    assert!(rt.find("captions-workspace").is_some());

    assert!(!rt.state.inspector_pane.is_open());
    click_center(&mut rt, "toolbar-inspector");
    assert!(rt.state.inspector_pane.is_open());
    click_center(&mut rt, "toolbar-inspector");
    assert!(!rt.state.inspector_pane.is_open());
}

#[test]
fn recognition_live_translation_pivot_and_same_language_notes() {
    let _guard = reset_shared_for_test();
    let mut rt = new_main_runtime();

    click_center(&mut rt, "nav-recognition");
    assert_eq!(rt.state.section, Section::Recognition);
    assert!(rt.find("live-translation-card").is_some());
    assert!(
        !rt.elements()
            .into_iter()
            .filter_map(|el| el.text)
            .any(|t| t.contains("Experimental")),
        "Recognition view should not display Experimental label"
    );

    rt.click("toggle-enable-translation");
    rt.frame(FRAME_DT);
    let settings = Shared::get().settings();
    assert!(settings.translation_enabled);
    assert!(settings.effective_translation_enabled());
    assert_eq!(settings.caption_mode, CaptionMode::Both);
    assert_eq!(settings.target_language.as_deref(), Some("id"));
    assert!(rt.find("target-language-trigger").is_some());
    assert!(rt.find("toggle-partial-translation").is_some());
    assert!(
        !rt.elements()
            .into_iter()
            .filter_map(|el| el.text)
            .any(|t| t.contains("Experimental")),
        "Expanded live translation card should not display Experimental label"
    );

    {
        let mut settings = Shared::get().settings.lock().unwrap();
        settings.language = Some("japanese".into());
        settings.target_language = Some("id".into());
    }
    Shared::get().revision.fetch_add(1, Ordering::Relaxed);
    rt.invalidate();
    rt.frame(FRAME_DT);
    assert!(rt.find("translation-pivot-note").is_some());

    {
        let mut settings = Shared::get().settings.lock().unwrap();
        settings.language = Some("english".into());
        settings.target_language = Some("en".into());
    }
    Shared::get().revision.fetch_add(1, Ordering::Relaxed);
    rt.invalidate();
    rt.frame(FRAME_DT);
    assert!(rt.find("translation-same-language").is_some());
    assert!(rt.find("translation-pivot-note").is_none());

    rt.wheel(640.0, 400.0, -400.0);
    for _ in 0..4 {
        rt.frame(FRAME_DT);
    }
    assert!(rt.find("translation-model-trigger").is_none());
    rt.click("translation-models-collapsible-trigger");
    rt.frame(FRAME_DT);
    assert!(rt.state.advanced.translation_models);
    assert!(rt.find("translation-model-trigger").is_some());

    assert!(
        Shared::get()
            .settings()
            .effective_partial_translation_enabled()
    );
    rt.click("toggle-partial-translation");
    rt.frame(FRAME_DT);
    assert!(
        !Shared::get()
            .settings()
            .effective_partial_translation_enabled()
    );
    rt.click("toggle-partial-translation");
    rt.frame(FRAME_DT);
    assert!(
        Shared::get()
            .settings()
            .effective_partial_translation_enabled()
    );
}

#[test]
fn captions_live_translation_mode_switch_and_unavailable_banner() {
    let _guard = reset_shared_for_test();
    {
        let mut settings = Shared::get().settings.lock().unwrap();
        settings.translation_enabled = true;
        settings.partial_translation_enabled = true;
        settings.target_language = Some("id".into());
        settings.caption_mode = CaptionMode::Both;
    }
    bump_snapshot(sample_translated_snapshot());

    let mut rt = new_main_runtime();
    assert!(rt.find("cap-1").is_some());
    assert!(rt.find("cap-2").is_some());
    assert!(rt.find("caption-partial").is_some());
    assert!(rt.find("caption-mode-switch").is_some());
    assert!(rt.find("transport-start").is_some());

    let [x, y, w, h] = rect_of(&rt, "caption-mode-switch");
    let cy = y + h * 0.5;
    let snap = Shared::get().snapshot();
    click_at(&mut rt, x + w * (1.0 / 6.0), cy);
    assert_eq!(Shared::get().settings().caption_mode, CaptionMode::Original);
    let original_copy =
        crate::captions_view::cached_transcript_text(&rt.state, Shared::get(), &snap);
    assert!(original_copy.contains("Welcome to Santhra offline live captions."));
    assert!(!original_copy.contains("Selamat datang"));
    assert!(original_copy.contains("another caption line arriving live"));

    click_at(&mut rt, x + w * 0.5, cy);
    assert_eq!(
        Shared::get().settings().caption_mode,
        CaptionMode::Translated
    );
    let translated_copy =
        crate::captions_view::cached_transcript_text(&rt.state, Shared::get(), &snap);
    assert!(translated_copy.contains("Selamat datang di Santhra caption langsung offline."));
    assert!(!translated_copy.contains("Welcome to Santhra"));
    assert!(translated_copy.contains("baris caption lain masuk secara langsung"));

    click_at(&mut rt, x + w * (5.0 / 6.0), cy);
    assert_eq!(Shared::get().settings().caption_mode, CaptionMode::Both);
    let both_copy = crate::captions_view::cached_transcript_text(&rt.state, Shared::get(), &snap);
    assert!(both_copy.contains(
        "[00:00] Welcome to Santhra offline live captions.\n        Selamat datang di Santhra caption langsung offline."
    ));
    assert!(both_copy.contains(
        "another caption line arriving live\n        baris caption lain masuk secara langsung"
    ));

    rt.state.translation_error = Some("model opus-mt-en-id-ct2-int8 is not downloaded".into());
    rt.invalidate();
    rt.frame(FRAME_DT);
    assert!(rt.find("translation-unavailable-banner").is_some());
}

#[test]
fn history_session_opens_and_displays_translated_segments() {
    let _guard = reset_shared_for_test();
    let (session_id, seg1, seg2) = app::with_history(|db| {
        let session = db.create_session(
            "Headless sync",
            "zipformer-en-20m",
            "system",
            Some("en".into()),
        )?;
        let seg1 = db.append_final(
            session.id,
            &Segment {
                text: "Hello from headless history.".into(),
                start_ms: 0,
                end_ms: Some(1500),
                status: SegmentStatus::Final,
                confidence: None,
            },
        )?;
        db.set_segment_translation(seg1, "Halo dari riwayat headless.")?;
        let seg2 = db.append_final(
            session.id,
            &Segment {
                text: "Second translated line.".into(),
                start_ms: 1500,
                end_ms: Some(3200),
                status: SegmentStatus::Final,
                confidence: None,
            },
        )?;
        db.set_segment_translation(seg2, "Baris terjemahan kedua.")?;
        Ok((session.id, seg1, seg2))
    })
    .expect("seed temp history db");

    let mut rt = new_main_runtime();
    click_center(&mut rt, "nav-history");
    assert_eq!(rt.state.section, Section::History);

    history_view::refresh(&mut rt.state);
    rt.invalidate();
    rt.frame(FRAME_DT);
    let session_key = format!("session-{session_id}");
    assert!(rt.find("history-session-list").is_some());
    assert!(rt.find(&session_key).is_some());

    click_center(&mut rt, &session_key);
    rt.frame(FRAME_DT);
    assert!(rt.state.history.open.is_some());
    assert!(rt.find("history-transcript").is_some());
    assert!(rt.find("history-segments").is_some());
    assert!(rt.find(&format!("hist-tr-{seg1}")).is_some());
    assert!(rt.find(&format!("hist-tr-{seg2}")).is_some());
}

#[test]
fn overlay_renders_original_translated_and_both_modes_headlessly() {
    let _guard = reset_shared_for_test();
    bump_snapshot(sample_translated_snapshot());
    let mut rt = Runtime::new(
        State::new("overlay"),
        overlay::view_overlay,
        (640.0, 220.0),
        Env::new(true, 1.0),
    );

    for mode in [
        CaptionMode::Original,
        CaptionMode::Translated,
        CaptionMode::Both,
    ] {
        {
            let mut settings = Shared::get().settings.lock().unwrap();
            settings.max_lines = 3;
            settings.translation_enabled = true;
            settings.partial_translation_enabled = true;
            settings.caption_mode = mode;
        }
        Shared::get().revision.fetch_add(1, Ordering::Relaxed);
        rt.invalidate();
        rt.frame(FRAME_DT);
        assert!(
            rt.find("ov-cap-1").is_some(),
            "missing ov-cap-1 in {mode:?}"
        );
        assert!(
            rt.find("ov-cap-partial").is_some(),
            "missing ov-cap-partial in {mode:?}"
        );
        let texts: Vec<String> = rt.elements().into_iter().filter_map(|el| el.text).collect();
        let has_source = texts
            .iter()
            .any(|t| t.contains("Welcome to Santhra offline live captions."));
        let has_tr = texts
            .iter()
            .any(|t| t.contains("Selamat datang di Santhra caption langsung offline."));
        match mode {
            CaptionMode::Original => {
                assert!(has_source, "Original mode missing source text");
                assert!(!has_tr, "Original mode unexpectedly showed translation");
            }
            CaptionMode::Translated => {
                assert!(!has_source, "Translated mode unexpectedly showed source");
                assert!(has_tr, "Translated mode missing translation text");
            }
            CaptionMode::Both => {
                assert!(has_source, "Both mode missing source text in overlay");
                assert!(has_tr, "Both mode missing translation text in overlay");
            }
        }
    }
}

#[test]
fn display_source_text_softens_all_caps_only() {
    assert_eq!(
        crate::captions_view::display_source_text("ON THE RUST PAGE WE BUILD APPS"),
        "On the rust page we build apps"
    );
    assert_eq!(
        crate::captions_view::display_source_text("Welcome to Santhra offline live captions."),
        "Welcome to Santhra offline live captions."
    );
    assert_eq!(
        crate::captions_view::display_source_text("RUSTCONF"),
        "RUSTCONF"
    );
    assert_eq!(crate::captions_view::display_source_text("OK GO"), "OK GO");
}

#[test]
fn both_mode_pending_final_keeps_two_tier_structure_without_badge() {
    let _guard = reset_shared_for_test();
    {
        let mut settings = Shared::get().settings.lock().unwrap();
        settings.translation_enabled = true;
        settings.partial_translation_enabled = true;
        settings.target_language = Some("id".into());
        settings.caption_mode = CaptionMode::Both;
    }
    bump_snapshot(CaptionSnapshot {
        partial: String::new(),
        partial_translation: None,
        finals: vec![CaptionLine {
            id: 42,
            text: "ON THE RUST PAGE TODAY".into(),
            start_ms: 0,
            end_ms: Some(1500),
            status: SegmentStatus::Final,
            confidence: None,
            translated_text: None,
            translation_status: TranslationStatus::Pending,
        }],
    });

    let mut rt = new_main_runtime();
    let elems_pending = rt.elements();
    let src_pending = elems_pending
        .iter()
        .find(|el| el.key.as_deref() == Some("cap-text-42"))
        .expect("missing cap-text-42 while pending");
    let tr_pending = elems_pending
        .iter()
        .find(|el| el.key.as_deref() == Some("cap-tr-42"))
        .expect("missing cap-tr-42 placeholder while pending");
    assert_eq!(src_pending.text.as_deref(), Some("On the rust page today"));
    assert_eq!(tr_pending.text.as_deref(), Some("Translating…"));
    assert!(
        !elems_pending
            .iter()
            .any(|el| el.text.as_deref() == Some("Pending")),
        "Both mode should suppress noisy Pending badge"
    );
    let src_pending_y = src_pending.rect[1];
    let tr_pending_y = tr_pending.rect[1];
    let src_pending_size = src_pending.text_style.as_ref().map(|s| s.size);

    bump_snapshot(CaptionSnapshot {
        partial: String::new(),
        partial_translation: None,
        finals: vec![CaptionLine {
            id: 42,
            text: "ON THE RUST PAGE TODAY".into(),
            start_ms: 0,
            end_ms: Some(1500),
            status: SegmentStatus::Final,
            confidence: None,
            translated_text: Some("Di halaman Rust hari ini".into()),
            translation_status: TranslationStatus::Completed,
        }],
    });
    rt.invalidate();
    rt.frame(FRAME_DT);
    let elems_done = rt.elements();
    let src_done = elems_done
        .iter()
        .find(|el| el.key.as_deref() == Some("cap-text-42"))
        .expect("missing cap-text-42 after completion");
    let tr_done = elems_done
        .iter()
        .find(|el| el.key.as_deref() == Some("cap-tr-42"))
        .expect("missing cap-tr-42 after completion");
    assert_eq!(src_done.text.as_deref(), Some("On the rust page today"));
    assert_eq!(tr_done.text.as_deref(), Some("Di halaman Rust hari ini"));
    assert_eq!(src_done.rect[1], src_pending_y);
    assert_eq!(tr_done.rect[1], tr_pending_y);
    assert_eq!(
        src_done.text_style.as_ref().map(|s| s.size),
        src_pending_size
    );
    let tr_size = tr_done.text_style.as_ref().map(|s| s.size).unwrap_or(0.0);
    assert!(
        tr_size >= 16.0,
        "expected translated font size >= 16.0, got {tr_size}"
    );
}

#[test]
fn split_screen_dock_fits_inside_viewport() {
    let _guard = reset_shared_for_test();
    {
        let mut settings = Shared::get().settings.lock().unwrap();
        settings.translation_enabled = true;
        settings.partial_translation_enabled = true;
        settings.target_language = Some("id".into());
        settings.caption_mode = CaptionMode::Both;
    }
    bump_snapshot(sample_translated_snapshot());
    let mut rt = Runtime::new(
        State::new("main"),
        app::view_main,
        (800.0, 700.0),
        Env::new(true, 1.0),
    );
    // Run multiple frames so SplitView layout updates stage_w before measuring dock.
    rt.frame(0.0);
    rt.frame(FRAME_DT);
    rt.frame(FRAME_DT);

    let source_rect = rect_of(&rt, "dock-source-trigger");
    let mode_rect = rect_of(&rt, "caption-mode-switch");
    let start_rect = rect_of(&rt, "transport-start");
    let dock_rect = rect_of(&rt, "transport-dock");
    assert!(
        mode_rect[0] + mode_rect[2] <= 800.0,
        "caption-mode-switch clipped: {mode_rect:?} (dock {dock_rect:?})"
    );
    assert!(
        start_rect[0] + start_rect[2] <= 800.0,
        "transport-start clipped: {start_rect:?} (dock {dock_rect:?})"
    );
    assert!(
        start_rect[0] + start_rect[2] <= dock_rect[0] + dock_rect[2] + 0.5,
        "transport-start overflows dock: src={source_rect:?} mode={mode_rect:?} start={start_rect:?} dock={dock_rect:?}"
    );
}
