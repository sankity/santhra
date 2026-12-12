use std::sync::atomic::Ordering;

use rune::{AppHandle, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};

use crate::app::{Shared, State, toggle_listening, toggle_overlay};

/// Installs the tray, if the desktop has one. Failure is not fatal: the window
/// then keeps its ordinary close behaviour.
pub fn install(app: AppHandle<State>) {
    let shared = Shared::get();
    let settings = shared.settings();
    let spec = TraySpec::new("com.sankity.santhra", "Santhra", icon())
        .tooltip("Santhra")
        .menu(menu(
            shared.running.load(Ordering::Relaxed),
            settings.overlay_enabled,
        ));
    let callback_app = app.clone();
    match Tray::new(spec, move |event| handle_event(&callback_app, event)) {
        Ok(tray) => {
            *shared.tray.lock().unwrap() = Some(tray);
            shared.tray_available.store(true, Ordering::Relaxed);
        }
        Err(err) => eprintln!("tray unavailable: {err}"),
    }
}

/// Rebuilds the menu after the running or overlay state changed.
pub fn refresh() {
    let shared = Shared::get();
    let running = shared.running.load(Ordering::Relaxed);
    let overlay = shared.settings().overlay_enabled;
    let menu = menu(running, overlay);
    if let Some(tray) = shared.tray.lock().unwrap().as_ref() {
        tray.set_menu(menu);
    }
}

fn handle_event(app: &AppHandle<State>, event: TrayEvent) {
    match event {
        TrayEvent::Activate { token } => show_main(app, token),
        TrayEvent::Menu(id) => match id.as_str() {
            "open" => show_main(app, None),
            "toggle" => app.update(|s, _| toggle_listening(s)),
            "overlay" => app.update(|s, _| toggle_overlay(s)),
            "quit" => app.quit(),
            _ => {}
        },
        _ => {}
    }
}

fn show_main(app: &AppHandle<State>, token: Option<String>) {
    let window = Shared::get().main_window.lock().unwrap().clone();
    match window {
        Some(window) => {
            window.show();
            if let Some(token) = token {
                window.activate(token);
            } else {
                window.focus();
            }
        }
        None => app.open(),
    }
}

fn menu(running: bool, overlay: bool) -> Vec<TrayItem> {
    vec![
        TrayItem::action("open", crate::i18n::t!("tray_open")),
        TrayItem::Separator,
        TrayItem::action(
            "toggle",
            if running {
                crate::i18n::t!("tray_stop")
            } else {
                crate::i18n::t!("tray_start")
            },
        ),
        TrayItem::check("overlay", crate::i18n::t!("tray_overlay"), overlay),
        TrayItem::Separator,
        TrayItem::action("quit", crate::i18n::t!("tray_quit")),
    ]
}

/// A small waveform glyph drawn in code, so the tray adds no binary asset.
fn icon() -> TrayIcon {
    const SIZE: u32 = 32;
    TrayIcon::rgba(SIZE, SIZE, icon_rgba()).template(true)
}

fn icon_rgba() -> Vec<u8> {
    const SIZE: u32 = 32;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for (x, top, bottom) in [(7, 10, 22), (14, 5, 27), (21, 12, 20)] {
        for y in top..bottom {
            for dx in 0..4 {
                let index = ((y * SIZE as i32 + x + dx) * 4) as usize;
                rgba[index..index + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_is_a_complete_rgba_bitmap() {
        let rgba = icon_rgba();
        assert_eq!(rgba.len(), (32 * 32 * 4) as usize);
        assert!(rgba.chunks(4).any(|pixel| pixel[3] == 255));
    }

    #[test]
    fn menu_reflects_running_and_overlay() {
        let idle = menu(false, false);
        assert!(matches!(&idle[2], TrayItem::Action { label, .. } if label == "Start listening"));
        assert!(matches!(&idle[3], TrayItem::Check { checked: false, .. }));
        let live = menu(true, true);
        assert!(matches!(&live[2], TrayItem::Action { label, .. } if label == "Stop listening"));
        assert!(matches!(&live[3], TrayItem::Check { checked: true, .. }));
    }
}
