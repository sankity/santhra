use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use rune::{
    El, FileDialogOptions, FileDialogResult, GrowthSpec, ScrollSpec, TextEdit, Tx, col, el, row,
    text,
};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Callout, Checkbox, Combobox, ComboboxOption,
    ComboboxState, Dialog, IconButton, Kit, ListRow, Loader, ScrollBar, SegmentedControl, Select,
    SplitAxis, SplitPane, Switch, TextArea, TextInput, Toast, ToastRegion, glyphs,
};
use santhra_models::speech_languages;
use santhra_transcript::ExportFormat;
use santhra_transcript::SessionQuery;
use santhra_transcript::{TranscriptSegment, TranscriptSession};

use crate::app::{Shared, State, with_history};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DateRange {
    #[default]
    All,
    Day,
    Week,
    Month,
}

pub fn date_range_name(range: DateRange) -> &'static str {
    match range {
        DateRange::All => "all",
        DateRange::Day => "day",
        DateRange::Week => "week",
        DateRange::Month => "month",
    }
}

pub fn date_range_from_name(name: Option<&str>) -> DateRange {
    match name {
        Some("day") => DateRange::Day,
        Some("week") => DateRange::Week,
        Some("month") => DateRange::Month,
        _ => DateRange::All,
    }
}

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
    pub notice_id: u64,
    pub editing: Option<(i64, TextEdit)>,
    pub selected: HashSet<i64>,
    pub bookmarks: HashSet<i64>,
    pub bookmarks_only: bool,
    pub notes: TextEdit,
    pub notes_open: bool,
    pub split_ratio: f32,
    pub open: Option<OpenTranscript>,
}

impl Default for HistoryState {
    fn default() -> Self {
        Self {
            query: TextEdit::default(),
            language: None,
            language_combo: ComboboxState::default(),
            range: DateRange::default(),
            sessions: Vec::new(),
            dirty: false,
            error: None,
            export_open: false,
            notice: None,
            notice_id: 0,
            editing: None,
            selected: HashSet::new(),
            bookmarks: HashSet::new(),
            bookmarks_only: false,
            notes: TextEdit::default(),
            notes_open: false,
            split_ratio: 0.32,
            open: None,
        }
    }
}

pub struct OpenTranscript {
    pub session: TranscriptSession,
    pub segments: Vec<TranscriptSegment>,
    pub visible: Vec<TranscriptSegment>,
    pub filter: Option<String>,
    pub show_all: bool,
    pub reveal_key: Option<String>,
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

fn set_notice(s: &mut State, message: impl Into<String>) {
    s.history.notice = Some(message.into());
    s.history.notice_id += 1;
}

fn clear_notice(s: &mut State) {
    s.history.notice = None;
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
            let reveal_key = matching(&segments, filter.as_deref())
                .first()
                .map(|seg| format!("seg-{}", seg.id));
            let show_all = filter.is_some();
            let visible = segments.clone();
            clear_notice(s);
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
                show_all,
                reveal_key,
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
        Err(err) => set_notice(s, format!("{err:#}")),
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
        Err(err) => set_notice(s, format!("{err:#}")),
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
        set_notice(s, "No segments selected");
        return;
    }
    tx.copy(santhra_transcript::render(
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
            set_notice(s, format!("{err:#}"));
            return;
        }
    }
    refresh_bookmarks(s);
    apply_filter(s);
    set_notice(s, "Bookmarks added");
}

fn save_edit(s: &mut State) {
    let Some((id, edit)) = &s.history.editing else {
        return;
    };
    let id = *id;
    let text = edit.text.trim().to_owned();
    if text.is_empty() {
        set_notice(s, "Segment text cannot be empty");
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
            set_notice(s, "Segment updated");
            apply_filter(s);
        }
        Err(err) => set_notice(s, format!("{err:#}")),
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
            set_notice(s, "Notes saved");
        }
        Err(err) => set_notice(s, format!("{err:#}")),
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
                .map(|open| santhra_transcript::render(format, &open.session, &open.segments));
            match rendered {
                Some(text) => match std::fs::write(&path, text) {
                    Ok(()) => set_notice(s, format!("Saved to {}", path.display())),
                    Err(err) => set_notice(s, format!("Could not save: {err}")),
                },
                None => set_notice(s, "Transcript is no longer open"),
            }
        }
        Ok(None) => {}
        Err(err) => set_notice(s, err.to_string()),
    }
}

fn copy_all(s: &mut State, tx: &mut Tx) {
    if let Some(open) = &s.history.open {
        tx.copy(santhra_transcript::render(
            ExportFormat::Txt,
            &open.session,
            &open.segments,
        ));
    }
}

pub fn history_body(s: &State, kit: &Kit, overlays: &mut Vec<El>, narrow: bool) -> El {
    let mut list_only = || {
        col()
            .key("history-body")
            .grow(1.0)
            .w_full()
            .max_w(920.0)
            .min_h(0.0)
            .px(24.0)
            .pb(24.0)
            .gap(16.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list_view(s, kit, overlays))
            .scroll_bar(kit)
    };
    let content = if narrow {
        if s.history.open.is_some() {
            transcript_body(s, kit, overlays)
        } else {
            list_only()
        }
    } else {
        let first = col()
            .key("history-list-pane")
            .w_full()
            .min_w(0.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list_view(s, kit, overlays))
            .scroll_bar(kit);
        let second = if s.history.open.is_some() {
            transcript_body(s, kit, overlays)
        } else {
            col()
                .key("history-detail-empty")
                .w_full()
                .min_w(0.0)
                .grow(1.0)
                .center()
                .child(
                    text(crate::i18n::t!("select_transcript"))
                        .font(kit.ty.ui_medium)
                        .color(kit.c.text_base),
                )
        };
        SplitPane::new(SplitAxis::Horizontal, s.history.split_ratio, first, second)
            .min_sizes(220.0, 360.0)
            .on_change(|s: &mut State, ratio| s.history.split_ratio = ratio)
            .build(kit)
    };
    if let Some(notice) = &s.history.notice {
        overlays.push(
            ToastRegion::new()
                .toast(
                    Toast::new(format!("history-notice-{}", s.history.notice_id), "History")
                        .description(notice.clone())
                        .on_close(|s: &mut State| clear_notice(s))
                        .build(kit),
                )
                .build(kit),
        );
    }
    content
}

fn list_view(s: &State, kit: &Kit, overlays: &mut Vec<El>) -> El {
    let search = TextInput::new(&s.history.query)
        .placeholder("Search titles and text")
        .leading_icon(&glyphs::SEARCH)
        .clear_button()
        .width(None)
        .on_edit(|s: &mut State| &mut s.history.query)
        .on_change(|s: &mut State, tx: &mut Tx| {
            s.history.dirty = true;
            tx.instant();
        })
        .build(kit);

    let range = SegmentedControl::new(
        &["All", "24h", "7d", "30d"],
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
    .modal_wheel_outside(true)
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

    let mut content = col().w_full().gap(16.0).child(search).child(
        row()
            .gap(12.0)
            .center_y()
            .flex_wrap()
            .child(range)
            .child(language),
    );

    if let Some(error) = &s.history.error {
        content = content.child(
            Callout::danger()
                .title("History unavailable")
                .description(error.clone())
                .role("alert")
                .build(kit),
        );
    }
    if s.history.dirty {
        content = content.child(
            row()
                .gap(8.0)
                .center_y()
                .child(Loader::new().size(14.0).color(kit.c.text_muted).build(kit))
                .child(
                    text(crate::i18n::t!("history_loading"))
                        .font(kit.ty.small)
                        .color(kit.c.text_muted),
                ),
        );
    }
    if s.history.sessions.is_empty() && s.history.error.is_none() && !s.history.dirty {
        return content
            .child(
                text(crate::i18n::t!("history_empty_title"))
                    .font(kit.ty.ui_medium)
                    .color(kit.c.text_base),
            )
            .child(
                text(crate::i18n::t!("history_empty_hint"))
                    .font(kit.ty.small)
                    .color(kit.c.text_faint),
            );
    }

    for session in &s.history.sessions {
        let id = session.id;
        let active = s
            .history
            .open
            .as_ref()
            .is_some_and(|open| open.session.id == id);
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
        let mut row = ListRow::new(title)
            .key(format!("session-{}", id))
            .description(meta.join("  ·  "))
            .selected(active)
            .on_press(move |s: &mut State| open_session(s, id));
        if active {
            row =
                row.trailing_accessory(Badge::new("Open").variant(BadgeVariant::Accent).build(kit));
        }
        content = content.child(row.build(kit));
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
    let edit_actions = if s.history.editing.is_some() {
        row()
            .gap(8.0)
            .center_y()
            .child(Button::new("Save").on_press(save_edit).build(kit))
            .child(
                Button::new("Cancel")
                    .on_press(|s: &mut State| s.history.editing = None)
                    .build(kit),
            )
    } else {
        el()
    };

    let mut header = col().w_full().gap(8.0).child(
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
                .child(text(title).font(kit.ty.ui_medium).color(kit.c.text_base))
                .child(
                    Select::new(
                        "export-format",
                        &["TXT", "Markdown", "JSON", "SRT", "WebVTT"],
                    )
                    .label("Export format")
                    .modal_wheel_outside(true)
                    .placeholder("Export")
                    .open(s.history.export_open)
                    .width(110.0)
                    .on_toggle(|s: &mut State| {
                        s.history.export_open = !s.history.export_open;
                    })
                    .on_choose(|s: &mut State, label, tx| begin_export(s, label, tx))
                    .build(kit, overlays),
                )
                .child(Button::new("Copy all").on_press(copy_all).build(kit))
                .child(
                    Checkbox::new(all_selected)
                        .label("Select all")
                        .on_toggle(|s: &mut State| toggle_select_all(s))
                        .build(kit),
                )
                .child(
                    Button::new("Copy selected")
                        .on_press(copy_selected)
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
                .child(edit_actions)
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
            Callout::danger()
                .title("History unavailable")
                .description(error.clone())
                .role("alert")
                .build(kit),
        );
    }
    if let Some(filter) = &open.filter {
        let matches = matching(&open.segments, Some(filter.as_str())).len();
        page = page.child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    Badge::new(format!("{matches} matches · showing all"))
                        .variant(BadgeVariant::Accent)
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
            64.0,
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
                let checkbox = Checkbox::new(selected)
                    .label("Select segment")
                    .hide_label()
                    .on_toggle(move |s: &mut State| toggle_selection(s, id))
                    .build(&kit);
                let stamp = text(clock(seg.start_ms))
                    .font(kit.ty.small)
                    .color(kit.c.text_faint)
                    .min_w(48.0);
                let star_icon = if bookmarked {
                    &glyphs::STAR_FILLED
                } else {
                    &glyphs::STAR
                };
                let star = IconButton::new(star_icon)
                    .label(if bookmarked {
                        "Remove bookmark"
                    } else {
                        "Bookmark"
                    })
                    .on_press(move |s: &mut State| toggle_bookmark(s, id))
                    .build(&kit);
                let edit_text = seg.source_text.clone();
                let edit_button = IconButton::new(&glyphs::CURSOR_TEXT)
                    .label("Edit segment text")
                    .on_press(move |s: &mut State| {
                        s.history.editing = Some((id, TextEdit::new(edit_text.clone())));
                    })
                    .build(&kit);
                let editor = if editing {
                    col()
                        .key(format!("editor-{}", id))
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(
                            TextArea::new(&s.history.editing.as_ref().expect("editing").1)
                                .label("Segment text")
                                .placeholder("Segment text")
                                .width(None)
                                .rows(2)
                                .auto_grow(2, 6)
                                .max_height(140.0)
                                .plain()
                                .on_edit(|s: &mut State| {
                                    &mut s.history.editing.as_mut().expect("editing").1
                                })
                                .build(&kit)
                                .font(Shared::get().caption_style(false)),
                        )
                } else {
                    text(seg.source_text.clone())
                        .wrap_anywhere()
                        .shrink()
                        .grow(1.0)
                        .min_w(0.0)
                        .color(kit.c.text_base)
                };
                row()
                    .key(id.to_string())
                    .w_full()
                    .gap(12.0)
                    .items_start()
                    .child(checkbox)
                    .child(stamp)
                    .child(editor)
                    .child({
                        let copy_text = seg.source_text.clone();
                        IconButton::new(&glyphs::COPY)
                            .label("Copy segment text")
                            .on_press(move |_: &mut State, tx: &mut Tx| {
                                tx.copy(copy_text.clone());
                            })
                            .build(&kit)
                    })
                    .child(star)
                    .child(edit_button)
            },
        )
        .reveal_selected(true)
        .virtual_selected_row(open.reveal_key.as_deref());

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
