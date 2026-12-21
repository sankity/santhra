//! Live Captions tab: Material 3 Top App Bar, scrollable live transcript stage,
//! floating Extended Record FAB, and Quick Display Options bottom sheet.

use rune::{
    Color, Cx, El, GrowthSpec, ScrollSpec, TextStyle, Tx, col, el, icon, row, spacer, text,
};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Callout, ControlSize, CopyButton, IconButton,
    IconButtonVariant, Kit, RollingText, Sheet, Slider, Spinner,
};

use crate::core::{self, OverlayBackdrop};
use crate::strings::t;
use crate::theme::{self, icons};
use crate::{CaptureState, Screen, State, format_mmss, lang};

pub fn captions_screen(s: &State, safe_area: [f32; 4], dark: bool, kit: &Kit) -> El {
    let l = lang(s);
    let [safe_top, safe_right, _safe_bottom, safe_left] = safe_area;
    let recording = matches!(s.capture, CaptureState::Recording);
    let transitioning = matches!(
        s.capture,
        CaptureState::Preparing | CaptureState::Starting | CaptureState::Stopping
    );

    // Status pill in Top App Bar
    let status_pill = if recording {
        let elapsed = s.elapsed_secs();
        Badge::new("")
            .colors(
                theme::recording_accent(dark).alpha(if dark { 0.22 } else { 0.14 }),
                theme::recording_pill_fg(dark),
                None,
            )
            .leading(
                el().size(7.0, 7.0)
                    .radius(4.0)
                    .fill(theme::recording_accent(dark)),
            )
            .trailing(
                RollingText::new("elapsed-timer", format_mmss(elapsed))
                    .font(TextStyle {
                        size: 12.0,
                        weight: 600.0,
                        ..kit.ty.mono
                    })
                    .color(theme::recording_pill_fg(dark))
                    .build(kit),
            )
            .a11y_children(true)
            .build(kit)
    } else if transitioning {
        Badge::new(match s.capture {
            CaptureState::Preparing => t(l, "preparing"),
            CaptureState::Stopping => t(l, "stopping"),
            _ => t(l, "starting"),
        })
        .colors(kit.c.layer_02, kit.c.text_muted, None)
        .leading(Spinner::new().size(12.0).build(kit))
        .build(kit)
    } else {
        theme::m3_pill_badge(t(l, "ready"), false, dark, kit)
    };

    // Trailing Top App Bar actions: Copy live text + Quick Display Options sheet
    let mut trailing = Vec::new();
    let has_text = !s.finals.is_empty() || !s.partial.is_empty();
    if has_text {
        trailing.push(s.copy_region.view("captions-copy", build_copy_button));
    }
    trailing.push(
        IconButton::new(&icons::OVERLAY_PIP)
            .label(if s.overlay_visible {
                t(l, "hide_overlay")
            } else {
                t(l, "show_overlay")
            })
            .variant(if s.overlay_visible {
                IconButtonVariant::Neutral
            } else {
                IconButtonVariant::Ghost
            })
            .control_size(ControlSize::Large)
            .on_press(|s: &mut State| {
                s.toggle_overlay();
            })
            .build(kit)
            .key("captions-overlay-btn"),
    );
    trailing.push(
        IconButton::new(&icons::SLIDERS)
            .label(t(l, "display_options"))
            .variant(IconButtonVariant::Ghost)
            .control_size(ControlSize::Large)
            .on_press(|s: &mut State| {
                let _ = s.quick_sheet.open();
            })
            .build(kit)
            .key("captions-display-btn"),
    );

    let top_bar = theme::top_app_bar(
        t(l, "captions"),
        Some(status_pill),
        trailing,
        safe_top,
        safe_left,
        safe_right,
        kit,
    );

    // Contextual alert callouts (missing model / permission denied / runtime error)
    let mut banners = Vec::new();
    if !s.active_model_installed {
        banners.push(
            Callout::warning()
                .title(t(l, "model_missing_title"))
                .description(t(l, "model_missing_desc"))
                .action(
                    Button::new(t(l, "open_models"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Regular)
                        .on_press(|s: &mut State| s.select_screen(Screen::Models))
                        .build(kit),
                )
                .build(kit),
        );
    }
    if let CaptureState::Denied(reason) | CaptureState::Failed(reason) = &s.capture {
        banners.push(
            Callout::danger()
                .title(t(l, "capture_blocked"))
                .description(reason.clone())
                .build(kit),
        );
    }

    // Main caption stage
    let stage = if !has_text {
        let empty = if recording {
            theme::empty_state(
                &icons::SOUND_WAVE,
                t(l, "listening_empty"),
                t(l, "listening_hint"),
                None,
                dark,
                kit,
            )
        } else {
            theme::empty_state(
                &icons::MIC,
                t(l, "ready_to_caption"),
                t(l, "idle"),
                None,
                dark,
                kit,
            )
        };
        let mut stage_col = col()
            .key("captions-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .pl(16.0 + safe_left)
            .pr(16.0 + safe_right)
            .pt(12.0)
            .pb(96.0)
            .gap(12.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            });
        for b in banners {
            stage_col = stage_col.child(b);
        }
        stage_col.child(empty)
    } else {
        let font_size = s.settings.caption_font_size.clamp(14.0, 32.0);
        let font_bits = font_size.to_bits();
        let caption_font = TextStyle {
            size: font_size,
            weight: 450.0,
            line_height: (font_size * 1.42).round(),
            ..kit.ty.ui
        };
        let trans_size = (font_size * 0.85).clamp(13.0, 26.0);
        let trans_font = TextStyle {
            size: trans_size,
            weight: 400.0,
            line_height: (trans_size * 1.42).round(),
            ..kit.ty.ui
        };
        let show_timestamps = s.settings.show_timestamps;

        let mut list = col()
            .key("caption-lines")
            .w_full()
            .min_w(0.0)
            .pl(16.0 + safe_left)
            .pr(16.0 + safe_right)
            .pt(14.0)
            .pb(100.0)
            .gap(14.0)
            .growth(GrowthSpec::default())
            .freeze_while_selected(true);

        for b in banners {
            list = list.child(b);
        }

        if let Some(session) = &s.session {
            list = list.child(
                row().center_y().gap(6.0).child(
                    Badge::new(session.source_label())
                        .variant(BadgeVariant::Subtle)
                        .build(kit),
                ),
            );
        }

        for line in &s.finals {
            let line_id = line.id;
            let version = (
                dark,
                show_timestamps,
                font_bits,
                line.start_ms,
                line.text.as_str(),
                line.translated_text.as_deref(),
            );
            list = list.child(
                rune::memo(format!("cap-{line_id}"), version, || {
                    build_final_line(line, caption_font, trans_font, show_timestamps, kit)
                })
                .key(format!("cap-{line_id}")),
            );
        }

        if !s.partial.is_empty() {
            list = list.child(
                col()
                    .key("caption-partial")
                    .w_full()
                    .min_w(0.0)
                    .streaming(true)
                    .adaptive_stream(12.0)
                    .retained(&s.captions_region, build_partial_caption),
            );
        }

        col()
            .key("captions-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::stick_bottom())
            .clip_fade(0.0, 14.0, 0.0, 24.0)
            .child(list)
    };

    // Floating Material 3 Extended Record FAB
    let fab = record_fab(s, dark, kit).pin(None, None, Some(16.0 + safe_right), Some(16.0));

    let body = el().w_full().grow(1.0).min_h(0.0).child(stage).child(fab);

    col()
        .key("screen-captions")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(top_bar)
        .child(body)
}

fn build_final_line(
    line: &santhra_transcript::CaptionLine,
    caption_font: TextStyle,
    trans_font: TextStyle,
    show_timestamps: bool,
    kit: &Kit,
) -> El {
    let mut block = col().w_full().min_w(0.0).gap(4.0);
    if show_timestamps {
        block = block.child(
            text(format_mmss(line.start_ms / 1000))
                .font(TextStyle {
                    size: 11.0,
                    weight: 500.0,
                    ..kit.ty.mono
                })
                .color(kit.c.text_muted),
        );
    }
    block = block.child(
        text(line.text.clone())
            .font(caption_font)
            .color(kit.c.text_base)
            .wrap_anywhere()
            .freeze_while_selected(true),
    );
    if let Some(translated) = &line.translated_text {
        block = block.child(
            text(translated.clone())
                .font(trans_font)
                .color(kit.c.text_muted)
                .wrap_anywhere()
                .freeze_while_selected(true),
        );
    }
    block
}

fn build_partial_caption(s: &State, cx: &mut Cx<State>) -> El {
    if s.partial.is_empty() {
        return el();
    }
    let dark = theme::resolve_dark(s.settings.ui_theme, cx.system_dark());
    let kit = theme::kit(dark);
    let font_size = s.settings.caption_font_size.clamp(14.0, 32.0);
    let caption_font = TextStyle {
        size: font_size,
        weight: 500.0,
        line_height: (font_size * 1.42).round(),
        ..kit.ty.ui
    };
    let trans_size = (font_size * 0.85).clamp(13.0, 26.0);
    let trans_font = TextStyle {
        size: trans_size,
        weight: 400.0,
        line_height: (trans_size * 1.42).round(),
        ..kit.ty.ui
    };

    let mut partial_copy = col().grow(1.0).min_w(0.0).gap(4.0).child(
        text(s.partial.clone())
            .font(caption_font)
            .color(kit.c.text_base)
            .wrap_anywhere()
            .freeze_while_selected(true),
    );
    if let Some(translation) = &s.partial_translation {
        partial_copy = partial_copy.child(
            text(translation.clone())
                .font(trans_font)
                .color(kit.c.text_muted)
                .wrap_anywhere()
                .freeze_while_selected(true),
        );
    }
    row()
        .w_full()
        .min_w(0.0)
        .padding(12.0)
        .gap(10.0)
        .radius(14.0)
        .fill(kit.c.layer_01)
        .border(1.0, theme::brand_accent(dark).alpha(0.32))
        .child(
            el().w(3.0)
                .h_full()
                .min_h(22.0)
                .radius(2.0)
                .fill(theme::brand_accent(dark)),
        )
        .child(partial_copy)
}

fn build_copy_button(s: &State, cx: &mut Cx<State>) -> El {
    let dark = theme::resolve_dark(s.settings.ui_theme, cx.system_dark());
    let kit = theme::kit(dark);
    let l = lang(s);
    let copy_text = s.live_transcript_text();
    if copy_text.is_empty() {
        return el();
    }
    CopyButton::new(copy_text)
        .label(t(l, "copy"))
        .icon_variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Large)
        .on_copy(|s: &mut State, _tx: &mut Tx| {
            let l = lang(s);
            s.push_toast(t(l, "copied"), None, false);
        })
        .build(kit)
}

fn record_fab(s: &State, dark: bool, kit: &Kit) -> El {
    let l = lang(s);
    let (bg, fg, label, leading, enabled) = match &s.capture {
        CaptureState::Idle | CaptureState::Denied(_) | CaptureState::Failed(_) => (
            theme::brand_accent(dark),
            Color::WHITE,
            t(l, "start_captions").to_owned(),
            icon(&icons::MIC, 18.0).color(Color::WHITE),
            true,
        ),
        CaptureState::Recording => (
            theme::recording_accent(dark),
            Color::WHITE,
            t(l, "stop").to_owned(),
            icon(&icons::STOP, 16.0).color(Color::WHITE),
            true,
        ),
        CaptureState::Preparing => (
            kit.c.layer_02,
            kit.c.text_base,
            t(l, "preparing").to_owned(),
            Spinner::new().size(16.0).build(kit),
            false,
        ),
        CaptureState::Starting => (
            kit.c.layer_02,
            kit.c.text_base,
            t(l, "starting").to_owned(),
            Spinner::new().size(16.0).build(kit),
            false,
        ),
        CaptureState::Stopping => (
            kit.c.layer_02,
            kit.c.text_base,
            t(l, "stopping").to_owned(),
            Spinner::new().size(16.0).build(kit),
            false,
        ),
    };

    let mut pill = row()
        .key("start-stop")
        .role("button")
        .label(label.clone())
        .focusable(enabled)
        .hit()
        .h(52.0)
        .px(20.0)
        .gap(10.0)
        .center()
        .radius(999.0)
        .fill(bg)
        .child(leading)
        .child(
            text(label)
                .font(TextStyle {
                    size: 15.0,
                    weight: 600.0,
                    line_height: 20.0,
                    ..kit.ty.ui
                })
                .color(fg),
        );

    if enabled {
        pill = pill.on_press(|s: &mut State| match s.capture {
            CaptureState::Idle | CaptureState::Denied(_) | CaptureState::Failed(_) => {
                s.capture = CaptureState::Preparing;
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
        });
    }

    kit.elevate(pill, &kit.elevation.floating)
}

/// Modal Bottom Sheet for quick live caption display adjustments (text size, translation, timestamps).
pub fn quick_display_sheet(
    s: &State,
    cx: &Cx<State>,
    dark: bool,
    kit: &Kit,
    overlays: &mut Vec<El>,
) {
    let l = lang(s);
    let font_size = s.settings.caption_font_size.clamp(14.0, 32.0);

    let size_control = col()
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(t(l, "caption_text_size"))
                        .font(kit.ty.ui_medium)
                        .color(kit.c.text_base),
                )
                .child(spacer())
                .child(
                    text(format!("{font_size:.0} pt"))
                        .font(kit.ty.mono)
                        .color(kit.c.text_muted),
                ),
        )
        .child(
            Slider::new("quick-font-size", font_size)
                .range(14.0..=32.0)
                .step(1.0)
                .fill()
                .label(t(l, "caption_text_size"))
                .hide_label()
                .on_change(|s: &mut State, v: f32, settled: bool| {
                    s.settings.caption_font_size = v.round().clamp(14.0, 32.0);
                    s.sync_overlay_style();
                    if settled {
                        let _ = s.settings.save();
                    }
                })
                .build(kit),
        );

    let body = col()
        .w_full()
        .gap(10.0)
        .child(size_control)
        .child(el().w_full().h(1.0).fill(kit.c.border_muted))
        .child(theme::m3_toggle_row(
            "quick-overlay",
            t(l, "floating_overlay"),
            Some(t(l, "floating_overlay_desc")),
            s.overlay_visible,
            false,
            |s: &mut State| {
                s.toggle_overlay();
            },
            kit,
        ))
        .child(theme::m3_toggle_row(
            "quick-touch-through",
            t(l, "overlay_touch_through"),
            Some(t(l, "overlay_touch_through_desc")),
            s.settings.overlay_touch_through,
            false,
            |s: &mut State| {
                s.settings.overlay_touch_through = !s.settings.overlay_touch_through;
                let _ = s.settings.save();
                s.sync_overlay_style();
            },
            kit,
        ))
        .child(
            col()
                .w_full()
                .gap(6.0)
                .pt(2.0)
                .child(
                    text(t(l, "overlay_style"))
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                )
                .child(theme::m3_segmented(
                    "quick-overlay-style",
                    &[t(l, "overlay_style_card"), t(l, "overlay_style_highlight")],
                    s.settings.overlay_style.index(),
                    |s: &mut State, idx: usize| {
                        s.settings.overlay_style = OverlayBackdrop::from_index(idx);
                        let _ = s.settings.save();
                        s.sync_overlay_style();
                    },
                    dark,
                    kit,
                )),
        )
        .child(theme::m3_toggle_row(
            "quick-timestamps",
            t(l, "show_timestamps"),
            Some(t(l, "show_timestamps_desc")),
            s.settings.show_timestamps,
            false,
            |s: &mut State| {
                s.settings.show_timestamps = !s.settings.show_timestamps;
                let _ = s.settings.save();
            },
            kit,
        ))
        .child(theme::m3_toggle_row(
            "quick-translation",
            t(l, "translation"),
            Some(t(l, "translation_desc")),
            s.settings.translation_enabled,
            false,
            |s: &mut State| {
                s.settings.translation_enabled = !s.settings.translation_enabled;
                let _ = s.settings.save();
            },
            kit,
        ));

    let footer = theme::m3_filled_button(
        "quick-done",
        t(l, "done"),
        None,
        false,
        |s: &mut State| {
            let _ = s.quick_sheet.close();
        },
        dark,
        kit,
    );

    Sheet::new("quick-display", &s.quick_sheet)
        .title(t(l, "display_options"))
        .description(t(l, "display_options_desc"))
        .grabber(true)
        .close_button(true)
        .outside_dismiss(true)
        .bind(|s: &mut State| &mut s.quick_sheet)
        .child(body)
        .footer(footer)
        .build(kit, cx, overlays);
}
