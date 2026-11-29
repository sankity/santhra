use std::time::{SystemTime, UNIX_EPOCH};

use rune::{Cursor, El, GrowthSpec, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Combobox, ComboboxOption, ComboboxState, Dialog,
    Kit, ScrollBar, SegmentedControl, TextInput, glyphs,
};
use santhra_models::speech_languages;
use santhra_storage::SessionQuery;
use transcript_core::{TranscriptSegment, TranscriptSession};

use crate::app::{Shared, State, with_history};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DateRange {
    #[default]
    All,
    Day,
    Week,
    Month,
}

#[derive(Default)]
pub struct HistoryState {
    pub query: TextEdit,
    pub language: Option<String>,
    pub language_combo: ComboboxState,
    pub range: DateRange,
    pub sessions: Vec<TranscriptSession>,
    pub dirty: bool,
    pub error: Option<String>,
    pub open: Option<OpenTranscript>,
}

pub struct OpenTranscript {
    pub session: TranscriptSession,
    pub segments: Vec<TranscriptSegment>,
    pub visible: Vec<TranscriptSegment>,
    pub filter: Option<String>,
    pub show_all: bool,
    pub rename: TextEdit,
    pub renaming: bool,
    pub confirm_delete: bool,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn ago(ms: i64) -> String {
    let seconds = (now_ms() - ms).max(0) / 1000;
    if seconds < 60 {
        "just now".into()
    } else if seconds < 3600 {
        format!("{} min ago", seconds / 60)
    } else if seconds < 86_400 {
        format!("{} h ago", seconds / 3600)
    } else if seconds < 2_592_000 {
        format!("{} d ago", seconds / 86_400)
    } else {
        format!("{} mo ago", seconds / 2_592_000)
    }
}

fn clock(ms: u64) -> String {
    format!("{:02}:{:02}", ms / 60_000, (ms / 1000) % 60)
}

fn matching<'a>(
    segments: &'a [TranscriptSegment],
    filter: Option<&str>,
) -> Vec<&'a TranscriptSegment> {
    segments
        .iter()
        .filter(|seg| filter.is_none_or(|q| seg.source_text.to_lowercase().contains(q)))
        .collect()
}

pub fn refresh(s: &mut State) {
    let search = s.history.query.text.trim().to_owned();
    let language = s.history.language.clone();
    let from_ms = match s.history.range {
        DateRange::All => None,
        DateRange::Day => Some(now_ms() - 86_400_000),
        DateRange::Week => Some(now_ms() - 7 * 86_400_000),
        DateRange::Month => Some(now_ms() - 30 * 86_400_000),
    };
    let result = with_history(|db| {
        db.find_sessions(&SessionQuery {
            search: (!search.is_empty()).then_some(search),
            language,
            from_ms,
            to_ms: None,
            limit: 200,
        })
    });
    match result {
        Ok(sessions) => {
            s.history.sessions = sessions;
            s.history.error = None;
        }
        Err(err) => s.history.error = Some(format!("{err:#}")),
    }
    s.history.dirty = false;
}

fn open_session(s: &mut State, id: i64) {
    let result = with_history(|db| Ok((db.session(id)?, db.segments(id)?)));
    match result {
        Ok((Some(session), segments)) => {
            let query = s.history.query.text.trim().to_owned();
            let filter = (!query.is_empty()).then(|| query.to_lowercase());
            let visible = matching(&segments, filter.as_deref())
                .into_iter()
                .cloned()
                .collect();
            s.history.open = Some(OpenTranscript {
                session,
                segments,
                visible,
                filter,
                show_all: false,
                rename: TextEdit::new(String::new()),
                renaming: false,
                confirm_delete: false,
            });
        }
        Ok((None, _)) => {
            s.history.dirty = true;
            s.history.error = Some("That transcript no longer exists".into());
        }
        Err(err) => s.history.error = Some(format!("{err:#}")),
    }
}

fn save_rename(s: &mut State) {
    let Some(open) = &s.history.open else { return };
    let title = open.rename.text.trim().to_owned();
    if title.is_empty() {
        return;
    }
    let id = open.session.id;
    match with_history(|db| db.rename_session(id, &title)) {
        Ok(()) => {
            if let Some(open) = &mut s.history.open {
                open.session.title = title;
                open.renaming = false;
            }
            s.history.error = None;
            s.history.dirty = true;
        }
        Err(err) => s.history.error = Some(format!("{err:#}")),
    }
}

fn delete_session(s: &mut State) {
    let Some(open) = &s.history.open else { return };
    let id = open.session.id;
    match with_history(|db| db.delete_session(id)) {
        Ok(()) => {
            s.history.open = None;
            s.history.error = None;
            s.history.dirty = true;
        }
        Err(err) => s.history.error = Some(format!("{err:#}")),
    }
}

fn show_all(s: &mut State) {
    if let Some(open) = &mut s.history.open {
        open.show_all = true;
        open.visible = open.segments.clone();
    }
}

pub fn history_body(s: &State, kit: &Kit, overlays: &mut Vec<El>, _narrow: bool) -> El {
    if s.history.open.is_some() {
        transcript_body(s, kit, overlays)
    } else {
        col()
            .key("history-body")
            .grow(1.0)
            .w_full()
            .min_h(0.0)
            .px(24.0)
            .pb(24.0)
            .gap(16.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list_view(s, kit, overlays))
            .scroll_bar(kit)
    }
}

fn list_view(s: &State, kit: &Kit, overlays: &mut Vec<El>) -> El {
    let search = TextInput::new(&s.history.query)
        .placeholder("Search titles and transcripts")
        .leading_icon(&glyphs::SEARCH)
        .clear_button()
        .width(Some(320.0))
        .on_edit(|s: &mut State| &mut s.history.query)
        .on_change(|s: &mut State, tx: &mut Tx| {
            s.history.dirty = true;
            tx.instant();
        })
        .build(kit);

    let range = SegmentedControl::new(
        &["All time", "24 hours", "7 days", "30 days"],
        Some(match s.history.range {
            DateRange::All => 0,
            DateRange::Day => 1,
            DateRange::Week => 2,
            DateRange::Month => 3,
        }),
    )
    .label("Time range")
    .fit()
    .on_pick(|s: &mut State, index, tx: &mut Tx| {
        s.history.range = match index {
            1 => DateRange::Day,
            2 => DateRange::Week,
            3 => DateRange::Month,
            _ => DateRange::All,
        };
        s.history.dirty = true;
        tx.instant();
    })
    .build(kit);

    let mut language_options = vec![ComboboxOption::new("all", "All languages")];
    language_options.extend(
        speech_languages()
            .iter()
            .map(|lang| ComboboxOption::new(lang.id, lang.label)),
    );
    let language = Combobox::new(
        "history-language",
        &s.history.language_combo,
        &language_options,
        |s: &mut State| &mut s.history.language_combo,
    )
    .label("Language")
    .current(Some(s.history.language.as_deref().unwrap_or("all")))
    .on_choose(|s: &mut State, id, tx| {
        s.history.language = if id == "all" {
            None
        } else {
            Some(id.to_owned())
        };
        s.history.dirty = true;
        tx.instant();
    })
    .build(kit, overlays);

    let mut content = col().w_full().gap(14.0).child(
        row()
            .gap(12.0)
            .center_y()
            .flex_wrap()
            .child(search)
            .child(range)
            .child(language),
    );

    if let Some(error) = &s.history.error {
        content = content.child(
            text(format!("History unavailable: {error}"))
                .font(kit.ty.small)
                .color(kit.c.danger.fg),
        );
    }
    if s.history.sessions.is_empty() && s.history.error.is_none() {
        return content
            .child(
                text("No transcripts yet.")
                    .font(kit.ty.body)
                    .color(kit.c.text_muted),
            )
            .child(
                text("Start a session to record one.")
                    .font(kit.ty.small)
                    .color(kit.c.text_faint),
            );
    }

    for session in &s.history.sessions {
        let id = session.id;
        let title = if session.title.trim().is_empty() {
            "Untitled session".to_owned()
        } else {
            session.title.clone()
        };
        let mut meta = vec![ago(session.updated_at_ms)];
        if let Some(language) = &session.source_language {
            meta.push(language.clone());
        }
        meta.push(session.model_id.clone());
        content = content.child(
            el().key(format!("session-{}", id))
                .w_full()
                .fill(kit.c.layer_01)
                .radius(8.0)
                .border(1.0, kit.c.border_muted)
                .px(14.0)
                .py(12.0)
                .gap(4.0)
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut State| open_session(s, id))
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(title)
                                .font(kit.ty.body_medium)
                                .color(kit.c.text_base)
                                .truncate(),
                        )
                        .child(
                            Badge::new(ago(session.updated_at_ms))
                                .variant(BadgeVariant::Neutral)
                                .build(kit),
                        ),
                )
                .child(
                    text(meta.join("  ·  "))
                        .font(kit.ty.small)
                        .color(kit.c.text_muted)
                        .truncate(),
                ),
        );
    }
    content
}

fn transcript_body(s: &State, kit: &Kit, overlays: &mut Vec<El>) -> El {
    let open = s.history.open.as_ref().expect("history transcript is open");
    let title = if open.session.title.trim().is_empty() {
        "Untitled session".to_owned()
    } else {
        open.session.title.clone()
    };
    let duration = open
        .session
        .ended_at_ms
        .unwrap_or(open.session.updated_at_ms)
        .saturating_sub(open.session.created_at_ms);
    let meta = format!(
        "{}  ·  {}  ·  {}",
        ago(open.session.created_at_ms),
        open.session.source_language.as_deref().unwrap_or("unknown"),
        clock((duration / 1000).max(0) as u64),
    );

    let mut header = col().w_full().gap(6.0).child(
        row().gap(8.0).center_y().flex_wrap().child(
            Button::new("Back")
                .on_press(|s: &mut State| s.history.open = None)
                .build(kit),
        ),
    );
    header = if open.renaming {
        let rename = TextInput::new(&open.rename)
            .placeholder("Session title")
            .width(Some(280.0))
            .on_edit(|s: &mut State| &mut s.history.open.as_mut().expect("open").rename)
            .on_submit(|s: &mut State, _| save_rename(s))
            .build(kit);
        header.child(
            row()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(rename)
                .child(Button::new("Save").on_press(save_rename).build(kit)),
        )
    } else {
        header.child(
            row()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(text(title).font(kit.ty.body_medium).color(kit.c.text_base))
                .child(
                    Button::new("Rename")
                        .on_press(|s: &mut State| {
                            if let Some(open) = &mut s.history.open {
                                open.renaming = true;
                                open.rename = TextEdit::new(open.session.title.clone());
                            }
                        })
                        .build(kit),
                )
                .child(
                    Button::new("Delete")
                        .variant(ButtonVariant::Danger)
                        .on_press(|s: &mut State| {
                            if let Some(open) = &mut s.history.open {
                                open.confirm_delete = true;
                            }
                        })
                        .build(kit),
                ),
        )
    };
    header = header.child(
        text(meta)
            .font(kit.ty.small)
            .color(kit.c.text_muted)
            .truncate(),
    );

    let mut page = col()
        .key("history-transcript")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(24.0)
        .pb(24.0)
        .gap(12.0)
        .child(header);

    if let Some(error) = &s.history.error {
        page = page.child(
            text(format!("History unavailable: {error}"))
                .font(kit.ty.small)
                .color(kit.c.danger.fg),
        );
    }
    if let Some(filter) = &open.filter
        && !open.show_all
    {
        page = page.child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    Badge::new(format!("{} matches", open.visible.len()))
                        .variant(BadgeVariant::Accent)
                        .build(kit),
                )
                .child(
                    Button::new("Show all")
                        .on_press(|s: &mut State| show_all(s))
                        .build(kit),
                )
                .child(
                    text(format!("for \"{filter}\""))
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                ),
        );
    }

    Dialog::new("delete-transcript", "Delete transcript?")
        .description("This deletes the transcript and all its segments. It can't be undone.")
        .open(open.confirm_delete)
        .on_close(|s: &mut State| {
            if let Some(open) = &mut s.history.open {
                open.confirm_delete = false;
            }
        })
        .fit()
        .child(
            Button::new("Delete")
                .variant(ButtonVariant::Danger)
                .on_press(delete_session)
                .build(kit),
        )
        .build(kit, overlays);

    let rows = col()
        .key("history-segments")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            open.visible.len(),
            48.0,
            |s: &State, i| {
                format!(
                    "seg-{}",
                    s.history.open.as_ref().expect("open").visible[i].id
                )
                .into()
            },
            |s: &State, i| {
                let seg = &s.history.open.as_ref().expect("open").visible[i];
                let kit = Kit::neutral(true);
                row()
                    .key(seg.id.to_string())
                    .w_full()
                    .gap(12.0)
                    .items_start()
                    .child(
                        text(clock(seg.start_ms))
                            .font(kit.ty.small)
                            .color(kit.c.text_faint)
                            .min_w(48.0),
                    )
                    .child(
                        text(seg.source_text.clone())
                            .wrap()
                            .font(Shared::get().caption_style(false))
                            .color(kit.c.text_base),
                    )
            },
        );

    page.child(
        col()
            .key("history-segment-viewport")
            .grow(1.0)
            .w_full()
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(rows)
            .scroll_bar(kit),
    )
}
