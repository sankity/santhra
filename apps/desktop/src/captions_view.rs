use std::sync::atomic::Ordering;

use rune::{Cx, El, GrowthSpec, OverlaySupport, ScrollSpec, col, el, icon, row, spacer, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Callout, Combobox, ComboboxOption, ControlSize,
    CopyButton, DescriptionList, Divider, Field, IconButton, IconButtonVariant, Kit, ListRow,
    Loader, Placement, Popover, RollingText, ScrollBar, SegmentedControl, Slider,
};
use santhra_models::{entry, speech_language};
use santhra_runtime::RecognitionPreset;
use santhra_transcript::TranslationStatus;

use crate::app::{
    Section, Shared, State, caption_mode_index, format_mmss, go_to_section, set_caption_mode,
    start_session, stop_session, toggle_overlay,
};
use crate::settings::{CaptionMode, OverlayStyle, Settings};
use crate::settings_view::{
    layout_index, set_click_through, set_highlight_opacity, set_opacity, set_overlay_layout,
    set_overlay_style, set_preset, set_source, style_index,
};
use crate::theme::{self, icons};

pub(crate) fn display_source_text(raw: &str) -> String {
    let word_count = raw.split_whitespace().count();
    let mut letters = 0usize;
    let mut uppercase = 0usize;
    for ch in raw.chars() {
        if ch.is_alphabetic() {
            letters += 1;
            if ch.is_uppercase() {
                uppercase += 1;
            }
        }
    }
    if word_count >= 2 && letters >= 8 && uppercase * 10 >= letters * 6 {
        let mut out = String::with_capacity(raw.len());
        let mut capitalized = false;
        for ch in raw.chars() {
            if !capitalized && ch.is_alphabetic() {
                capitalized = true;
                out.extend(ch.to_uppercase());
            } else {
                out.extend(ch.to_lowercase());
            }
        }
        out
    } else {
        raw.to_owned()
    }
}

#[allow(clippy::too_many_arguments)]
pub fn captions_body(
    s: &State,
    shared: &Shared,
    settings: &Settings,
    kit: &Kit,
    overlays: &mut Vec<El>,
    narrow: bool,
    compact_dock: bool,
    tight_dock: bool,
    dark: bool,
) -> El {
    let snapshot = shared.snapshot();
    let running = s.session.is_some();
    let model_ok = shared.model_ok.load(Ordering::Relaxed);
    let pad_x = if narrow { 16.0 } else { 32.0 };
    let font_key = {
        let font = shared.font.lock().unwrap();
        (font.family, font.size.to_bits())
    };
    let mode_key = caption_mode_index(settings.caption_mode);

    let stage = if snapshot.finals.is_empty() && snapshot.partial.is_empty() {
        empty_stage(s, settings, kit, running, model_ok, dark)
    } else {
        let mut lines = col()
            .key("caption-lines")
            .w_full()
            .max_w(780.0)
            .gap(20.0)
            .px(pad_x)
            .pt(28.0)
            .pb(28.0)
            .growth(GrowthSpec::default());
        for line in &snapshot.finals {
            let status_key = translation_status_key(line.translation_status);
            let version = (
                dark,
                narrow,
                settings.effective_translation_enabled(),
                mode_key,
                font_key,
                line.start_ms,
                status_key,
                line.text.as_str(),
                line.translated_text.as_deref(),
            );
            let line_id = line.id;
            lines = lines.child(
                rune::memo(format!("cap-{line_id}"), version, || {
                    caption_line(
                        CaptionContent {
                            key_prefix: Some(line_id),
                            text: &line.text,
                            translated: line.translated_text.as_deref(),
                            status: line.translation_status,
                            mode: settings.caption_mode,
                            italic: false,
                            start_ms: Some(line.start_ms),
                        },
                        shared,
                        settings,
                        narrow,
                        dark,
                        kit,
                    )
                })
                .key(format!("cap-{line_id}")),
            );
        }
        if settings.show_partial && !snapshot.partial.is_empty() {
            lines = lines.child(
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
            .key("captions")
            .grow(1.0)
            .w_full()
            .min_h(0.0)
            .items_center()
            .scroll(ScrollSpec { stick_bottom: true })
            .clip_fade(0.0, 20.0, 0.0, 28.0)
            .child(lines)
            .scroll_bar(kit)
    };

    let dock = transport_dock(
        s,
        shared,
        settings,
        &snapshot,
        kit,
        overlays,
        running,
        model_ok,
        narrow,
        compact_dock,
        tight_dock,
        dark,
    );

    let mut workspace = col()
        .key("captions-workspace")
        .grow(1.0)
        .w_full()
        .min_h(0.0);
    if let Some(err) = &s.translation_error {
        workspace = workspace.child(
            row().w_full().justify_center().px(pad_x).pt(16.0).child(
                col().w_full().max_w(780.0).child(
                    Callout::warning()
                        .description(format!("Translation unavailable: {err}"))
                        .build(kit)
                        .key("translation-unavailable-banner"),
                ),
            ),
        );
    }
    workspace.child(stage).child(dock)
}

fn empty_stage(
    s: &State,
    settings: &Settings,
    kit: &Kit,
    running: bool,
    model_ok: bool,
    dark: bool,
) -> El {
    let active_model = settings
        .model_id
        .as_deref()
        .and_then(entry)
        .map(|item| item.label)
        .unwrap_or(crate::i18n::t!("legacy_folder"));
    let lang_label = settings
        .language
        .as_deref()
        .and_then(speech_language)
        .map(|l| l.label)
        .unwrap_or("English");
    let source_name = active_source_label(settings);

    let (title, hint) = if !model_ok {
        (
            crate::i18n::t!("no_model_title"),
            crate::i18n::t!("no_model_hint"),
        )
    } else if running {
        (
            crate::i18n::t!("listening_title"),
            crate::i18n::t!("no_speech_hint"),
        )
    } else {
        (
            crate::i18n::t!("no_captions_yet"),
            crate::i18n::t!("press_start_hint"),
        )
    };

    let emblem = if running {
        row()
            .size(44.0, 44.0)
            .radius(22.0)
            .center()
            .fill(theme::live_accent(dark).alpha(0.14))
            .border(1.0, theme::live_accent(dark).alpha(0.32))
            .child(
                Loader::new()
                    .size(18.0)
                    .color(theme::live_accent(dark))
                    .build(kit),
            )
    } else {
        row()
            .size(44.0, 44.0)
            .radius(22.0)
            .center()
            .fill(kit.c.layer_02)
            .border(1.0, kit.c.border_muted)
            .child(icon(&icons::BRAND_MARK, 18.0).color(kit.c.icon_muted))
    };

    let mut hero = col()
        .max_w(420.0)
        .gap(12.0)
        .items_center()
        .child(emblem)
        .child(
            text(title)
                .font(kit.ty.body_medium)
                .color(kit.c.text_base)
                .center(),
        )
        .child(
            text(hint)
                .font(kit.ty.small)
                .color(kit.c.text_muted)
                .wrap()
                .center(),
        );

    if !model_ok {
        hero = hero.child(
            row().pt(4.0).child(
                Button::new(crate::i18n::t!("open_recognition"))
                    .icon(&icons::DOWNLOAD)
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Large)
                    .on_press(|s: &mut State| go_to_section(s, Section::Recognition))
                    .build(kit),
            ),
        );
    } else {
        let context_pill = row()
            .mt(4.0)
            .px(12.0)
            .py(6.0)
            .radius(999.0)
            .fill(kit.c.layer_01)
            .border(1.0, kit.c.border_muted)
            .gap(8.0)
            .center_y()
            .child(
                text(format!("{source_name}  ·  {lang_label}  ·  {active_model}"))
                    .font(kit.ty.small)
                    .color(kit.c.text_muted)
                    .truncate(),
            );
        hero = hero.child(context_pill);
    }

    let _ = s;
    col()
        .key("captions")
        .grow(1.0)
        .w_full()
        .min_h(0.0)
        .px(24.0)
        .center()
        .child(hero)
}

#[allow(clippy::too_many_arguments)]
fn transport_dock(
    s: &State,
    shared: &Shared,
    settings: &Settings,
    snapshot: &santhra_transcript::CaptionSnapshot,
    kit: &Kit,
    overlays: &mut Vec<El>,
    running: bool,
    model_ok: bool,
    narrow: bool,
    compact_dock: bool,
    tight_dock: bool,
    dark: bool,
) -> El {
    let source_label = active_source_label(settings);
    let compact_btn = compact_dock || tight_dock;
    let targets = shared.targets();

    let mut source_list = col().w(260.0).gap(2.0).padding(4.0);
    let current_target = settings.target.as_deref();
    source_list = source_list.child(source_option_row(
        crate::i18n::t!("default_sink").to_owned(),
        current_target.is_none(),
        None,
        kit,
    ));
    if let Some(targets) = targets.as_deref() {
        for src in targets {
            let key = src.source.key();
            let active = current_target.is_some() && current_target == key.as_deref();
            source_list = source_list.child(source_option_row(src.label.clone(), active, key, kit));
        }
    }

    let source_max_w = if tight_dock && !compact_dock {
        104.0
    } else if compact_dock {
        130.0
    } else {
        220.0
    };
    let source_trigger = Button::new(source_label.clone())
        .icon(&icons::SPEAKER)
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .expanded(s.source_popover_open)
        .help(crate::i18n::t!("audio_source"))
        .on_press(|s: &mut State| {
            if !s.source_popover_open {
                crate::app::refresh_sources();
            }
            s.source_popover_open = !s.source_popover_open;
        })
        .build(kit)
        .key("dock-source-trigger")
        .max_w(source_max_w)
        .shrink();

    let source_popover = Popover::new("dock-source")
        .trigger(source_trigger)
        .label(crate::i18n::t!("audio_source"))
        .open(s.source_popover_open)
        .placement(Placement::TopStart)
        .on_close(|s: &mut State| s.source_popover_open = false)
        .child(source_list)
        .build(kit, overlays);

    let mode_switch = if settings.effective_translation_enabled() && !compact_dock {
        SegmentedControl::new(
            &[
                crate::i18n::t!("mode_original"),
                crate::i18n::t!("mode_translated"),
                crate::i18n::t!("mode_both"),
            ],
            Some(caption_mode_index(settings.caption_mode)),
        )
        .key("caption-mode-switch")
        .label(crate::i18n::t!("caption_display"))
        .fit()
        .on_pick(|s: &mut State, index, _| set_caption_mode(s, index))
        .build(kit)
    } else {
        el()
    };

    let elapsed_badge = if running {
        let secs = s
            .session_started_at
            .map(|start| start.elapsed().as_secs())
            .unwrap_or(0);
        let clock = format!("{:02}:{:02}", secs / 60, secs % 60);
        Badge::new("")
            .colors(theme::live_accent(dark).alpha(0.12), kit.c.text_base, None)
            .leading(
                el().size(6.0, 6.0)
                    .radius(3.0)
                    .fill(theme::live_accent(dark))
                    .a11y_hidden(),
            )
            .trailing(
                RollingText::new("live-elapsed", clock)
                    .font(kit.ty.mono)
                    .color(kit.c.text_base)
                    .duration(0.32)
                    .build(kit),
            )
            .build(kit)
    } else {
        el()
    };

    let has_text = !snapshot.finals.is_empty() || !snapshot.partial.is_empty();
    let copy_btn = if has_text {
        s.copy_region.view("dock-copy", build_dock_copy_button)
    } else {
        el()
    };

    let transport_btn = if running {
        let label = if compact_btn {
            crate::i18n::t!("stop")
        } else {
            crate::i18n::t!("stop_listening")
        };
        let mut btn = Button::new(label)
            .icon(&icons::STOP)
            .variant(ButtonVariant::Danger)
            .control_size(if compact_btn {
                ControlSize::Regular
            } else {
                ControlSize::Large
            })
            .shortcut(settings.shortcut.clone())
            .on_press(stop_session);
        if !compact_btn {
            btn = btn.show_shortcut();
        }
        btn.build(kit).key("transport-stop")
    } else {
        let label = if compact_btn {
            crate::i18n::t!("start")
        } else {
            crate::i18n::t!("start_listening")
        };
        let mut btn = Button::new(label)
            .icon(&icons::PLAY)
            .variant(ButtonVariant::Contrast)
            .control_size(if compact_btn {
                ControlSize::Regular
            } else {
                ControlSize::Large
            })
            .disabled(!model_ok)
            .shortcut(settings.shortcut.clone())
            .on_press(start_session);
        if !compact_btn {
            btn = btn.show_shortcut();
        }
        btn.build(kit).key("transport-start")
    };

    let mut bar = row()
        .key("transport-dock")
        .w_full()
        .min_w(0.0)
        .max_w(780.0)
        .px(if tight_dock { 8.0 } else { 10.0 })
        .py(8.0)
        .gap(if tight_dock { 4.0 } else { 8.0 })
        .center_y()
        .radius(14.0)
        .fill(kit.c.layer_01.alpha(if dark { 0.88 } else { 0.92 }))
        .border(1.0, kit.c.border_base)
        .backdrop_blur(14.0)
        .child(source_popover);
    if settings.effective_translation_enabled() && !compact_dock {
        bar = bar.child(mode_switch);
    }
    bar = bar.child(spacer());
    if running && !tight_dock {
        bar = bar.child(elapsed_badge);
    }
    if has_text {
        bar = bar.child(copy_btn);
    }
    bar = bar.child(transport_btn);

    row()
        .w_full()
        .min_w(0.0)
        .px(if narrow || tight_dock { 8.0 } else { 24.0 })
        .pb(16.0)
        .pt(8.0)
        .justify_center()
        .child(bar)
}

fn source_option_row(label: String, active: bool, target: Option<String>, kit: &Kit) -> El {
    let leading = if active {
        icon(&rune_kit::glyphs::CHECK_SMALL, 12.0).color(kit.c.icon_base)
    } else {
        el().size(12.0, 12.0)
    };
    ListRow::new(label)
        .control_size(ControlSize::Small)
        .selected(active)
        .leading(leading)
        .on_press(move |s: &mut State| {
            set_source(s, target.clone());
            s.source_popover_open = false;
        })
        .build(kit)
}

pub fn live_inspector(
    s: &State,
    shared: &Shared,
    settings: &Settings,
    kit: &Kit,
    overlays: &mut Vec<El>,
    dark: bool,
) -> El {
    let targets = shared.targets();
    let loading = shared.sources_loading.load(Ordering::Relaxed);
    let snapshot = shared.snapshot();
    let caps = shared.overlay_status.lock().unwrap().capabilities;
    let click_through_ok = caps.is_none_or(|c| c.click_through != OverlaySupport::Unsupported);

    let mut source_options = vec![ComboboxOption::new(
        "default",
        crate::i18n::t!("default_sink"),
    )];
    if let Some(targets) = targets.as_deref() {
        for source in targets {
            source_options.push(ComboboxOption::new(
                source.source.key().unwrap_or_else(|| "default".into()),
                source.label.clone(),
            ));
        }
    }
    if let Some(current) = settings.target.as_deref()
        && !source_options.iter().any(|o| o.id == current)
    {
        source_options.push(ComboboxOption::new(current.to_owned(), current.to_owned()));
    }
    let source_picker = Combobox::new(
        "inspector-source",
        &s.inspector_source_combo,
        &source_options,
        |s: &mut State| &mut s.inspector_source_combo,
    )
    .label(crate::i18n::t!("audio_source"))
    .fill()
    .modal_wheel_outside(true)
    .current(Some(settings.target.as_deref().unwrap_or("default")))
    .on_choose(|s, id, _| {
        set_source(
            s,
            if id == "default" {
                None
            } else {
                Some(id.to_owned())
            },
        );
    })
    .build(kit, overlays);

    let preset = settings
        .preset
        .as_deref()
        .and_then(RecognitionPreset::parse);
    let preset_index = preset.and_then(|p| RecognitionPreset::ALL.iter().position(|x| *x == p));

    let active_model = settings
        .model_id
        .as_deref()
        .and_then(entry)
        .map(|item| format!("{} (~{} MB)", item.label, item.ram_mb))
        .unwrap_or_else(|| crate::i18n::t!("legacy_folder").to_owned());

    let secs = s
        .session_started_at
        .map(|start| start.elapsed().as_secs())
        .unwrap_or(0);
    let elapsed_str = format!("{:02}:{:02}", secs / 60, secs % 60);

    let telemetry = DescriptionList::new()
        .key("live-telemetry")
        .dividers(true)
        .item(crate::i18n::t!("elapsed_label"), elapsed_str)
        .item(
            crate::i18n::t!("segments_label"),
            snapshot.finals.len().to_string(),
        )
        .item(crate::i18n::t!("model_label"), active_model)
        .build(kit);

    let refresh_btn = IconButton::new(&icons::REFRESH)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(crate::i18n::t!("refresh_sources"))
        .help(crate::i18n::t!("refresh_sources"))
        .disabled(loading)
        .on_press(|_: &mut State| crate::app::refresh_sources())
        .build(kit);

    let mut body = col()
        .w_full()
        .min_w(0.0)
        .padding(16.0)
        .gap(16.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .center_y()
                .justify_between()
                .child(
                    text(crate::i18n::t!("session_controls"))
                        .font(kit.ty.ui_medium)
                        .color(kit.c.text_base),
                )
                .child(refresh_btn),
        )
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .gap(12.0)
                .child(
                    Field::new()
                        .label(crate::i18n::t!("audio_source"))
                        .control(source_picker)
                        .build(kit),
                )
                .child(
                    Field::new()
                        .label(crate::i18n::t!("preset_label"))
                        .control(
                            SegmentedControl::new(
                                &[
                                    crate::i18n::t!("preset_fast"),
                                    crate::i18n::t!("preset_balanced"),
                                    crate::i18n::t!("preset_accurate"),
                                ],
                                preset_index,
                            )
                            .label(crate::i18n::t!("preset_label"))
                            .fit()
                            .on_pick(|s, index, _| set_preset(s, index))
                            .build(kit),
                        )
                        .build(kit),
                ),
        )
        .child(Divider::horizontal().build(kit))
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .gap(12.0)
                .child(
                    text(crate::i18n::t!("overlay_quick"))
                        .font(kit.ty.small_medium)
                        .color(kit.c.text_muted),
                )
                .child(theme::toggle_row(
                    crate::i18n::t!("show_overlay"),
                    settings.overlay_enabled,
                    false,
                    toggle_overlay,
                    kit,
                ))
                .child(
                    Field::new()
                        .label(crate::i18n::t!("overlay_style"))
                        .control(
                            SegmentedControl::new(
                                &[
                                    crate::i18n::t!("style_card"),
                                    crate::i18n::t!("style_text_highlight"),
                                ],
                                Some(style_index(settings.overlay_style)),
                            )
                            .label(crate::i18n::t!("overlay_style"))
                            .fit()
                            .on_pick(|s, index, _| set_overlay_style(s, index))
                            .build(kit),
                        )
                        .build(kit),
                )
                .child(
                    Field::new()
                        .label(crate::i18n::t!("caption_lines"))
                        .control(
                            SegmentedControl::new(
                                &[
                                    crate::i18n::t!("layout_full"),
                                    crate::i18n::t!("layout_compact"),
                                    crate::i18n::t!("layout_last_line"),
                                ],
                                Some(layout_index(settings.overlay_layout)),
                            )
                            .label(crate::i18n::t!("caption_lines"))
                            .fit()
                            .on_pick(|s, index, _| set_overlay_layout(s, index))
                            .build(kit),
                        )
                        .build(kit),
                )
                .child(if settings.overlay_style == OverlayStyle::TextHighlight {
                    theme::labeled_slider(
                        crate::i18n::t!("highlight_opacity"),
                        format!("{:.0}%", settings.highlight_opacity * 100.0),
                        Slider::new("inspector-highlight-opacity", settings.highlight_opacity)
                            .range(0.2..=1.0)
                            .step(0.05)
                            .label(crate::i18n::t!("highlight_opacity"))
                            .hide_label()
                            .fill()
                            .value_text(format!("{:.0}%", settings.highlight_opacity * 100.0))
                            .on_change(set_highlight_opacity)
                            .build(kit),
                        kit,
                    )
                } else {
                    theme::labeled_slider(
                        crate::i18n::t!("opacity"),
                        format!("{:.0}%", settings.overlay_opacity * 100.0),
                        Slider::new("inspector-opacity", settings.overlay_opacity)
                            .range(0.1..=1.0)
                            .step(0.05)
                            .label(crate::i18n::t!("opacity"))
                            .hide_label()
                            .fill()
                            .value_text(format!("{:.0}%", settings.overlay_opacity * 100.0))
                            .on_change(set_opacity)
                            .build(kit),
                        kit,
                    )
                })
                .child(theme::toggle_row(
                    crate::i18n::t!("click_through"),
                    settings.overlay_click_through,
                    !click_through_ok,
                    {
                        let value = settings.overlay_click_through;
                        move |s: &mut State| set_click_through(s, !value)
                    },
                    kit,
                )),
        )
        .child(Divider::horizontal().build(kit))
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(
                    text(crate::i18n::t!("live_telemetry"))
                        .font(kit.ty.small_medium)
                        .color(kit.c.text_muted),
                )
                .child(telemetry),
        );

    if let Some(code) = &s.detected_language {
        let label = santhra_models::speech_language_by_whisper_code(code)
            .map(|l| l.label)
            .unwrap_or(code);
        body = body.child(
            Badge::new(crate::i18n::tf!(
                "detected_language",
                &[("language", &label)]
            ))
            .variant(BadgeVariant::Accent)
            .build(kit),
        );
    }

    let _ = dark;
    col()
        .key("live-inspector")
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(body)
        .scroll_bar(kit)
}

fn active_source_label(settings: &Settings) -> String {
    match settings.target.as_deref() {
        None => crate::i18n::t!("default_sink").to_owned(),
        Some(key) => {
            let targets = Shared::get().targets();
            targets
                .and_then(|list| {
                    list.iter()
                        .find(|src| src.source.key().as_deref() == Some(key))
                        .map(|src| src.label.clone())
                })
                .unwrap_or_else(|| key.to_owned())
        }
    }
}

fn translation_status_key(status: TranslationStatus) -> u8 {
    match status {
        TranslationStatus::NotRequested => 0,
        TranslationStatus::Pending => 1,
        TranslationStatus::Completed => 2,
        TranslationStatus::Failed => 3,
    }
}

pub(crate) fn cached_transcript_text(
    s: &State,
    shared: &Shared,
    snapshot: &santhra_transcript::CaptionSnapshot,
) -> String {
    let settings = shared.settings();
    let effective_tr = settings.effective_translation_enabled();
    let mode = if effective_tr {
        settings.caption_mode
    } else {
        CaptionMode::Original
    };
    let rev = shared.snapshot_revision();
    let cache_key =
        rev.wrapping_mul(8) ^ (caption_mode_index(mode) << 1) ^ usize::from(effective_tr);
    let mut cache = s.captions_text_cache.lock().unwrap();
    if cache.0 == cache_key {
        return cache.1.clone();
    }
    let mut lines: Vec<String> = snapshot
        .finals
        .iter()
        .map(|l| {
            let stamp = format_mmss(l.start_ms);
            let translated = l
                .translated_text
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty());
            match (mode, translated) {
                (CaptionMode::Translated, Some(tr)) => format!("[{stamp}] {tr}"),
                (CaptionMode::Both, Some(tr)) => format!("[{stamp}] {}\n        {tr}", l.text),
                _ => format!("[{stamp}] {}", l.text),
            }
        })
        .collect();
    if !snapshot.partial.is_empty() {
        let partial_tr = snapshot
            .partial_translation
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty());
        let partial_line = match (mode, partial_tr) {
            (CaptionMode::Translated, Some(tr)) => tr.to_owned(),
            (CaptionMode::Both, Some(tr)) => format!("{}\n        {tr}", snapshot.partial),
            _ => snapshot.partial.clone(),
        };
        lines.push(partial_line);
    }
    let joined = lines.join("\n");
    *cache = (cache_key, joined.clone());
    joined
}

fn build_dock_copy_button(s: &State, cx: &mut Cx<State>) -> El {
    let shared = Shared::get();
    let settings = shared.settings();
    let dark = theme::resolve_dark(settings.ui_theme, cx.system_dark());
    let kit = theme::kit(dark);
    let tight_dock = cx
        .layout_with("captions-workspace", |r| r[2] < 740.0)
        .unwrap_or(false);
    let snapshot = shared.snapshot();
    let text = cached_transcript_text(s, shared, &snapshot);
    CopyButton::new(text)
        .bind(&s.copy_captions_state, |s: &mut State| {
            &mut s.copy_captions_state
        })
        .show_label(!tight_dock)
        .label(crate::i18n::t!("copy_all"))
        .copied_label(crate::i18n::t!("copied"))
        .help(crate::i18n::t!("copy_all"))
        .build(kit)
}

fn build_partial_caption(_: &State, cx: &mut Cx<State>) -> El {
    let shared = Shared::get();
    let settings = shared.settings();
    if !settings.show_partial {
        return el();
    }
    let snapshot = shared.snapshot();
    if snapshot.partial.is_empty() {
        return el();
    }
    let dark = theme::resolve_dark(settings.ui_theme, cx.system_dark());
    let kit = theme::kit(dark);
    let narrow = cx.layout_with("split", |r| r[2] < 760.0).unwrap_or(false);
    let partial_status = if snapshot.partial_translation.is_some() {
        TranslationStatus::Completed
    } else if settings.effective_partial_translation_enabled()
        && !shared.translation_unavailable.load(Ordering::Relaxed)
    {
        TranslationStatus::Pending
    } else {
        TranslationStatus::NotRequested
    };
    caption_line(
        CaptionContent {
            key_prefix: None,
            text: &snapshot.partial,
            translated: snapshot.partial_translation.as_deref(),
            status: partial_status,
            mode: settings.caption_mode,
            italic: true,
            start_ms: None,
        },
        shared,
        &settings,
        narrow,
        dark,
        kit,
    )
}

fn translation_badge(status: TranslationStatus, kit: &Kit) -> Option<El> {
    let (label, variant) = match status {
        TranslationStatus::Pending => (crate::i18n::t!("badge_pending"), BadgeVariant::Subtle),
        TranslationStatus::Failed => (crate::i18n::t!("badge_failed"), BadgeVariant::Neutral),
        TranslationStatus::Completed | TranslationStatus::NotRequested => return None,
    };
    Some(Badge::new(label).variant(variant).build(kit))
}

struct CaptionContent<'a> {
    key_prefix: Option<u64>,
    text: &'a str,
    translated: Option<&'a str>,
    status: TranslationStatus,
    mode: CaptionMode,
    italic: bool,
    start_ms: Option<u64>,
}

fn caption_line(
    content: CaptionContent<'_>,
    shared: &Shared,
    settings: &Settings,
    narrow: bool,
    dark: bool,
    kit: &Kit,
) -> El {
    let mut style = shared.caption_style(content.italic);
    if narrow {
        style.size = style.size.min(24.0);
    }
    style = style.lh(style.size * 1.48);

    let translated_style = style;
    let mut source_muted_style = shared.caption_style(content.italic);
    if narrow {
        source_muted_style.size = source_muted_style.size.min(20.0);
    }
    source_muted_style.size = (style.size * 0.78).clamp(11.5, 16.0);
    source_muted_style = source_muted_style.lh(source_muted_style.size * 1.4);

    let primary_ink = if content.italic {
        kit.c.text_base.alpha(0.84)
    } else {
        kit.c.text_base
    };
    let text_key = match content.key_prefix {
        Some(id) => format!("cap-text-{id}"),
        None => "cap-text-partial".to_owned(),
    };
    let trans_key = match content.key_prefix {
        Some(id) => format!("cap-tr-{id}"),
        None => "cap-tr-partial".to_owned(),
    };

    let original = text(content.text.to_owned())
        .key(text_key.clone())
        .selectable(true)
        .freeze_while_selected(true)
        .wrap_anywhere()
        .shrink()
        .grow(1.0)
        .min_w(0.0)
        .font(style)
        .color(primary_ink);
    let badge = if content.mode == CaptionMode::Both && content.status == TranslationStatus::Pending
    {
        None
    } else {
        translation_badge(content.status, kit)
    };

    let gutter = match content.start_ms {
        Some(ms) => col().w(46.0).pt(6.0).shrink().child(
            text(format_mmss(ms))
                .font(kit.ty.mono)
                .color(kit.c.text_faint),
        ),
        None => col().w(46.0).pt(8.0).items_end().pr(10.0).shrink().child(
            el().size(3.0, 18.0)
                .radius(1.5)
                .fill(theme::live_accent(dark)),
        ),
    };

    let body = if !settings.effective_translation_enabled() || content.mode == CaptionMode::Original
    {
        original
    } else if content.mode == CaptionMode::Both {
        let muted_source = text(display_source_text(content.text))
            .key(text_key)
            .selectable(true)
            .freeze_while_selected(true)
            .wrap_anywhere()
            .shrink()
            .grow(1.0)
            .min_w(0.0)
            .font(source_muted_style)
            .color(kit.c.text_muted.alpha(0.82));
        match (content.translated, content.status) {
            (Some(translated), _) => col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(4.0)
                .child(muted_source)
                .child(
                    text(translated.to_owned())
                        .key(trans_key)
                        .selectable(true)
                        .freeze_while_selected(true)
                        .wrap_anywhere()
                        .shrink()
                        .grow(1.0)
                        .min_w(0.0)
                        .font(translated_style)
                        .color(primary_ink),
                ),
            (None, TranslationStatus::Pending) => {
                let mut pending_style = shared.caption_style(true);
                pending_style.size = translated_style.size;
                pending_style = pending_style.lh(translated_style.size * 1.48);
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(4.0)
                    .child(muted_source)
                    .child(
                        text(crate::i18n::t!("translating_placeholder"))
                            .key(trans_key)
                            .selectable(false)
                            .wrap_anywhere()
                            .shrink()
                            .grow(1.0)
                            .min_w(0.0)
                            .font(pending_style)
                            .color(kit.c.text_faint),
                    )
            }
            (None, TranslationStatus::Failed) => original,
            (None, _) => muted_source,
        }
    } else {
        match (content.translated, content.status) {
            (Some(translated), _) => text(translated.to_owned())
                .key(trans_key)
                .selectable(true)
                .freeze_while_selected(true)
                .wrap_anywhere()
                .shrink()
                .grow(1.0)
                .min_w(0.0)
                .font(translated_style)
                .color(primary_ink),
            (None, TranslationStatus::Pending) => text(display_source_text(content.text))
                .key(text_key)
                .selectable(true)
                .freeze_while_selected(true)
                .wrap_anywhere()
                .shrink()
                .grow(1.0)
                .min_w(0.0)
                .font(style)
                .color(kit.c.text_muted),
            (None, _) => original,
        }
    };

    let mut line = row()
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .items_start()
        .child(gutter)
        .child(body.grow(1.0).shrink().min_w(0.0));
    if let Some(badge) = badge {
        line = line.child(col().pt(6.0).child(badge));
    }
    line
}
