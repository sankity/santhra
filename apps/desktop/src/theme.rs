use std::sync::OnceLock;

use rune::{Color, ColorScheme, El, Icon, col, el, row, spacer, text};
use rune_kit::{Kit, PopupBackdrop, Switch};
use serde::{Deserialize, Serialize};

pub const FONTS: &[&[u8]] = rune_theme_opencode::FONTS;
pub const FAMILIES: (&str, &str) = rune_theme_opencode::FAMILIES;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiTheme {
    #[default]
    System,
    Light,
    Dark,
}

impl UiTheme {
    pub fn to_color_scheme(self) -> ColorScheme {
        match self {
            UiTheme::System => ColorScheme::System,
            UiTheme::Light => ColorScheme::Light,
            UiTheme::Dark => ColorScheme::Dark,
        }
    }

    pub fn index(self) -> usize {
        match self {
            UiTheme::System => 0,
            UiTheme::Light => 1,
            UiTheme::Dark => 2,
        }
    }

    pub fn from_index(index: usize) -> Self {
        match index {
            1 => UiTheme::Light,
            2 => UiTheme::Dark,
            _ => UiTheme::System,
        }
    }
}

pub fn resolve_dark(theme: UiTheme, system_dark: bool) -> bool {
    match theme {
        UiTheme::System => system_dark,
        UiTheme::Light => false,
        UiTheme::Dark => true,
    }
}

/// Returns Santhra's cached Modern Minimalist `Kit` for the resolved appearance, anchored on
/// `rune-theme-opencode`'s WCAG-calibrated tokens with frosted popups and crisp spacing.
pub fn kit(dark: bool) -> &'static Kit {
    static DARK: OnceLock<Kit> = OnceLock::new();
    static LIGHT: OnceLock<Kit> = OnceLock::new();
    let slot = if dark { &DARK } else { &LIGHT };
    slot.get_or_init(|| {
        let mut k = rune_theme_opencode::kit(dark).clone();
        k.metrics.popup_backdrop =
            Some(PopupBackdrop::frosted(18.0, if dark { 0.86 } else { 0.92 }));
        k
    })
}

/// Semantic accent for live recording indicator dots and active partial-caption accents.
pub fn live_accent(dark: bool) -> Color {
    rune_theme_opencode::scale("apple", dark, 9)
}

/// Semantic warning accent for heavy RAM models or caution indicators.
pub fn warn_accent(dark: bool) -> Color {
    rune_theme_opencode::scale("amber", dark, 9)
}

/// Semantic brand mark highlight.
pub fn brand_accent(dark: bool) -> Color {
    rune_theme_opencode::scale("cobalt", dark, 9)
}

/// Clean Modern Minimalist rounded surface card with optional title, subtitle, and header action.
pub fn surface_card(
    title: Option<&str>,
    subtitle: Option<&str>,
    action: Option<El>,
    content: El,
    kit: &Kit,
) -> El {
    let mut card = col()
        .w_full()
        .min_w(0.0)
        .padding(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(kit.c.layer_01)
        .border(1.0, kit.c.border_muted);

    if title.is_some() || subtitle.is_some() || action.is_some() {
        let mut heading = col().grow(1.0).min_w(0.0).gap(2.0);
        if let Some(t) = title {
            heading = heading.child(text(t).font(kit.ty.ui_medium).color(kit.c.text_base));
        }
        if let Some(sub) = subtitle {
            heading = heading.child(text(sub).wrap().font(kit.ty.small).color(kit.c.text_muted));
        }
        let mut header = row()
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .center_y()
            .child(heading);
        if let Some(act) = action {
            header = header.child(act);
        }
        card = card.child(header);
    }

    card.child(content)
}

/// Full-width settings toggle row with the switch neatly aligned to the trailing edge.
pub fn toggle_row<S: 'static>(
    label: &str,
    checked: bool,
    disabled: bool,
    on_toggle: impl Fn(&mut S) + 'static,
    kit: &Kit,
) -> El {
    let ink = if disabled {
        kit.c.text_faint
    } else {
        kit.c.text_base
    };
    row()
        .w_full()
        .min_w(0.0)
        .py(2.0)
        .gap(12.0)
        .center_y()
        .child(
            text(label)
                .font(kit.ty.body)
                .color(ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            Switch::new(checked)
                .label(label)
                .hide_label()
                .disabled(disabled)
                .on_toggle(on_toggle)
                .build(kit),
        )
}

/// Full-width labeled slider with a crisp right-aligned tabular mono value readout.
pub fn labeled_slider(label: &str, value_display: String, slider: El, kit: &Kit) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .center_y()
                .child(text(label).font(kit.ty.small).color(kit.c.text_base))
                .child(spacer())
                .child(
                    text(value_display)
                        .font(kit.ty.mono)
                        .color(kit.c.text_muted),
                ),
        )
        .child(slider)
}

/// Clean progress meter bar with explicit accent fill so low percentages stay legible.
pub fn ram_meter(
    label: &str,
    value_display: String,
    ratio: f32,
    heavy: bool,
    dark: bool,
    kit: &Kit,
) -> El {
    let clamped = ratio.clamp(0.0, 1.0);
    let fill_color = if heavy {
        warn_accent(dark)
    } else {
        brand_accent(dark)
    };
    let fill_grow = clamped.max(if clamped > 0.0 { 0.04 } else { 0.0 });
    let rest_grow = (1.0 - fill_grow).max(0.0);
    col()
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .center_y()
                .child(text(label).font(kit.ty.small).color(kit.c.text_muted))
                .child(spacer())
                .child(text(value_display).font(kit.ty.mono).color(if heavy {
                    fill_color
                } else {
                    kit.c.text_muted
                })),
        )
        .child(
            row()
                .w_full()
                .h(6.0)
                .radius(3.0)
                .fill(kit.c.layer_03)
                .clip_rounded(3.0)
                .child(el().grow(fill_grow).h(6.0).radius(3.0).fill(fill_color))
                .child(el().grow(rest_grow).h(6.0)),
        )
}

/// Cohesive 16x16 minimal vector icon catalog (consistent 1.3px stroke, zero duplicates).
pub mod icons {
    use super::Icon;

    pub static BRAND_MARK: Icon = Icon {
        name: "santhra-brand",
        view: 100.0,
        body: r#"<path d="M 73 20 H 36 A 14 14 0 0 0 22.05 35.2 M 27 80 H 64 A 14 14 0 0 0 77.95 64.8" stroke="currentColor" stroke-width="14" stroke-linecap="round" fill="none"/><rect x="27" y="44" width="6" height="12" rx="3" fill="currentColor"/><rect x="37" y="39" width="6" height="22" rx="3" fill="currentColor"/><rect x="47" y="33" width="6" height="34" rx="3" fill="currentColor"/><rect x="57" y="39" width="6" height="22" rx="3" fill="currentColor"/><rect x="67" y="44" width="6" height="12" rx="3" fill="currentColor"/>"#,
    };

    pub static LIVE_WAVE: Icon = Icon {
        name: "santhra-live-wave",
        view: 16.0,
        body: r#"<path d="M2.5 8H4.5L6.2 4.2L8.3 11.8L10.3 6.2L11.7 8H13.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    };

    pub static HISTORY_CLOCK: Icon = Icon {
        name: "santhra-history",
        view: 16.0,
        body: r#"<circle cx="8" cy="8" r="5.5" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M8 5V8.2L10.2 9.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    };

    pub static SLIDERS_AUDIO: Icon = Icon {
        name: "santhra-sliders",
        view: 16.0,
        body: r#"<path d="M2.5 4.75H13.5M2.5 11.25H13.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/><circle cx="6" cy="4.75" r="1.65" fill="currentColor"/><circle cx="10.25" cy="11.25" r="1.65" fill="currentColor"/>"#,
    };

    pub static PALETTE: Icon = Icon {
        name: "santhra-palette",
        view: 16.0,
        body: r#"<rect x="2.5" y="3" width="11" height="10" rx="2.5" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M2.5 6.75H13.5M6.75 6.75V13" stroke="currentColor" stroke-width="1.3"/>"#,
    };

    pub static INFO_CIRCLE: Icon = Icon {
        name: "santhra-info",
        view: 16.0,
        body: r#"<circle cx="8" cy="8" r="5.5" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M8 7.25V11" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/><circle cx="8" cy="5.2" r="0.75" fill="currentColor"/>"#,
    };

    pub static OVERLAY_PIP: Icon = Icon {
        name: "santhra-overlay-pip",
        view: 16.0,
        body: r#"<rect x="2" y="3" width="12" height="10" rx="2" stroke="currentColor" stroke-width="1.3" fill="none"/><rect x="6.5" y="7.5" width="5.5" height="3.5" rx="1" fill="currentColor"/>"#,
    };

    pub static PLAY: Icon = Icon {
        name: "santhra-play",
        view: 16.0,
        body: r#"<path d="M5.25 3.75L12.25 8L5.25 12.25V3.75Z" fill="currentColor" stroke="currentColor" stroke-width="1.1" stroke-linejoin="round"/>"#,
    };

    pub static STOP: Icon = Icon {
        name: "santhra-stop",
        view: 16.0,
        body: r#"<rect x="4.25" y="4.25" width="7.5" height="7.5" rx="1.5" fill="currentColor"/>"#,
    };

    pub static SPEAKER: Icon = Icon {
        name: "santhra-speaker",
        view: 16.0,
        body: r#"<path d="M3 6.25H5.5L8.75 3.75V12.25L5.5 9.75H3V6.25Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/><path d="M11 6C11.9 6.75 11.9 9.25 11 10" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" fill="none"/><path d="M12.75 4.5C14.2 5.9 14.2 10.1 12.75 11.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" fill="none"/>"#,
    };

    pub static MORE_HORIZONTAL: Icon = Icon {
        name: "santhra-more",
        view: 16.0,
        body: r#"<circle cx="3.75" cy="8" r="1.15" fill="currentColor"/><circle cx="8" cy="8" r="1.15" fill="currentColor"/><circle cx="12.25" cy="8" r="1.15" fill="currentColor"/>"#,
    };

    pub static EXPORT_SHARE: Icon = Icon {
        name: "santhra-export",
        view: 16.0,
        body: r#"<path d="M8 2.75V9.75M8 2.75L5.25 5.5M8 2.75L10.75 5.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M3 9.75V12C3 12.7 3.55 13.25 4.25 13.25H11.75C12.45 13.25 13 12.7 13 12V9.75" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" fill="none"/>"#,
    };

    pub static REFRESH: Icon = Icon {
        name: "santhra-refresh",
        view: 16.0,
        body: r#"<path d="M12.5 8A4.5 4.5 0 1 1 11.2 4.8L12.75 6.25" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M12.75 3.5V6.25H10" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    };

    pub static TRASH: Icon = Icon {
        name: "santhra-trash",
        view: 16.0,
        body: r#"<path d="M3 4.5H13M6 4.5V3.25C6 2.85 6.35 2.5 6.75 2.5H9.25C9.65 2.5 10 2.85 10 3.25V4.5M4.5 4.5L5.1 12.25C5.15 12.8 5.6 13.25 6.15 13.25H9.85C10.4 13.25 10.85 12.8 10.9 12.25L11.5 4.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    };

    pub static NOTES: Icon = Icon {
        name: "santhra-notes",
        view: 16.0,
        body: r#"<rect x="3" y="2.5" width="10" height="11" rx="1.75" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M5.5 6H10.5M5.5 8.5H10.5M5.5 11H8.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>"#,
    };

    pub static DOWNLOAD: Icon = Icon {
        name: "santhra-download",
        view: 16.0,
        body: r#"<path d="M8 2.75V10M8 10L5.25 7.25M8 10L10.75 7.25M3 12.75H13" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    };

    pub static PENCIL: Icon = Icon {
        name: "santhra-pencil",
        view: 16.0,
        body: r#"<path d="M11.3 2.7L13.3 4.7L5.6 12.4L3 13L3.6 10.4L11.3 2.7Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round" fill="none"/>"#,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_theme_index_roundtrips() {
        for theme in [UiTheme::System, UiTheme::Light, UiTheme::Dark] {
            assert_eq!(UiTheme::from_index(theme.index()), theme);
        }
        assert_eq!(UiTheme::from_index(99), UiTheme::System);
    }

    #[test]
    fn resolve_dark_respects_override_and_system() {
        assert!(resolve_dark(UiTheme::System, true));
        assert!(!resolve_dark(UiTheme::System, false));
        assert!(resolve_dark(UiTheme::Dark, false));
        assert!(!resolve_dark(UiTheme::Light, true));
    }

    #[test]
    fn kit_builds_for_both_modes_with_frosted_popups() {
        for dark in [false, true] {
            let k = kit(dark);
            assert!(k.metrics.popup_backdrop.is_some());
        }
    }
}
