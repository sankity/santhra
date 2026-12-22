//! Settings tab: grouped Material 3 cards for Appearance, Language & Recognition,
//! and a Collapsible System & Diagnostics panel with DescriptionList and Engine Test.

use rune::{Color, El, ScrollSpec, TextHighlight, TextStyle, col, el, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, Callout, Collapsible, ControlSize, DescriptionList,
    DescriptionListLayout, Kit, ListRow, Slider, Spinner,
};

use crate::core::{self, OVERLAY_HIGHLIGHT_SWATCHES, OverlayBackdrop, UiTheme};
use crate::strings::t;
use crate::theme;
use crate::{Screen, State, lang};

pub fn settings_screen(s: &State, safe_area: [f32; 4], dark: bool, kit: &Kit) -> El {
    let l = lang(s);
    let [safe_top, safe_right, _safe_bottom, safe_left] = safe_area;

    let version_badge =
        theme::m3_pill_badge(format!("v{}", env!("CARGO_PKG_VERSION")), false, dark, kit);

    let top_bar = theme::top_app_bar(
        t(l, "settings"),
        None,
        vec![version_badge],
        safe_top,
        safe_left,
        safe_right,
        kit,
    );

    // 1. Appearance Card
    let font_size = s.settings.caption_font_size.clamp(14.0, 32.0);
    let theme_seg = theme::m3_segmented(
        "set-theme",
        &[
            t(l, "theme_system"),
            t(l, "theme_light"),
            t(l, "theme_dark"),
        ],
        s.settings.ui_theme.index(),
        |s: &mut State, idx: usize| {
            s.settings.ui_theme = UiTheme::from_index(idx);
            let l = lang(s);
            if let Err(err) = s.settings.save() {
                s.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
            }
            s.sync_overlay_style();
        },
        dark,
        kit,
    );

    let font_preview = col()
        .w_full()
        .padding(12.0)
        .radius(12.0)
        .fill(kit.c.layer_02)
        .border(1.0, kit.c.border_muted)
        .child(
            text(t(l, "preview_sample"))
                .font(TextStyle {
                    size: font_size,
                    weight: 450.0,
                    line_height: (font_size * 1.4).round(),
                    ..kit.ty.ui
                })
                .color(kit.c.text_base)
                .wrap(),
        );

    let font_slider_section = col()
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
            Slider::new("settings-font-size", font_size)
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
        )
        .child(font_preview);

    let appearance_card = theme::m3_card(
        Some(t(l, "appearance")),
        None,
        None,
        col()
            .w_full()
            .gap(14.0)
            .child(
                col()
                    .w_full()
                    .gap(6.0)
                    .child(
                        text(t(l, "theme"))
                            .font(kit.ty.small)
                            .color(kit.c.text_muted),
                    )
                    .child(theme_seg),
            )
            .child(el().w_full().h(1.0).fill(kit.c.border_muted))
            .child(font_slider_section)
            .child(el().w_full().h(1.0).fill(kit.c.border_muted))
            .child(theme::m3_toggle_row(
                "set-timestamps",
                t(l, "show_timestamps"),
                Some(t(l, "show_timestamps_desc")),
                s.settings.show_timestamps,
                false,
                |s: &mut State| {
                    s.settings.show_timestamps = !s.settings.show_timestamps;
                    let _ = s.settings.save();
                },
                kit,
            )),
        kit,
    );

    // 2. Floating Overlay Card
    let opacity = s.settings.overlay_opacity.clamp(0.40, 0.95);
    let opacity_pct = (opacity * 100.0).round() as u32;
    let overlay_lines_idx = s.settings.overlay_max_lines.clamp(1, 5) - 1;
    let sample_text = t(l, "preview_sample");
    let preview_size = font_size.clamp(14.0, 20.0);
    let is_highlight = s.settings.overlay_style == OverlayBackdrop::TextHighlight;
    let preview_style = TextStyle {
        size: preview_size,
        weight: 500.0,
        line_height: if is_highlight {
            (preview_size * 1.56).round()
        } else {
            (preview_size * 1.38).round()
        },
        ..kit.ty.ui
    };
    let mut preview_label = text(sample_text)
        .font(preview_style)
        .color(Color::WHITE)
        .wrap();
    if is_highlight {
        let bg = rune::color::hex(&s.settings.overlay_highlight_color)
            .unwrap_or(Color::BLACK)
            .alpha(opacity);
        preview_label = preview_label.text_highlight(
            TextHighlight::new(0..sample_text.len(), bg)
                .pad(4.0)
                .vpad(2.5)
                .radius(5.0),
        );
    }
    let preview_inner = if is_highlight {
        col().w_full().px(12.0).py(10.0).child(preview_label)
    } else {
        let card_bg = rune::color::hex("#121318")
            .unwrap_or(Color::BLACK)
            .alpha(opacity);
        col()
            .w_full()
            .px(12.0)
            .py(10.0)
            .radius(10.0)
            .fill(card_bg)
            .border(1.0, Color::WHITE.alpha(0.16))
            .child(preview_label)
    };
    let overlay_preview = col()
        .w_full()
        .padding(12.0)
        .radius(12.0)
        .fill(rune::color::hex("#18181F").unwrap_or(Color::BLACK))
        .border(1.0, kit.c.border_muted)
        .child(preview_inner);
    let mut overlay_body = col().w_full().gap(10.0);

    if !s.overlay_permission {
        overlay_body = overlay_body.child(
            Callout::info()
                .title(t(l, "overlay_permission_title"))
                .description(t(l, "overlay_permission_desc"))
                .action(
                    Button::new(t(l, "grant_permission"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Regular)
                        .on_press(|s: &mut State| s.request_overlay_permission())
                        .build(kit)
                        .key("overlay-grant-btn"),
                )
                .build(kit),
        );
    }

    let mut style_section = col()
        .w_full()
        .gap(8.0)
        .child(
            text(t(l, "overlay_style"))
                .font(kit.ty.small)
                .color(kit.c.text_muted),
        )
        .child(theme::m3_segmented(
            "set-overlay-style",
            &[t(l, "overlay_style_card"), t(l, "overlay_style_highlight")],
            s.settings.overlay_style.index(),
            |s: &mut State, idx: usize| {
                s.settings.overlay_style = OverlayBackdrop::from_index(idx);
                let l = lang(s);
                if let Err(err) = s.settings.save() {
                    s.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
                }
                s.sync_overlay_style();
            },
            dark,
            kit,
        ));

    if is_highlight {
        let mut swatches = row().w_full().gap(8.0).flex_wrap().center_y();
        let active_hex = s
            .settings
            .overlay_highlight_color
            .trim()
            .to_ascii_uppercase();
        for (name, hex) in OVERLAY_HIGHLIGHT_SWATCHES {
            let selected = active_hex == hex;
            let fill = rune::color::hex(hex).unwrap_or(Color::BLACK);
            let ring_color = if selected {
                theme::brand_accent(dark)
            } else {
                kit.c.border_base
            };
            let swatch = row()
                .key(format!("hl-color-{name}"))
                .role("button")
                .label(name)
                .focusable(true)
                .hit()
                .size(34.0, 34.0)
                .radius(999.0)
                .center()
                .border(if selected { 2.5 } else { 1.0 }, ring_color)
                .on_press(move |s: &mut State| {
                    s.settings.overlay_highlight_color = hex.to_owned();
                    let l = lang(s);
                    if let Err(err) = s.settings.save() {
                        s.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
                    }
                    s.sync_overlay_style();
                })
                .child(
                    el().size(24.0, 24.0)
                        .radius(999.0)
                        .fill(fill)
                        .border(1.0, Color::WHITE.alpha(0.22)),
                );
            swatches = swatches.child(swatch);
        }
        style_section = style_section.child(
            col()
                .w_full()
                .gap(6.0)
                .pt(2.0)
                .child(
                    text(t(l, "overlay_highlight_color"))
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                )
                .child(swatches),
        );
    }

    style_section = style_section.child(overlay_preview);

    overlay_body = overlay_body
        .child(theme::m3_toggle_row(
            "set-overlay-visible",
            t(l, "show_overlay"),
            Some(t(l, "floating_overlay_desc")),
            s.overlay_visible,
            false,
            |s: &mut State| s.toggle_overlay(),
            kit,
        ))
        .child(el().w_full().h(1.0).fill(kit.c.border_muted))
        .child(theme::m3_toggle_row(
            "set-overlay-auto",
            t(l, "overlay_auto_show"),
            Some(t(l, "overlay_auto_show_desc")),
            s.settings.overlay_enabled,
            false,
            |s: &mut State| {
                s.settings.overlay_enabled = !s.settings.overlay_enabled;
                let l = lang(s);
                if let Err(err) = s.settings.save() {
                    s.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
                }
            },
            kit,
        ))
        .child(el().w_full().h(1.0).fill(kit.c.border_muted))
        .child(theme::m3_toggle_row(
            "set-overlay-touch-through",
            t(l, "overlay_touch_through"),
            Some(t(l, "overlay_touch_through_desc")),
            s.settings.overlay_touch_through,
            false,
            |s: &mut State| {
                s.settings.overlay_touch_through = !s.settings.overlay_touch_through;
                let l = lang(s);
                if let Err(err) = s.settings.save() {
                    s.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
                }
                s.sync_overlay_style();
            },
            kit,
        ))
        .child(el().w_full().h(1.0).fill(kit.c.border_muted))
        .child(style_section)
        .child(el().w_full().h(1.0).fill(kit.c.border_muted))
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(
                            text(t(l, "overlay_opacity"))
                                .font(kit.ty.ui_medium)
                                .color(kit.c.text_base),
                        )
                        .child(spacer())
                        .child(
                            text(format!("{opacity_pct}%"))
                                .font(kit.ty.mono)
                                .color(kit.c.text_muted),
                        ),
                )
                .child(
                    Slider::new(
                        "set-overlay-opacity",
                        s.settings.overlay_opacity.clamp(0.40, 0.95),
                    )
                    .range(0.40..=0.95)
                    .step(0.05)
                    .fill()
                    .label(t(l, "overlay_opacity"))
                    .hide_label()
                    .on_change(|s: &mut State, v: f32, settled: bool| {
                        s.settings.overlay_opacity = v.clamp(0.40, 0.95);
                        s.sync_overlay_style();
                        if settled {
                            let _ = s.settings.save();
                        }
                    })
                    .build(kit),
                ),
        )
        .child(el().w_full().h(1.0).fill(kit.c.border_muted))
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    text(t(l, "overlay_lines"))
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                )
                .child(theme::m3_segmented(
                    "set-overlay-lines",
                    &["1", "2", "3", "4", "5"],
                    overlay_lines_idx,
                    |s: &mut State, idx: usize| {
                        s.settings.overlay_max_lines = (idx + 1).clamp(1, 5);
                        let l = lang(s);
                        if let Err(err) = s.settings.save() {
                            s.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
                        }
                        s.sync_overlay_style();
                    },
                    dark,
                    kit,
                )),
        );

    let overlay_card = theme::m3_card(
        Some(t(l, "floating_overlay")),
        None,
        None,
        overlay_body,
        kit,
    );

    // 3. Language & Recognition Card
    let mut lang_pills = row()
        .key("set-language")
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .center_y();
    for lang_opt in santhra_models::speech_languages() {
        let Some(code) = lang_opt.whisper_code else {
            continue;
        };
        let selected = code.eq_ignore_ascii_case(&s.settings.language);
        let fill = if selected {
            theme::tonal_container(dark)
        } else {
            kit.c.layer_02
        };
        let fg = if selected {
            theme::on_tonal_container(dark)
        } else {
            kit.c.text_muted
        };
        let border = if selected {
            theme::brand_accent(dark)
        } else {
            kit.c.border_muted
        };
        let pill = Button::new(code.to_uppercase())
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Regular)
            .skin_with(move |sk| {
                sk.fill(fill)
                    .sheen(None)
                    .shadows(Vec::new())
                    .ring(Some((if selected { 1.5 } else { 1.0 }, border)))
                    .ink(fg)
                    .icon(fg)
            })
            .on_press(move |s: &mut State| {
                s.set_language(code);
            })
            .build(kit)
            .key(format!("set-lang-{code}"))
            .h(32.0)
            .radius(999.0);
        lang_pills = lang_pills.child(pill);
    }

    let active_model_label = santhra_models::entry(&s.settings.model_id)
        .map(|entry| entry.label)
        .unwrap_or(&s.settings.model_id);
    let model_installed = s.active_model_installed;

    let active_model_row = ListRow::new(t(l, "active_model"))
        .key("settings-manage-model")
        .description(active_model_label.to_owned())
        .trailing_accessory(theme::m3_pill_badge(
            if model_installed {
                t(l, "installed")
            } else {
                t(l, "not_installed")
            },
            model_installed,
            dark,
            kit,
        ))
        .chevron()
        .control_size(ControlSize::Large)
        .on_press(|s: &mut State| s.select_screen(Screen::Models))
        .build(kit);

    let mut rec_body = col()
        .w_full()
        .gap(10.0)
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    text(t(l, "language"))
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                )
                .child(lang_pills),
        )
        .child(el().w_full().h(1.0).fill(kit.c.border_muted))
        .child(active_model_row)
        .child(el().w_full().h(1.0).fill(kit.c.border_muted))
        .child(theme::m3_toggle_row(
            "set-vad",
            t(l, "vad"),
            Some(t(l, "vad_desc")),
            s.settings.vad_enabled,
            false,
            |s: &mut State| {
                s.settings.vad_enabled = !s.settings.vad_enabled;
                let l = lang(s);
                if let Err(err) = s.settings.save() {
                    s.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
                }
            },
            kit,
        ))
        .child(el().w_full().h(1.0).fill(kit.c.border_muted))
        .child(theme::m3_toggle_row(
            "set-save",
            t(l, "save_transcripts"),
            Some(t(l, "save_transcripts_desc")),
            s.settings.save_transcripts,
            false,
            |s: &mut State| {
                s.settings.save_transcripts = !s.settings.save_transcripts;
                let l = lang(s);
                if let Err(err) = s.settings.save() {
                    s.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
                }
            },
            kit,
        ))
        .child(el().w_full().h(1.0).fill(kit.c.border_muted))
        .child(theme::m3_toggle_row(
            "set-translation",
            t(l, "translation"),
            Some(t(l, "translation_desc")),
            s.settings.translation_enabled,
            false,
            |s: &mut State| {
                s.settings.translation_enabled = !s.settings.translation_enabled;
                let l = lang(s);
                if let Err(err) = s.settings.save() {
                    s.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
                }
            },
            kit,
        ));

    if s.settings.translation_enabled {
        let active_target = s.settings.target_code();
        let mut target_pills = row().w_full().gap(6.0).flex_wrap().center_y();
        for lang_opt in santhra_models::speech_languages() {
            let Some(code) = lang_opt.whisper_code else {
                continue;
            };
            let selected = code.eq_ignore_ascii_case(active_target);
            let fill = if selected {
                theme::tonal_container(dark)
            } else {
                kit.c.layer_02
            };
            let fg = if selected {
                theme::on_tonal_container(dark)
            } else {
                kit.c.text_muted
            };
            let border = if selected {
                theme::brand_accent(dark)
            } else {
                kit.c.border_muted
            };
            let pill = Button::new(code.to_uppercase())
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Regular)
                .skin_with(move |sk| {
                    sk.fill(fill)
                        .sheen(None)
                        .shadows(Vec::new())
                        .ring(Some((if selected { 1.5 } else { 1.0 }, border)))
                        .ink(fg)
                        .icon(fg)
                })
                .on_press(move |s: &mut State| {
                    s.set_target_language(code);
                })
                .build(kit)
                .key(format!("set-target-{code}"))
                .h(32.0)
                .radius(999.0);
            target_pills = target_pills.child(pill);
        }

        rec_body = rec_body.child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    text(t(l, "target_language"))
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                )
                .child(target_pills),
        );

        let same_language = s.settings.language.eq_ignore_ascii_case(active_target);
        if same_language {
            rec_body = rec_body.child(
                Callout::info()
                    .description(t(l, "translation_same_language"))
                    .build(kit),
            );
        } else if s.settings.translation_route().is_some_and(|r| r.is_pivot()) {
            rec_body = rec_body.child(
                Callout::info()
                    .title(t(l, "translation_pivot_note_title"))
                    .description(format!(
                        "{} → EN → {}: {}",
                        s.settings.language.to_uppercase(),
                        active_target.to_uppercase(),
                        t(l, "translation_pivot_note")
                    ))
                    .build(kit),
            );
        }

        if !same_language && !s.translation_model_installed {
            rec_body = rec_body.child(
                Callout::info()
                    .description(t(l, "translation_missing_hint"))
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
    }

    let recognition_card = theme::m3_card(Some(t(l, "recognition")), None, None, rec_body, kit);

    // 3. System & Diagnostics (Collapsible)
    let mut dl = DescriptionList::new()
        .layout(DescriptionListLayout::Stacked)
        .control_size(ControlSize::Regular)
        .dividers(true);
    for check in &s.checks {
        let value = match &check.value {
            Ok(v) => v.clone(),
            Err(err) => format!("error: {err:#}"),
        };
        dl = dl.item_mono(check.label, value);
    }

    let engine_btn = if s.busy {
        Button::new(t(l, "running"))
            .variant(ButtonVariant::Loading)
            .control_size(ControlSize::Large)
            .leading(Spinner::new().size(16.0).build(kit))
            .disabled(true)
            .build(kit)
            .key("run-engine-test")
            .w_full()
            .h(48.0)
            .radius(14.0)
    } else {
        theme::m3_tonal_button(
            "run-engine-test",
            t(l, "run_engine_test"),
            None,
            false,
            |s: &mut State| {
                s.busy = true;
                s.engine.request((), |()| core::engine_test());
            },
            dark,
            kit,
        )
    };

    let mut diag_body = col()
        .w_full()
        .pt(10.0)
        .gap(12.0)
        .child(dl.build(kit))
        .child(engine_btn);

    if let Some((ok, output)) = &s.engine_out {
        let callout = if *ok {
            Callout::success()
                .title(t(l, "engine_test_ok"))
                .description(output.clone())
                .build(kit)
        } else {
            Callout::danger()
                .title(t(l, "engine_test_failed"))
                .description(output.clone())
                .build(kit)
        };
        diag_body = diag_body.child(callout);
    }

    let diagnostics_collapsible = Collapsible::new(t(l, "diagnostics"), s.diagnostics_open)
        .arrow_always()
        .arrow_end()
        .control_size(ControlSize::Regular)
        .on_toggle(|s: &mut State| s.diagnostics_open = !s.diagnostics_open)
        .child(diag_body)
        .build(kit)
        .key("settings-diagnostics");

    let diagnostics_card = theme::m3_card(None, None, None, diagnostics_collapsible, kit);

    let scroll = col()
        .key("settings-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .pl(16.0 + safe_left)
                .pr(16.0 + safe_right)
                .pt(14.0)
                .pb(28.0)
                .gap(14.0)
                .child(appearance_card)
                .child(overlay_card)
                .child(recognition_card)
                .child(diagnostics_card),
        );

    col()
        .key("screen-settings")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(top_bar)
        .child(scroll)
}
