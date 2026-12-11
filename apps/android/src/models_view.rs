//! Models tab: Device memory meter, grouped ASR and companion (VAD / translation)
//! model cards with live download Progress bars and confirmation dialogs.

use std::sync::{Arc, Mutex};

use rune::{El, ScrollSpec, TextStyle, col, el, icon, row, spacer, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};

use crate::core::{self, ModelRow};
use crate::strings::t;
use crate::theme::{self, icons};
use crate::{ConfirmAction, DownloadUi, State, lang};

pub fn models_screen(s: &State, safe_area: [f32; 4], dark: bool, kit: &Kit) -> El {
    let l = lang(s);
    let [safe_top, safe_right, _safe_bottom, safe_left] = safe_area;

    let lang_pill = row()
        .key("models-lang-toggle")
        .role("button")
        .label(t(l, "language"))
        .focusable(true)
        .hit()
        .h(36.0)
        .px(12.0)
        .gap(6.0)
        .center()
        .radius(999.0)
        .fill(theme::tonal_container(dark))
        .on_press(|s: &mut State| {
            let next = if s.settings.language == "id" {
                "en"
            } else {
                "id"
            };
            s.set_language(next);
        })
        .child(
            text(format!("{} ⇄", s.settings.language.to_uppercase()))
                .font(TextStyle {
                    size: 12.5,
                    weight: 600.0,
                    ..kit.ty.ui
                })
                .color(theme::on_tonal_container(dark)),
        );

    let top_bar = theme::top_app_bar(
        t(l, "models"),
        None,
        vec![lang_pill],
        safe_top,
        safe_left,
        safe_right,
        kit,
    );

    let memory_card = theme::m3_card(
        Some(t(l, "device_memory")),
        None,
        None,
        theme::ram_meter(s.device_mem, dark, kit),
        kit,
    );

    let asr_models: Vec<&ModelRow> = s.models.iter().filter(|m| m.category == "asr").collect();
    let companion_models: Vec<&ModelRow> =
        s.models.iter().filter(|m| m.category != "asr").collect();

    let mut content = col()
        .w_full()
        .min_w(0.0)
        .pl(16.0 + safe_left)
        .pr(16.0 + safe_right)
        .pt(14.0)
        .pb(28.0)
        .gap(16.0)
        .child(memory_card);

    content = content.child(section_heading(
        t(l, "speech_models"),
        t(l, "speech_models_desc"),
        kit,
    ));
    let mut asr_col = col().w_full().gap(10.0);
    for model in asr_models {
        asr_col = asr_col.child(model_card(s, model, dark, kit));
    }
    content = content.child(asr_col);

    if !companion_models.is_empty() {
        content = content.child(section_heading(
            t(l, "support_models"),
            t(l, "support_models_desc"),
            kit,
        ));
        let mut comp_col = col().w_full().gap(10.0);
        for model in companion_models {
            comp_col = comp_col.child(model_card(s, model, dark, kit));
        }
        content = content.child(comp_col);
    }

    let scroll = col()
        .key("models-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(content);

    col()
        .key("screen-models")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(top_bar)
        .child(scroll)
}

fn section_heading(title: &str, subtitle: &str, kit: &Kit) -> El {
    col()
        .w_full()
        .px(2.0)
        .gap(2.0)
        .child(
            text(title.to_owned())
                .font(TextStyle {
                    size: 14.0,
                    weight: 600.0,
                    line_height: 18.0,
                    ..kit.ty.ui
                })
                .color(kit.c.text_base),
        )
        .child(
            text(subtitle.to_owned())
                .font(kit.ty.small)
                .color(kit.c.text_muted)
                .wrap(),
        )
}

fn model_card(s: &State, model: &ModelRow, dark: bool, kit: &Kit) -> El {
    let l = lang(s);
    let is_current = model.id == s.settings.model_id;
    let downloading_this = s
        .downloading
        .as_ref()
        .is_some_and(|download| download.id == model.id);
    let any_downloading = s.downloading.is_some();

    let mut badges = row().flex_wrap().gap(6.0).center_y();
    if !downloading_this {
        if is_current {
            badges = badges.child(theme::m3_pill_badge(t(l, "current"), true, dark, kit));
        }
        if model.installed {
            badges = badges.child(theme::m3_pill_badge(t(l, "installed"), false, dark, kit));
        } else {
            badges = badges.child(theme::m3_pill_badge(
                t(l, "not_installed"),
                false,
                dark,
                kit,
            ));
        }
    }
    if !model.fits && !is_current {
        badges = badges.child(
            row()
                .px(8.0)
                .py(2.0)
                .radius(999.0)
                .fill(theme::warn_accent(dark).alpha(if dark { 0.22 } else { 0.14 }))
                .child(
                    text(t(l, "too_large"))
                        .font(TextStyle {
                            size: 11.0,
                            weight: 600.0,
                            ..kit.ty.ui
                        })
                        .color(theme::warn_accent(dark)),
                ),
        );
    }

    let inline_delete =
        model.installed && !downloading_this && (model.category != "asr" || is_current);
    let mut badges_row = row()
        .w_full()
        .min_w(0.0)
        .center_y()
        .gap(8.0)
        .child(badges.grow(1.0));
    if inline_delete {
        let id = model.id.to_owned();
        let label = model.label.to_owned();
        badges_row = badges_row.child(
            IconButton::new(&icons::TRASH)
                .label(t(l, "delete"))
                .variant(IconButtonVariant::Danger)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut State| {
                    s.confirm_dialog = Some(ConfirmAction::DeleteModel {
                        id: id.clone(),
                        label: label.clone(),
                    });
                })
                .build(kit)
                .key(format!("del-{}", model.id)),
        );
    }

    let size_mb = (model.bytes / 1_000_000).max(1);
    let specs = format!("{size_mb} MB · RAM {} MB", model.ram_mb);

    let mut card_body = col()
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .center_y()
                .gap(8.0)
                .child(
                    text(model.label)
                        .font(TextStyle {
                            size: 15.0,
                            weight: 600.0,
                            line_height: 20.0,
                            ..kit.ty.ui
                        })
                        .color(kit.c.text_base)
                        .grow(1.0)
                        .wrap(),
                )
                .child(if is_current && !downloading_this {
                    icon(&icons::CHECK, 16.0).color(theme::live_accent(dark))
                } else {
                    rune::el()
                }),
        )
        .child(
            text(specs)
                .font(TextStyle {
                    size: 12.0,
                    ..kit.ty.mono
                })
                .color(kit.c.text_muted),
        )
        .child(badges_row);

    if let Some(download) = s.downloading.as_ref().filter(|_| downloading_this) {
        let ratio = (*download.progress.lock().unwrap()).clamp(0.0, 1.0);
        let pct = (ratio * 100.0).round() as u32;
        let fill_grow = ratio.max(if ratio > 0.0 { 0.04 } else { 0.0 });
        let rest_grow = (1.0 - fill_grow).max(0.0);
        card_body = card_body.child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(
                            text(t(l, "downloading"))
                                .font(kit.ty.small)
                                .color(theme::on_tonal_container(dark)),
                        )
                        .child(spacer())
                        .child(
                            text(format!("{pct}%"))
                                .font(kit.ty.mono)
                                .color(kit.c.text_base),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .h(6.0)
                        .radius(3.0)
                        .fill(kit.c.layer_03)
                        .clip_rounded(3.0)
                        .child(
                            el().grow(fill_grow)
                                .h(6.0)
                                .radius(3.0)
                                .fill(theme::brand_accent(dark)),
                        )
                        .child(el().grow(rest_grow).h(6.0)),
                ),
        );
    } else if model.installed && !inline_delete {
        let id = model.id.to_owned();
        let del_id = model.id.to_owned();
        let del_label = model.label.to_owned();
        let actions = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                theme::m3_tonal_button(
                    format!("use-{}", model.id),
                    t(l, "use"),
                    None,
                    false,
                    move |s: &mut State| {
                        s.settings.model_id = id.clone();
                        let l = lang(s);
                        if let Err(err) = s.settings.save() {
                            s.push_toast(t(l, "error"), Some(format!("{err:#}")), true);
                        } else {
                            s.push_toast(t(l, "model_activated"), None, false);
                        }
                    },
                    dark,
                    kit,
                )
                .grow(1.0),
            )
            .child(
                IconButton::new(&icons::TRASH)
                    .label(t(l, "delete"))
                    .variant(IconButtonVariant::Danger)
                    .control_size(ControlSize::Large)
                    .on_press(move |s: &mut State| {
                        s.confirm_dialog = Some(ConfirmAction::DeleteModel {
                            id: del_id.clone(),
                            label: del_label.clone(),
                        });
                    })
                    .build(kit)
                    .key(format!("del-{}", model.id)),
            );
        card_body = card_body.child(actions);
    } else if !model.installed {
        let id = model.id.to_owned();
        let category = model.category.to_owned();
        card_body = card_body.child(theme::m3_tonal_button(
            format!("dl-{}", model.id),
            t(l, "download"),
            Some(&icons::DOWNLOAD),
            any_downloading,
            move |s: &mut State| {
                let progress = Arc::new(Mutex::new(0.0f32));
                s.downloading = Some(DownloadUi {
                    id: id.clone(),
                    progress: progress.clone(),
                });
                let input = (id.clone(), category.clone(), progress);
                s.download_latest
                    .request(input, |(id, category, progress)| {
                        core::download_model(&id, progress)?;
                        if category == "asr" {
                            core::download_model(
                                santhra_models::VAD_MODEL_ID,
                                Arc::new(Mutex::new(0.0)),
                            )?;
                        }
                        Ok(())
                    });
            },
            dark,
            kit,
        ));
    }

    let mut card = col()
        .w_full()
        .min_w(0.0)
        .padding(16.0)
        .radius(16.0)
        .fill(kit.c.layer_01)
        .border(
            1.0,
            if is_current {
                theme::brand_accent(dark).alpha(0.55)
            } else {
                kit.c.border_muted
            },
        )
        .child(card_body);

    if is_current {
        card = card.key(format!("model-card-active-{}", model.id));
    }
    card
}
