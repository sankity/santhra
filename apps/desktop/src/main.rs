#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod captions_view;
#[cfg(test)]
mod headless_tests;
mod history_view;
mod i18n;
mod notify;
mod overlay;
mod settings;
mod settings_view;
mod theme;
mod tray;

use std::sync::atomic::Ordering;

use rune::{App, AppSpec, CloseResponse, Key, KeyEvent, Tx, WindowSpec};
use rune_kit::shell::is_sidebar_toggle;

use app::{Shared, State};

fn main() {
    rune::set_app_id("com.sankity.santhra");
    let _ = rune_notify::register(&rune_notify::Identity::new(
        "com.sankity.santhra",
        "Santhra",
    ));
    rune_notify::on_click(|_| {
        let window = Shared::get().main_window.lock().unwrap().clone();
        if let Some(window) = window {
            window.show();
            window.focus();
        }
    });
    let settings = Shared::get().settings();
    i18n::I18N.set_locale(i18n::negotiate_locale(settings.ui_language.as_deref()));

    let mut main_app = App::new(main_spec())
        .color_scheme(settings.ui_theme.to_color_scheme())
        .keep_running()
        .release_gpu_when_closed()
        .virtual_row_cold_budget(2 << 20, 1024)
        .on_window(|window| {
            let shared = Shared::get();
            *shared.main_window.lock().unwrap() = Some(window.clone());
            if !shared.refresh_displays().is_empty() {
                apply_overlay_options();
            }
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

    let overlay = main_app.overlay(overlay::configured(&settings), State::new("overlay"));
    *Shared::get().overlay.lock().unwrap() = Some(overlay.clone());
    if settings.overlay_enabled {
        overlay.show();
    }

    let windows = vec![WindowSpec::from_app("main", main_app)];
    rune::run_windows(move |displays| {
        if !displays.is_empty() {
            Shared::get().set_displays(displays.to_vec());
            apply_overlay_options();
        }
        windows
    });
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

fn quit_cleanup(s: &mut State, _: &mut Tx) {
    app::on_close(s);
}

/// Ctrl+1..5 jumps between sections, mirroring the sidebar order. Rune reports the
/// primary modifier as `cmd` (Ctrl off macOS), and Ctrl chords arrive as `Key::Command`.
fn section_shortcut(ev: &KeyEvent) -> Option<app::Section> {
    let m = ev.mods;
    if !m.cmd || m.shift || m.alt {
        return None;
    }
    match ev.key {
        Key::Command(digit) => app::section_for_number(digit),
        _ => None,
    }
}

fn is_inspector_toggle(ev: &KeyEvent) -> bool {
    let m = ev.mods;
    m.cmd && m.shift && !m.alt && matches!(ev.key, Key::Command('i' | 'I'))
}

fn is_settings_shortcut(ev: &KeyEvent) -> bool {
    let m = ev.mods;
    m.cmd && !m.shift && !m.alt && matches!(ev.key, Key::Command(','))
}

fn is_find_shortcut(ev: &KeyEvent) -> bool {
    let m = ev.mods;
    m.cmd && !m.shift && !m.alt && matches!(ev.key, Key::Command('f' | 'F'))
}

fn main_spec() -> AppSpec<State> {
    let window_size = Shared::get()
        .settings()
        .window_size
        .map(|[w, h]| (w.max(640.0), h.max(480.0)))
        .unwrap_or((1040.0, 680.0));
    AppSpec {
        min_size: Some((640.0, 480.0)),
        fonts: theme::FONTS,
        families: theme::FAMILIES,
        setup: Some(app::setup),
        poll: Some(app::poll_main),
        on_key: Some(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if is_sidebar_toggle(ev) {
                s.sidebar_pane.toggle();
                true
            } else if is_inspector_toggle(ev) {
                if matches!(s.section, app::Section::Captions | app::Section::History) {
                    s.inspector_pane.toggle();
                }
                true
            } else if is_settings_shortcut(ev) {
                app::go_to_section(s, app::Section::Recognition);
                tx.instant();
                true
            } else if is_find_shortcut(ev)
                && s.section == app::Section::History
                && s.history.open.is_some()
            {
                history_view::toggle_find(s, tx);
                true
            } else if let Some(section) = section_shortcut(ev) {
                app::go_to_section(s, section);
                tx.instant();
                true
            } else {
                false
            }
        }),
        scenes: &[
            ("captions", app::scene_captions),
            ("captions-light", app::scene_captions_light),
            ("captions-translated", app::scene_captions_translated),
            ("captions-inspector", app::scene_captions_inspector),
            ("history", app::scene_history),
            ("history-open", app::scene_history_open),
            ("recognition", app::scene_recognition),
            ("recognition-auto", app::scene_recognition_auto),
            ("recognition-vad", app::scene_recognition_vad),
            ("recognition-accurate", app::scene_recognition_accurate),
            ("appearance", app::scene_appearance),
            ("appearance-light", app::scene_appearance_light),
            ("about", app::scene_about),
            ("font-picker", app::scene_font_picker),
            ("source-picker", app::scene_source_picker),
            ("language-picker", app::scene_language_picker),
            ("model-picker", app::scene_model_picker),
        ],
        ..AppSpec::new(
            "Santhra",
            window_size,
            || State::new("main"),
            app::view_main,
        )
    }
}

pub(crate) fn apply_overlay_options() {
    let shared = Shared::get();
    let settings = shared.settings();
    let handle = shared.overlay.lock().unwrap().clone();
    if let Some(handle) = handle {
        handle.set_input(overlay::input_for(settings.overlay_click_through));
        handle.set_display(overlay::display_target_for(&settings, &shared.displays()));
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
    let handle = shared.overlay.lock().unwrap().clone();
    if let Some(handle) = handle {
        if enabled {
            handle.show();
        } else {
            handle.hide();
        }
    }
    shared.publish();
}

#[cfg(test)]
mod tests {
    use rune::Mods;

    use super::*;

    fn ctrl_key(ch: char, shift: bool) -> KeyEvent {
        KeyEvent {
            key: Key::Command(ch),
            mods: Mods {
                cmd: true,
                ctrl: true,
                shift,
                ..Default::default()
            },
        }
    }

    #[test]
    fn ctrl_digits_jump_between_sections() {
        assert_eq!(
            section_shortcut(&ctrl_key('1', false)),
            Some(app::Section::Captions)
        );
        assert_eq!(
            section_shortcut(&ctrl_key('3', false)),
            Some(app::Section::Recognition)
        );
        assert_eq!(
            section_shortcut(&ctrl_key('5', false)),
            Some(app::Section::About)
        );
        assert_eq!(section_shortcut(&ctrl_key('7', false)), None);
    }

    #[test]
    fn plain_or_shifted_digits_do_not_jump() {
        let plain = KeyEvent {
            key: Key::Text("1".into()),
            mods: Mods::default(),
        };
        assert_eq!(section_shortcut(&plain), None);
        assert_eq!(section_shortcut(&ctrl_key('1', true)), None);
    }

    #[test]
    fn workspace_shortcuts_match_expected_chords() {
        assert!(is_inspector_toggle(&ctrl_key('i', true)));
        assert!(!is_inspector_toggle(&ctrl_key('i', false)));
        assert!(is_settings_shortcut(&ctrl_key(',', false)));
        assert!(is_find_shortcut(&ctrl_key('f', false)));
        assert!(!is_find_shortcut(&ctrl_key('f', true)));
    }
}
