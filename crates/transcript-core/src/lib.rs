use caption_core::Segment;

pub use caption_core::SegmentStatus;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptSession {
    pub id: i64,
    pub title: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub ended_at_ms: Option<i64>,
    pub source_language: Option<String>,
    pub target_language: Option<String>,
    pub model_id: String,
    pub source_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Speaker {
    pub id: i64,
    pub session_id: i64,
    pub label: String,
    pub display_name: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranslationStatus {
    #[default]
    NotRequested,
    Pending,
    Completed,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptSegment {
    pub id: i64,
    pub session_id: i64,
    pub source_text: String,
    pub translated_text: Option<String>,
    pub source_language: Option<String>,
    pub target_language: Option<String>,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub speaker_id: Option<i64>,
    pub status: SegmentStatus,
    pub confidence: Option<f32>,
    pub translation_status: TranslationStatus,
    pub updated_at_ms: i64,
    pub revision: u32,
}

impl TranscriptSegment {
    /// Map a final `Segment` from the ASR boundary into a persistable row.
    /// `id` and `updated_at_ms` come from the caller because the storage layer
    /// assigns both at insert time.
    pub fn from_segment(session_id: i64, id: i64, segment: &Segment, updated_at_ms: i64) -> Self {
        Self {
            id,
            session_id,
            source_text: segment.text.clone(),
            translated_text: None,
            source_language: None,
            target_language: None,
            start_ms: segment.start_ms,
            end_ms: segment.end_ms,
            speaker_id: None,
            status: segment.status,
            confidence: segment.confidence,
            translation_status: TranslationStatus::NotRequested,
            updated_at_ms,
            revision: 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TranscriptEvent {
    SessionStarted(TranscriptSession),
    SessionUpdated(TranscriptSession),
    SessionEnded { session_id: i64, ended_at_ms: i64 },
    SessionDeleted { session_id: i64 },
    SegmentAdded(TranscriptSegment),
    SegmentUpdated(TranscriptSegment),
    SegmentDeleted { session_id: i64, segment_id: i64 },
    SpeakerUpdated(Speaker),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(end_ms: Option<u64>) -> Segment {
        Segment {
            text: "hello world".into(),
            start_ms: 1200,
            end_ms,
            status: SegmentStatus::Final,
            confidence: Some(0.75),
        }
    }

    #[test]
    fn from_segment_copies_asr_fields_and_defaults_translation() {
        let row = TranscriptSegment::from_segment(7, 42, &segment(Some(4800)), 99);
        assert_eq!(row.id, 42);
        assert_eq!(row.session_id, 7);
        assert_eq!(row.source_text, "hello world");
        assert_eq!(row.start_ms, 1200);
        assert_eq!(row.end_ms, Some(4800));
        assert_eq!(row.status, SegmentStatus::Final);
        assert_eq!(row.confidence, Some(0.75));
        assert_eq!(row.translation_status, TranslationStatus::NotRequested);
        assert_eq!(row.translated_text, None);
        assert_eq!(row.revision, 1);
        assert_eq!(row.updated_at_ms, 99);
    }

    #[test]
    fn from_segment_keeps_missing_end_ms() {
        let row = TranscriptSegment::from_segment(1, 2, &segment(None), 3);
        assert_eq!(row.end_ms, None);
        assert_eq!(row.start_ms, 1200);
    }

    #[test]
    fn speaker_can_be_assigned_without_changing_timing() {
        let mut row = TranscriptSegment::from_segment(1, 2, &segment(Some(4800)), 3);
        assert_eq!(row.speaker_id, None);
        row.speaker_id = Some(9);
        assert_eq!(row.speaker_id, Some(9));
        assert_eq!((row.start_ms, row.end_ms), (1200, Some(4800)));
    }

    #[test]
    fn events_carry_the_ids_they_refer_to() {
        assert_eq!(
            TranscriptEvent::SessionEnded {
                session_id: 7,
                ended_at_ms: 5000,
            },
            TranscriptEvent::SessionEnded {
                session_id: 7,
                ended_at_ms: 5000,
            }
        );
        assert_eq!(
            TranscriptEvent::SegmentDeleted {
                session_id: 7,
                segment_id: 42,
            },
            TranscriptEvent::SegmentDeleted {
                session_id: 7,
                segment_id: 42,
            }
        );
    }
}
