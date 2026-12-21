//! History tab & Session Detail pushed page: searchable transcript list with SwipeRow
//! quick actions, native NavigationStack detail view, and Material 3 Export Bottom Sheet.

use rune::{Cx, El, GrowthSpec, ScrollSpec, TextStyle, Tx, col, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, CopyButton, Divider, IconButton, IconButtonVariant, Kit,
    ListRow, NavigationPage, Sheet, Spinner, SwipeAction, SwipeActionTone, SwipeActions, SwipeRow,
    TextInput,
};
use santhra_transcript::ExportFormat;

use crate::core;
use crate::strings::t;
use crate::theme::{self, icons};
use crate::{ConfirmAction, HistoryState, Route, State, format_mmss, format_session_date, lang};

pub fn history_screen(s: &State, cx: &Cx<State>, safe_area: [f32; 4], dark: bool, kit: &Kit) -> El {
    let l = lang(s);
    let [safe_top, safe_right, _safe_bottom, safe_left] = safe_area;

    let count_badge = if !s.history.is_empty() {
        Some(theme::m3_pill_badge(
            s.history.len().to_string(),
            false,
            dark,
            kit,
        ))
    } else {
        None
    };

    let trailing = if s.search_open {
        Vec::new()
    } else {
        vec![
            IconButton::new(&icons::SEARCH)
                .label(t(l, "search"))
                .variant(IconButtonVariant::Ghost)
                .control_size(ControlSize::Large)
                .on_press(|s: &mut State| {
                    s.search_open = true;
                })
                .build(kit)
                .key("history-search-toggle"),
        ]
    };

    let top_bar = theme::top_app_bar(
        t(l, "history"),
        count_badge,
        trailing,
        safe_top,
        safe_left,
        safe_right,
        kit,
    );

    let mut page = col()
        .key("screen-history")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(top_bar);

    if s.search_open {
        let search_input = TextInput::new(&s.search_query)
            .placeholder(t(l, "search_placeholder"))
            .leading_icon(&icons::SEARCH)
            .width(None)
            .on_edit(|s: &mut State| &mut s.search_query)
            .on_change(|s: &mut State, _tx: &mut Tx| {
                if s.last_history_query.as_deref() != Some(s.search_query.text.trim()) {
                    s.reload_history();
                }
            })
            .build(kit)
            .key("history-search-input")
            .grow(1.0)
            .min_w(0.0);

        let bar = row()
            .w_full()
            .pl(16.0 + safe_left)
            .pr(12.0 + safe_right)
            .py(10.0)
            .gap(8.0)
            .center_y()
            .fill(kit.c.bg_base)
            .child(search_input)
            .child(
                IconButton::new(&icons::CLOSE)
                    .label(t(l, "clear_search"))
                    .variant(IconButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .on_press(|s: &mut State| {
                        if !s.search_query.text.is_empty() {
                            s.search_query = rune::TextEdit::new("");
                            s.reload_history();
                        } else {
                            s.search_open = false;
                        }
                    })
                    .build(kit)
                    .key("history-search-close"),
            );

        page = page.child(bar).child(Divider::horizontal().build(kit));
    }

    let body = if s.history_state == HistoryState::Loading && s.history.is_empty() {
        col()
            .w_full()
            .grow(1.0)
            .center()
            .child(Spinner::new().size(24.0).build(kit))
    } else if s.history.is_empty() {
        let is_searching = !s.search_query.text.trim().is_empty();
        if is_searching {
            theme::empty_state(
                &icons::SEARCH,
                t(l, "no_matches"),
                t(l, "no_matches_desc"),
                Some(
                    Button::new(t(l, "clear_search"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Large)
                        .on_press(|s: &mut State| {
                            s.search_query = rune::TextEdit::new("");
                            s.reload_history();
                        })
                        .build(kit),
                ),
                dark,
                kit,
            )
        } else {
            theme::empty_state(
                &icons::HISTORY,
                t(l, "no_sessions"),
                t(l, "no_sessions_desc"),
                None,
                dark,
                kit,
            )
        }
    } else {
        let reduced_motion = cx.is_reduced_motion();
        let list = col()
            .key("history-list")
            .w_full()
            .min_w(0.0)
            .pl(16.0 + safe_left)
            .pr(16.0 + safe_right)
            .pt(14.0)
            .pb(24.0)
            .gap(10.0)
            .growth(GrowthSpec::default())
            .virtual_rows(
                s.history.len(),
                76.0,
                |s: &State, i| {
                    let id = s.history.get(i).map(|sess| sess.id).unwrap_or(i as i64);
                    format!("sess-{id}").into()
                },
                move |s: &State, i| {
                    let Some(session) = s.history.get(i) else {
                        return rune::el();
                    };
                    let l = lang(s);
                    let kit = theme::kit(dark);
                    let id = session.id;
                    let title = if session.title.trim().is_empty() {
                        format!("Session #{id}")
                    } else {
                        session.title.clone()
                    };
                    let date_str = format_session_date(session.created_at_ms);
                    let dur_str = session
                        .ended_at_ms
                        .and_then(|end| end.checked_sub(session.created_at_ms))
                        .filter(|ms| *ms > 0)
                        .map(|ms| format_mmss((ms / 1000) as u64));
                    let meta = match dur_str {
                        Some(dur) => format!("{date_str} · {dur}"),
                        None => date_str,
                    };

                    let card = col()
                        .w_full()
                        .min_w(0.0)
                        .radius(16.0)
                        .fill(kit.c.layer_01)
                        .border(1.0, kit.c.border_muted)
                        .child(
                            ListRow::new(title.clone())
                                .key(format!("sess-row-{id}"))
                                .description(meta)
                                .trailing_accessory(theme::m3_pill_badge(
                                    session.model_id.clone(),
                                    false,
                                    dark,
                                    kit,
                                ))
                                .chevron()
                                .control_size(ControlSize::Large)
                                .on_press(move |s: &mut State| {
                                    s.open_session_detail(id);
                                })
                                .build(kit),
                        );

                    let del_title = title.clone();
                    let actions = SwipeActions::new()
                        .trailing(
                            SwipeAction::new("delete", t(l, "delete"))
                                .icon(&icons::TRASH)
                                .danger()
                                .on_trigger(move |s: &mut State| {
                                    s.confirm_dialog = Some(ConfirmAction::DeleteSession {
                                        id,
                                        title: del_title.clone(),
                                    });
                                }),
                        )
                        .trailing(
                            SwipeAction::new("export", t(l, "export"))
                                .icon(&icons::EXPORT)
                                .tone(SwipeActionTone::Accent)
                                .on_trigger(move |s: &mut State| {
                                    s.export_target = Some((id, title.clone()));
                                    let _ = s.export_sheet.open();
                                }),
                        );

                    SwipeRow::new(format!("sess-swipe-{id}"), id, &s.history_swipe, card)
                        .reduced_motion(reduced_motion)
                        .actions(actions)
                        .surface_fill(kit.c.page)
                        .bind(|s: &mut State| &mut s.history_swipe)
                        .build(kit)
                },
            );

        col()
            .key("history-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list)
    };

    page.child(body)
}

/// Pushed `NavigationPage` rendering the full detail view for an open transcript session.
pub fn session_detail_page(s: &State, id: i64, dark: bool, kit: &Kit) -> NavigationPage {
    let l = lang(s);

    let (title, body, trailing) =
        if let Some(open) = s.open_session.as_ref().filter(|o| o.session.id == id) {
            let session = &open.session;
            let segments = &open.segments;
            let title = if session.title.trim().is_empty() {
                format!("Session #{id}")
            } else {
                session.title.clone()
            };

            let mut trailing_controls = Vec::new();
            if !open.full_text.is_empty() {
                trailing_controls.push(
                    CopyButton::new(open.full_text.clone())
                        .label(t(l, "copy"))
                        .control_size(ControlSize::Regular)
                        .on_copy(|s: &mut State, _tx: &mut Tx| {
                            let l = lang(s);
                            s.push_toast(t(l, "copied"), None, false);
                        })
                        .build(kit)
                        .key("detail-copy"),
                );
            }
            let export_title = title.clone();
            trailing_controls.push(
                IconButton::new(&icons::EXPORT)
                    .label(t(l, "export"))
                    .variant(IconButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut State| {
                        s.export_target = Some((id, export_title.clone()));
                        let _ = s.export_sheet.open();
                    })
                    .build(kit)
                    .key("detail-export-btn"),
            );

            let date_str = format_session_date(session.created_at_ms);
            let dur_str = session
                .ended_at_ms
                .and_then(|end| end.checked_sub(session.created_at_ms))
                .filter(|ms| *ms > 0)
                .map(|ms| format_mmss((ms / 1000) as u64));

            let mut meta_badges = row()
                .w_full()
                .flex_wrap()
                .gap(6.0)
                .child(theme::m3_pill_badge(date_str, false, dark, kit))
                .child(theme::m3_pill_badge(
                    session.model_id.clone(),
                    false,
                    dark,
                    kit,
                ))
                .child(theme::m3_pill_badge(
                    format!("{} seg", segments.len()),
                    false,
                    dark,
                    kit,
                ));
            if let Some(dur) = dur_str {
                meta_badges = meta_badges.child(theme::m3_pill_badge(dur, true, dark, kit));
            }

            let del_title = title.clone();
            let meta_card = theme::m3_card(
                None,
                None,
                None,
                col().w_full().gap(12.0).child(meta_badges).child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(
                            theme::m3_tonal_button(
                                "hist-export",
                                t(l, "export"),
                                Some(&icons::EXPORT),
                                false,
                                {
                                    let export_title = title.clone();
                                    move |s: &mut State| {
                                        s.export_target = Some((id, export_title.clone()));
                                        let _ = s.export_sheet.open();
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
                                    s.confirm_dialog = Some(ConfirmAction::DeleteSession {
                                        id,
                                        title: del_title.clone(),
                                    });
                                })
                                .build(kit)
                                .key("detail-delete-btn"),
                        ),
                ),
                kit,
            );

            let mut content = col()
                .w_full()
                .min_w(0.0)
                .px(16.0)
                .pt(14.0)
                .pb(32.0)
                .gap(14.0)
                .child(meta_card);

            if segments.is_empty() {
                content = content.child(theme::empty_state(
                    &icons::CAPTIONS,
                    t(l, "segments_empty"),
                    "",
                    None,
                    dark,
                    kit,
                ));
            } else {
                let seg_rows = col()
                    .key("detail-segments")
                    .w_full()
                    .min_w(0.0)
                    .gap(14.0)
                    .growth(GrowthSpec::default())
                    .virtual_rows(
                        segments.len(),
                        88.0,
                        move |s: &State, i| {
                            let seg_id = s
                                .open_session
                                .as_ref()
                                .filter(|o| o.session.id == id)
                                .and_then(|o| o.segments.get(i))
                                .map(|seg| seg.id)
                                .unwrap_or(i as i64);
                            format!("seg-{seg_id}").into()
                        },
                        move |s: &State, i| {
                            let Some(seg) = s
                                .open_session
                                .as_ref()
                                .filter(|o| o.session.id == id)
                                .and_then(|o| o.segments.get(i))
                            else {
                                return rune::el();
                            };
                            build_segment_card(seg, theme::kit(dark))
                        },
                    );
                content = content.child(seg_rows);
            }

            let scroll = col()
                .key("detail-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(content);

            (title, scroll, trailing_controls)
        } else {
            let loading = col()
                .w_full()
                .grow(1.0)
                .center()
                .child(Spinner::new().size(24.0).build(kit));
            (t(l, "history").to_owned(), loading, Vec::new())
        };

    let mut page = NavigationPage::new(format!("detail-{id}"), title, body)
        .back_label(t(l, "back"))
        .background(kit.c.page);
    for act in trailing {
        page = page.trailing(act);
    }
    page
}

fn build_segment_card(seg: &santhra_transcript::TranscriptSegment, kit: &Kit) -> El {
    let mut seg_col = col()
        .w_full()
        .min_w(0.0)
        .padding(14.0)
        .gap(5.0)
        .radius(14.0)
        .fill(kit.c.layer_01)
        .border(1.0, kit.c.border_muted)
        .child(
            text(format_mmss(seg.start_ms / 1000))
                .font(TextStyle {
                    size: 11.0,
                    weight: 500.0,
                    ..kit.ty.mono
                })
                .color(kit.c.text_muted),
        )
        .child(
            text(seg.source_text.clone())
                .font(kit.ty.body)
                .color(kit.c.text_base)
                .wrap_anywhere(),
        );
    if let Some(tr) = &seg.translated_text
        && !tr.is_empty()
    {
        seg_col = seg_col.child(
            text(tr.clone())
                .font(kit.ty.ui)
                .color(kit.c.text_muted)
                .wrap_anywhere(),
        );
    }
    seg_col
}

/// Material 3 Modal Bottom Sheet for picking one of the 5 transcript export formats.
pub fn export_sheet(s: &State, cx: &Cx<State>, dark: bool, kit: &Kit, overlays: &mut Vec<El>) {
    let l = lang(s);
    let target_id = s.export_target.as_ref().map(|(id, _)| *id);
    let subtitle = s
        .export_target
        .as_ref()
        .map(|(_, title)| title.clone())
        .unwrap_or_else(|| t(l, "export_sheet_desc").to_owned());

    let formats: [(ExportFormat, &str, &str); 5] = [
        (ExportFormat::Txt, "TXT", t(l, "fmt_txt_desc")),
        (ExportFormat::Markdown, "MD", t(l, "fmt_md_desc")),
        (ExportFormat::Json, "JSON", t(l, "fmt_json_desc")),
        (ExportFormat::Srt, "SRT", t(l, "fmt_srt_desc")),
        (ExportFormat::Vtt, "VTT", t(l, "fmt_vtt_desc")),
    ];

    let mut list = col().w_full().gap(8.0);
    for (fmt, code, desc) in formats {
        let code_pill = row()
            .w(50.0)
            .h(26.0)
            .radius(8.0)
            .center()
            .fill(theme::tonal_container(dark))
            .child(
                text(code)
                    .font(TextStyle {
                        size: 11.5,
                        weight: 700.0,
                        ..kit.ty.mono
                    })
                    .color(theme::on_tonal_container(dark)),
            );

        let fmt_row = col()
            .w_full()
            .min_w(0.0)
            .radius(14.0)
            .fill(kit.c.layer_01)
            .border(1.0, kit.c.border_muted)
            .child(
                ListRow::new(desc.to_owned())
                    .key(format!("export-fmt-{}", fmt.extension()))
                    .leading(code_pill)
                    .trailing_accessory(icon(&icons::EXPORT, 16.0).color(kit.c.text_muted))
                    .control_size(ControlSize::Large)
                    .on_press(move |s: &mut State| {
                        if let Some(id) = target_id {
                            s.export_latest
                                .request((id, fmt), |(id, fmt)| core::export_session(id, fmt));
                        }
                        let _ = s.export_sheet.close();
                    })
                    .build(kit),
            );
        list = list.child(fmt_row);
    }

    Sheet::new("export-sheet", &s.export_sheet)
        .title(t(l, "export_sheet_title"))
        .description(subtitle)
        .grabber(true)
        .close_button(true)
        .outside_dismiss(true)
        .bind(|s: &mut State| &mut s.export_sheet)
        .child(list)
        .build(kit, cx, overlays);
}

#[allow(dead_code)]
pub fn route_is_detail(route: &Route) -> bool {
    matches!(route, Route::SessionDetail(_))
}
