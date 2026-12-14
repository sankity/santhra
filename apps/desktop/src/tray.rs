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

/// Monochrome Santhra S-waveform glyph rasterized in code so the tray adds no binary asset.
fn icon() -> TrayIcon {
    const SIZE: u32 = 32;
    TrayIcon::rgba(SIZE, SIZE, icon_rgba()).template(true)
}

fn dist_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let apx = px - ax;
    let apy = py - ay;
    let denom = abx * abx + aby * aby;
    let t = if denom > 0.0 {
        ((apx * abx + apy * aby) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = px - (ax + t * abx);
    let dy = py - (ay + t * aby);
    (dx * dx + dy * dy).sqrt()
}

fn dist_arc(px: f32, py: f32, cx: f32, cy: f32, r: f32, start_deg: f32, end_deg: f32) -> f32 {
    let mut ang = (py - cy).atan2(px - cx).to_degrees();
    if ang < 0.0 {
        ang += 360.0;
    }
    let clamped = ang.clamp(start_deg, end_deg).to_radians();
    let ax = cx + r * clamped.cos();
    let ay = cy + r * clamped.sin();
    let dx = px - ax;
    let dy = py - ay;
    (dx * dx + dy * dy).sqrt()
}

fn icon_rgba() -> Vec<u8> {
    const SIZE: u32 = 32;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    let bars: [(f32, f32, f32); 5] = [
        (30.0, 47.0, 53.0),
        (40.0, 42.0, 58.0),
        (50.0, 36.0, 64.0),
        (60.0, 42.0, 58.0),
        (70.0, 47.0, 53.0),
    ];
    for y in 0..SIZE {
        for x in 0..SIZE {
            // Map pixel center to 100x100 logo space with slight padding.
            let px = (x as f32 + 0.5) * (100.0 / SIZE as f32);
            let py = (y as f32 + 0.5) * (100.0 / SIZE as f32);

            let top_ribbon = dist_segment(px, py, 36.0, 20.0, 73.0, 20.0)
                .min(dist_arc(px, py, 36.0, 34.0, 14.0, 175.0, 270.0))
                - 7.0;
            let bot_ribbon = dist_segment(px, py, 27.0, 80.0, 64.0, 80.0)
                .min(dist_arc(px, py, 64.0, 66.0, 14.0, 0.0, 90.0))
                - 7.0;
            let mut bar_d = f32::INFINITY;
            for (bx, top, bot) in bars {
                bar_d = bar_d.min(dist_segment(px, py, bx, top, bx, bot) - 3.0);
            }
            let d = top_ribbon.min(bot_ribbon).min(bar_d);
            // Smooth 1-pixel anti-aliased edge (~3.125 logo units per pixel).
            let cov = (0.5 - d / 3.125).clamp(0.0, 1.0);
            let alpha = (cov * 255.0).round() as u8;
            if alpha > 0 {
                let index = ((y * SIZE + x) * 4) as usize;
                rgba[index..index + 4].copy_from_slice(&[255, 255, 255, alpha]);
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
