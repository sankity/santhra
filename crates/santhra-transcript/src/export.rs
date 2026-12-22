use crate::domain::{TranscriptSegment, TranscriptSession};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Txt,
    Markdown,
    Json,
    Srt,
    Vtt,
}

impl ExportFormat {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "txt" | "text" => Some(Self::Txt),
            "md" | "markdown" => Some(Self::Markdown),
            "json" => Some(Self::Json),
            "srt" => Some(Self::Srt),
            "vtt" | "webvtt" => Some(Self::Vtt),
            _ => None,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Txt => "txt",
            Self::Markdown => "md",
            Self::Json => "json",
            Self::Srt => "srt",
            Self::Vtt => "vtt",
        }
    }
}

#[derive(Serialize)]
struct Export<'a> {
    session: &'a TranscriptSession,
    segments: &'a [TranscriptSegment],
}

pub fn render(
    format: ExportFormat,
    session: &TranscriptSession,
    segments: &[TranscriptSegment],
) -> String {
    match format {
        ExportFormat::Txt => render_txt(segments),
        ExportFormat::Markdown => render_markdown(session, segments),
        ExportFormat::Json => serde_json::to_string_pretty(&Export { session, segments })
            .unwrap_or_else(|_| String::from("{}")),
        ExportFormat::Srt => render_srt(segments),
        ExportFormat::Vtt => render_vtt(segments),
    }
}

fn clock(ms: u64) -> String {
    format!("{:02}:{:02}", ms / 60_000, (ms / 1_000) % 60)
}

fn stamp(ms: u64, separator: char) -> String {
    format!(
        "{:02}:{:02}:{:02}{}{:03}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1_000) % 60,
        separator,
        ms % 1_000
    )
}

fn end_ms(segment: &TranscriptSegment, next: Option<&TranscriptSegment>) -> u64 {
    let end = segment
        .end_ms
        .or_else(|| next.map(|segment| segment.start_ms))
        .unwrap_or_else(|| segment.start_ms.saturating_add(1));
    end.max(segment.start_ms.saturating_add(1))
}

fn trimmed_translation(segment: &TranscriptSegment) -> Option<&str> {
    segment
        .translated_text
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn render_txt(segments: &[TranscriptSegment]) -> String {
    let mut out = String::new();
    for segment in segments {
        out.push_str(&format!(
            "[{}] {}\n",
            clock(segment.start_ms),
            segment.source_text
        ));
        if let Some(tr) = trimmed_translation(segment) {
            out.push_str(&format!("        {tr}\n"));
        }
    }
    out
}

fn render_markdown(session: &TranscriptSession, segments: &[TranscriptSegment]) -> String {
    let duration = session
        .ended_at_ms
        .unwrap_or(session.updated_at_ms)
        .saturating_sub(session.created_at_ms)
        .max(0) as u64;
    let target_line = session
        .target_language
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|tgt| format!("- Target language: {tgt}\n"))
        .unwrap_or_default();
    let mut out = format!(
        "# {}\n\n- Recorded: {} ms since epoch\n- Language: {}\n{}- Model: {}\n- Duration: {}\n\n",
        session.title,
        session.created_at_ms,
        session.source_language.as_deref().unwrap_or("unknown"),
        target_line,
        session.model_id,
        clock(duration / 1_000),
    );
    for segment in segments {
        out.push_str(&format!(
            "## [{}] {}\n\n",
            clock(segment.start_ms),
            segment.source_text
        ));
        if let Some(tr) = trimmed_translation(segment) {
            out.push_str(&format!("> {tr}\n\n"));
        }
    }
    out
}

fn render_srt(segments: &[TranscriptSegment]) -> String {
    let mut out = String::new();
    for (index, segment) in segments.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}",
            index + 1,
            stamp(segment.start_ms, ','),
            stamp(end_ms(segment, segments.get(index + 1)), ','),
            segment.source_text,
        ));
        if let Some(tr) = trimmed_translation(segment) {
            out.push('\n');
            out.push_str(tr);
        }
        out.push_str("\n\n");
    }
    out
}

fn render_vtt(segments: &[TranscriptSegment]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for (index, segment) in segments.iter().enumerate() {
        out.push_str(&format!(
            "{} --> {}\n{}",
            stamp(segment.start_ms, '.'),
            stamp(end_ms(segment, segments.get(index + 1)), '.'),
            segment.source_text,
        ));
        if let Some(tr) = trimmed_translation(segment) {
            out.push('\n');
            out.push_str(tr);
        }
        out.push_str("\n\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::SegmentStatus;

    fn session() -> TranscriptSession {
        TranscriptSession {
            id: 7,
            title: "A tab".into(),
            created_at_ms: 1_000,
            updated_at_ms: 6_000,
            ended_at_ms: Some(6_000),
            source_language: Some("en".into()),
            target_language: None,
            model_id: "zipformer".into(),
            source_id: "app:1".into(),
            notes: String::new(),
        }
    }

    fn segment(id: i64, start_ms: u64, end_ms: Option<u64>, text: &str) -> TranscriptSegment {
        TranscriptSegment {
            id,
            session_id: 7,
            source_text: text.into(),
            translated_text: None,
            source_language: None,
            target_language: None,
            start_ms,
            end_ms,
            speaker_id: None,
            status: SegmentStatus::Final,
            confidence: None,
            translation_status: crate::domain::TranslationStatus::NotRequested,
            updated_at_ms: 0,
            revision: 1,
        }
    }

    fn segments() -> Vec<TranscriptSegment> {
        vec![
            segment(1, 1_250, Some(2_500), "hello world"),
            segment(2, 3_600_000, None, "after an hour"),
        ]
    }

    #[test]
    fn parse_format_names() {
        assert_eq!(ExportFormat::parse("TXT"), Some(ExportFormat::Txt));
        assert_eq!(ExportFormat::parse("text"), Some(ExportFormat::Txt));
        assert_eq!(
            ExportFormat::parse("markdown"),
            Some(ExportFormat::Markdown)
        );
        assert_eq!(ExportFormat::parse("vtt"), Some(ExportFormat::Vtt));
        assert_eq!(ExportFormat::parse("webvtt"), Some(ExportFormat::Vtt));
        assert_eq!(ExportFormat::parse("nope"), None);
        assert_eq!(ExportFormat::Markdown.extension(), "md");
    }

    #[test]
    fn txt_has_timed_lines() {
        let text = render(ExportFormat::Txt, &session(), &segments());
        assert_eq!(text, "[00:01] hello world\n[60:00] after an hour\n");
    }

    #[test]
    fn markdown_has_metadata_and_headings() {
        let text = render(ExportFormat::Markdown, &session(), &segments());
        assert!(text.starts_with("# A tab\n"));
        assert!(text.contains("- Language: en\n"));
        assert!(text.contains("- Model: zipformer\n"));
        assert!(text.contains("## [00:01] hello world\n"));
    }

    #[test]
    fn json_keeps_session_and_segment_fields() {
        let text = render(ExportFormat::Json, &session(), &segments());
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["session"]["title"], "A tab");
        assert_eq!(value["segments"][0]["source_text"], "hello world");
        assert_eq!(value["segments"][0]["status"], "final");
        assert_eq!(value["segments"][0]["translation_status"], "not_requested");
    }

    #[test]
    fn srt_blocks_are_numbered_and_timed() {
        let text = render(ExportFormat::Srt, &session(), &segments());
        let blocks: Vec<&str> = text.trim_end().split("\n\n").collect();
        assert_eq!(blocks.len(), 2);
        for (index, block) in blocks.iter().enumerate() {
            let lines: Vec<&str> = block.lines().collect();
            assert_eq!(lines.len(), 3);
            assert_eq!(lines[0], (index + 1).to_string());
            let times: Vec<&str> = lines[1].split(" --> ").collect();
            assert_eq!(times.len(), 2);
            assert_eq!(times[0], stamp(parse_stamp(times[0]), ','));
            assert_eq!(times[1], stamp(parse_stamp(times[1]), ','));
            assert!(parse_stamp(times[1]) > parse_stamp(times[0]));
        }
        assert!(blocks[0].contains("00:00:01,250 --> 00:00:02,500"));
    }

    #[test]
    fn vtt_has_header_and_no_indices() {
        let text = render(ExportFormat::Vtt, &session(), &segments());
        assert!(text.starts_with("WEBVTT\n\n"));
        assert!(text.contains("00:00:01.250 --> 00:00:02.500\nhello world"));
        assert!(!text.contains("1 -->"));
        assert!(!text.contains('\r'));
    }

    #[test]
    fn missing_end_uses_next_start_or_one_ms() {
        let text = render(ExportFormat::Srt, &session(), &segments());
        assert!(text.contains("01:00:00,000 --> 01:00:00,001\n"));
        let single = render(
            ExportFormat::Vtt,
            &session(),
            &[segment(1, 500, None, "only")],
        );
        assert!(single.contains("00:00:00.500 --> 00:00:00.501\n"));
    }

    #[test]
    fn bilingual_exports_include_trimmed_translation_and_omit_blank() {
        let mut s = session();
        s.target_language = Some("id".into());
        let mut translated = segment(1, 1_250, Some(2_500), "hello world");
        translated.translated_text = Some("  halo dunia  ".into());
        let mut blank = segment(2, 3_000, Some(4_000), "still english");
        blank.translated_text = Some("   \n\t ".into());
        let missing = segment(3, 4_500, Some(5_500), "no translation");
        let list = [translated, blank, missing];

        let txt = render(ExportFormat::Txt, &s, &list);
        assert_eq!(
            txt,
            "[00:01] hello world\n        halo dunia\n[00:03] still english\n[00:04] no translation\n"
        );

        let md = render(ExportFormat::Markdown, &s, &list);
        assert!(md.contains("- Language: en\n- Target language: id\n- Model: zipformer\n"));
        assert!(md.contains("## [00:01] hello world\n\n> halo dunia\n\n"));
        assert!(md.contains("## [00:03] still english\n\n## [00:04] no translation\n\n"));
        assert!(!md.contains("> \n"));

        let srt = render(ExportFormat::Srt, &s, &list);
        assert!(srt.contains("1\n00:00:01,250 --> 00:00:02,500\nhello world\nhalo dunia\n\n"));
        assert!(srt.contains("2\n00:00:03,000 --> 00:00:04,000\nstill english\n\n"));
        assert!(srt.contains("3\n00:00:04,500 --> 00:00:05,500\nno translation\n\n"));

        let vtt = render(ExportFormat::Vtt, &s, &list);
        assert!(vtt.contains("00:00:01.250 --> 00:00:02.500\nhello world\nhalo dunia\n\n"));
        assert!(vtt.contains("00:00:03.000 --> 00:00:04.000\nstill english\n\n"));
        assert!(vtt.contains("00:00:04.500 --> 00:00:05.500\nno translation\n\n"));

        let mut no_target = session();
        no_target.target_language = Some(String::new());
        let md_no_target = render(ExportFormat::Markdown, &no_target, &segments());
        assert!(!md_no_target.contains("Target language:"));
    }

    fn parse_stamp(value: &str) -> u64 {
        let (time, millis) = value.split_once(',').unwrap();
        let parts: Vec<u64> = time.split(':').map(|part| part.parse().unwrap()).collect();
        ((parts[0] * 60 + parts[1]) * 60 + parts[2]) * 1_000 + millis.parse::<u64>().unwrap()
    }
}
