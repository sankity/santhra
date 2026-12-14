//! Modern Material 3 + Minimalist Professional design system for Santhra Android,
//! built on `rune-theme-opencode` tokens and official `rune-kit` primitives.

use rune::{Color, El, Icon, TextStyle, col, el, icon, row, spacer, text};
use rune_kit::{ControlSize, Kit, PopupBackdrop, Switch};

use crate::core::{DeviceMemory, UiTheme};
use crate::strings::{Lang, t};
use crate::{Screen, State};

pub const FONTS: &[&[u8]] = rune_theme_opencode::FONTS;
pub const FAMILIES: (&str, &str) = rune_theme_opencode::FAMILIES;

/// Height of the Material 3 Top App Bar content row (excluding top safe area).
pub const TOP_BAR_HEIGHT: f32 = 56.0;
/// Height of the Material 3 Bottom Navigation Bar content row (excluding bottom safe area).
pub const BOTTOM_NAV_HEIGHT: f32 = 68.0;

pub fn resolve_dark(theme: UiTheme, system_dark: bool) -> bool {
    match theme {
        UiTheme::System => system_dark,
        UiTheme::Light => false,
        UiTheme::Dark => true,
    }
}

/// Builds Santhra Android's `Kit` anchored on `rune-theme-opencode`'s WCAG-calibrated palette.
pub fn kit(dark: bool) -> Kit {
    let mut k = rune_theme_opencode::kit(dark).clone();
    k.metrics.popup_backdrop = Some(PopupBackdrop::frosted(18.0, if dark { 0.88 } else { 0.94 }));
    k
}

/// Primary brand accent (Material 3 primary / cobalt).
pub fn brand_accent(dark: bool) -> Color {
    rune_theme_opencode::scale("cobalt", dark, 9)
}

/// Subtle tonal container behind active M3 bottom navigation icons and chips.
pub fn tonal_container(dark: bool) -> Color {
    if dark {
        brand_accent(true).alpha(0.22)
    } else {
        brand_accent(false).alpha(0.13)
    }
}

/// Foreground ink on a tonal brand container.
pub fn on_tonal_container(dark: bool) -> Color {
    if dark {
        rune_theme_opencode::scale("cobalt", true, 11)
    } else {
        rune_theme_opencode::scale("cobalt", false, 11)
    }
}

/// Semantic recording / destructive red (`#DC2626` light, `#EF4444` dark).
pub fn recording_accent(dark: bool) -> Color {
    rune::color::hex(if dark { "#EF4444" } else { "#DC2626" }).unwrap_or(Color::BLACK)
}

/// High-contrast recording foreground ink on tinted recording pills (WCAG AA+).
pub fn recording_pill_fg(dark: bool) -> Color {
    rune::color::hex(if dark { "#FCA5A5" } else { "#B91C1C" }).unwrap_or(Color::WHITE)
}

/// Material 3 filled primary button (`48dp` height, rounded 14dp, flat brand cobalt).
pub fn m3_filled_button<S: 'static>(
    key: impl Into<String>,
    label: &str,
    leading: Option<&'static Icon>,
    disabled: bool,
    on_press: impl Fn(&mut S) + 'static,
    dark: bool,
    kit: &Kit,
) -> El {
    let mut btn = row()
        .key(key.into())
        .role("button")
        .label(label.to_owned())
        .focusable(!disabled)
        .hit()
        .w_full()
        .h(48.0)
        .px(18.0)
        .gap(8.0)
        .center()
        .radius(14.0)
        .fill(if disabled {
            kit.c.layer_02
        } else {
            brand_accent(dark)
        });
    let fg = if disabled {
        kit.c.text_muted
    } else {
        Color::WHITE
    };
    if let Some(ic) = leading {
        btn = btn.child(icon(ic, 16.0).color(fg));
    }
    btn = btn.child(
        text(label.to_owned())
            .font(TextStyle {
                size: 14.5,
                weight: 600.0,
                line_height: 18.0,
                ..kit.ty.ui
            })
            .color(fg),
    );
    if !disabled {
        btn = btn.on_press(on_press);
    }
    btn
}

/// Material 3 tonal button (`48dp` height, soft brand tonal container + high-contrast ink).
pub fn m3_tonal_button<S: 'static>(
    key: impl Into<String>,
    label: &str,
    leading: Option<&'static Icon>,
    disabled: bool,
    on_press: impl Fn(&mut S) + 'static,
    dark: bool,
    kit: &Kit,
) -> El {
    let bg = if disabled {
        kit.c.layer_02
    } else {
        tonal_container(dark)
    };
    let fg = if disabled {
        kit.c.text_muted
    } else {
        on_tonal_container(dark)
    };
    let mut btn = row()
        .key(key.into())
        .role("button")
        .label(label.to_owned())
        .focusable(!disabled)
        .hit()
        .w_full()
        .h(48.0)
        .px(16.0)
        .gap(8.0)
        .center()
        .radius(14.0)
        .fill(bg)
        .border(
            1.0,
            if disabled {
                kit.c.border_muted
            } else {
                brand_accent(dark).alpha(if dark { 0.30 } else { 0.20 })
            },
        );
    if let Some(ic) = leading {
        btn = btn.child(icon(ic, 16.0).color(fg));
    }
    btn = btn.child(
        text(label.to_owned())
            .font(TextStyle {
                size: 14.5,
                weight: 600.0,
                line_height: 18.0,
                ..kit.ty.ui
            })
            .color(fg),
    );
    if !disabled {
        btn = btn.on_press(on_press);
    }
    btn
}

/// Material 3 pill badge with soft full-pill rounding and comfortable padding.
pub fn m3_pill_badge(label: impl Into<String>, accent: bool, dark: bool, kit: &Kit) -> El {
    let (bg, fg) = if accent {
        (tonal_container(dark), on_tonal_container(dark))
    } else {
        (kit.c.layer_02, kit.c.text_muted)
    };
    row()
        .px(10.0)
        .py(3.0)
        .radius(999.0)
        .center()
        .fill(bg)
        .child(
            text(label.into())
                .font(TextStyle {
                    size: 11.5,
                    weight: 600.0,
                    line_height: 15.0,
                    ..kit.ty.ui
                })
                .color(fg),
        )
}

/// Material 3 high-contrast segmented button group (clear track vs tonal active pill in Light & Dark).
pub fn m3_segmented<S: 'static>(
    key: impl Into<String>,
    labels: &[&str],
    selected: usize,
    on_pick: impl Fn(&mut S, usize) + Clone + 'static,
    dark: bool,
    kit: &Kit,
) -> El {
    let track_bg = if dark {
        kit.c.page
    } else {
        rune::color::hex("#EEF0F4").unwrap_or(kit.c.layer_02)
    };
    let mut track = row()
        .key(key.into())
        .role("radiogroup")
        .w_full()
        .padding(4.0)
        .gap(4.0)
        .radius(14.0)
        .fill(track_bg)
        .border(1.0, kit.c.border_muted);

    for (idx, &lbl) in labels.iter().enumerate() {
        let active = idx == selected;
        let handler = on_pick.clone();
        let seg = row()
            .role("radio")
            .label(lbl)
            .focusable(true)
            .hit()
            .grow(1.0)
            .min_w(0.0)
            .h(40.0)
            .px(10.0)
            .center()
            .radius(10.0)
            .fill(if active {
                if dark {
                    tonal_container(true)
                } else {
                    Color::WHITE
                }
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if active {
                    if dark {
                        brand_accent(true).alpha(0.42)
                    } else {
                        brand_accent(false).alpha(0.28)
                    }
                } else {
                    Color::TRANSPARENT
                },
            )
            .on_press(move |s: &mut S| handler(s, idx))
            .child(
                text(lbl)
                    .font(TextStyle {
                        size: 13.5,
                        weight: if active { 600.0 } else { 500.0 },
                        line_height: 18.0,
                        ..kit.ty.ui
                    })
                    .color(if active {
                        if dark {
                            on_tonal_container(true)
                        } else {
                            brand_accent(false)
                        }
                    } else {
                        kit.c.text_muted
                    })
                    .truncate(),
            );
        track = track.child(seg);
    }
    track
}

/// Semantic active / ready green.
pub fn live_accent(dark: bool) -> Color {
    rune_theme_opencode::scale("apple", dark, 9)
}

/// Semantic warning amber for heavy RAM models.
pub fn warn_accent(dark: bool) -> Color {
    rune_theme_opencode::scale("amber", dark, 9)
}

/// Material 3 Top App Bar with safe-area top inset, crisp title, optional leading status/badge,
/// and right-aligned contextual actions.
pub fn top_app_bar(
    title: &str,
    badge: Option<El>,
    trailing: Vec<El>,
    safe_top: f32,
    safe_left: f32,
    safe_right: f32,
    kit: &Kit,
) -> El {
    let mut left_group = row().grow(1.0).min_w(0.0).center_y().gap(10.0).child(
        text(title.to_owned())
            .font(TextStyle {
                size: 20.0,
                weight: 600.0,
                line_height: 26.0,
                ..kit.ty.ui
            })
            .color(kit.c.text_base)
            .truncate(),
    );
    if let Some(b) = badge {
        left_group = left_group.child(b);
    }

    let mut bar = row()
        .w_full()
        .h(TOP_BAR_HEIGHT)
        .pl(16.0 + safe_left)
        .pr(12.0 + safe_right)
        .center_y()
        .gap(8.0)
        .child(left_group);

    if !trailing.is_empty() {
        bar = bar.child(row().center_y().gap(4.0).children(trailing));
    }

    col()
        .key("top-app-bar")
        .w_full()
        .pt(safe_top)
        .fill(kit.c.bg_base)
        .child(bar)
        .child(el().w_full().h(1.0).fill(kit.c.border_muted))
}

/// Material 3 Bottom Navigation Bar with 4 destinations, active tonal indicator pill (64x32dp),
/// >=48dp touch height, and safe-area bottom inset.
pub fn bottom_nav_bar(
    active: Screen,
    recording: bool,
    safe_area: [f32; 4],
    lang: Lang,
    dark: bool,
    kit: &Kit,
) -> El {
    let [_safe_top, safe_right, safe_bottom, safe_left] = safe_area;
    let items: [(Screen, &str, &str, &'static Icon); 4] = [
        (
            Screen::Captions,
            "tab-captions",
            "captions",
            &icons::CAPTIONS,
        ),
        (Screen::History, "tab-history", "history", &icons::HISTORY),
        (Screen::Models, "tab-models", "models", &icons::MODELS),
        (
            Screen::Settings,
            "tab-settings",
            "settings",
            &icons::SETTINGS,
        ),
    ];

    let mut nav_row = row()
        .w_full()
        .h(BOTTOM_NAV_HEIGHT)
        .pl(8.0 + safe_left)
        .pr(8.0 + safe_right)
        .gap(4.0)
        .center_y();

    for (screen, key, label_key, ic) in items {
        let is_active = active == screen;
        let label = t(lang, label_key);
        let icon_color = if is_active {
            on_tonal_container(dark)
        } else {
            kit.c.text_muted
        };
        let label_color = if is_active {
            kit.c.text_base
        } else {
            kit.c.text_muted
        };

        let mut pill = row()
            .w(60.0)
            .h(32.0)
            .radius(16.0)
            .center()
            .fill(if is_active {
                tonal_container(dark)
            } else {
                Color::TRANSPARENT
            })
            .child(icon(ic, 20.0).color(icon_color));

        if screen == Screen::Captions && recording {
            pill = pill.child(
                el().size(9.0, 9.0)
                    .radius(5.0)
                    .fill(recording_accent(dark))
                    .border(1.5, kit.c.bg_base)
                    .pin(None, Some(3.0), Some(13.0), None),
            );
        }

        let item = col()
            .key(key)
            .role("button")
            .label(label)
            .focusable(true)
            .hit()
            .grow(1.0)
            .min_h(52.0)
            .h_full()
            .center()
            .gap(4.0)
            .on_press(move |s: &mut State| {
                s.select_screen(screen);
            })
            .child(pill)
            .child(
                text(label)
                    .font(TextStyle {
                        size: 11.5,
                        weight: if is_active { 600.0 } else { 500.0 },
                        line_height: 14.0,
                        ..kit.ty.ui
                    })
                    .color(label_color)
                    .truncate(),
            );

        nav_row = nav_row.child(item);
    }

    col()
        .key("bottom-nav-bar")
        .role("navigation")
        .w_full()
        .pb(safe_bottom)
        .fill(kit.c.bg_base)
        .child(el().w_full().h(1.0).fill(kit.c.border_muted))
        .child(nav_row)
}

/// Clean Material 3 tonal surface card (`radius(16.0)`, `16dp` padding, subtle hairline border).
pub fn m3_card(
    title: Option<&str>,
    subtitle: Option<&str>,
    trailing: Option<El>,
    content: El,
    kit: &Kit,
) -> El {
    let mut card = col()
        .w_full()
        .min_w(0.0)
        .padding(16.0)
        .gap(12.0)
        .radius(16.0)
        .fill(kit.c.layer_01)
        .border(1.0, kit.c.border_muted);

    if title.is_some() || subtitle.is_some() || trailing.is_some() {
        let mut heading = col().grow(1.0).min_w(0.0).gap(2.0);
        if let Some(t) = title {
            heading = heading.child(
                text(t.to_owned())
                    .font(TextStyle {
                        size: 15.0,
                        weight: 600.0,
                        line_height: 20.0,
                        ..kit.ty.ui
                    })
                    .color(kit.c.text_base),
            );
        }
        if let Some(sub) = subtitle {
            heading = heading.child(
                text(sub.to_owned())
                    .wrap()
                    .font(kit.ty.small)
                    .color(kit.c.text_muted),
            );
        }
        let mut header = row()
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .center_y()
            .child(heading);
        if let Some(tr) = trailing {
            header = header.child(tr);
        }
        card = card.child(header);
    }

    card.child(content)
}

/// Mobile-ergonomic toggle row (`min_h(52.0)`) with title, optional description, and official Switch.
pub fn m3_toggle_row<S: 'static>(
    key: &str,
    label: &str,
    description: Option<&str>,
    checked: bool,
    disabled: bool,
    on_toggle: impl Fn(&mut S) + 'static,
    kit: &Kit,
) -> El {
    let mut copy = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(label.to_owned())
            .font(kit.ty.ui_medium)
            .color(kit.c.text_base)
            .wrap(),
    );
    if let Some(desc) = description {
        copy = copy.child(
            text(desc.to_owned())
                .font(kit.ty.small)
                .color(kit.c.text_muted)
                .wrap(),
        );
    }

    let mut sw = Switch::new(checked)
        .label(label)
        .hide_label()
        .control_size(ControlSize::Regular)
        .disabled(disabled);
    if !disabled {
        sw = sw.on_toggle(move |s: &mut S| on_toggle(s));
    }

    row()
        .key(key.to_owned())
        .w_full()
        .min_w(0.0)
        .min_h(52.0)
        .py(4.0)
        .gap(12.0)
        .center_y()
        .child(copy)
        .child(sw.build(kit))
}

/// Visual device memory meter showing total RAM, available RAM, and safe model budget.
pub fn ram_meter(mem: DeviceMemory, dark: bool, kit: &Kit) -> El {
    let total = mem.total_mb.max(1);
    let used = total.saturating_sub(mem.available_mb);
    let used_ratio = (used as f32 / total as f32).clamp(0.0, 1.0);
    let heavy = used_ratio > 0.80;
    let fill_color = if heavy {
        warn_accent(dark)
    } else {
        brand_accent(dark)
    };
    let fill_grow = used_ratio.max(if used_ratio > 0.0 { 0.04 } else { 0.0 });
    let rest_grow = (1.0 - fill_grow).max(0.0);

    let total_gb = mem.total_mb as f32 / 1024.0;
    let free_gb = mem.available_mb as f32 / 1024.0;
    let used_gb = used as f32 / 1024.0;
    let budget_label = if mem.budget_mb >= 1024 {
        format!("{:.1} GB", mem.budget_mb as f32 / 1024.0)
    } else {
        format!("{} MB", mem.budget_mb)
    };

    col()
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .center_y()
                .child(
                    text(format!("{used_gb:.1} / {total_gb:.1} GB used"))
                        .font(kit.ty.ui_medium)
                        .color(kit.c.text_base),
                )
                .child(spacer())
                .child(
                    text(format!(
                        "{free_gb:.1} GB free · {} cores",
                        mem.logical_cores
                    ))
                    .font(kit.ty.mono)
                    .color(kit.c.text_muted),
                ),
        )
        .child(
            row()
                .w_full()
                .h(8.0)
                .radius(4.0)
                .fill(kit.c.layer_03)
                .clip_rounded(4.0)
                .child(el().grow(fill_grow).h(8.0).radius(4.0).fill(fill_color))
                .child(el().grow(rest_grow).h(8.0)),
        )
        .child(
            text(format!(
                "Recommended model budget: up to {budget_label} RAM"
            ))
            .font(kit.ty.small)
            .color(kit.c.text_muted),
        )
}

/// Minimalist empty state centered vertically with a soft tonal icon container.
pub fn empty_state(
    ic: &'static Icon,
    title: &str,
    subtitle: &str,
    action: Option<El>,
    dark: bool,
    kit: &Kit,
) -> El {
    let badge = el()
        .size(56.0, 56.0)
        .radius(18.0)
        .fill(tonal_container(dark))
        .center()
        .child(icon(ic, 24.0).color(on_tonal_container(dark)));

    let mut box_col = col()
        .w_full()
        .max_w(320.0)
        .items_center()
        .gap(10.0)
        .child(badge)
        .child(
            text(title.to_owned())
                .font(TextStyle {
                    size: 17.0,
                    weight: 600.0,
                    line_height: 22.0,
                    ..kit.ty.ui
                })
                .color(kit.c.text_base)
                .align(rune::Align::Center)
                .wrap(),
        )
        .child(
            text(subtitle.to_owned())
                .font(kit.ty.ui)
                .color(kit.c.text_muted)
                .align(rune::Align::Center)
                .wrap(),
        );

    if let Some(act) = action {
        box_col = box_col.child(el().pt(6.0).child(act));
    }

    col()
        .w_full()
        .grow(1.0)
        .center()
        .px(24.0)
        .py(32.0)
        .child(box_col)
}

/// Cohesive 16x16 minimal vector icon catalog (Lucide-inspired 1.4px stroke, zero emojis).
pub mod icons {
    use super::Icon;

    pub static CAPTIONS: Icon = Icon {
        name: "m3-captions",
        view: 16.0,
        body: r#"<rect x="2" y="3.25" width="12" height="9.5" rx="2" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M4.75 7.25H7.25M9 7.25H11.25M4.75 9.75H9.25M10.75 9.75H11.25" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>"#,
    };

    pub static HISTORY: Icon = Icon {
        name: "m3-history",
        view: 16.0,
        body: r#"<circle cx="8" cy="8" r="5.5" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M8 5V8.2L10.3 9.6" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    };

    pub static MODELS: Icon = Icon {
        name: "m3-models",
        view: 16.0,
        body: r#"<rect x="4.5" y="4.5" width="7" height="7" rx="1.4" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M6.5 2V4.5M9.5 2V4.5M6.5 11.5V14M9.5 11.5V14M2 6.5H4.5M2 9.5H4.5M11.5 6.5H14M11.5 9.5H14" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>"#,
    };

    pub static SETTINGS: Icon = Icon {
        name: "m3-settings-gear",
        view: 16.0,
        body: r#"<path d="M6.7 2.25H9.3L9.7 3.85C10.1 4 10.45 4.2 10.8 4.45L12.35 3.95L13.65 6.2L12.4 7.3C12.45 7.53 12.48 7.76 12.48 8C12.48 8.24 12.45 8.47 12.4 8.7L13.65 9.8L12.35 12.05L10.8 11.55C10.45 11.8 10.1 12 9.7 12.15L9.3 13.75H6.7L6.3 12.15C5.9 12 5.55 11.8 5.2 11.55L3.65 12.05L2.35 9.8L3.6 8.7C3.55 8.47 3.52 8.24 3.52 8C3.52 7.76 3.55 7.53 3.6 7.3L2.35 6.2L3.65 3.95L5.2 4.45C5.55 4.2 5.9 4 6.3 3.85L6.7 2.25Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/><circle cx="8" cy="8" r="2" stroke="currentColor" stroke-width="1.3" fill="none"/>"#,
    };

    pub static MIC: Icon = Icon {
        name: "m3-mic",
        view: 16.0,
        body: r#"<rect x="5.75" y="2.25" width="4.5" height="7.25" rx="2.25" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="M3.5 7.75A4.5 4.5 0 0 0 12.5 7.75M8 12.25V14.25M5.75 14.25H10.25" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" fill="none"/>"#,
    };

    pub static STOP: Icon = Icon {
        name: "m3-stop",
        view: 16.0,
        body: r#"<rect x="4" y="4" width="8" height="8" rx="1.6" fill="currentColor"/>"#,
    };

    pub static SLIDERS: Icon = Icon {
        name: "m3-sliders",
        view: 16.0,
        body: r#"<path d="M2.5 4.5H13.5M2.5 8H13.5M2.5 11.5H13.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/><circle cx="5.5" cy="4.5" r="1.4" fill="currentColor"/><circle cx="10.5" cy="8" r="1.4" fill="currentColor"/><circle cx="6.5" cy="11.5" r="1.4" fill="currentColor"/>"#,
    };

    pub static SEARCH: Icon = Icon {
        name: "m3-search",
        view: 16.0,
        body: r#"<circle cx="7" cy="7" r="4.5" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M10.4 10.4L13.5 13.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>"#,
    };

    pub static CLOSE: Icon = Icon {
        name: "m3-close",
        view: 16.0,
        body: r#"<path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
    };

    pub static DOWNLOAD: Icon = Icon {
        name: "m3-download",
        view: 16.0,
        body: r#"<path d="M8 2.5V10.5M5 7.75L8 10.75L11 7.75M3 13H13" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    };

    pub static TRASH: Icon = Icon {
        name: "m3-trash",
        view: 16.0,
        body: r#"<path d="M3 4.5H13M6 4.5V3.25C6 2.84 6.34 2.5 6.75 2.5H9.25C9.66 2.5 10 2.84 10 3.25V4.5M4.5 4.5L5.1 12.5C5.14 13.06 5.6 13.5 6.16 13.5H9.84C10.4 13.5 10.86 13.06 10.9 12.5L11.5 4.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    };

    pub static EXPORT: Icon = Icon {
        name: "m3-export",
        view: 16.0,
        body: r#"<path d="M8 10.5V2.5M5 5.25L8 2.25L11 5.25M3 10.5V12.25C3 12.8 3.45 13.25 4 13.25H12C12.55 13.25 13 12.8 13 12.25V10.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    };

    pub static CHECK: Icon = Icon {
        name: "m3-check",
        view: 16.0,
        body: r#"<path d="M3.25 8.5L6.5 11.75L12.75 4.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    };

    pub static CHEVRON_RIGHT: Icon = Icon {
        name: "m3-chevron-right",
        view: 16.0,
        body: r#"<path d="M6 3.5L10.5 8L6 12.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    };

    pub static OVERLAY_PIP: Icon = Icon {
        name: "m3-overlay-pip",
        view: 16.0,
        body: r#"<rect x="2" y="3" width="12" height="10" rx="2" stroke="currentColor" stroke-width="1.35" fill="none"/><rect x="7.5" y="7.5" width="4.75" height="3.75" rx="1" fill="currentColor"/>"#,
    };

    pub static SOUND_WAVE: Icon = Icon {
        name: "m3-sound-wave",
        view: 100.0,
        body: r#"<path d="M 73 20 H 36 A 14 14 0 0 0 22.05 35.2 M 27 80 H 64 A 14 14 0 0 0 77.95 64.8" stroke="currentColor" stroke-width="14" stroke-linecap="round" fill="none"/><rect x="27" y="44" width="6" height="12" rx="3" fill="currentColor"/><rect x="37" y="39" width="6" height="22" rx="3" fill="currentColor"/><rect x="47" y="33" width="6" height="34" rx="3" fill="currentColor"/><rect x="57" y="39" width="6" height="22" rx="3" fill="currentColor"/><rect x="67" y="44" width="6" height="12" rx="3" fill="currentColor"/>"#,
    };
}
