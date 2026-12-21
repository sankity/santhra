use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use rune_notify::Notification;

use crate::app::DownloadStatus;

/// Suppress identical notifications within this window while allowing later retries to surface.
const DEDUP_COOLDOWN: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    DownloadDone(String),
    DownloadFailed(String),
    CaptureFailed(String),
    SourceLost(String),
}

impl Event {
    pub fn id(&self) -> String {
        match self {
            Event::DownloadDone(model) => format!("download:done:{model}"),
            Event::DownloadFailed(reason) => format!("download:failed:{reason}"),
            Event::CaptureFailed(reason) => format!("capture:failed:{reason}"),
            Event::SourceLost(label) => format!("source:lost:{label}"),
        }
    }

    fn notification(&self) -> Notification {
        let id = self.id();
        match self {
            Event::DownloadDone(model) => {
                Notification::new(id, crate::i18n::t!("notify_model_ready")).body(crate::i18n::tf!(
                    "notify_model_ready_body",
                    &[("model", model)]
                ))
            }
            Event::DownloadFailed(reason) => {
                Notification::new(id, crate::i18n::t!("notify_download_failed"))
                    .body(reason.clone())
            }
            Event::CaptureFailed(reason) => {
                Notification::new(id, crate::i18n::t!("notify_capture_stopped"))
                    .body(reason.clone())
            }
            Event::SourceLost(label) => {
                Notification::new(id, crate::i18n::t!("notify_source_lost")).body(crate::i18n::tf!(
                    "notify_source_lost_body",
                    &[("label", label)]
                ))
            }
        }
    }
}

pub fn event_for_download(status: &DownloadStatus) -> Option<Event> {
    match status {
        DownloadStatus::Done(model) => Some(Event::DownloadDone(model.clone())),
        DownloadStatus::Failed { error, .. } => Some(Event::DownloadFailed(error.clone())),
        _ => None,
    }
}

fn claim_at(posted: &mut HashMap<String, Instant>, event: &Event, now: Instant) -> bool {
    let key = event.id();
    if let Some(last) = posted.get(&key)
        && now.saturating_duration_since(*last) < DEDUP_COOLDOWN
    {
        return false;
    }
    posted.retain(|_, ts| now.saturating_duration_since(*ts) < DEDUP_COOLDOWN);
    posted.insert(key, now);
    true
}

/// Posts on a background thread: the first notification on Linux may wait ~2.5 s
/// for the notification server, and errors here must never touch the UI thread.
pub fn post(event: Event) {
    static POSTED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    let mut posted = POSTED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if !claim_at(&mut posted, &event, Instant::now()) {
        return;
    }
    drop(posted);
    std::thread::spawn(move || {
        if !rune_notify::available() || rune_notify::app_focused() {
            return;
        }
        let _ = rune_notify::post(&event.notification());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_terminal_downloads_notify() {
        assert!(event_for_download(&DownloadStatus::Idle).is_none());
        assert!(
            event_for_download(&DownloadStatus::Running {
                id: "m".into(),
                file: "f".into(),
                done: 1,
                total: 2,
            })
            .is_none()
        );
        assert_eq!(
            event_for_download(&DownloadStatus::Done("m".into())),
            Some(Event::DownloadDone("m".into()))
        );
        assert_eq!(
            event_for_download(&DownloadStatus::Failed {
                id: "m".into(),
                error: "boom".into(),
            }),
            Some(Event::DownloadFailed("boom".into()))
        );
    }

    #[test]
    fn duplicate_events_are_deduplicated_within_cooldown() {
        let mut posted = HashMap::new();
        let event = Event::DownloadDone("m".into());
        let t0 = Instant::now();
        assert!(claim_at(&mut posted, &event, t0));
        assert!(!claim_at(&mut posted, &event, t0 + Duration::from_secs(5)));
        assert!(claim_at(
            &mut posted,
            &Event::DownloadDone("other".into()),
            t0 + Duration::from_secs(5)
        ));
        assert!(claim_at(&mut posted, &event, t0 + DEDUP_COOLDOWN));
    }
}
