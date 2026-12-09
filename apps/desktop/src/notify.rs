use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use rune_notify::Notification;

use crate::app::DownloadStatus;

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
                Notification::new(id, "Model ready").body(format!("{model} finished downloading"))
            }
            Event::DownloadFailed(reason) => {
                Notification::new(id, "Model download failed").body(reason.clone())
            }
            Event::CaptureFailed(reason) => {
                Notification::new(id, "Audio capture stopped").body(reason.clone())
            }
            Event::SourceLost(label) => {
                Notification::new(id, "Audio source lost").body(format!("Continuing on {label}"))
            }
        }
    }
}

pub fn event_for_download(status: &DownloadStatus) -> Option<Event> {
    match status {
        DownloadStatus::Done(model) => Some(Event::DownloadDone(model.clone())),
        DownloadStatus::Failed(reason) => Some(Event::DownloadFailed(reason.clone())),
        _ => None,
    }
}

fn claim(posted: &mut HashSet<String>, event: &Event) -> bool {
    posted.insert(event.id())
}

/// Posts on a background thread: the first notification on Linux may wait ~2.5 s
/// for the notification server, and errors here must never touch the UI thread.
pub fn post(event: Event) {
    static POSTED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let mut posted = POSTED.get_or_init(Default::default).lock().unwrap();
    if !claim(&mut posted, &event) {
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
            event_for_download(&DownloadStatus::Failed("boom".into())),
            Some(Event::DownloadFailed("boom".into()))
        );
    }

    #[test]
    fn duplicate_events_are_claimed_once() {
        let mut posted = HashSet::new();
        let event = Event::DownloadDone("m".into());
        assert!(claim(&mut posted, &event));
        assert!(!claim(&mut posted, &event));
        assert!(claim(&mut posted, &Event::DownloadDone("other".into())));
    }
}
