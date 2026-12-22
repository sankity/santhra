use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rune::{
    El, FileDialogOptions, FileDialogResult, GrowthSpec, ScrollSpec, TextEdit, Tx, col, icon, row,
    spacer, text,
};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Callout, Checkbox, Combobox, ComboboxOption,
    ComboboxState, ControlSize, CopyButton, DescriptionList, Dialog, Divider, FindBar,
    FindBarAppearance, IconButton, IconButtonVariant, Kit, ListRow, Loader, Menu, MenuItem,
    Placement, ScrollBar, SegmentedControl, SplitAxis, SplitPane, TextArea, TextInput, Toast,
    ToastRegion, glyphs,
};
use santhra_models::speech_languages;
use santhra_transcript::{
    ExportFormat, SegmentStatus, SessionQuery, TranscriptSegment, TranscriptSession,
    TranslationStatus,
};

use crate::app::{Section, Shared, State, with_history};
use crate::theme::{self, icons};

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
    pub more_open: bool,
    pub find_open: bool,
    pub find_query: TextEdit,
    pub find_match_index: Option<usize>,
    pub selecting: bool,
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
            more_open: false,
            find_open: false,
            find_query: TextEdit::default(),
            find_match_index: None,
            selecting: false,
            notice: None,
            notice_id: 0,
            editing: None,
            selected: HashSet::new(),
            bookmarks: HashSet::new(),
            bookmarks_only: false,
            notes: TextEdit::default(),
            notes_open: false,
            split_ratio: 0.36,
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
    pub cached_txt: Mutex<Option<String>>,
}

impl OpenTranscript {
    pub fn plain_text(&self) -> String {
        let mut cache = self.cached_txt.lock().unwrap();
        if let Some(text) = cache.as_ref() {
            return text.clone();
        }
        let rendered = santhra_transcript::render(ExportFormat::Txt, &self.session, &self.segments);
        *cache = Some(rendered.clone());
        rendered
    }

    pub fn invalidate_text_cache(&self) {
        *self.cached_txt.lock().unwrap() = None;
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn ago(ms: i64) -> String {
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

fn segment_matches_query(seg: &TranscriptSegment, query_lower: &str) -> bool {
    seg.source_text.to_lowercase().contains(query_lower)
        || seg
            .translated_text
            .as_deref()
            .is_some_and(|tr| tr.to_lowercase().contains(query_lower))
}

fn matching<'a>(
    segments: &'a [TranscriptSegment],
    filter: Option<&str>,
) -> Vec<&'a TranscriptSegment> {
    segments
        .iter()
        .filter(|seg| filter.is_none_or(|q| segment_matches_query(seg, q)))
        .collect()
}

fn find_matches(open: &OpenTranscript, query: &str) -> Vec<i64> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    open.visible
        .iter()
        .filter(|seg| segment_matches_query(seg, &needle))
        .map(|seg| seg.id)
        .collect()
}

fn sync_find_reveal(s: &mut State) {
    let Some(open) = &mut s.history.open else {
        s.history.find_match_index = None;
        return;
    };
    let matches = find_matches(open, &s.history.find_query.text);
    if matches.is_empty() {
        s.history.find_match_index = None;
        return;
    }
    let idx = s
        .history
        .find_match_index
        .unwrap_or(0)
        .min(matches.len() - 1);
    s.history.find_match_index = Some(idx);
    open.reveal_key = Some(format!("seg-{}", matches[idx]));
}

fn step_find(s: &mut State, forward: bool) {
    let Some(open) = &mut s.history.open else {
        return;
    };
    let matches = find_matches(open, &s.history.find_query.text);
    if matches.is_empty() {
        s.history.find_match_index = None;
        return;
    }
    let len = matches.len();
    let next = match s.history.find_match_index {
        Some(cur) if forward => (cur + 1) % len,
        Some(cur) => (cur + len - 1) % len,
        None => 0,
    };
    s.history.find_match_index = Some(next);
    open.reveal_key = Some(format!("seg-{}", matches[next]));
}

pub fn toggle_find(s: &mut State, tx: &mut Tx) {
    if s.history.find_open {
        s.history.find_open = false;
        s.history.find_match_index = None;
    } else {
        s.history.find_open = true;
        s.history.find_query.focused = true;
        sync_find_reveal(s);
        tx.focus("history-find", false);
    }
    tx.instant();
}

pub fn open_session_from_sidebar(s: &mut State, id: i64) {
    s.section = Section::History;
    if s.history.sessions.is_empty() {
        refresh(s);
    }
    open_session(s, id);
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
            s.history.more_open = false;
            s.history.find_open = false;
            s.history.find_query = TextEdit::default();
            s.history.find_match_index = None;
            s.history.selecting = false;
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
                cached_txt: Mutex::new(None),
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
                open.invalidate_text_cache();
            }
            s.history.error = None;
            s.history.dirty = true;
            s.recent_dirty = true;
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
            s.recent_dirty = true;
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
        .filter(|seg| query.as_ref().is_none_or(|q| segment_matches_query(seg, q)))
        .filter(|seg| !bookmarks_only || bookmarks.contains(&seg.id))
        .cloned()
        .collect();
    sync_find_reveal(s);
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
    set_notice(s, format!("Copied {} segments", selected.len()));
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
                open.invalidate_text_cache();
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
                open.invalidate_text_cache();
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

pub fn history_body(s: &State, kit: &Kit, overlays: &mut Vec<El>, narrow: bool) -> El {
    let mut list_only = || {
        col()
            .key("history-body")
            .grow(1.0)
            .w_full()
            .max_w(920.0)
            .min_h(0.0)
            .px(20.0)
            .py(16.0)
            .gap(12.0)
            .child(list_view(s, kit, overlays))
    };
    let content = if narrow {
        if s.history.open.is_some() {
            transcript_body(s, kit, overlays, true)
        } else {
            list_only()
        }
    } else {
        let first = col()
            .key("history-list-pane")
            .w_full()
            .h_full()
            .min_w(0.0)
            .min_h(0.0)
            .px(16.0)
            .py(16.0)
            .child(list_view(s, kit, overlays));
        let second = if s.history.open.is_some() {
            transcript_body(s, kit, overlays, false)
        } else {
            col()
                .key("history-detail-empty")
                .w_full()
                .min_w(0.0)
                .grow(1.0)
                .gap(8.0)
                .center()
                .child(
                    text(crate::i18n::t!("select_transcript"))
                        .font(kit.ty.ui_medium)
                        .color(kit.c.text_base),
                )
                .child(
                    text(crate::i18n::t!("history_empty_hint"))
                        .font(kit.ty.small)
                        .color(kit.c.text_faint),
                )
        };
        SplitPane::new(SplitAxis::Horizontal, s.history.split_ratio, first, second)
            .min_sizes(272.0, 380.0)
            .on_change(|s: &mut State, ratio| s.history.split_ratio = ratio)
            .build(kit)
    };
    if let Some(notice) = &s.history.notice {
        overlays.push(
            ToastRegion::new()
                .toast(
                    Toast::new(
                        format!("history-notice-{}", s.history.notice_id),
                        crate::i18n::t!("nav_history"),
                    )
                    .description(notice.clone())
                    .on_close(|s: &mut State| clear_notice(s))
                    .build(kit),
                )
                .build(kit),
        );
    }
    content
}

pub fn history_inspector(s: &State, kit: &Kit) -> El {
    let Some(open) = &s.history.open else {
        return col()
            .key("history-inspector-empty")
            .w_full()
            .h_full()
            .padding(20.0)
            .center()
            .child(
                text(crate::i18n::t!("select_transcript"))
                    .font(kit.ty.small)
                    .color(kit.c.text_faint),
            );
    };

    let duration = open
        .session
        .ended_at_ms
        .unwrap_or(open.session.updated_at_ms)
        .saturating_sub(open.session.created_at_ms);

    let details = DescriptionList::new()
        .key("history-session-details")
        .dividers(true)
        .item(
            crate::i18n::t!("elapsed_label"),
            clock((duration / 1000).max(0) as u64 * 1000),
        )
        .item(
            crate::i18n::t!("segments_label"),
            open.segments.len().to_string(),
        )
        .item(
            crate::i18n::t!("language"),
            open.session.source_language.as_deref().unwrap_or("unknown"),
        )
        .item(
            crate::i18n::t!("model_label"),
            open.session.model_id.clone(),
        )
        .item(
            crate::i18n::t!("source_label"),
            open.session.source_id.clone(),
        )
        .build(kit);

    let body = col()
        .w_full()
        .min_w(0.0)
        .padding(16.0)
        .gap(16.0)
        .child(
            text(crate::i18n::t!("session_details"))
                .font(kit.ty.ui_medium)
                .color(kit.c.text_base),
        )
        .child(details)
        .child(Divider::horizontal().build(kit))
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .center_y()
                .justify_between()
                .child(
                    text(crate::i18n::t!("session_notes"))
                        .font(kit.ty.small_medium)
                        .color(kit.c.text_muted),
                )
                .child(
                    Button::new(crate::i18n::t!("save"))
                        .control_size(ControlSize::Small)
                        .on_press(save_notes)
                        .build(kit),
                ),
        )
        .child(
            TextArea::new(&s.history.notes)
                .label(crate::i18n::t!("session_notes"))
                .placeholder(crate::i18n::t!("notes_placeholder"))
                .width(None)
                .rows(6)
                .on_edit(|s: &mut State| &mut s.history.notes)
                .build(kit),
        );

    col()
        .key("history-inspector")
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(body)
        .scroll_bar(kit)
}

fn list_view(s: &State, kit: &Kit, overlays: &mut Vec<El>) -> El {
    let mut search_builder = TextInput::new(&s.history.query)
        .placeholder("Search transcripts")
        .leading_icon(&glyphs::SEARCH)
        .width(None)
        .on_edit(|s: &mut State| &mut s.history.query)
        .on_change(|s: &mut State, tx: &mut Tx| {
            s.history.dirty = true;
            tx.instant();
        });
    if !s.history.query.text.is_empty() {
        search_builder = search_builder.clear_button();
    }
    let search = search_builder.build(kit);

    let range = SegmentedControl::new(
        &["All", "1d", "7d", "1m"],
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
    .fill()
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

    let mut content = col()
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(search)
        .child(range)
        .child(language);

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
        return content.child(
            col()
                .w_full()
                .py(24.0)
                .gap(4.0)
                .items_center()
                .child(
                    text(crate::i18n::t!("history_empty_title"))
                        .font(kit.ty.ui_medium)
                        .color(kit.c.text_base),
                )
                .child(
                    text(crate::i18n::t!("history_empty_hint"))
                        .font(kit.ty.small)
                        .color(kit.c.text_faint),
                ),
        );
    }

    let open_key = s
        .history
        .open
        .as_ref()
        .map(|open| format!("session-{}", open.session.id));
    let rows = col()
        .key("history-session-list")
        .w_full()
        .gap(2.0)
        .pt(4.0)
        .growth(GrowthSpec::default())
        .virtual_rows(
            s.history.sessions.len(),
            56.0,
            |s: &State, i| format!("session-{}", s.history.sessions[i].id).into(),
            |s: &State, i| {
                let session = &s.history.sessions[i];
                let id = session.id;
                let active = s
                    .history
                    .open
                    .as_ref()
                    .is_some_and(|open| open.session.id == id);
                let title = if session.title.trim().is_empty() {
                    crate::i18n::t!("untitled_session").to_owned()
                } else {
                    session.title.clone()
                };
                let mut meta = vec![ago(session.updated_at_ms)];
                if let Some(language) = &session.source_language {
                    meta.push(language.clone());
                }
                let dark = Shared::get().dark.load(Ordering::Relaxed);
                let kit = theme::kit(dark);
                ListRow::new(title)
                    .key(format!("session-{id}"))
                    .description(meta.join(" · "))
                    .selected(active)
                    .on_press(move |s: &mut State| open_session(s, id))
                    .build(kit)
            },
        )
        .reveal_selected(true)
        .virtual_selected_row(open_key.as_deref());
    let viewport = col()
        .key("history-session-viewport")
        .grow(1.0)
        .w_full()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .clip_fade(0.0, 8.0, 0.0, 12.0)
        .child(rows)
        .scroll_bar(kit);
    content.grow(1.0).min_h(0.0).child(viewport)
}

fn transcript_body(s: &State, kit: &Kit, overlays: &mut Vec<El>, narrow: bool) -> El {
    let open = s.history.open.as_ref().expect("history transcript is open");
    let title = if open.session.title.trim().is_empty() {
        crate::i18n::t!("untitled_session").to_owned()
    } else {
        open.session.title.clone()
    };
    let duration = open
        .session
        .ended_at_ms
        .unwrap_or(open.session.updated_at_ms)
        .saturating_sub(open.session.created_at_ms);
    let seg_count = crate::i18n::tf!("segments_count", &[("count", &open.segments.len())]);
    let meta = format!(
        "{}  ·  {}  ·  {}  ·  {}",
        ago(open.session.created_at_ms),
        open.session.source_language.as_deref().unwrap_or("unknown"),
        clock((duration / 1000).max(0) as u64 * 1000),
        seg_count,
    );

    let full_text = open.plain_text();
    let copy_all_btn = CopyButton::new(full_text)
        .bind(&s.copy_transcript_state, |s: &mut State| {
            &mut s.copy_transcript_state
        })
        .show_label(!narrow)
        .label(crate::i18n::t!("copy_all"))
        .copied_label(crate::i18n::t!("copied"))
        .help(crate::i18n::t!("copy_all"))
        .build(kit);

    let export_trigger = Button::new(crate::i18n::t!("export"))
        .icon(&icons::EXPORT_SHARE)
        .variant(ButtonVariant::Ghost)
        .expanded(s.history.export_open)
        .on_press(|s: &mut State| {
            s.history.export_open = !s.history.export_open;
            s.history.more_open = false;
        })
        .build(kit);
    let export_menu = Menu::new("history-export-menu")
        .label(crate::i18n::t!("export"))
        .trigger(export_trigger)
        .placement(Placement::BottomEnd)
        .open(s.history.export_open)
        .on_close(|s: &mut State| s.history.export_open = false)
        .item(
            MenuItem::new("TXT")
                .on_select_tx(|s: &mut State, tx: &mut Tx| begin_export(s, "TXT", tx)),
        )
        .item(
            MenuItem::new("Markdown")
                .on_select_tx(|s: &mut State, tx: &mut Tx| begin_export(s, "Markdown", tx)),
        )
        .item(
            MenuItem::new("JSON")
                .on_select_tx(|s: &mut State, tx: &mut Tx| begin_export(s, "JSON", tx)),
        )
        .item(
            MenuItem::new("SRT")
                .on_select_tx(|s: &mut State, tx: &mut Tx| begin_export(s, "SRT", tx)),
        )
        .item(
            MenuItem::new("WebVTT")
                .on_select_tx(|s: &mut State, tx: &mut Tx| begin_export(s, "WebVTT", tx)),
        )
        .build(kit, overlays);

    let more_trigger = IconButton::new(&icons::MORE_HORIZONTAL)
        .variant(IconButtonVariant::GhostMuted)
        .expanded(s.history.more_open)
        .label(crate::i18n::t!("more_actions"))
        .help(crate::i18n::t!("more_actions"))
        .on_press(|s: &mut State| {
            s.history.more_open = !s.history.more_open;
            s.history.export_open = false;
        })
        .build(kit);

    let more_menu = Menu::new("history-more-menu")
        .label(crate::i18n::t!("more_actions"))
        .trigger(more_trigger)
        .placement(Placement::BottomEnd)
        .open(s.history.more_open)
        .on_close(|s: &mut State| s.history.more_open = false)
        .item(
            MenuItem::new(crate::i18n::t!("find_in_transcript"))
                .icon(&glyphs::SEARCH)
                .shortcut("Ctrl+F")
                .on_select_tx(|s: &mut State, tx: &mut Tx| {
                    s.history.more_open = false;
                    toggle_find(s, tx);
                }),
        )
        .item(
            MenuItem::new(crate::i18n::t!("bookmarks_only"))
                .icon(&glyphs::STAR)
                .checked(s.history.bookmarks_only)
                .on_select(|s: &mut State| {
                    s.history.bookmarks_only = !s.history.bookmarks_only;
                    apply_filter(s);
                }),
        )
        .item(
            MenuItem::new(crate::i18n::t!("select_segments"))
                .checked(s.history.selecting)
                .on_select(|s: &mut State| {
                    s.history.selecting = !s.history.selecting;
                    if !s.history.selecting {
                        s.history.selected.clear();
                    }
                    s.history.more_open = false;
                }),
        )
        .item(
            MenuItem::new(crate::i18n::t!("session_notes"))
                .icon(&icons::NOTES)
                .on_select(|s: &mut State| {
                    s.history.more_open = false;
                    s.history.notes_open = true;
                }),
        )
        .item(
            MenuItem::new(crate::i18n::t!("rename"))
                .icon(&glyphs::CURSOR_TEXT)
                .on_select(|s: &mut State| {
                    s.history.more_open = false;
                    if let Some(open) = &mut s.history.open {
                        open.renaming = true;
                        open.rename = TextEdit::new(open.session.title.clone());
                    }
                }),
        )
        .separator()
        .item(
            MenuItem::new(crate::i18n::t!("delete"))
                .icon(&icons::TRASH)
                .danger(true)
                .on_select(|s: &mut State| {
                    s.history.more_open = false;
                    if let Some(open) = &mut s.history.open {
                        open.confirm_delete = true;
                    }
                }),
        )
        .build(kit, overlays);

    let title_block = if open.renaming {
        let rename = TextInput::new(&open.rename)
            .placeholder("Session title")
            .width(Some(260.0))
            .on_edit(|s: &mut State| &mut s.history.open.as_mut().expect("open").rename)
            .on_submit(|s: &mut State, _| save_rename(s))
            .build(kit);
        row()
            .gap(8.0)
            .center_y()
            .child(rename)
            .child(
                Button::new(crate::i18n::t!("save"))
                    .variant(ButtonVariant::Contrast)
                    .on_press(save_rename)
                    .build(kit),
            )
            .child(
                Button::new(crate::i18n::t!("cancel"))
                    .variant(ButtonVariant::Ghost)
                    .on_press(|s: &mut State| {
                        if let Some(open) = &mut s.history.open {
                            open.renaming = false;
                        }
                    })
                    .build(kit),
            )
    } else {
        let mut lead = row().gap(8.0).center_y().grow(1.0).min_w(0.0);
        if narrow {
            lead = lead.child(
                IconButton::new(&glyphs::CHEVRON_LEFT)
                    .variant(IconButtonVariant::GhostMuted)
                    .label(crate::i18n::t!("back"))
                    .on_press(|s: &mut State| s.history.open = None)
                    .build(kit),
            );
        }
        lead.child(
            text(title)
                .font(kit.ty.body_medium)
                .color(kit.c.text_base)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
    };

    let header_bar = col()
        .w_full()
        .min_w(0.0)
        .px(if narrow { 16.0 } else { 24.0 })
        .pt(16.0)
        .pb(12.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .child(title_block)
                .child(more_menu),
        )
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .child(
                    text(meta)
                        .font(kit.ty.small)
                        .color(kit.c.text_muted)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .truncate(),
                )
                .children(s.history.bookmarks_only.then(|| {
                    Badge::new(crate::i18n::t!("bookmarks_only"))
                        .variant(BadgeVariant::Accent)
                        .build(kit)
                }))
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(copy_all_btn)
                        .child(export_menu),
                ),
        );

    let mut page = col()
        .key("history-transcript")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(header_bar)
        .child(Divider::horizontal().build(kit));

    if s.history.find_open {
        let matches = find_matches(open, &s.history.find_query.text);
        let find_bar = FindBar::new(&s.history.find_query)
            .appearance(FindBarAppearance::Inline)
            .placeholder(crate::i18n::t!("find_placeholder"))
            .matches(s.history.find_match_index, matches.len())
            .on_edit(|s: &mut State| &mut s.history.find_query)
            .on_change(|s: &mut State, _| sync_find_reveal(s))
            .on_step(|s: &mut State, forward, _| step_find(s, forward))
            .on_close(|s: &mut State, _| {
                s.history.find_open = false;
                s.history.find_match_index = None;
            })
            .build(kit)
            .key("history-find");
        page = page.child(find_bar);
    }

    if s.history.selecting || !s.history.selected.is_empty() {
        let all_selected = !open.visible.is_empty()
            && open
                .visible
                .iter()
                .all(|seg| s.history.selected.contains(&seg.id));
        let bulk_bar = row()
            .w_full()
            .px(if narrow { 16.0 } else { 24.0 })
            .py(8.0)
            .gap(8.0)
            .center_y()
            .fill(kit.c.layer_01)
            .child(
                Checkbox::new(all_selected)
                    .label(crate::i18n::t!("select_all"))
                    .on_toggle(|s: &mut State| toggle_select_all(s))
                    .build(kit),
            )
            .child(
                Badge::new(format!("{} selected", s.history.selected.len()))
                    .variant(BadgeVariant::Accent)
                    .build(kit),
            )
            .child(spacer())
            .child(
                Button::new(crate::i18n::t!("copy_selected"))
                    .control_size(ControlSize::Small)
                    .disabled(s.history.selected.is_empty())
                    .on_press(copy_selected)
                    .build(kit),
            )
            .child(
                Button::new(crate::i18n::t!("bookmark_selected"))
                    .control_size(ControlSize::Small)
                    .disabled(s.history.selected.is_empty())
                    .on_press(bookmark_selected)
                    .build(kit),
            )
            .child(
                Button::new(crate::i18n::t!("done"))
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| {
                        s.history.selecting = false;
                        s.history.selected.clear();
                    })
                    .build(kit),
            );
        page = page.child(bulk_bar).child(Divider::horizontal().build(kit));
    }

    if s.history.editing.is_some() {
        let edit_bar = row()
            .w_full()
            .px(if narrow { 16.0 } else { 24.0 })
            .py(8.0)
            .gap(8.0)
            .center_y()
            .fill(kit.c.layer_01)
            .child(
                text("Editing segment")
                    .font(kit.ty.small_medium)
                    .color(kit.c.text_muted),
            )
            .child(spacer())
            .child(
                Button::new(crate::i18n::t!("cancel"))
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| s.history.editing = None)
                    .build(kit),
            )
            .child(
                Button::new(crate::i18n::t!("save"))
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Small)
                    .on_press(save_edit)
                    .build(kit),
            );
        page = page.child(edit_bar).child(Divider::horizontal().build(kit));
    }

    if let Some(error) = &s.history.error {
        page = page.child(
            col().px(24.0).pt(12.0).child(
                Callout::danger()
                    .title("History unavailable")
                    .description(error.clone())
                    .role("alert")
                    .build(kit),
            ),
        );
    }
    if let Some(filter) = &open.filter {
        let matches = matching(&open.segments, Some(filter.as_str())).len();
        page = page.child(
            row()
                .px(24.0)
                .pt(10.0)
                .gap(8.0)
                .center_y()
                .child(
                    Badge::new(format!("{matches} matches"))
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
            Button::new(crate::i18n::t!("delete"))
                .variant(ButtonVariant::Danger)
                .on_press(delete_session)
                .build(kit),
        )
        .build(kit, overlays);

    Dialog::new("session-notes", crate::i18n::t!("session_notes"))
        .open(s.history.notes_open)
        .on_close(|s: &mut State| s.history.notes_open = false)
        .fit()
        .child(
            TextArea::new(&s.history.notes)
                .placeholder(crate::i18n::t!("notes_placeholder"))
                .rows(6)
                .on_edit(|s: &mut State| &mut s.history.notes)
                .build(kit),
        )
        .child(
            Button::new(crate::i18n::t!("save"))
                .variant(ButtonVariant::Contrast)
                .on_press(save_notes)
                .build(kit),
        )
        .build(kit, overlays);

    let show_checkboxes = s.history.selecting || !s.history.selected.is_empty();
    let pad_x = if narrow { 16.0 } else { 24.0 };
    let find_needle: Arc<str> = if s.history.find_open {
        Arc::from(s.history.find_query.text.trim().to_lowercase())
    } else {
        Arc::from("")
    };
    let rows = col()
        .key("history-segments")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            open.visible.len(),
            60.0,
            |s: &State, i| {
                format!(
                    "seg-{}",
                    s.history.open.as_ref().expect("open").visible[i].id
                )
                .into()
            },
            move |s: &State, i| {
                let open = s.history.open.as_ref().expect("open");
                let seg = &open.visible[i];
                let id = seg.id;
                let selected = s.history.selected.contains(&id);
                let bookmarked = s.history.bookmarks.contains(&id);
                let editing = s
                    .history
                    .editing
                    .as_ref()
                    .is_some_and(|(edit_id, _)| *edit_id == id);
                let is_find_match =
                    !find_needle.is_empty() && segment_matches_query(seg, &find_needle);
                let dark = Shared::get().dark.load(Ordering::Relaxed);
                let kit = theme::kit(dark);

                let stamp = text(clock(seg.start_ms))
                    .font(kit.ty.mono)
                    .color(kit.c.text_faint)
                    .min_w(44.0)
                    .pt(2.0);
                let star = if bookmarked {
                    IconButton::from_el(
                        icon(&glyphs::STAR_FILLED, 13.0).color(theme::warn_accent(dark)),
                    )
                    .variant(IconButtonVariant::Ghost)
                    .control_size(ControlSize::Regular)
                    .label("Remove bookmark")
                    .on_press(move |s: &mut State| toggle_bookmark(s, id))
                    .build(kit)
                } else {
                    IconButton::new(&glyphs::STAR)
                        .variant(IconButtonVariant::GhostMuted)
                        .control_size(ControlSize::Regular)
                        .label("Bookmark")
                        .on_press(move |s: &mut State| toggle_bookmark(s, id))
                        .build(kit)
                };
                let edit_button = IconButton::new(&icons::PENCIL)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Regular)
                    .label("Edit segment text")
                    .on_press(move |s: &mut State| {
                        if let Some(text) = s
                            .history
                            .open
                            .as_ref()
                            .and_then(|o| o.visible.iter().find(|seg| seg.id == id))
                            .map(|seg| seg.source_text.clone())
                        {
                            s.history.editing = Some((id, TextEdit::new(text)));
                        }
                    })
                    .build(kit);
                let copy_button = IconButton::new(&glyphs::COPY)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Regular)
                    .label("Copy segment text")
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        if let Some(text) = s
                            .history
                            .open
                            .as_ref()
                            .and_then(|o| o.visible.iter().find(|seg| seg.id == id))
                            .map(|seg| {
                                match seg
                                    .translated_text
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|t| !t.is_empty())
                                {
                                    Some(translated) => {
                                        format!("{}\n{translated}", seg.source_text)
                                    }
                                    None => seg.source_text.clone(),
                                }
                            })
                        {
                            tx.copy(text);
                        }
                    })
                    .build(kit);

                let editor = if editing {
                    col()
                        .key(format!("editor-{id}"))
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
                                .build(kit),
                        )
                } else if let Some(translated) = seg
                    .translated_text
                    .as_deref()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                {
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(4.0)
                        .child(
                            text(seg.source_text.clone())
                                .wrap_anywhere()
                                .font(kit.ty.body)
                                .color(kit.c.text_base),
                        )
                        .child(
                            text(translated.to_owned())
                                .wrap_anywhere()
                                .font(kit.ty.body)
                                .color(kit.c.text_muted)
                                .key(format!("hist-tr-{id}")),
                        )
                } else {
                    text(seg.source_text.clone())
                        .wrap_anywhere()
                        .shrink()
                        .grow(1.0)
                        .min_w(0.0)
                        .font(kit.ty.body)
                        .color(kit.c.text_base)
                };

                let mut seg_row = row()
                    .key(id.to_string())
                    .w_full()
                    .px(pad_x)
                    .py(10.0)
                    .gap(12.0)
                    .items_start();

                if is_find_match {
                    seg_row = seg_row.fill(theme::brand_accent(dark).alpha(0.12));
                } else if bookmarked {
                    seg_row = seg_row.fill(theme::warn_accent(dark).alpha(0.08));
                }

                if show_checkboxes {
                    let checkbox = Checkbox::new(selected)
                        .label("Select segment")
                        .hide_label()
                        .on_toggle(move |s: &mut State| toggle_selection(s, id))
                        .build(kit);
                    seg_row = seg_row.child(checkbox);
                }

                seg_row.child(stamp).child(editor).child(
                    row()
                        .gap(2.0)
                        .center_y()
                        .child(copy_button)
                        .child(star)
                        .child(edit_button),
                )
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
            .clip_fade(0.0, 12.0, 0.0, 16.0)
            .child(rows)
            .scroll_bar(kit),
    )
}

/// Seeds a demo session and transcript for headless visual inspection (`--scene history-open`).
pub fn seed_demo_transcript(s: &mut State) {
    let now = now_ms();
    let session = TranscriptSession {
        id: 42,
        title: "Product Design Sync — Q4 Roadmap".into(),
        created_at_ms: now - 3_600_000,
        updated_at_ms: now - 3_200_000,
        ended_at_ms: Some(now - 3_200_000),
        source_language: Some("english".into()),
        target_language: None,
        model_id: "zipformer-en-20m".into(),
        source_id: "Default sink".into(),
        notes: "Action items:\n- Finalize minimalist desktop shell\n- Verify light & dark contrast ratios".into(),
    };
    let other = TranscriptSession {
        id: 41,
        title: "Podcast — Local Speech Recognition on Linux".into(),
        created_at_ms: now - 86_400_000,
        updated_at_ms: now - 86_000_000,
        ended_at_ms: Some(now - 86_000_000),
        source_language: Some("english".into()),
        target_language: Some("id".into()),
        model_id: "zipformer-multilingual-2025-02-10".into(),
        source_id: "Firefox — YouTube".into(),
        notes: String::new(),
    };
    let segments = vec![
        TranscriptSegment {
            id: 101,
            session_id: 42,
            source_text: "Let's start by reviewing the offline caption latency numbers from our latest PipeWire benchmark.".into(),
            translated_text: None,
            source_language: Some("english".into()),
            target_language: None,
            start_ms: 4_000,
            end_ms: Some(9_200),
            speaker_id: None,
            status: SegmentStatus::Final,
            confidence: None,
            translation_status: TranslationStatus::NotRequested,
            updated_at_ms: now - 3_500_000,
            revision: 1,
        },
        TranscriptSegment {
            id: 102,
            session_id: 42,
            source_text: "Zipformer English runs around thirty milliseconds real-time factor with roughly one hundred megabytes of resident memory.".into(),
            translated_text: None,
            source_language: Some("english".into()),
            target_language: None,
            start_ms: 11_000,
            end_ms: Some(18_500),
            speaker_id: None,
            status: SegmentStatus::Final,
            confidence: None,
            translation_status: TranslationStatus::NotRequested,
            updated_at_ms: now - 3_480_000,
            revision: 1,
        },
        TranscriptSegment {
            id: 103,
            session_id: 42,
            source_text: "For the desktop interface we should keep the reading stage spacious and move secondary actions into menus and a collapsible inspector.".into(),
            translated_text: None,
            source_language: Some("english".into()),
            target_language: None,
            start_ms: 21_000,
            end_ms: Some(29_400),
            speaker_id: None,
            status: SegmentStatus::Final,
            confidence: None,
            translation_status: TranslationStatus::NotRequested,
            updated_at_ms: now - 3_460_000,
            revision: 1,
        },
    ];
    s.section = Section::History;
    s.recent_sessions = vec![session.clone(), other.clone()];
    s.recent_dirty = false;
    s.history.dirty = false;
    s.history.sessions = vec![session.clone(), other];
    s.history.bookmarks.clear();
    s.history.bookmarks.insert(102);
    s.history.notes = TextEdit::new(session.notes.clone());
    s.history.open = Some(OpenTranscript {
        session,
        visible: segments.clone(),
        segments,
        filter: None,
        show_all: true,
        reveal_key: None,
        rename: TextEdit::new(String::new()),
        renaming: false,
        confirm_delete: false,
        cached_txt: Mutex::new(None),
    });
    s.inspector_pane.set_open(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_transcript_caches_and_invalidates_plain_text() {
        let session = TranscriptSession {
            id: 1,
            title: "Original".into(),
            created_at_ms: 0,
            updated_at_ms: 1000,
            ended_at_ms: Some(1000),
            source_language: Some("english".into()),
            target_language: None,
            model_id: "m".into(),
            source_id: "s".into(),
            notes: String::new(),
        };
        let seg = TranscriptSegment {
            id: 10,
            session_id: 1,
            source_text: "hello world".into(),
            translated_text: None,
            source_language: Some("english".into()),
            target_language: None,
            start_ms: 0,
            end_ms: Some(1000),
            speaker_id: None,
            status: SegmentStatus::Final,
            confidence: None,
            translation_status: TranslationStatus::NotRequested,
            updated_at_ms: 1000,
            revision: 1,
        };
        let mut open = OpenTranscript {
            session,
            visible: vec![seg.clone()],
            segments: vec![seg],
            filter: None,
            show_all: true,
            reveal_key: None,
            rename: TextEdit::new(String::new()),
            renaming: false,
            confirm_delete: false,
            cached_txt: Mutex::new(None),
        };

        let first = open.plain_text();
        assert!(first.contains("hello world"));

        // Mutating without invalidating returns cached copy.
        open.segments[0].source_text = "updated line".into();
        assert_eq!(open.plain_text(), first);

        // Invalidating refreshes rendered plain text.
        open.invalidate_text_cache();
        let refreshed = open.plain_text();
        assert!(refreshed.contains("updated line"));
        assert!(!refreshed.contains("hello world"));
    }

    #[test]
    fn segment_matches_query_checks_source_and_translated_text() {
        let seg = TranscriptSegment {
            id: 1,
            session_id: 1,
            source_text: "Good morning".into(),
            translated_text: Some("Selamat pagi".into()),
            source_language: Some("en".into()),
            target_language: Some("id".into()),
            start_ms: 0,
            end_ms: Some(1000),
            speaker_id: None,
            status: SegmentStatus::Final,
            confidence: None,
            translation_status: TranslationStatus::Completed,
            updated_at_ms: 1000,
            revision: 1,
        };
        assert!(segment_matches_query(&seg, "morning"));
        assert!(segment_matches_query(&seg, "selamat"));
        assert!(!segment_matches_query(&seg, "malam"));
    }
}
