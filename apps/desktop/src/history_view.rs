use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use rune::{
    Cursor, El, FileDialogOptions, FileDialogResult, GrowthSpec, ScrollSpec, TextEdit, Tx, col, el,
    row, text,
};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Checkbox, Combobox, ComboboxOption, ComboboxState,
    Dialog, IconButton, Kit, ScrollBar, SegmentedControl, Select, Switch, TextArea, TextInput,
    glyphs,
};
use santhra_models::speech_languages;
use santhra_storage::SessionQuery;
use transcript_core::{TranscriptSegment, TranscriptSession};
use transcript_export::ExportFormat;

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
    pub export_open: bool,
    pub notice: Option<String>,
    pub editing: Option<(i64, TextEdit)>,
    pub selected: HashSet<i64>,
    pub bookmarks: HashSet<i64>,
    pub bookmarks_only: bool,
    pub notes: TextEdit,
    pub notes_open: bool,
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
    let result = with_history(|db| Ok((db.session(id)?, db.segments(id)?, db.bookmarks(id)?)));
    match result {
        Ok((Some(session), segments, bookmarks)) => {
            let query = s.history.query.text.trim().to_owned();
            let filter = (!query.is_empty()).then(|| query.to_lowercase());
            let visible = matching(&segments, filter.as_deref())
                .into_iter()
                .cloned()
                .collect();
            s.history.notice = None;
            s.history.export_open = false;
            s.history.editing = None;
            s.history.selected.clear();
            s.history.bookmarks = bookmarks.into_iter().map(|b| b.segment_id).collect();
            s.history.bookmarks_only = false;
            s.history.notes = TextEdit::new(session.notes.clone());
            s.history.notes_open = false;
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
        Ok((None, _, _)) => {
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
    }
    apply_filter(s);
}

fn apply_filter(s: &mut State) {
    let bookmarks = s.history.bookmarks.clone();
    let bookmarks_only = s.history.bookmarks_only;
    let Some(open) = &mut s.history.open else {
        return;
    };
    let query = match (&open.filter, open.show_all) {
        (Some(q), false) => Some(q.clone()),
        _ => None,
    };
    open.visible = open
        .segments
        .iter()
        .filter(|seg| {
            query
                .as_ref()
                .is_none_or(|q| seg.source_text.to_lowercase().contains(q))
        })
        .filter(|seg| !bookmarks_only || bookmarks.contains(&seg.id))
        .cloned()
        .collect();
}

fn refresh_bookmarks(s: &mut State) {
    let Some(session_id) = s.history.open.as_ref().map(|open| open.session.id) else {
        return;
    };
    match with_history(|db| db.bookmarks(session_id)) {
        Ok(items) => {
            s.history.bookmarks = items.into_iter().map(|b| b.segment_id).collect();
        }
        Err(err) => s.history.notice = Some(format!("{err:#}")),
    }
}

fn toggle_bookmark(s: &mut State, segment_id: i64) {
    let Some(session_id) = s.history.open.as_ref().map(|open| open.session.id) else {
        return;
    };
    let result = if s.history.bookmarks.contains(&segment_id) {
        with_history(|db| db.remove_bookmark(session_id, segment_id))
    } else {
        with_history(|db| db.add_bookmark(session_id, segment_id))
    };
    match result {
        Ok(()) => {
            refresh_bookmarks(s);
            apply_filter(s);
        }
        Err(err) => s.history.notice = Some(format!("{err:#}")),
    }
}

fn toggle_selection(s: &mut State, segment_id: i64) {
    if !s.history.selected.remove(&segment_id) {
        s.history.selected.insert(segment_id);
    }
}

fn toggle_select_all(s: &mut State) {
    let Some(open) = &s.history.open else { return };
    let all = !open.visible.is_empty()
        && open
            .visible
            .iter()
            .all(|seg| s.history.selected.contains(&seg.id));
    if all {
        s.history.selected.clear();
    } else {
        for seg in &open.visible {
            s.history.selected.insert(seg.id);
        }
    }
}

fn copy_selected(s: &mut State, tx: &mut Tx) {
    let Some(open) = &s.history.open else { return };
    let selected: Vec<TranscriptSegment> = open
        .segments
        .iter()
        .filter(|seg| s.history.selected.contains(&seg.id))
        .cloned()
        .collect();
    if selected.is_empty() {
        s.history.notice = Some("No segments selected".into());
        return;
    }
    tx.copy(transcript_export::render(
        ExportFormat::Txt,
        &open.session,
        &selected,
    ));
}

fn bookmark_selected(s: &mut State) {
    let ids: Vec<i64> = s.history.selected.iter().copied().collect();
    let Some(session_id) = s.history.open.as_ref().map(|open| open.session.id) else {
        return;
    };
    for id in ids {
        if let Err(err) = with_history(|db| db.add_bookmark(session_id, id)) {
            s.history.notice = Some(format!("{err:#}"));
            return;
        }
    }
    refresh_bookmarks(s);
    apply_filter(s);
    s.history.notice = Some("Bookmarks added".into());
}

fn save_edit(s: &mut State) {
    let Some((id, edit)) = &s.history.editing else {
        return;
    };
    let id = *id;
    let text = edit.text.trim().to_owned();
    if text.is_empty() {
        s.history.notice = Some("Segment text cannot be empty".into());
        return;
    }
    let update = text.clone();
    match with_history(|db| db.update_segment_text(id, &update)) {
        Ok(()) => {
            if let Some(open) = &mut s.history.open
                && let Some(seg) = open.segments.iter_mut().find(|seg| seg.id == id)
            {
                seg.source_text = text;
                seg.revision += 1;
            }
            s.history.editing = None;
            s.history.notice = Some("Segment updated".into());
            apply_filter(s);
        }
        Err(err) => s.history.notice = Some(format!("{err:#}")),
    }
}

fn save_notes(s: &mut State) {
    let Some(session_id) = s.history.open.as_ref().map(|open| open.session.id) else {
        return;
    };
    let notes = s.history.notes.text.clone();
    match with_history(|db| db.set_session_notes(session_id, &notes)) {
        Ok(()) => {
            if let Some(open) = &mut s.history.open {
                open.session.notes = notes;
            }
            s.history.notes_open = false;
            s.history.notice = Some("Notes saved".into());
        }
        Err(err) => s.history.notice = Some(format!("{err:#}")),
    }
}

fn slug(title: &str) -> String {
    title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_ascii_lowercase()
}

fn begin_export(s: &mut State, label: &str, tx: &mut Tx) {
    let Some(format) = ExportFormat::parse(label) else {
        return;
    };
    let Some(open) = s.history.open.as_ref() else {
        return;
    };
    s.history.export_open = false;
    let name = slug(&open.session.title);
    let name = if name.is_empty() { "transcript" } else { &name };
    tx.save_file(
        FileDialogOptions {
            title: "Export transcript".into(),
            file_name: Some(format!(
                "{}-{}.{}",
                name,
                open.session.id,
                format.extension()
            )),
            ..FileDialogOptions::default()
        }
        .filter("Transcript", &[format.extension()]),
        move |s: &mut State, result: FileDialogResult, _| save_export(s, result, format),
    );
}

fn save_export(s: &mut State, result: FileDialogResult, format: ExportFormat) {
    match result {
        Ok(Some(path)) => {
            let rendered = s
                .history
                .open
                .as_ref()
                .map(|open| transcript_export::render(format, &open.session, &open.segments));
            match rendered {
                Some(text) => match std::fs::write(&path, text) {
                    Ok(()) => s.history.notice = Some(format!("Saved to {}", path.display())),
                    Err(err) => s.history.notice = Some(format!("Could not save: {err}")),
                },
                None => s.history.notice = Some("Transcript is no longer open".into()),
            }
        }
        Ok(None) => {}
        Err(err) => s.history.notice = Some(err.to_string()),
    }
}

fn copy_all(s: &mut State, tx: &mut Tx) {
    if let Some(open) = &s.history.open {
        tx.copy(transcript_export::render(
            ExportFormat::Txt,
            &open.session,
            &open.segments,
        ));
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
    let all_selected = !open.visible.is_empty()
        && open
            .visible
            .iter()
            .all(|seg| s.history.selected.contains(&seg.id));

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
                    Select::new(
                        "export-format",
                        &["TXT", "Markdown", "JSON", "SRT", "WebVTT"],
                    )
                    .label("Export format")
                    .placeholder("Export")
                    .open(s.history.export_open)
                    .width(110.0)
                    .on_toggle(|s: &mut State| {
                        s.history.export_open = !s.history.export_open;
                    })
                    .on_choose(|s: &mut State, label, tx| begin_export(s, label, tx))
                    .build(kit, overlays),
                )
                .child(Button::new("Copy all").on_press_tx(copy_all).build(kit))
                .child(
                    Checkbox::new(all_selected)
                        .label("Select all")
                        .on_toggle(|s: &mut State| toggle_select_all(s))
                        .build(kit),
                )
                .child(
                    Button::new("Copy selected")
                        .on_press_tx(copy_selected)
                        .build(kit),
                )
                .child(
                    Button::new("Bookmark selected")
                        .on_press(bookmark_selected)
                        .build(kit),
                )
                .child(
                    Switch::new(s.history.bookmarks_only)
                        .label("Bookmarks only")
                        .on_toggle(|s: &mut State| {
                            s.history.bookmarks_only = !s.history.bookmarks_only;
                            apply_filter(s);
                        })
                        .build(kit),
                )
                .child(
                    Button::new("Notes")
                        .on_press(|s: &mut State| {
                            s.history.notes_open = true;
                        })
                        .build(kit),
                )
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
    if !s.history.selected.is_empty() {
        header = header.child(
            Badge::new(format!("{} selected", s.history.selected.len()))
                .variant(BadgeVariant::Accent)
                .build(kit),
        );
    }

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
    if let Some(notice) = &s.history.notice {
        page = page.child(
            text(notice)
                .font(kit.ty.small)
                .color(if notice.starts_with("Saved") {
                    kit.c.success.fg
                } else {
                    kit.c.danger.fg
                }),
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

    Dialog::new("session-notes", "Session notes")
        .open(s.history.notes_open)
        .on_close(|s: &mut State| s.history.notes_open = false)
        .fit()
        .child(
            TextArea::new(&s.history.notes)
                .placeholder("Notes for this session")
                .rows(6)
                .on_edit(|s: &mut State| &mut s.history.notes)
                .build(kit),
        )
        .child(Button::new("Save").on_press(save_notes).build(kit))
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
                let id = seg.id;
                let selected = s.history.selected.contains(&id);
                let bookmarked = s.history.bookmarks.contains(&id);
                let editing = s
                    .history
                    .editing
                    .as_ref()
                    .is_some_and(|(edit_id, _)| *edit_id == id);
                let kit = Kit::neutral(true);
                let mut body = row()
                    .key(id.to_string())
                    .w_full()
                    .gap(12.0)
                    .items_start()
                    .child(
                        Checkbox::new(selected)
                            .label("Select segment")
                            .hide_label()
                            .on_toggle(move |s: &mut State| toggle_selection(s, id))
                            .build(&kit),
                    )
                    .child(
                        text(clock(seg.start_ms))
                            .font(kit.ty.small)
                            .color(kit.c.text_faint)
                            .min_w(48.0),
                    );
                body = if editing {
                    let input = TextInput::new(&s.history.editing.as_ref().expect("editing").1)
                        .placeholder("Segment text")
                        .on_edit(|s: &mut State| {
                            &mut s.history.editing.as_mut().expect("editing").1
                        })
                        .on_submit(|s: &mut State, _| save_edit(s))
                        .build(&kit)
                        .grow(1.0);
                    body.child(
                        row()
                            .gap(8.0)
                            .center_y()
                            .flex_wrap()
                            .child(input)
                            .child(Button::new("Save").on_press(save_edit).build(&kit))
                            .child(
                                Button::new("Cancel")
                                    .on_press(|s: &mut State| {
                                        s.history.editing = None;
                                    })
                                    .build(&kit),
                            ),
                    )
                } else {
                    body.child(
                        text(seg.source_text.clone())
                            .wrap()
                            .font(Shared::get().caption_style(false))
                            .color(kit.c.text_base),
                    )
                    .child({
                        let copy_text = seg.source_text.clone();
                        IconButton::new(&glyphs::COPY)
                            .on_press_tx(move |_: &mut State, tx: &mut Tx| {
                                tx.copy(copy_text.clone());
                            })
                            .build(&kit)
                    })
                };
                body.child({
                    let star = if bookmarked {
                        &glyphs::STAR_FILLED
                    } else {
                        &glyphs::STAR
                    };
                    IconButton::new(star)
                        .on_press(move |s: &mut State| toggle_bookmark(s, id))
                        .build(&kit)
                })
                .child({
                    let edit_text = seg.source_text.clone();
                    IconButton::new(&glyphs::CURSOR_TEXT)
                        .on_press(move |s: &mut State| {
                            s.history.editing = Some((id, TextEdit::new(edit_text.clone())));
                        })
                        .build(&kit)
                })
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
