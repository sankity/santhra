use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use anyhow::Result;

mod core;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
pub use self::android::{clear_host_activity, init_host, prepare_capture, probe_host};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "android")))]
mod unsupported;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(any(target_os = "windows", target_os = "android", test))]
mod convert;

#[cfg(test)]
mod fake;

pub use self::core::{AudioBackend, AudioCapabilities, AudioFormat, AudioSourceInfo};

pub const SAMPLE_RATE: u32 = 16_000;
pub(crate) const QUEUE_CHUNKS: usize = 64;

pub struct Capture {
    pub rx: mpsc::Receiver<Vec<f32>>,
    pub dropped: Arc<AtomicU64>,
}

/// What a capture stream listens to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Default sink monitor (whole system mix).
    Default,
    /// A specific sink's monitor, by `node.name` (Linux) or endpoint id (Windows).
    Sink(String),
    /// A single application stream, by `object.serial` (one browser tab, one app).
    App(u32),
}

impl Target {
    /// Decode the `settings.target` / CLI string form. Absent = default sink.
    pub fn from_key(key: Option<&str>) -> Target {
        match key {
            None => Target::Default,
            Some(key) => match key.strip_prefix("app:") {
                Some(serial) => match serial.parse() {
                    Ok(serial) => Target::App(serial),
                    Err(_) => Target::Sink(key.to_owned()),
                },
                None => Target::Sink(key.to_owned()),
            },
        }
    }

    /// Encode back to the string form (`None` for the default sink).
    pub fn key(&self) -> Option<String> {
        match self {
            Target::Default => None,
            Target::Sink(name) => Some(name.clone()),
            Target::App(serial) => Some(format!("app:{serial}")),
        }
    }

    /// The sink this target captures; `None` for the default sink and app streams.
    pub fn sink_name(&self) -> Option<&str> {
        match self {
            Target::Sink(name) => Some(name),
            _ => None,
        }
    }
}

/// Audio Core names for the same two types; `Target`/`Capture` stay canonical so the
/// CLI, settings and persisted keys keep their spelling.
pub type AudioSource = Target;
pub type AudioStream = Capture;

/// An app target that no longer exists falls back to the default sink.
pub fn resolve_target(target: Target, sources: &[AudioSourceInfo]) -> Target {
    match target {
        Target::App(serial)
            if sources
                .iter()
                .any(|info| info.source == Target::App(serial)) =>
        {
            Target::App(serial)
        }
        Target::App(_) => Target::Default,
        other => other,
    }
}

pub fn backend() -> &'static dyn AudioBackend {
    #[cfg(target_os = "linux")]
    static BACKEND: linux::PipeWire = linux::PipeWire;
    #[cfg(target_os = "windows")]
    static BACKEND: windows::Wasapi = windows::Wasapi;
    #[cfg(target_os = "android")]
    static BACKEND: android::Android = android::Android;
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "android")))]
    static BACKEND: unsupported::Unsupported = unsupported::Unsupported;
    &BACKEND
}

pub fn spawn(target: Target, stop: Arc<AtomicBool>) -> Result<Capture> {
    let target = match target {
        Target::App(_) => resolve_target(target, &list_sources()),
        other => other,
    };
    backend().open(&target, stop)
}

/// Runtime notices from the last source enumeration (see [`AudioBackend::notices`]).
pub fn source_notices() -> Vec<String> {
    backend().notices()
}

/// Enumerate capture sources; bounded so a stuck server cannot hang callers.
pub fn list_sources() -> Vec<AudioSourceInfo> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(backend().sources());
    });
    rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default()
}

pub fn to_mono(bytes: &[u8], channels: usize) -> Vec<f32> {
    let samples: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let channels = channels.max(1);
    if channels == 1 {
        return samples;
    }
    samples
        .chunks(channels)
        .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32_bytes(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn to_mono_passthrough_and_average() {
        assert_eq!(to_mono(&f32_bytes(&[0.5, -0.5]), 1), vec![0.5, -0.5]);
        let stereo = f32_bytes(&[0.5, -0.5, 1.0, 0.0]);
        assert_eq!(to_mono(&stereo, 2), vec![0.0, 0.5]);
    }

    #[test]
    fn to_mono_ignores_trailing_partial_sample() {
        assert_eq!(
            to_mono(&[1, 2, 3, 4, 5], 1),
            vec![f32::from_le_bytes([1, 2, 3, 4])]
        );
    }

    #[test]
    fn target_key_roundtrip() {
        assert_eq!(Target::from_key(None), Target::Default);
        assert_eq!(
            Target::from_key(Some("default")),
            Target::Sink("default".into())
        );
        assert_eq!(Target::key(&Target::Default), None);
        for target in [Target::Sink("test-sink".into()), Target::App(645)] {
            assert_eq!(Target::from_key(target.key().as_deref()), target);
        }
        assert_eq!(Target::App(645).key().as_deref(), Some("app:645"));
        assert_eq!(Target::Sink("s".into()).sink_name(), Some("s"));
        assert_eq!(Target::Default.sink_name(), None);
    }
}
