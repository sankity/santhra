use rune::tok::motion;
use rune::{
    Color, El, OverlaySupport, ScrollSpec, Shortcut, ShortcutError, Tx, col, el, icon, row, spacer,
    text,
};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Callout, Collapsible, ColorPicker, Combobox,
    ComboboxOption, ControlSize, CopyButton, DescriptionList, Divider, Field, Hsv, IconButton,
    IconButtonVariant, Kit, Loader, NumberField, Placement, Popover, Progress, ScrollBar,
    SegmentedControl, ShortcutRecorder, Slider,
};
use santhra_models::{Language, catalog, entry, model_dir, speech_language, speech_languages};
use santhra_runtime::RecognitionPreset;

use crate::app::{
    DownloadStatus, FontChoice, Shared, State, cancel_download, leaked_family, model_ready,
    refresh_model, restart_session, start_download, toggle_overlay, use_model,
};
use crate::settings::{
    BACKGROUND_PRESETS, HIGHLIGHT_PRESETS, OverlayAnchor, OverlayLayout, OverlayShadow,
    OverlayStyle, Settings,
};
use crate::theme::{self, UiTheme, icons};

/// Scrollable minimalist settings pane body with comfortable reading measure.
fn body(kit: &Kit, content: El, narrow: bool) -> El {
    let pad = if narrow { 16.0 } else { 24.0 };
    col()
        .key("settings-body")
        .grow(1.0)
        .w_full()
        .min_h(0.0)
        .items_center()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .clip_fade(0.0, 12.0, 0.0, 20.0)
        .child(
            col()
                .w_full()
                .max_w(940.0)
                .px(pad)
                .py(20.0)
                .gap(16.0)
                .child(content),
        )
        .scroll_bar(kit)
}

fn two_columns(left: El, right: El, narrow: bool) -> El {
    let columns = if narrow {
        col().items_stretch()
    } else {
        row().items_start()
    };
    columns
        .w_full()
        .min_w(0.0)
        .gap(16.0)
        .child(left)
        .child(right)
}

fn column(narrow: bool) -> El {
    let e = col().w_full().min_w(0.0).gap(16.0);
    if narrow { e } else { e.grow(1.0) }
}

pub(crate) fn recognition_body(
    s: &State,
    settings: &Settings,
    kit: &Kit,
    overlays: &mut Vec<El>,
    narrow: bool,
    dark: bool,
) -> El {
    let shared = Shared::get();
    let (targets, notices, loading) = {
        let targets = shared.targets();
        let notices = shared.source_notices.lock().unwrap().clone();
        let loading = shared
            .sources_loading
            .load(std::sync::atomic::Ordering::Relaxed);
        (targets, notices, loading)
    };
    if targets.is_none() && !loading {
        crate::app::refresh_sources();
    }
    let targets = targets.as_deref().map(Vec::as_slice).unwrap_or(&[]);
    let shortcut_error = shared.shortcut_error.lock().unwrap().clone();
    let active = settings.model_id.as_deref().and_then(entry);
    let pending = s.pending_model.and_then(entry);
    let target = pending
        .or(active)
        .unwrap_or_else(|| santhra_models::default_for(Language::English));
    let installed = shared.is_model_installed(target);
    let download = { shared.download.lock().unwrap().clone() };
    let target_view = model_download_view(&download, target.id);
    let downloading_this = matches!(
        target_view,
        ModelDownloadView::Connecting | ModelDownloadView::Progress { .. }
    );
    let any_downloading = matches!(&download, DownloadStatus::Running { .. });
    let (badge, variant, status, progress) = match &target_view {
        ModelDownloadView::Connecting => (
            "DOWNLOADING",
            BadgeVariant::Subtle,
            crate::i18n::t!("downloading_open").into(),
            None,
        ),
        ModelDownloadView::Progress { ratio, .. } => (
            "DOWNLOADING",
            BadgeVariant::Subtle,
            crate::i18n::tf!(
                "download_percent",
                &[("percent", &((ratio * 100.0) as u32))]
            ),
            Some(*ratio),
        ),
        ModelDownloadView::Failed(err) => ("ERROR", BadgeVariant::Neutral, (*err).to_owned(), None),
        _ if matches!(&download, DownloadStatus::Done(id) if id == target.id) => (
            crate::i18n::t!("ready_upper"),
            BadgeVariant::Accent,
            crate::i18n::t!("download_verified").into(),
            None,
        ),
        _ if installed => (
            crate::i18n::t!("ready_upper"),
            BadgeVariant::Accent,
            crate::i18n::t!("installed_verified").into(),
            None,
        ),
        _ => (
            crate::i18n::t!("not_installed_upper"),
            BadgeVariant::Neutral,
            crate::i18n::t!("download_to_use_model").into(),
            None,
        ),
    };
    let progress_text = match &target_view {
        ModelDownloadView::Progress {
            file, done, total, ..
        } => Some(download_progress_text(file, *done, *total)),
        _ => None,
    };
    let active_label = active
        .map(|item| item.label)
        .unwrap_or(crate::i18n::t!("legacy_folder"));
    let needs_activate = pending.is_some_and(|item| Some(item.id) != active.map(|a| a.id));
    let device = shared.device_resources();
    let budget_mb = device.model_budget_mb().max(1);
    let ram_ratio = (target.ram_mb as f32 / budget_mb as f32).clamp(0.0, 1.0);
    let too_heavy = santhra_models::fit(target, &device) == santhra_models::Fit::TooHeavy;

    let mut actions_vec = Vec::new();
    if !installed && !downloading_this {
        actions_vec.push(
            Button::new(crate::i18n::t!("download"))
                .icon(&icons::DOWNLOAD)
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .disabled(any_downloading)
                .on_press(download_selected)
                .build(kit),
        );
    }
    if downloading_this {
        actions_vec.push(
            Button::new(crate::i18n::t!("cancel"))
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(cancel_download_clicked)
                .build(kit),
        );
    }
    if needs_activate {
        actions_vec.push(
            Button::new(crate::i18n::t!("activate"))
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .on_press(activate_selected)
                .build(kit),
        );
    }
    let header_action =
        (!actions_vec.is_empty()).then(|| row().gap(6.0).center_y().children(actions_vec));

    let active_desc = crate::i18n::tf!(
        "active_model_desc",
        &[
            ("language", &target.language.label()),
            ("size", &(target.total_bytes() / 1_000_000)),
            ("ram", &target.ram_mb),
            ("buffer", &settings.buffer_ms),
        ]
    );

    let mut summary_content = col()
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .child(Badge::new(badge).variant(variant).build(kit))
                .child(
                    text(active_label)
                        .font(kit.ty.body_medium)
                        .color(kit.c.text_base)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                ),
        )
        .child(
            text(status)
                .wrap()
                .font(kit.ty.small)
                .color(kit.c.text_muted),
        )
        .child(theme::ram_meter(
            crate::i18n::t!("ram_budget"),
            crate::i18n::tf!(
                "ram_budget_value",
                &[("ram", &target.ram_mb), ("budget", &budget_mb)]
            ),
            ram_ratio,
            too_heavy,
            dark,
            kit,
        ));
    if let Some(code) = &s.detected_language {
        let label = santhra_models::speech_language_by_whisper_code(code)
            .map(|language| language.label)
            .unwrap_or(code);
        summary_content = summary_content.child(
            text(crate::i18n::tf!(
                "detected_language",
                &[("language", &label)]
            ))
            .wrap()
            .font(kit.ty.small)
            .color(kit.c.text_muted),
        );
    }
    if matches!(target_view, ModelDownloadView::Connecting) {
        summary_content = summary_content.child(
            Progress::new(None)
                .label(crate::i18n::t!("downloading"))
                .build(kit),
        );
    } else if let Some(ratio) = progress {
        let bar = Progress::new(Some(ratio))
            .label(crate::i18n::t!("downloading"))
            .show_value();
        let bar = match progress_text {
            Some(text) => bar.value_text(text),
            None => bar,
        };
        summary_content = summary_content.child(bar.build(kit));
    }
    let summary_card = theme::surface_card(
        Some(crate::i18n::t!("active_model")),
        Some(&active_desc),
        header_action,
        summary_content,
        kit,
    );

    let language_value = settings
        .language
        .clone()
        .unwrap_or_else(|| Language::English.as_str().to_owned());
    let language_options: Vec<ComboboxOption> = speech_languages()
        .iter()
        .filter(|language| {
            catalog().iter().any(|model| {
                model.category == santhra_models::ModelCategory::Asr
                    && santhra_models::matches_language_id(model, language.id)
            })
        })
        .map(|lang| ComboboxOption::new(lang.id, lang.label))
        .collect();
    let language_picker = Combobox::new(
        "language",
        &s.language_combo,
        &language_options,
        |s: &mut State| &mut s.language_combo,
    )
    .label(crate::i18n::t!("language"))
    .fill()
    .modal_wheel_outside(true)
    .disabled(settings.detect_language)
    .current(Some(language_value.as_str()))
    .on_choose(|s, id, _| {
        if let Some(language) = speech_language(id) {
            set_language(s, language.id);
        }
    })
    .build(kit, overlays);

    let language = settings.language.as_deref();
    let mut model_options: Vec<ComboboxOption> = catalog()
        .iter()
        .filter(|item| {
            item.category == santhra_models::ModelCategory::Asr
                && language.is_none_or(|id| santhra_models::matches_language_id(item, id))
        })
        .map(|item| {
            let mut option = ComboboxOption::new(item.id, item.label);
            option.detail = match santhra_models::fit(item, &device) {
                santhra_models::Fit::TooHeavy => {
                    crate::i18n::tf!("model_ram_heavy", &[("ram", &item.ram_mb)])
                }
                _ => crate::i18n::tf!("model_ram", &[("ram", &item.ram_mb)]),
            };
            option
        })
        .collect();
    if !model_options.iter().any(|option| option.id == target.id) {
        model_options.push(ComboboxOption::new(target.id, target.label));
    }
    let model_picker = Combobox::new("model", &s.model_combo, &model_options, |s: &mut State| {
        &mut s.model_combo
    })
    .label(crate::i18n::t!("model"))
    .fill()
    .modal_wheel_outside(true)
    .current(Some(target.id))
    .on_choose(|s, id, _| {
        if let Some(item) = entry(id) {
            select_model(s, item.id);
        }
    })
    .build(kit, overlays);

    let mut details = DescriptionList::new()
        .key("model-details")
        .dividers(true)
        .item(
            crate::i18n::t!("detail_status"),
            if installed {
                crate::i18n::t!("installed")
            } else {
                crate::i18n::t!("not_installed")
            },
        )
        .item(
            crate::i18n::t!("detail_size"),
            format!("{} MB", target.total_bytes() / 1_000_000),
        )
        .item(
            crate::i18n::t!("detail_ram"),
            format!("~{} MB", target.ram_mb),
        )
        .item(crate::i18n::t!("detail_license"), target.license)
        .item(crate::i18n::t!("detail_source"), target.source)
        .item(crate::i18n::t!("language"), target.language.label())
        .item(crate::i18n::t!("detail_kind"), target.kind.as_str());
    for file in target.files {
        details = details.item(
            file.name,
            format!("{:.1} MB", file.bytes as f64 / 1_000_000.0),
        );
    }
    let model_details = Collapsible::new(
        crate::i18n::t!("model_details_files"),
        s.advanced.model_details,
    )
    .arrow_always()
    .arrow_end()
    .control_size(ControlSize::Regular)
    .on_toggle(|s: &mut State| s.advanced.model_details = !s.advanced.model_details)
    .child(col().pt(8.0).child(details.build(kit)))
    .build(kit);

    let mut source_options = vec![ComboboxOption::new(
        "default",
        crate::i18n::t!("default_sink"),
    )];
    for source in targets {
        source_options.push(ComboboxOption::new(
            source.source.key().unwrap_or_else(|| "default".into()),
            source.label.clone(),
        ));
    }
    if let Some(current) = settings.target.as_deref()
        && !source_options.iter().any(|option| option.id == current)
    {
        source_options.push(ComboboxOption::new(current.to_owned(), current.to_owned()));
    }
    let source_picker = Combobox::new(
        "source",
        &s.source_combo,
        &source_options,
        |s: &mut State| &mut s.source_combo,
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
    let preset_index = preset.and_then(|preset| {
        RecognitionPreset::ALL
            .iter()
            .position(|item| *item == preset)
    });
    let preset_description = match preset {
        Some(RecognitionPreset::Fast) => crate::i18n::t!("preset_desc_fast"),
        Some(RecognitionPreset::Balanced) => crate::i18n::t!("preset_desc_balanced"),
        Some(RecognitionPreset::Accurate) => crate::i18n::t!("preset_desc_accurate"),
        None => crate::i18n::t!("preset_desc_custom"),
    };
    let preset_language = effective_language(s, settings);
    let preset_installed =
        preset.is_some_and(|preset| shared.is_preset_installed(preset, preset_language));
    let preset_model = preset.map(|preset| preset.model_for(preset_language));

    let mut choose_content = col()
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .child(
            Field::new()
                .label(crate::i18n::t!("recognition_preset"))
                .control(
                    SegmentedControl::new(
                        &[
                            crate::i18n::t!("preset_fast"),
                            crate::i18n::t!("preset_balanced"),
                            crate::i18n::t!("preset_accurate"),
                        ],
                        preset_index,
                    )
                    .label(crate::i18n::t!("recognition_preset"))
                    .fit()
                    .on_pick(|s, index, _| set_preset(s, index))
                    .build(kit),
                )
                .build(kit),
        )
        .child(
            text(preset_description)
                .wrap()
                .font(kit.ty.small)
                .color(kit.c.text_muted),
        )
        .child(
            Field::new()
                .label(crate::i18n::t!("language"))
                .control(language_picker)
                .build(kit),
        )
        .child(
            Field::new()
                .label(crate::i18n::t!("model"))
                .control(model_picker)
                .build(kit),
        )
        .child(theme::toggle_row(
            crate::i18n::t!("detect_language"),
            settings.detect_language,
            false,
            {
                let value = settings.detect_language;
                move |s: &mut State| set_detect_language(s, !value)
            },
            kit,
        ));
    if let Some(model) = preset_model
        && !preset_installed
        && target.id != model.id
    {
        choose_content = choose_content
            .child(
                text(crate::i18n::tf!(
                    "preset_prefers",
                    &[("model", &model.label)]
                ))
                .wrap()
                .font(kit.ty.small)
                .color(kit.c.text_muted),
            )
            .child(secondary_download_control(
                &download,
                model.id,
                crate::i18n::tf!("download_model_named", &[("model", &model.label)]),
                download_preset_model,
                kit,
            ));
    }
    if too_heavy {
        choose_content = choose_content.child(
            Callout::warning()
                .title(crate::i18n::t!("memory_warning_title"))
                .description(crate::i18n::tf!(
                    "memory_warning_desc",
                    &[
                        ("model", &target.label),
                        ("ram", &target.ram_mb),
                        ("budget", &budget_mb),
                    ]
                ))
                .build(kit),
        );
    }
    let recommended = santhra_models::recommended_model(effective_language(s, settings), &device);
    if let Some(recommended) = recommended
        && recommended.id != target.id
    {
        choose_content = choose_content.child(
            text(crate::i18n::tf!(
                "recommended_device",
                &[("model", &recommended.label), ("ram", &recommended.ram_mb)]
            ))
            .wrap()
            .font(kit.ty.small)
            .color(kit.c.text_muted),
        );
    }
    if settings.detect_language {
        let window = settings.detection_window_ms as f32 / 1000.0;
        choose_content = choose_content.child(theme::labeled_slider(
            crate::i18n::t!("detection_window"),
            format!("{window:.0} s"),
            Slider::new("detection-window", window)
                .range(1.0..=10.0)
                .step(1.0)
                .label(crate::i18n::t!("detection_window"))
                .hide_label()
                .fill()
                .value_text(format!("{window:.0} s"))
                .on_change(|s: &mut State, value, settled| set_detection_window(s, value, settled))
                .build(kit),
            kit,
        ));
        choose_content = match shared.installed_lid_model() {
            Some(lid) => choose_content.child(
                text(crate::i18n::tf!("lid_uses", &[("model", &lid.label)]))
                    .wrap()
                    .font(kit.ty.small)
                    .color(kit.c.text_muted),
            ),
            None => choose_content
                .child(
                    Callout::warning()
                        .title(crate::i18n::t!("lid_title"))
                        .description(crate::i18n::t!("lid_desc"))
                        .build(kit),
                )
                .child(secondary_download_control(
                    &download,
                    "whisper-tiny-multilingual",
                    crate::i18n::t!("download_whisper_tiny"),
                    download_lid,
                    kit,
                )),
        };
    }
    choose_content = choose_content
        .child(Divider::horizontal().build(kit))
        .child(model_details)
        .child(
            text(if needs_activate {
                crate::i18n::t!("press_activate")
            } else {
                crate::i18n::t!("changes_apply")
            })
            .wrap()
            .font(kit.ty.small)
            .color(kit.c.text_faint),
        );
    let choose_model_card = theme::surface_card(
        Some(crate::i18n::t!("model")),
        None,
        None,
        choose_content,
        kit,
    );

    let vad_installed =
        entry(santhra_models::VAD_MODEL_ID).is_some_and(|model| shared.is_model_installed(model));
    let streaming = target.kind.is_streaming();
    let mut vad_inner = col()
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .pt(8.0)
        .child(theme::toggle_row(
            crate::i18n::t!("vad_label"),
            settings.vad_enabled,
            !streaming,
            {
                let value = settings.vad_enabled;
                move |s: &mut State| set_vad_enabled(s, !value)
            },
            kit,
        ));
    if !streaming {
        vad_inner = vad_inner.child(
            text(crate::i18n::t!("streaming_only"))
                .wrap()
                .font(kit.ty.small)
                .color(kit.c.text_muted),
        );
    } else if settings.vad_enabled {
        if vad_installed {
            let silence_secs = settings.vad_min_silence_ms as f32 / 1000.0;
            vad_inner = vad_inner
                .child(theme::labeled_slider(
                    crate::i18n::t!("threshold"),
                    format!("{:.2}", settings.vad_threshold),
                    Slider::new("vad-threshold", settings.vad_threshold)
                        .range(0.1..=0.9)
                        .step(0.05)
                        .label(crate::i18n::t!("threshold"))
                        .hide_label()
                        .fill()
                        .value_text(format!("{:.2}", settings.vad_threshold))
                        .on_change(|s: &mut State, value, settled| {
                            set_vad_threshold(s, value, settled)
                        })
                        .build(kit),
                    kit,
                ))
                .child(theme::labeled_slider(
                    crate::i18n::t!("min_silence"),
                    format!("{silence_secs:.1} s"),
                    Slider::new("vad-min-silence", silence_secs)
                        .range(0.3..=2.0)
                        .step(0.1)
                        .label(crate::i18n::t!("min_silence"))
                        .hide_label()
                        .fill()
                        .value_text(format!("{silence_secs:.1} s"))
                        .on_change(|s: &mut State, value, settled| {
                            set_vad_min_silence(s, value, settled)
                        })
                        .build(kit),
                    kit,
                ))
                .child(
                    text(crate::i18n::t!("vad_desc"))
                        .wrap()
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                );
        } else {
            vad_inner = vad_inner
                .child(
                    Callout::warning()
                        .title(crate::i18n::t!("vad_needs_model"))
                        .description(crate::i18n::t!("vad_needs_desc"))
                        .build(kit),
                )
                .child(secondary_download_control(
                    &download,
                    santhra_models::VAD_MODEL_ID,
                    crate::i18n::t!("download_silero"),
                    download_vad,
                    kit,
                ));
        }
    }
    let vad_card = theme::surface_card(
        None,
        None,
        None,
        Collapsible::new(crate::i18n::t!("vad_title"), s.advanced.vad)
            .arrow_always()
            .arrow_end()
            .trailing(
                Badge::new(if settings.vad_enabled { "ON" } else { "OFF" })
                    .variant(if settings.vad_enabled {
                        BadgeVariant::Accent
                    } else {
                        BadgeVariant::Subtle
                    })
                    .build(kit),
            )
            .on_toggle(|s: &mut State| s.advanced.vad = !s.advanced.vad)
            .child(vad_inner)
            .build(kit),
        kit,
    );

    let translation_models =
        santhra_models::for_category(santhra_models::ModelCategory::Translation);
    let translation_options: Vec<ComboboxOption> = translation_models
        .iter()
        .map(|item| ComboboxOption::new(item.id, item.label))
        .collect();
    let translation_entry = translation_model(s);
    let translation_installed = shared.is_model_installed(translation_entry);
    let translation_picker = Combobox::new(
        "translation-model",
        &s.translation_combo,
        &translation_options,
        |s: &mut State| &mut s.translation_combo,
    )
    .label(crate::i18n::t!("translation_model"))
    .fill()
    .modal_wheel_outside(true)
    .current(settings.translation_model_id.as_deref())
    .on_choose(|s, id, _| select_translation(s, id))
    .build(kit, overlays);
    let target_options: Vec<ComboboxOption> = santhra_models::speech_languages()
        .iter()
        .filter_map(|lang| {
            lang.whisper_code
                .map(|code| ComboboxOption::new(code, lang.label))
        })
        .collect();
    let source_code = santhra_models::whisper_language_code(effective_language(s, settings));
    let target_code = settings.target_language.as_deref();
    let active_pair = source_code.zip(target_code);
    let active_route =
        active_pair.and_then(|(src, tgt)| santhra_models::translation_route(src, tgt));
    let same_language = active_pair.is_some_and(|(src, tgt)| src.eq_ignore_ascii_case(tgt));
    let target_picker = Combobox::new(
        "target-language",
        &s.target_language_combo,
        &target_options,
        |s: &mut State| &mut s.target_language_combo,
    )
    .label(crate::i18n::t!("target_language"))
    .fill()
    .modal_wheel_outside(true)
    .current(settings.target_language.as_deref())
    .on_choose(|s, id, _| set_target_language(s, id))
    .build(kit, overlays);

    let translation_download = match model_download_view(&download, translation_entry.id) {
        ModelDownloadView::Connecting => Some((None, None, String::new())),
        ModelDownloadView::Progress {
            ratio,
            file,
            done,
            total,
        } => {
            let percent = (total > 0).then(|| done.saturating_mul(100) / total);
            Some((Some(ratio), percent, file.to_owned()))
        }
        _ => None,
    };
    let mut translation_actions = row().gap(8.0).flex_wrap();
    if !translation_installed && translation_download.is_none() {
        translation_actions = translation_actions.child(
            Button::new(crate::i18n::t!("download"))
                .icon(&icons::DOWNLOAD)
                .control_size(ControlSize::Small)
                .disabled(any_downloading)
                .on_press(download_translation)
                .build(kit),
        );
    }
    if translation_download.is_some() {
        translation_actions = translation_actions.child(
            Button::new(crate::i18n::t!("cancel"))
                .control_size(ControlSize::Small)
                .on_press(cancel_download_clicked)
                .build(kit),
        );
    }
    if translation_installed {
        translation_actions = translation_actions.child(
            Button::new(crate::i18n::t!("uninstall"))
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Small)
                .on_press(uninstall_translation)
                .build(kit),
        );
    }
    let translation_status = match &translation_download {
        Some((_, Some(percent), file)) => crate::i18n::tf!(
            "translation_downloading_percent",
            &[("percent", percent), ("file", file)]
        ),
        Some((_, None, _)) => crate::i18n::t!("downloading_open").into(),
        None if matches!(&download, DownloadStatus::Done(id) if id == translation_entry.id) => {
            crate::i18n::t!("download_verified").into()
        }
        None if matches!(
            model_download_view(&download, translation_entry.id),
            ModelDownloadView::Failed(_)
        ) =>
        {
            match model_download_view(&download, translation_entry.id) {
                ModelDownloadView::Failed(error) => error.to_owned(),
                _ => unreachable!(),
            }
        }
        None if translation_installed => crate::i18n::t!("installed_verified").into(),
        None => crate::i18n::t!("download_to_use_translation").into(),
    };

    fn lang_label(code: &str) -> &str {
        santhra_models::speech_language_by_whisper_code(code)
            .map(|lang| lang.label)
            .unwrap_or(code)
    }
    let translation_subtitle = if !settings.translation_enabled {
        crate::i18n::t!("live_translation_desc").into()
    } else {
        match (same_language, active_pair, active_route) {
            (false, Some((src, tgt)), Some(santhra_models::TranslationRoute::Direct(_))) => {
                crate::i18n::tf!(
                    "translation_route_direct",
                    &[("source", &lang_label(src)), ("target", &lang_label(tgt))]
                )
            }
            (false, Some((src, tgt)), Some(santhra_models::TranslationRoute::Pivot { .. })) => {
                crate::i18n::tf!(
                    "translation_route_pivot",
                    &[("source", &lang_label(src)), ("target", &lang_label(tgt))]
                )
            }
            _ => crate::i18n::t!("live_translation_desc").into(),
        }
    };

    let mut live_translation_inner = col().w_full().min_w(0.0).gap(12.0).child(
        col()
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .child(theme::toggle_row_keyed(
                "toggle-enable-translation",
                crate::i18n::t!("live_translation"),
                settings.translation_enabled,
                false,
                |s: &mut State| {
                    let current = Shared::get().settings().translation_enabled;
                    set_translation_enabled(s, !current);
                },
                kit,
            ))
            .child(
                text(translation_subtitle)
                    .wrap()
                    .font(kit.ty.small)
                    .color(kit.c.text_muted),
            ),
    );

    if settings.translation_enabled {
        live_translation_inner = live_translation_inner
            .child(Divider::horizontal().build(kit))
            .child(
                Field::new()
                    .label(crate::i18n::t!("target_language"))
                    .control(target_picker)
                    .build(kit),
            );
        if same_language {
            live_translation_inner = live_translation_inner.child(
                Callout::info()
                    .description(crate::i18n::t!("translation_same_language"))
                    .build(kit)
                    .key("translation-same-language"),
            );
        } else if let Some(santhra_models::TranslationRoute::Direct(model)) = active_route {
            live_translation_inner = live_translation_inner.child(translation_model_row(
                model,
                shared,
                &download,
                any_downloading,
                kit,
            ));
        } else if let (
            Some((src, tgt)),
            Some(santhra_models::TranslationRoute::Pivot { first, second }),
        ) = (active_pair, active_route)
        {
            live_translation_inner = live_translation_inner
                .child(
                    Callout::info()
                        .description(crate::i18n::tf!(
                            "translation_pivot_note",
                            &[
                                ("source", &src.to_uppercase()),
                                ("target", &tgt.to_uppercase()),
                                ("first", &first.label),
                                ("second", &second.label),
                            ]
                        ))
                        .build(kit)
                        .key("translation-pivot-note"),
                )
                .child(translation_model_row(
                    first,
                    shared,
                    &download,
                    any_downloading,
                    kit,
                ))
                .child(translation_model_row(
                    second,
                    shared,
                    &download,
                    any_downloading,
                    kit,
                ));
        }

        live_translation_inner = live_translation_inner.child(theme::toggle_row_keyed(
            "toggle-partial-translation",
            crate::i18n::t!("translate_partial"),
            settings.partial_translation_enabled,
            false,
            |s: &mut State| {
                let current = Shared::get().settings().partial_translation_enabled;
                set_partial_translation_enabled(s, !current);
            },
            kit,
        ));

        let mut models_inner = col()
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .pt(8.0)
            .child(
                Field::new()
                    .label(crate::i18n::t!("model"))
                    .control(translation_picker)
                    .build(kit),
            )
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .center_y()
                    .justify_between()
                    .child(
                        text(format!(
                            "{}→{} · {} MB · {}",
                            translation_entry.translation_source.unwrap_or("?"),
                            translation_entry.translation_target.unwrap_or("?"),
                            translation_entry.total_bytes() / 1_000_000,
                            translation_entry.license,
                        ))
                        .wrap()
                        .shrink()
                        .grow(1.0)
                        .min_w(0.0)
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                    )
                    .child(translation_actions.shrink()),
            )
            .child(
                text(translation_status)
                    .wrap()
                    .font(kit.ty.small)
                    .color(kit.c.text_muted),
            );
        if let Some((ratio, _, _)) = translation_download {
            models_inner = models_inner.child(
                Progress::new(ratio)
                    .label(crate::i18n::t!("downloading"))
                    .show_value()
                    .build(kit),
            );
        }

        live_translation_inner = live_translation_inner.child(
            Collapsible::new(
                crate::i18n::t!("manage_translation_models"),
                s.advanced.translation_models,
            )
            .key("translation-models-collapsible")
            .arrow_always()
            .arrow_end()
            .on_toggle(|s: &mut State| {
                s.advanced.translation_models = !s.advanced.translation_models;
            })
            .child(models_inner)
            .build(kit),
        );
    }

    let live_translation_card = theme::surface_card(None, None, None, live_translation_inner, kit)
        .key("live-translation-card");

    let mut audio_content = col().w_full().min_w(0.0).gap(12.0).child(
        Field::new()
            .label(crate::i18n::t!("audio_source"))
            .control(source_picker)
            .build(kit),
    );
    if loading {
        audio_content = audio_content.child(
            row()
                .gap(8.0)
                .center_y()
                .child(Loader::new().size(14.0).color(kit.c.text_muted).build(kit))
                .child(
                    text(crate::i18n::t!("refreshing_sources"))
                        .wrap()
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                ),
        );
    }
    for notice in &notices {
        audio_content = audio_content.child(Callout::info().description(notice.clone()).build(kit));
    }

    let recorder = ShortcutRecorder::new(
        "shortcut-recorder",
        &s.shortcut_recorder,
        |s: &mut State| &mut s.shortcut_recorder,
    )
    .label(crate::i18n::t!("global_shortcut"))
    .on_change(record_shortcut)
    .build(kit);

    let perf_disclosure = Collapsible::new(
        crate::i18n::t!("advanced_performance"),
        s.advanced.performance,
    )
    .arrow_always()
    .arrow_end()
    .control_size(ControlSize::Regular)
    .on_toggle(|s: &mut State| s.advanced.performance = !s.advanced.performance)
    .child(
        col().w_full().pt(8.0).gap(10.0).child(
            Field::new()
                .label(crate::i18n::t!("threads"))
                .control(
                    NumberField::new(&s.threads_field)
                        .min(1.0)
                        .max(8.0)
                        .step(1.0)
                        .integer()
                        .allow_empty(false)
                        .stepper(true)
                        .width(None)
                        .label(crate::i18n::t!("threads"))
                        .on_edit(|s: &mut State| &mut s.threads_field)
                        .on_change(|s: &mut State, value| set_threads(s, value))
                        .build(kit)
                        .key("threads-field"),
                )
                .build(kit),
        ),
    )
    .build(kit);

    audio_content = audio_content
        .child(theme::toggle_row(
            crate::i18n::t!("launch_login"),
            settings.start_on_launch,
            false,
            {
                let value = settings.start_on_launch;
                move |s: &mut State| set_start_on_launch(s, !value)
            },
            kit,
        ))
        .child(
            Field::new()
                .label(crate::i18n::t!("global_shortcut"))
                .control(recorder)
                .build(kit),
        )
        .child(
            text(match &shortcut_error {
                Some(error) => crate::i18n::tf!("shortcut_error", &[("error", error)]),
                None => crate::i18n::t!("shortcut_recorder_hint").to_owned(),
            })
            .wrap()
            .font(kit.ty.small)
            .color(kit.c.text_muted),
        )
        .child(Divider::horizontal().build(kit))
        .child(perf_disclosure);

    let audio_card = theme::surface_card(
        Some(crate::i18n::t!("audio_voice")),
        None,
        Some(
            IconButton::new(&icons::REFRESH)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(crate::i18n::t!("refresh_model_check"))
                .help(crate::i18n::t!("refresh_model_check"))
                .disabled(loading)
                .on_press(refresh_model)
                .build(kit),
        ),
        audio_content,
        kit,
    );

    let secondary = column(narrow)
        .child(audio_card)
        .child(vad_card)
        .child(live_translation_card);

    body(
        kit,
        two_columns(
            column(narrow).child(summary_card).child(choose_model_card),
            secondary,
            narrow,
        ),
        narrow,
    )
}

pub(crate) fn appearance_body(
    s: &State,
    settings: &Settings,
    kit: &Kit,
    overlays: &mut Vec<El>,
    narrow: bool,
    dark: bool,
) -> El {
    let caps = Shared::get().overlay_status.lock().unwrap().capabilities;
    let placement_ok = caps.is_none_or(|caps| caps.placement != OverlaySupport::Unsupported);
    let click_through_ok =
        caps.is_none_or(|caps| caps.click_through != OverlaySupport::Unsupported);

    let preview = live_preview_card(settings, kit, dark);

    let current_font = settings.font_family.as_deref().unwrap_or("default");
    let mut font_options: Vec<ComboboxOption> = vec![ComboboxOption::new(
        "default",
        crate::i18n::t!("system_default"),
    )];
    if s.font_combo.is_open() {
        let locale = crate::i18n::I18N.locale();
        let mut cache = s.font_families_cache.lock().unwrap();
        let families = match cache.as_ref() {
            Some((cached_locale, list)) if *cached_locale == locale => list,
            _ => {
                let mut built = Vec::new();
                for fam in rune::text::installed_families() {
                    if fam.name().starts_with('.') {
                        continue;
                    }
                    let n = fam.weights().len();
                    let detail = if n == 1 {
                        crate::i18n::t!("font_weight_one").to_owned()
                    } else {
                        crate::i18n::tf!("font_weights", &[("count", &n)])
                    };
                    built.push((fam.name(), detail));
                }
                &cache.insert((locale, built)).1
            }
        };
        font_options.reserve(families.len());
        for (name, detail) in families {
            let mut option = ComboboxOption::new(*name, *name);
            option.detail = detail.clone();
            font_options.push(option);
        }
    }
    if current_font != "default" && !font_options.iter().any(|o| o.id == current_font) {
        font_options.insert(1, ComboboxOption::new(current_font, current_font));
    }
    let font_picker = Combobox::new("font", &s.font_combo, &font_options, |s: &mut State| {
        &mut s.font_combo
    })
    .label(crate::i18n::t!("font"))
    .fill()
    .current(Some(current_font))
    .search_placeholder(crate::i18n::t!("search_fonts"))
    .on_choose(|s, id, _| {
        set_font(
            s,
            if id == "default" {
                None
            } else {
                Some(id.to_owned())
            },
        );
    })
    .build(kit, overlays);

    let mut text_color_popover = Popover::new("text-color")
        .trigger(color_trigger(s.text_hsv, kit, |s: &mut State| {
            s.text_picker_open = !s.text_picker_open;
            s.bg_picker_open = false;
            s.highlight_picker_open = false;
        }))
        .label(crate::i18n::t!("text_colour"))
        .open(s.text_picker_open)
        .placement(Placement::BottomStart)
        .on_close(|s: &mut State| {
            s.text_picker_open = false;
            Shared::get().save_settings();
        });
    if s.text_picker_open {
        let text_swatches: Vec<Hsv> = [
            "#ffffff", "#e5e5e5", "#fde047", "#fb923c", "#f87171", "#4ade80",
        ]
        .iter()
        .filter_map(|&c| Hsv::from_hex(c))
        .collect();
        text_color_popover = text_color_popover.child(
            ColorPicker::new(s.text_hsv)
                .label(crate::i18n::t!("text_colour"))
                .swatches(text_swatches)
                .hex_field(&s.text_hex, |s: &mut State| &mut s.text_hex)
                .on_change(|s: &mut State, hsv, _tx| {
                    s.text_hsv = hsv;
                    let shared = Shared::get();
                    shared.settings.lock().unwrap().set_text_color(hsv);
                    shared.publish();
                })
                .build(kit),
        );
    }
    let text_color_popover = text_color_popover.build(kit, overlays);

    let mut bg_color_popover = Popover::new("bg-color")
        .trigger(color_trigger(s.bg_hsv, kit, |s: &mut State| {
            s.bg_picker_open = !s.bg_picker_open;
            s.text_picker_open = false;
            s.highlight_picker_open = false;
        }))
        .label(crate::i18n::t!("background_colour"))
        .open(s.bg_picker_open)
        .placement(Placement::BottomStart)
        .on_close(|s: &mut State| {
            s.bg_picker_open = false;
            Shared::get().save_settings();
        });
    if s.bg_picker_open {
        let bg_swatches: Vec<Hsv> = BACKGROUND_PRESETS
            .iter()
            .filter_map(|(_, hex)| {
                let raw = hex.trim_start_matches('#');
                Hsv::from_hex(&format!("#{}", &raw[..raw.len().min(6)]))
            })
            .collect();
        bg_color_popover = bg_color_popover.child(
            ColorPicker::new(s.bg_hsv)
                .label(crate::i18n::t!("background_colour"))
                .swatches(bg_swatches)
                .hex_field(&s.bg_hex, |s: &mut State| &mut s.bg_hex)
                .on_change(|s: &mut State, hsv, _tx| {
                    s.bg_hsv = hsv;
                    let shared = Shared::get();
                    shared.settings.lock().unwrap().set_background_color(hsv);
                    shared.publish();
                })
                .build(kit),
        );
    }
    let bg_color_popover = bg_color_popover.build(kit, overlays);

    let mut highlight_color_popover = Popover::new("highlight-color")
        .trigger(color_trigger(s.highlight_hsv, kit, |s: &mut State| {
            s.highlight_picker_open = !s.highlight_picker_open;
            s.text_picker_open = false;
            s.bg_picker_open = false;
        }))
        .label(crate::i18n::t!("highlight_colour"))
        .open(s.highlight_picker_open)
        .placement(Placement::BottomStart)
        .on_close(|s: &mut State| {
            s.highlight_picker_open = false;
            Shared::get().save_settings();
        });
    if s.highlight_picker_open {
        let highlight_swatches: Vec<Hsv> = HIGHLIGHT_PRESETS
            .iter()
            .filter_map(|(_, hex)| {
                let raw = hex.trim_start_matches('#');
                Hsv::from_hex(&format!("#{}", &raw[..raw.len().min(6)]))
            })
            .collect();
        highlight_color_popover = highlight_color_popover.child(
            ColorPicker::new(s.highlight_hsv)
                .label(crate::i18n::t!("highlight_colour"))
                .swatches(highlight_swatches)
                .hex_field(&s.highlight_hex, |s: &mut State| &mut s.highlight_hex)
                .on_change(|s: &mut State, hsv, _tx| {
                    s.highlight_hsv = hsv;
                    let shared = Shared::get();
                    shared.settings.lock().unwrap().set_highlight_color(hsv);
                    shared.publish();
                })
                .build(kit),
        );
    }
    let highlight_color_popover = highlight_color_popover.build(kit, overlays);

    let interface_card = theme::surface_card(
        Some(crate::i18n::t!("interface_title")),
        None,
        None,
        col()
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .child(
                Field::new()
                    .label(crate::i18n::t!("theme"))
                    .control(
                        SegmentedControl::new(
                            &[
                                crate::i18n::t!("theme_system"),
                                crate::i18n::t!("theme_light"),
                                crate::i18n::t!("theme_dark"),
                            ],
                            Some(settings.ui_theme.index()),
                        )
                        .label(crate::i18n::t!("theme"))
                        .fit()
                        .on_pick(|s: &mut State, index, tx: &mut Tx| set_ui_theme(s, index, tx))
                        .build(kit),
                    )
                    .build(kit),
            )
            .child(
                Field::new()
                    .label(crate::i18n::t!("ui_language"))
                    .control(
                        SegmentedControl::new(
                            &[
                                crate::i18n::t!("ui_language_system"),
                                crate::i18n::t!("ui_language_en"),
                                crate::i18n::t!("ui_language_id_short"),
                            ],
                            Some(match settings.ui_language.as_deref() {
                                Some("en") => 1,
                                Some("id") => 2,
                                _ => 0,
                            }),
                        )
                        .label(crate::i18n::t!("ui_language"))
                        .fit()
                        .on_pick(|s: &mut State, index, _| set_ui_language(s, index))
                        .build(kit),
                    )
                    .build(kit),
            ),
        kit,
    );

    let caption_text_card = theme::surface_card(
        Some(crate::i18n::t!("caption_text_title")),
        None,
        None,
        col()
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .child(
                Field::new()
                    .label(crate::i18n::t!("font"))
                    .control(font_picker)
                    .build(kit),
            )
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .gap(12.0)
                    .child(
                        Field::new()
                            .label(crate::i18n::t!("font_size"))
                            .control(
                                NumberField::new(&s.font_field)
                                    .min(12.0)
                                    .max(72.0)
                                    .step(1.0)
                                    .integer()
                                    .allow_empty(false)
                                    .stepper(true)
                                    .width(None)
                                    .label(crate::i18n::t!("font_size"))
                                    .on_edit(|s: &mut State| &mut s.font_field)
                                    .on_change(|s: &mut State, value| set_font_size(s, value))
                                    .build(kit)
                                    .key("font-size-field"),
                            )
                            .build(kit)
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(
                        Field::new()
                            .label(crate::i18n::t!("caption_lines"))
                            .control(
                                NumberField::new(&s.lines_field)
                                    .min(1.0)
                                    .max(5.0)
                                    .step(1.0)
                                    .integer()
                                    .allow_empty(false)
                                    .stepper(true)
                                    .width(None)
                                    .label(crate::i18n::t!("caption_lines"))
                                    .on_edit(|s: &mut State| &mut s.lines_field)
                                    .on_change(|s: &mut State, value| set_lines(s, value))
                                    .build(kit)
                                    .key("caption-lines-field"),
                            )
                            .build(kit)
                            .grow(1.0)
                            .min_w(0.0),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .gap(12.0)
                    .child(
                        Field::new()
                            .label(crate::i18n::t!("text_colour"))
                            .control(text_color_popover)
                            .build(kit)
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(
                        Field::new()
                            .label(crate::i18n::t!("background"))
                            .control(bg_color_popover)
                            .build(kit)
                            .grow(1.0)
                            .min_w(0.0),
                    ),
            )
            .child(theme::toggle_row(
                crate::i18n::t!("show_partial"),
                settings.show_partial,
                false,
                {
                    let value = settings.show_partial;
                    move |s: &mut State| set_show_partial(s, !value)
                },
                kit,
            )),
        kit,
    );

    let highlight_mode = settings.overlay_style == OverlayStyle::TextHighlight;
    let mut overlay_controls = col()
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .child(theme::toggle_row(
            crate::i18n::t!("show_overlay"),
            settings.overlay_enabled,
            false,
            toggle_overlay,
            kit,
        ))
        .child(position_matrix_field(settings, kit, placement_ok, dark))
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
                    .on_pick(|s: &mut State, index, _| set_overlay_style(s, index))
                    .build(kit),
                )
                .build(kit),
        );
    if highlight_mode {
        overlay_controls = overlay_controls.child(
            Field::new()
                .label(crate::i18n::t!("highlight_colour"))
                .control(highlight_color_popover)
                .build(kit),
        );
    }
    let opacity_control = if highlight_mode {
        theme::labeled_slider(
            crate::i18n::t!("highlight_opacity"),
            format!("{:.0}%", settings.highlight_opacity * 100.0),
            Slider::new("highlight-opacity", settings.highlight_opacity)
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
            Slider::new("opacity", settings.overlay_opacity)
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
    };
    overlay_controls = overlay_controls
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
                    .on_pick(|s: &mut State, index, _| set_overlay_layout(s, index))
                    .build(kit),
                )
                .build(kit),
        )
        .child(
            Field::new()
                .label(crate::i18n::t!("text_shadow"))
                .control(
                    SegmentedControl::new(
                        &[
                            crate::i18n::t!("shadow_off"),
                            crate::i18n::t!("shadow_soft"),
                            crate::i18n::t!("shadow_strong"),
                        ],
                        Some(shadow_index(settings.overlay_shadow)),
                    )
                    .label(crate::i18n::t!("text_shadow"))
                    .fit()
                    .on_pick(|s: &mut State, index, _| set_overlay_shadow(s, index))
                    .build(kit),
                )
                .build(kit),
        )
        .child(theme::toggle_row(
            crate::i18n::t!("frosted_backdrop"),
            settings.overlay_frosted,
            highlight_mode,
            {
                let value = settings.overlay_frosted;
                move |s: &mut State| set_overlay_frosted(s, !value)
            },
            kit,
        ))
        .child(theme::toggle_row(
            crate::i18n::t!("click_through"),
            settings.overlay_click_through,
            !click_through_ok,
            {
                let value = settings.overlay_click_through;
                move |s: &mut State| set_click_through(s, !value)
            },
            kit,
        ))
        .child(opacity_control)
        .child(theme::labeled_slider(
            crate::i18n::t!("width"),
            format!("{:.0} px", settings.overlay_width),
            Slider::new("width", settings.overlay_width)
                .range(crate::overlay::MIN_SIZE.0..=crate::overlay::MAX_SIZE.0)
                .step(10.0)
                .label(crate::i18n::t!("width"))
                .hide_label()
                .fill()
                .value_text(format!("{:.0} px", settings.overlay_width))
                .on_change(set_width)
                .build(kit),
            kit,
        ))
        .child(theme::labeled_slider(
            crate::i18n::t!("height"),
            format!("{:.0} px", settings.overlay_height),
            Slider::new("height", settings.overlay_height)
                .range(crate::overlay::MIN_SIZE.1..=crate::overlay::MAX_SIZE.1)
                .step(10.0)
                .label(crate::i18n::t!("height"))
                .hide_label()
                .fill()
                .value_text(format!("{:.0} px", settings.overlay_height))
                .on_change(set_height)
                .build(kit),
            kit,
        ))
        .child(
            Callout::neutral()
                .description(crate::overlay::status_text(
                    &Shared::get().overlay_status.lock().unwrap(),
                ))
                .build(kit),
        );

    let overlay_card = theme::surface_card(
        Some(crate::i18n::t!("overlay")),
        None,
        None,
        overlay_controls,
        kit,
    );

    body(
        kit,
        col()
            .w_full()
            .min_w(0.0)
            .gap(16.0)
            .child(preview)
            .child(two_columns(
                column(narrow)
                    .child(interface_card)
                    .child(caption_text_card),
                column(narrow).child(overlay_card),
                narrow,
            )),
        narrow,
    )
}

fn live_preview_card(settings: &Settings, kit: &Kit, _dark: bool) -> El {
    let shared = Shared::get();
    let highlight = settings.overlay_style == OverlayStyle::TextHighlight;
    let mut final_style = shared.caption_style(false);
    final_style.size = final_style.size.clamp(16.0, 28.0);
    final_style = if highlight {
        crate::overlay::caption_text_style(final_style, settings.overlay_style)
    } else {
        final_style.lh(final_style.size * 1.45)
    };
    let mut partial_style = shared.caption_style(true);
    partial_style.size = (final_style.size * 0.90).max(14.0);
    partial_style = if highlight {
        crate::overlay::caption_text_style(partial_style, settings.overlay_style)
    } else {
        partial_style.lh(partial_style.size * 1.45)
    };

    let final_text = crate::i18n::t!("preview_sample_final");
    let partial_text = crate::i18n::t!("preview_sample_partial");

    let mut sample_final = text(final_text)
        .font(final_style)
        .color(settings.text_color_value())
        .wrap()
        .max_lines(settings.max_lines.max(1))
        .elide_head();
    let mut sample_partial = text(partial_text)
        .font(partial_style)
        .color(settings.text_color_value().alpha(0.78))
        .wrap()
        .max_lines(settings.max_lines.max(1))
        .elide_head();

    if let Some((dx, dy, blur)) = crate::overlay::shadow_spec(settings.overlay_shadow) {
        let sc = crate::overlay::shadow_color();
        sample_final = sample_final.text_shadow(dx, dy, blur, sc);
        sample_partial = sample_partial.text_shadow(dx, dy, blur, sc);
    }

    sample_final = crate::overlay::apply_text_highlight(
        sample_final,
        final_text,
        final_style.size,
        settings,
        false,
    );
    sample_partial = crate::overlay::apply_text_highlight(
        sample_partial,
        partial_text,
        partial_style.size,
        settings,
        true,
    );

    let mut overlay_surface = col()
        .w_full()
        .px(18.0)
        .py(14.0)
        .gap(6.0)
        .radius(12.0)
        .child(sample_final);

    if settings.show_partial {
        overlay_surface = overlay_surface.child(sample_partial);
    }
    if !highlight {
        overlay_surface = overlay_surface
            .fill(settings.background_color_value())
            .border(1.0, settings.text_color_value().alpha(0.16));
        if settings.overlay_frosted && settings.overlay_opacity < 0.99 {
            overlay_surface = overlay_surface.backdrop_blur(10.0);
        }
    }

    // Always host the overlay preview on a dark desktop backdrop stage so low-opacity
    // light-text overlays remain legible and accurately demonstrate transparency in Light Mode.
    let stage_bg = rune::color::hex("#18181F").unwrap_or(Color::BLACK);
    let stage = col()
        .w_full()
        .padding(14.0)
        .radius(10.0)
        .fill(stage_bg)
        .border(1.0, kit.c.border_muted)
        .child(overlay_surface);

    let badge_opacity = if highlight {
        settings.highlight_opacity
    } else {
        settings.overlay_opacity
    };
    theme::surface_card(
        Some(crate::i18n::t!("live_preview")),
        None,
        Some(
            Badge::new(format!("{:.0}%", badge_opacity * 100.0))
                .variant(BadgeVariant::Subtle)
                .build(kit),
        ),
        stage,
        kit,
    )
}

fn position_matrix_field(settings: &Settings, kit: &Kit, enabled: bool, _dark: bool) -> El {
    let field = Field::new().label(crate::i18n::t!("position"));
    if !enabled {
        return field
            .control(
                text(crate::i18n::t!("position_unavailable"))
                    .wrap()
                    .font(kit.ty.small)
                    .color(kit.c.text_muted),
            )
            .build(kit);
    }
    let custom = settings.overlay_pos.is_some();
    let cell = |label: &str, anchor: OverlayAnchor| {
        let selected = !custom && settings.overlay_anchor == anchor;
        Button::new(label)
            .variant(if selected {
                ButtonVariant::Neutral
            } else {
                ButtonVariant::Ghost
            })
            .pressed(selected)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut State| set_overlay_anchor(s, anchor))
            .build(kit)
            .grow(1.0)
    };
    let top_row = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            text(crate::i18n::t!("pos_top"))
                .font(kit.ty.small)
                .color(kit.c.text_faint)
                .w(48.0),
        )
        .child(cell(crate::i18n::t!("pos_left"), OverlayAnchor::TopLeft))
        .child(cell(
            crate::i18n::t!("pos_center"),
            OverlayAnchor::TopCenter,
        ))
        .child(cell(crate::i18n::t!("pos_right"), OverlayAnchor::TopRight));
    let bottom_row = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            text(crate::i18n::t!("pos_bottom"))
                .font(kit.ty.small)
                .color(kit.c.text_faint)
                .w(48.0),
        )
        .child(cell(crate::i18n::t!("pos_left"), OverlayAnchor::BottomLeft))
        .child(cell(
            crate::i18n::t!("pos_center"),
            OverlayAnchor::BottomCenter,
        ))
        .child(cell(
            crate::i18n::t!("pos_right"),
            OverlayAnchor::BottomRight,
        ));

    let mut controls = col().w_full().gap(8.0).child(
        col()
            .w_full()
            .padding(8.0)
            .gap(6.0)
            .radius(kit.radius.md)
            .fill(kit.c.layer_02)
            .border(1.0, kit.c.border_muted)
            .child(top_row)
            .child(bottom_row),
    );

    if custom {
        controls = controls.child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    text(crate::i18n::t!("custom_position"))
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                )
                .child(spacer())
                .child(
                    Button::new(crate::i18n::t!("reset_position"))
                        .control_size(ControlSize::Small)
                        .on_press(reset_overlay_position)
                        .build(kit),
                ),
        );
    }
    field.control(controls).build(kit)
}

fn color_trigger(hsv: Hsv, kit: &Kit, on_press: fn(&mut State)) -> El {
    let swatch = hsv.to_color();
    let hex = hsv.hex();
    let border = kit.c.border_weak;
    let muted = kit.c.text_muted;
    let mono = kit.ty.mono;
    Button::new(hex.clone())
        .label_with(move |_ty, _ink| {
            row()
                .gap(8.0)
                .center_y()
                .child(
                    el().size(14.0, 14.0)
                        .radius(3.0)
                        .fill(swatch)
                        .border(1.0, border),
                )
                .child(text(hex.clone()).font(mono).color(muted))
        })
        .on_press(on_press)
        .build(kit)
}

pub(crate) fn about_body(s: &State, kit: &Kit, _dark: bool) -> El {
    let config_path = Settings::path().display().to_string();
    let caps = santhra_runtime::backend().capabilities();
    let mut parts = Vec::new();
    if caps.default_sink {
        parts.push(crate::i18n::t!("caps_system_audio"));
    }
    if caps.sinks {
        parts.push(crate::i18n::t!("caps_sinks"));
    }
    if caps.app_streams {
        parts.push(crate::i18n::t!("caps_app_streams"));
    }
    parts.push(if caps.microphone {
        crate::i18n::t!("caps_microphone")
    } else {
        crate::i18n::t!("caps_microphone_off")
    });
    let audio_summary = format!("{} — {}", caps.platform, parts.join(", "));

    let info_list = DescriptionList::new()
        .key("about-info")
        .dividers(true)
        .item(
            crate::i18n::t!("version_label"),
            format!("v{}", env!("CARGO_PKG_VERSION")),
        )
        .item(crate::i18n::t!("audio_backend_label"), audio_summary)
        .item(crate::i18n::t!("config_label"), config_path.clone())
        .build(kit);

    let copy_path = CopyButton::new(config_path)
        .bind(&s.copy_config_state, |s: &mut State| {
            &mut s.copy_config_state
        })
        .show_label(true)
        .label(crate::i18n::t!("copy_config_path"))
        .copied_label(crate::i18n::t!("copied"))
        .build(kit);

    let about_content = col()
        .w_full()
        .min_w(0.0)
        .gap(14.0)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    row()
                        .size(38.0, 38.0)
                        .radius(10.0)
                        .center()
                        .fill(kit.c.layer_02)
                        .border(1.0, kit.c.border_muted)
                        .child(icon(&icons::BRAND_MARK, 18.0).color(kit.c.icon_base)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(
                                    text(crate::i18n::t!("app_name"))
                                        .font(kit.ty.body_medium)
                                        .color(kit.c.text_base),
                                )
                                .child(
                                    Badge::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                        .variant(BadgeVariant::Subtle)
                                        .build(kit),
                                ),
                        )
                        .child(
                            text(crate::i18n::t!("about_tagline"))
                                .font(kit.ty.small)
                                .color(kit.c.text_muted),
                        ),
                )
                .child(copy_path),
        )
        .child(Divider::horizontal().build(kit))
        .child(info_list)
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text(crate::i18n::t!("about_changes"))
                        .wrap()
                        .font(kit.ty.small)
                        .color(kit.c.text_faint),
                )
                .child(
                    text(crate::i18n::t!("about_overlay_backend"))
                        .wrap()
                        .font(kit.ty.small)
                        .color(kit.c.text_faint),
                ),
        );

    let about_card = theme::surface_card(None, None, None, about_content, kit);

    let mut licences_list = DescriptionList::new().key("model-licences").dividers(true);
    for item in catalog() {
        licences_list =
            licences_list.item(item.label, format!("{} ({})", item.license, item.source));
    }
    let licences_card = theme::surface_card(
        None,
        None,
        None,
        Collapsible::new(crate::i18n::t!("model_licences"), s.advanced.licences)
            .arrow_always()
            .arrow_end()
            .on_toggle(|s: &mut State| s.advanced.licences = !s.advanced.licences)
            .child(col().pt(8.0).child(licences_list.build(kit)))
            .build(kit),
        kit,
    );

    body(
        kit,
        col()
            .w_full()
            .max_w(720.0)
            .gap(16.0)
            .child(about_card)
            .child(licences_card),
        false,
    )
}

fn set_language(s: &mut State, id: &'static str) {
    let shared = Shared::get();
    {
        let mut settings = shared.settings.lock().unwrap();
        settings.language = Some(id.to_owned());
        let current = settings.model_id.as_deref().and_then(entry);
        if current.is_none_or(|item| !santhra_models::matches_language_id(item, id)) {
            let preset = settings
                .preset
                .as_deref()
                .and_then(RecognitionPreset::parse);
            if let Some((model, dir)) = preset.and_then(|preset| preset.installed_model_for(id)) {
                settings.model_id = Some(model.id.into());
                settings.model_kind = Some(model.kind.as_str().into());
                settings.model_dir = dir.display().to_string();
            } else if let Some(default) = santhra_models::default_for_id(id) {
                settings.model_id = Some(default.id.into());
                settings.model_kind = Some(default.kind.as_str().into());
                settings.model_dir = model_dir(default.id)
                    .map(|dir| dir.display().to_string())
                    .unwrap_or_else(|_| settings.model_dir.clone());
            }
        }
        sync_translation_route(s, &mut settings);
    }
    s.pending_model = None;
    shared.save_settings();
    restart_if_listening(s);
}

pub(crate) fn set_preset(s: &mut State, index: usize) {
    let Some(preset) = RecognitionPreset::ALL.get(index).copied() else {
        return;
    };
    let shared = Shared::get();
    {
        let mut settings = shared.settings.lock().unwrap();
        settings.preset = Some(preset.as_str().to_owned());
        let profile = preset.profile();
        settings.chunk_ms = profile.chunk_ms;
        settings.buffer_ms = profile.buffer_ms;
        settings.threads = profile.threads;
        s.threads_field = rune_kit::NumberFieldState::new(Some(profile.threads as f64));
        let language = settings
            .language
            .clone()
            .unwrap_or_else(|| "english".into());
        match preset.installed_model_for(&language) {
            Some((model, dir)) => {
                settings.model_id = Some(model.id.to_owned());
                settings.model_kind = Some(model.kind.as_str().to_owned());
                settings.model_dir = dir.display().to_string();
                s.pending_model = None;
            }
            None => {
                let wanted = preset.model_for(&language);
                if settings.model_id.as_deref() != Some(wanted.id) {
                    s.pending_model = Some(wanted.id);
                }
            }
        }
    }
    shared.save_settings();
    restart_if_listening(s);
}

fn download_preset_model(_s: &mut State) {
    let settings = Shared::get().settings();
    let language = settings.language.as_deref().unwrap_or("english");
    if let Some(preset) = settings
        .preset
        .as_deref()
        .and_then(RecognitionPreset::parse)
    {
        start_download(preset.model_for(language).id);
    }
}

fn set_detect_language(s: &mut State, enabled: bool) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().detect_language = enabled;
    shared.save_settings();
    restart_if_listening(s);
}

fn set_detection_window(s: &mut State, value: f32, settled: bool) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().detection_window_ms = (value * 1000.0).round() as u32;
    persist(shared, settled);
    if settled {
        restart_if_listening(s);
    }
}

fn download_lid(_s: &mut State) {
    start_download("whisper-tiny-multilingual");
}

fn set_vad_enabled(s: &mut State, enabled: bool) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().vad_enabled = enabled;
    shared.save_settings();
    restart_if_listening(s);
}

fn set_vad_threshold(s: &mut State, value: f32, settled: bool) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().vad_threshold = value;
    persist(shared, settled);
    if settled {
        restart_if_listening(s);
    }
}

fn set_vad_min_silence(s: &mut State, value: f32, settled: bool) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().vad_min_silence_ms = (value * 1000.0).round() as u32;
    persist(shared, settled);
    if settled {
        restart_if_listening(s);
    }
}

fn download_vad(_s: &mut State) {
    start_download(santhra_models::VAD_MODEL_ID);
}

fn select_model(s: &mut State, id: &'static str) {
    s.pending_model = Some(id);
}

/// Language the recommendation should target: the detected one when auto-language is on.
fn effective_language<'a>(s: &State, settings: &'a Settings) -> &'a str {
    if settings.detect_language
        && let Some(language) = s
            .detected_language
            .as_deref()
            .and_then(santhra_models::speech_language_by_whisper_code)
    {
        return language.id;
    }
    settings.language.as_deref().unwrap_or("english")
}

fn target_model(s: &State) -> &'static santhra_models::ModelEntry {
    let settings = Shared::get().settings();
    s.pending_model
        .and_then(entry)
        .or_else(|| settings.model_id.as_deref().and_then(entry))
        .unwrap_or_else(|| santhra_models::default_for(Language::English))
}

fn download_selected(s: &mut State) {
    start_download(target_model(s).id);
}

fn set_translation_enabled(s: &mut State, enabled: bool) {
    let shared = Shared::get();
    {
        let mut settings = shared.settings.lock().unwrap();
        settings.translation_enabled = enabled;
        if enabled {
            if settings.target_language.is_none() {
                let default_target =
                    match santhra_models::whisper_language_code(effective_language(s, &settings)) {
                        Some("en") => "id",
                        _ => "en",
                    };
                settings.target_language = Some(default_target.to_owned());
                sync_translation_route(s, &mut settings);
            }
            if settings.caption_mode == crate::settings::CaptionMode::Original {
                settings.caption_mode = crate::settings::CaptionMode::Both;
            }
        }
    }
    shared.save_settings();
    restart_if_listening(s);
}

fn translation_model_row(
    model: &'static santhra_models::ModelEntry,
    shared: &Shared,
    download: &DownloadStatus,
    any_downloading: bool,
    kit: &Kit,
) -> El {
    let model_id = model.id;
    let installed = shared.is_model_installed(model);
    let ready_actions = |kit: &Kit| {
        row()
            .gap(6.0)
            .center_y()
            .shrink()
            .child(
                Badge::new(crate::i18n::t!("model_ready"))
                    .variant(BadgeVariant::Accent)
                    .build(kit),
            )
            .child(
                Button::new(crate::i18n::t!("uninstall"))
                    .variant(ButtonVariant::Danger)
                    .control_size(ControlSize::Small)
                    .on_press(move |_s: &mut State| uninstall_model(model_id))
                    .build(kit),
            )
    };
    let (status_text, action, extra) = match model_download_view(download, model_id) {
        ModelDownloadView::Connecting => (
            crate::i18n::t!("downloading_open").into(),
            Button::new(crate::i18n::t!("cancel"))
                .control_size(ControlSize::Small)
                .on_press(cancel_download_clicked)
                .build(kit),
            Some(
                col()
                    .w_full()
                    .min_w(0.0)
                    .gap(4.0)
                    .child(
                        Progress::new(None)
                            .label(crate::i18n::t!("downloading"))
                            .build(kit),
                    )
                    .child(
                        text(crate::i18n::t!("downloading_open"))
                            .wrap()
                            .font(kit.ty.small)
                            .color(kit.c.text_muted),
                    ),
            ),
        ),
        ModelDownloadView::Progress {
            ratio,
            file,
            done,
            total,
        } => {
            let status = if let Some(percent) = done.saturating_mul(100).checked_div(total) {
                crate::i18n::tf!(
                    "translation_downloading_percent",
                    &[("percent", &percent), ("file", &file)]
                )
            } else {
                crate::i18n::t!("downloading_open").into()
            };
            (
                status.clone(),
                Button::new(crate::i18n::t!("cancel"))
                    .control_size(ControlSize::Small)
                    .on_press(cancel_download_clicked)
                    .build(kit),
                Some(
                    col()
                        .w_full()
                        .min_w(0.0)
                        .gap(4.0)
                        .child(
                            Progress::new(Some(ratio))
                                .label(crate::i18n::t!("downloading"))
                                .show_value()
                                .value_text(download_progress_text(file, done, total))
                                .build(kit),
                        )
                        .child(
                            text(status)
                                .wrap()
                                .font(kit.ty.small)
                                .color(kit.c.text_muted),
                        ),
                ),
            )
        }
        ModelDownloadView::Failed(err) => (
            if installed {
                crate::i18n::t!("installed_verified").into()
            } else {
                crate::i18n::t!("download_to_use_translation").into()
            },
            if installed {
                ready_actions(kit)
            } else {
                Button::new(crate::i18n::t!("download"))
                    .icon(&icons::DOWNLOAD)
                    .control_size(ControlSize::Small)
                    .disabled(any_downloading)
                    .on_press(move |_s: &mut State| start_download(model_id))
                    .build(kit)
            },
            Some(
                col()
                    .w_full()
                    .min_w(0.0)
                    .child(text(err).wrap().font(kit.ty.small).color(kit.c.text_muted)),
            ),
        ),
        ModelDownloadView::Idle | ModelDownloadView::OtherRunning if installed => (
            if matches!(download, DownloadStatus::Done(id) if id == model_id) {
                crate::i18n::t!("download_verified").into()
            } else {
                crate::i18n::t!("installed_verified").into()
            },
            ready_actions(kit),
            None,
        ),
        ModelDownloadView::Idle | ModelDownloadView::OtherRunning => (
            crate::i18n::t!("download_to_use_translation").into(),
            Button::new(crate::i18n::t!("download"))
                .icon(&icons::DOWNLOAD)
                .control_size(ControlSize::Small)
                .disabled(any_downloading)
                .on_press(move |_s: &mut State| start_download(model_id))
                .build(kit),
            None,
        ),
    };
    let mut item = col().w_full().min_w(0.0).gap(6.0).child(
        row()
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .center_y()
            .justify_between()
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        text(model.label)
                            .wrap()
                            .font(kit.ty.body_medium)
                            .color(kit.c.text_base),
                    )
                    .child(
                        text(format!(
                            "{} MB · {}",
                            model.total_bytes() / 1_000_000,
                            status_text
                        ))
                        .wrap()
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                    ),
            )
            .child(action.shrink()),
    );
    if let Some(extra) = extra {
        item = item.child(extra);
    }
    item
}

fn set_partial_translation_enabled(s: &mut State, enabled: bool) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().partial_translation_enabled = enabled;
    shared.save_settings();
    restart_if_listening(s);
}

fn sync_translation_route(s: &State, settings: &mut Settings) {
    let Some(target) = settings.target_language.as_deref() else {
        return;
    };
    let Some(src) = santhra_models::whisper_language_code(effective_language(s, settings)) else {
        return;
    };
    match santhra_models::translation_route(src, target) {
        Some(santhra_models::TranslationRoute::Direct(model)) => {
            settings.translation_model_id = Some(model.id.to_owned());
        }
        Some(santhra_models::TranslationRoute::Pivot { .. }) => {
            settings.translation_model_id = None;
        }
        None => {}
    }
}

fn set_target_language(s: &mut State, id: &str) {
    let shared = Shared::get();
    {
        let mut settings = shared.settings.lock().unwrap();
        settings.target_language = Some(id.to_owned());
        sync_translation_route(s, &mut settings);
    }
    shared.save_settings();
    restart_if_listening(s);
}

fn translation_model(_s: &State) -> &'static santhra_models::ModelEntry {
    let settings = Shared::get().settings();
    settings
        .translation_model_id
        .as_deref()
        .and_then(entry)
        .unwrap_or_else(|| {
            santhra_models::for_category(santhra_models::ModelCategory::Translation)
                .first()
                .copied()
                .unwrap()
        })
}

fn select_translation(s: &mut State, id: &str) {
    if entry(id).is_none() {
        return;
    }
    let shared = Shared::get();
    shared.settings.lock().unwrap().translation_model_id = Some(id.to_owned());
    shared.save_settings();
    restart_if_listening(s);
}

fn download_translation(s: &mut State) {
    let id = translation_model(s).id;
    start_download(id);
}

fn uninstall_model(id: &'static str) {
    let shared = Shared::get();
    if let Err(err) = santhra_models::uninstall_model(id) {
        *shared.download.lock().unwrap() = DownloadStatus::Failed {
            id: id.to_owned(),
            error: format!("{err:#}"),
        };
    }
    shared.invalidate_model_presence();
    shared.publish();
}

fn uninstall_translation(s: &mut State) {
    uninstall_model(translation_model(s).id);
}

fn cancel_download_clicked(_s: &mut State) {
    cancel_download();
}

fn activate_selected(s: &mut State) {
    let id = target_model(s).id;
    use_model(id);
    s.pending_model = None;
    restart_if_listening(s);
}

/// Re-apply settings to a running ASR session. Skip when the new model is not installed,
/// so a waiting download does not kill the session that is currently captioning.
fn restart_if_listening(s: &mut State) {
    if s.session.is_some() && model_ready(&Shared::get().settings()) {
        restart_session(s);
    }
}

fn persist(shared: &Shared, settled: bool) {
    if settled {
        shared.save_settings();
    } else {
        shared.publish();
    }
}

fn set_threads(_s: &mut State, value: Option<f64>) {
    let Some(value) = value else { return };
    let shared = Shared::get();
    {
        let mut settings = shared.settings.lock().unwrap();
        settings.threads = value.round().clamp(1.0, 8.0) as i32;
        if let Some(preset) = settings
            .preset
            .as_deref()
            .and_then(RecognitionPreset::parse)
            && settings.threads != preset.profile().threads
        {
            settings.preset = None;
        }
    }
    shared.save_settings();
}

fn set_lines(_s: &mut State, value: Option<f64>) {
    let Some(value) = value else { return };
    let shared = Shared::get();
    shared.settings.lock().unwrap().max_lines = value.round().clamp(1.0, 5.0) as usize;
    shared.save_settings();
}

pub(crate) fn set_opacity(_s: &mut State, value: f32, settled: bool) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().overlay_opacity = value;
    persist(shared, settled);
}

pub(crate) fn set_highlight_opacity(_s: &mut State, value: f32, settled: bool) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().highlight_opacity = value.clamp(0.2, 1.0);
    persist(shared, settled);
}

fn set_width(_s: &mut State, value: f32, settled: bool) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().overlay_width = value;
    persist(shared, settled);
}

fn set_height(_s: &mut State, value: f32, settled: bool) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().overlay_height = value;
    persist(shared, settled);
}

fn set_font_size(_s: &mut State, value: Option<f64>) {
    let Some(value) = value else { return };
    let value = value.round().clamp(12.0, 72.0) as f32;
    let shared = Shared::get();
    shared.settings.lock().unwrap().font_size = value;
    shared.font.lock().unwrap().size = value;
    shared.save_settings();
}

macro_rules! switch_fn {
    ($name:ident, $field:ident) => {
        fn $name(_s: &mut State, value: bool) {
            let shared = Shared::get();
            shared.settings.lock().unwrap().$field = value;
            shared.save_settings();
        }
    };
}

switch_fn!(set_show_partial, show_partial);
switch_fn!(set_overlay_frosted, overlay_frosted);

fn set_start_on_launch(s: &mut State, value: bool) {
    match rune::login_item::set_enabled(value) {
        Ok(status) => {
            let shared = Shared::get();
            shared.settings.lock().unwrap().start_on_launch = status.is_enabled();
            shared.save_settings();
        }
        Err(err) => {
            s.status = crate::i18n::tf!("launch_login_error", &[("error", &err)]);
            Shared::get().publish();
        }
    }
}

fn record_shortcut(
    s: &mut State,
    next: Option<&Shortcut>,
    _tx: &mut Tx,
) -> Result<(), ShortcutError> {
    let chord = next
        .map(ToString::to_string)
        .unwrap_or_else(|| "ctrl+alt+space".into());
    let shared = Shared::get();
    shared.settings.lock().unwrap().shortcut = chord.clone();
    shared.save_settings();
    let msg = crate::i18n::tf!("shortcut_saved", &[("chord", &chord)]);
    s.status = msg.clone();
    s.push_toast(crate::i18n::t!("global_shortcut"), msg);
    Ok(())
}

pub(crate) fn layout_index(layout: OverlayLayout) -> usize {
    match layout {
        OverlayLayout::Full => 0,
        OverlayLayout::Compact => 1,
        OverlayLayout::LastLine => 2,
    }
}

pub(crate) fn style_index(style: OverlayStyle) -> usize {
    match style {
        OverlayStyle::Card => 0,
        OverlayStyle::TextHighlight => 1,
    }
}

pub(crate) fn set_overlay_style(_s: &mut State, index: usize) {
    let style = match index {
        1 => OverlayStyle::TextHighlight,
        _ => OverlayStyle::Card,
    };
    let shared = Shared::get();
    shared.settings.lock().unwrap().overlay_style = style;
    shared.save_settings();
}

fn shadow_index(shadow: OverlayShadow) -> usize {
    match shadow {
        OverlayShadow::Off => 0,
        OverlayShadow::Soft => 1,
        OverlayShadow::Strong => 2,
    }
}

fn set_overlay_anchor(_s: &mut State, anchor: OverlayAnchor) {
    let shared = Shared::get();
    {
        let mut settings = shared.settings.lock().unwrap();
        settings.overlay_anchor = anchor;
        settings.overlay_pos = None;
    }
    shared.save_settings();
}

fn reset_overlay_position(_s: &mut State) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().overlay_pos = None;
    shared.save_settings();
}

pub(crate) fn set_overlay_layout(_s: &mut State, index: usize) {
    let layout = match index {
        1 => OverlayLayout::Compact,
        2 => OverlayLayout::LastLine,
        _ => OverlayLayout::Full,
    };
    let shared = Shared::get();
    shared.settings.lock().unwrap().overlay_layout = layout;
    shared.save_settings();
}

fn set_overlay_shadow(_s: &mut State, index: usize) {
    let shadow = match index {
        1 => OverlayShadow::Soft,
        2 => OverlayShadow::Strong,
        _ => OverlayShadow::Off,
    };
    let shared = Shared::get();
    shared.settings.lock().unwrap().overlay_shadow = shadow;
    shared.save_settings();
}

fn set_ui_theme(_s: &mut State, index: usize, tx: &mut Tx) {
    let theme = UiTheme::from_index(index);
    let scheme = theme.to_color_scheme();
    let shared = Shared::get();
    shared.settings.lock().unwrap().ui_theme = theme;
    tx.set_color_scheme(scheme);
    tx.color_motion(motion::CALM);
    if let Some(handle) = shared.app_handle.lock().unwrap().clone() {
        handle.set_color_scheme(scheme);
    }
    shared.save_settings();
}

fn set_ui_language(_s: &mut State, index: usize) {
    let (stored, locale) = match index {
        1 => (Some("en"), crate::i18n::I18N.find_locale("en").unwrap_or(0)),
        2 => (Some("id"), crate::i18n::I18N.find_locale("id").unwrap_or(0)),
        _ => (None, crate::i18n::negotiate_locale(None)),
    };
    let shared = Shared::get();
    shared.settings.lock().unwrap().ui_language = stored.map(str::to_owned);
    crate::i18n::I18N.set_locale(locale);
    shared.save_settings();
}

pub(crate) fn set_click_through(_s: &mut State, value: bool) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().overlay_click_through = value;
    crate::apply_overlay_options();
    shared.save_settings();
}

fn set_font(_s: &mut State, name: Option<String>) {
    let shared = Shared::get();
    let size = {
        let mut settings = shared.settings.lock().unwrap();
        settings.font_family = name.clone();
        settings.font_size
    };
    *shared.font.lock().unwrap() = FontChoice {
        family: name.as_deref().map(leaked_family),
        size,
    };
    shared.save_settings();
}

pub(crate) fn set_source(s: &mut State, name: Option<String>) {
    let shared = Shared::get();
    shared.settings.lock().unwrap().target = name;
    shared.save_settings();
    if s.session.is_some() {
        crate::app::restart_session(s);
    }
}

#[derive(Debug, PartialEq)]
enum ModelDownloadView<'a> {
    Idle,
    OtherRunning,
    Connecting,
    Progress {
        ratio: f32,
        file: &'a str,
        done: u64,
        total: u64,
    },
    Failed(&'a str),
}

fn model_download_view<'a>(download: &'a DownloadStatus, model_id: &str) -> ModelDownloadView<'a> {
    match download {
        DownloadStatus::Running {
            id,
            file,
            done,
            total,
        } if id == model_id => {
            if *total == 0 || (file.is_empty() && *done == 0) {
                ModelDownloadView::Connecting
            } else {
                ModelDownloadView::Progress {
                    ratio: (*done as f32 / *total as f32).clamp(0.0, 1.0),
                    file,
                    done: *done,
                    total: *total,
                }
            }
        }
        DownloadStatus::Running { .. } => ModelDownloadView::OtherRunning,
        DownloadStatus::Failed { id, error } if id == model_id => ModelDownloadView::Failed(error),
        _ => ModelDownloadView::Idle,
    }
}

fn download_progress_text(file: &str, done: u64, total: u64) -> String {
    let suffix = if file.is_empty() {
        String::new()
    } else {
        format!(" · {file}")
    };
    crate::i18n::tf!(
        "download_progress",
        &[
            ("done", &format!("{:.1}", done as f64 / 1_000_000.0)),
            ("total", &format!("{:.1}", total as f64 / 1_000_000.0)),
            ("suffix", &suffix),
        ],
    )
}

fn secondary_download_control(
    download: &DownloadStatus,
    model_id: &str,
    label: impl Into<String>,
    on_press: fn(&mut State),
    kit: &Kit,
) -> El {
    let (progress_bar, status_text) = match model_download_view(download, model_id) {
        ModelDownloadView::Connecting => (
            Progress::new(None)
                .label(crate::i18n::t!("downloading"))
                .build(kit),
            crate::i18n::t!("downloading_open").into(),
        ),
        ModelDownloadView::Progress {
            ratio,
            file,
            done,
            total,
        } => (
            Progress::new(Some(ratio))
                .label(crate::i18n::t!("downloading"))
                .show_value()
                .value_text(download_progress_text(file, done, total))
                .build(kit),
            crate::i18n::tf!(
                "download_percent",
                &[("percent", &((ratio * 100.0) as u32))]
            ),
        ),
        ModelDownloadView::Failed(error) => {
            return col()
                .w_full()
                .min_w(0.0)
                .gap(6.0)
                .child(
                    text(error)
                        .wrap()
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                )
                .child(
                    Button::new(label)
                        .icon(&icons::DOWNLOAD)
                        .on_press(on_press)
                        .build(kit),
                );
        }
        ModelDownloadView::OtherRunning => {
            return Button::new(label)
                .icon(&icons::DOWNLOAD)
                .disabled(true)
                .on_press(on_press)
                .build(kit);
        }
        ModelDownloadView::Idle => {
            return Button::new(label)
                .icon(&icons::DOWNLOAD)
                .on_press(on_press)
                .build(kit);
        }
    };
    col()
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(progress_bar)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(
                    text(status_text)
                        .wrap()
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                )
                .child(
                    Button::new(crate::i18n::t!("cancel"))
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(cancel_download_clicked)
                        .build(kit),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_download_view_classifies_states() {
        let connecting_empty = DownloadStatus::Running {
            id: "lid".into(),
            file: String::new(),
            done: 0,
            total: 75_000_000,
        };
        assert_eq!(
            model_download_view(&connecting_empty, "lid"),
            ModelDownloadView::Connecting
        );
        assert_eq!(
            model_download_view(&connecting_empty, "other"),
            ModelDownloadView::OtherRunning
        );

        let connecting_unknown = DownloadStatus::Running {
            id: "lid".into(),
            file: "model.bin".into(),
            done: 10,
            total: 0,
        };
        assert_eq!(
            model_download_view(&connecting_unknown, "lid"),
            ModelDownloadView::Connecting
        );

        let progress = DownloadStatus::Running {
            id: "lid".into(),
            file: "model.bin".into(),
            done: 25,
            total: 100,
        };
        assert_eq!(
            model_download_view(&progress, "lid"),
            ModelDownloadView::Progress {
                ratio: 0.25,
                file: "model.bin",
                done: 25,
                total: 100,
            }
        );

        let failed = DownloadStatus::Failed {
            id: "lid".into(),
            error: "network error".into(),
        };
        assert_eq!(
            model_download_view(&failed, "lid"),
            ModelDownloadView::Failed("network error")
        );
        assert_eq!(
            model_download_view(&failed, "other"),
            ModelDownloadView::Idle
        );
    }
}
