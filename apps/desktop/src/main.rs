mod app;
mod history_view;
mod notify;
mod overlay;
mod settings;
mod settings_view;
mod tray;

use std::sync::atomic::Ordering;

use rune::{App, AppSpec, CloseResponse, KeyEvent, Tx, WindowOptions, WindowSpec};
use rune_kit::shell::is_sidebar_toggle;

use app::{Shared, State};

fn main() {
    rune::set_app_id("santhra");
    let _ = rune_notify::register(&rune_notify::Identity::new("santhra", "Santhra"));
    rune_notify::on_click(|_| {
        let window = Shared::get().main_window.lock().unwrap().clone();
        if let Some(window) = window {
            window.show();
            window.focus();
        }
    });
    let settings = Shared::get().settings();

    let mut main_app = App::new(main_spec())
        .keep_running()
        .on_window(|window| {
            *Shared::get().main_window.lock().unwrap() = Some(window.clone());
        })
        .on_close_request(close_request)
        .on_quit(quit_cleanup);
    if !rune::is_headless() {
        main_app = main_app
            .global_shortcut_named(
                &settings.shortcut,
                "toggle-listening",
                "Start/stop listening",
                toggle_shortcut,
            )
            .global_shortcut_named(
                "ctrl+alt+o",
                "toggle-overlay",
                "Show/hide the caption overlay",
                toggle_overlay_shortcut,
            );
    }
    let handle = main_app.handle();
    *Shared::get().app_handle.lock().unwrap() = Some(handle.clone());
    if !rune::is_headless() {
        tray::install(handle);
    }

    let mut windows = vec![WindowSpec::from_app("main", main_app)];
    if settings.overlay_enabled {
        windows.push(overlay_spec().state(State::new("overlay")));
    }
    rune::run_windows(|_| windows);
}

fn toggle_shortcut(s: &mut State, _: &mut Tx) {
    app::toggle_listening(s);
}

fn toggle_overlay_shortcut(s: &mut State, _: &mut Tx) {
    app::toggle_overlay(s);
}

fn close_request(_: &mut State, tx: &mut Tx) -> CloseResponse {
    let shared = Shared::get();
    if !shared.tray_available.load(Ordering::Relaxed) {
        tx.quit();
        return CloseResponse::Close;
    }
    if let Some(window) = shared.main_window.lock().unwrap().as_ref() {
        window.hide();
    }
    CloseResponse::Defer
}

fn quit_cleanup(_: &mut State, _: &mut Tx) {
    app::on_close();
}

fn main_spec() -> AppSpec<State> {
    AppSpec {
        min_size: Some((640.0, 480.0)),
        setup: Some(app::setup),
        poll: Some(app::poll_main),
        on_key: Some(|s: &mut State, ev: &KeyEvent, _tx: &mut Tx| {
            if is_sidebar_toggle(ev) {
                s.sidebar_pane.toggle();
                true
            } else {
                false
            }
        }),
        scenes: &[
            ("captions", app::scene_captions),
            ("captions-translated", app::scene_captions_translated),
            ("history", app::scene_history),
            ("recognition", app::scene_recognition),
            ("recognition-auto", app::scene_recognition_auto),
            ("recognition-vad", app::scene_recognition_vad),
            ("recognition-accurate", app::scene_recognition_accurate),
            ("appearance", app::scene_appearance),
            ("about", app::scene_about),
            ("font-picker", app::scene_font_picker),
            ("source-picker", app::scene_source_picker),
            ("language-picker", app::scene_language_picker),
            ("model-picker", app::scene_model_picker),
        ],
        ..AppSpec::new(
            "Santhra",
            (900.0, 600.0),
            || State::new("main"),
            app::view_main,
        )
    }
}

fn overlay_spec() -> WindowSpec<State> {
    let settings = Shared::get().settings();
    let spec = AppSpec {
        setup: Some(app::setup),
        poll: Some(app::poll_readonly),
        scenes: &[("captions", app::scene_captions)],
        ..AppSpec::new(
            "Santhra captions",
            (settings.overlay_width, 180.0),
            || State::new("overlay"),
            overlay::view_overlay,
        )
    };
    WindowSpec::new("overlay", spec)
        .on_close(|s, _: &mut Tx| {
            let _ = s;
            let shared = Shared::get();
            if std::env::var_os("WAYLAND_DISPLAY").is_none() {
                let handle = { shared.overlay.lock().unwrap().clone() };
                if let Some(place) = handle.and_then(|h| h.placement()) {
                    shared.settings.lock().unwrap().overlay_pos =
                        Some([place.position.0 as f32, place.position.1 as f32]);
                    let settings = shared.settings();
                    let _ = settings.save();
                }
            }
            *shared.overlay.lock().unwrap() = None;
        })
        .options(WindowOptions {
            transparent: true,
            borderless: true,
            always_on_top: settings.overlay_always_on_top,
            click_through: settings.overlay_click_through,
            resizable: true,
            min_size: Some((240.0, 80.0)),
            max_size: Some((1600.0, 600.0)),
            ..Default::default()
        })
}

pub(crate) fn apply_overlay_options() {
    let shared = Shared::get();
    let settings = shared.settings();
    let handle = { shared.overlay.lock().unwrap().clone() };
    if let Some(handle) = handle {
        handle.set_always_on_top(settings.overlay_always_on_top);
        if let Err(err) = handle.set_click_through(settings.overlay_click_through) {
            eprintln!("click-through: {err}");
        }
    }
}

pub(crate) fn set_overlay_enabled(enabled: bool) {
    let shared = Shared::get();
    {
        let mut settings = shared.settings.lock().unwrap();
        if settings.overlay_enabled == enabled {
            return;
        }
        settings.overlay_enabled = enabled;
    }
    let settings = shared.settings();
    let _ = settings.save();
    if enabled {
        let handle = rune::open_window(overlay_spec());
        *shared.overlay.lock().unwrap() = Some(handle);
    } else {
        let handle = { shared.overlay.lock().unwrap().take() };
        if let Some(handle) = handle {
            handle.close();
        }
    }
    shared.publish();
}
