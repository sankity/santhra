//! Device resource probe and model-fit recommendations.
//!
//! RAM estimates come from the catalog (`ModelEntry::ram_mb`); this module only reads how much
//! memory the machine (or cgroup) can spare and decides whether a model fits.

#[cfg(not(windows))]
use std::fs;

use crate::{ModelCategory, ModelEntry};

/// Memory kept aside for the OS, desktop UI, and audio buffers. Scaled down on small machines.
const RAM_RESERVE_MAX_MB: u64 = 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeviceResources {
    pub total_ram_mb: u64,
    pub available_ram_mb: u64,
    pub logical_cores: usize,
}

impl DeviceResources {
    pub fn new(total_ram_mb: u64, available_ram_mb: u64, logical_cores: usize) -> Self {
        Self {
            total_ram_mb,
            available_ram_mb,
            logical_cores,
        }
    }

    /// True when memory could not be read (for example off Linux). Callers skip recommendations.
    pub fn is_unknown(&self) -> bool {
        self.available_ram_mb == 0
    }

    /// Memory this process may spend on one loaded model: available minus the reserve.
    pub fn model_budget_mb(&self) -> u64 {
        if self.available_ram_mb == 0 {
            return 0;
        }
        let reserve = RAM_RESERVE_MAX_MB.min(self.available_ram_mb / 3);
        self.available_ram_mb - reserve
    }
}

/// Read total/available memory and CPU count. Best effort: unknown values stay zero.
pub fn probe() -> DeviceResources {
    let (total, available) = probe_memory_mb();
    let logical_cores = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(0);
    DeviceResources {
        total_ram_mb: total,
        available_ram_mb: available,
        logical_cores,
    }
}

#[cfg(windows)]
fn probe_memory_mb() -> (u64, u64) {
    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
    }
    let mut status = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ok == 0 {
        return (0, 0);
    }
    (
        status.ull_total_phys / (1024 * 1024),
        status.ull_avail_phys / (1024 * 1024),
    )
}

#[cfg(not(windows))]
fn probe_memory_mb() -> (u64, u64) {
    let meminfo = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let (mut total, mut available) = parse_meminfo(&meminfo);
    if let Some(limit) = cgroup_limit_mb() {
        total = total.min(limit);
        available = match cgroup_used_mb() {
            Some(used) => available.min(limit.saturating_sub(used)),
            None => available.min(limit),
        };
    }
    (total, available)
}

#[cfg(any(not(windows), test))]
fn parse_meminfo(text: &str) -> (u64, u64) {
    let mut total = 0;
    let mut available = 0;
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("MemTotal:") {
            total = kb_to_mb(value);
        } else if let Some(value) = line.strip_prefix("MemAvailable:") {
            available = kb_to_mb(value);
        }
    }
    (total, available)
}

#[cfg(any(not(windows), test))]
fn kb_to_mb(value: &str) -> u64 {
    value
        .split_whitespace()
        .next()
        .and_then(|number| number.parse::<u64>().ok())
        .map(|kb| kb / 1024)
        .unwrap_or(0)
}

#[cfg(not(windows))]
fn read_limit_mb(path: &str) -> Option<u64> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim();
    if text == "max" {
        return None;
    }
    text.parse::<u64>().ok().map(|bytes| bytes / 1024 / 1024)
}

#[cfg(not(windows))]
fn cgroup_limit_mb() -> Option<u64> {
    read_limit_mb("/sys/fs/cgroup/memory.max")
        .or_else(|| read_limit_mb("/sys/fs/cgroup/memory/memory.limit_in_bytes"))
}

#[cfg(not(windows))]
fn cgroup_used_mb() -> Option<u64> {
    read_limit_mb("/sys/fs/cgroup/memory.current")
        .or_else(|| read_limit_mb("/sys/fs/cgroup/memory/memory.usage_in_bytes"))
}

/// Whether a model can run on this device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Fits,
    TooHeavy,
    /// Unknown device, or a model category with no RAM recommendation (translation, VAD).
    Unknown,
}

pub fn fit(entry: &ModelEntry, device: &DeviceResources) -> Fit {
    if device.is_unknown() || entry.category != ModelCategory::Asr {
        return Fit::Unknown;
    }
    if u64::from(entry.ram_mb) > device.model_budget_mb() {
        Fit::TooHeavy
    } else {
        Fit::Fits
    }
}

/// Cheapest installed streaming model for a language that fits the device, else `None`.
pub fn recommended_model(
    language_id: &str,
    device: &DeviceResources,
) -> Option<&'static ModelEntry> {
    recommended_model_with(language_id, device, |entry| {
        crate::model_dir(entry.id)
            .map(|dir| crate::files_present(entry, &dir))
            .unwrap_or(false)
    })
}

/// Testable core of [`recommended_model`]; the caller supplies the installed check.
pub fn recommended_model_with(
    language_id: &str,
    device: &DeviceResources,
    installed: impl Fn(&ModelEntry) -> bool,
) -> Option<&'static ModelEntry> {
    if device.is_unknown() {
        return None;
    }
    crate::for_language_id(language_id)
        .into_iter()
        .filter(|entry| {
            entry.category == ModelCategory::Asr
                && fit(entry, device) == Fit::Fits
                && installed(entry)
        })
        .min_by_key(|entry| (!entry.kind.is_streaming(), entry.ram_mb))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str) -> &'static ModelEntry {
        crate::entry(id).expect("catalog entry")
    }

    #[test]
    fn parses_meminfo() {
        let text = "MemTotal:       16384000 kB\nMemFree: 100 kB\nMemAvailable:    8192000 kB\n";
        assert_eq!(parse_meminfo(text), (16_000, 8_000));
        assert_eq!(parse_meminfo(""), (0, 0));
        assert_eq!(parse_meminfo("MemTotal: nope kB"), (0, 0));
    }

    #[test]
    fn budget_keeps_a_reserve() {
        assert_eq!(DeviceResources::new(16_000, 0, 8).model_budget_mb(), 0);
        assert_eq!(DeviceResources::new(4_000, 900, 4).model_budget_mb(), 600);
        assert_eq!(
            DeviceResources::new(8_000, 1_500, 8).model_budget_mb(),
            1_000
        );
        assert_eq!(
            DeviceResources::new(16_000, 3_000, 8).model_budget_mb(),
            2_000
        );
    }

    #[test]
    fn fit_respects_the_budget() {
        let small = DeviceResources::new(4_000, 900, 4);
        assert_eq!(fit(entry("zipformer-en-20m"), &small), Fit::Fits);
        assert_eq!(fit(entry("nemotron-3-5-asr-560ms"), &small), Fit::TooHeavy);
        assert_eq!(
            fit(entry("opus-mt-en-id-ct2-int8"), &small),
            Fit::Unknown,
            "translation runs in its own process"
        );
        let unknown = DeviceResources::default();
        assert_eq!(fit(entry("zipformer-en-20m"), &unknown), Fit::Unknown);
    }

    #[test]
    fn recommends_the_cheapest_fitting_streaming_model() {
        let roomy = DeviceResources::new(16_000, 8_000, 8);
        let picked = recommended_model_with("english", &roomy, |_| true).unwrap();
        assert_eq!(picked.id, "zipformer-en-20m");

        let tight = DeviceResources::new(4_000, 900, 4);
        let picked = recommended_model_with("english", &tight, |_| true).unwrap();
        assert_eq!(picked.id, "zipformer-en-20m");

        let tiny = DeviceResources::new(2_000, 300, 2);
        assert_eq!(tiny.model_budget_mb(), 200);
        assert!(
            recommended_model_with("chinese", &tiny, |_| true).is_none(),
            "streaming and offline Chinese models both exceed the budget"
        );

        assert!(recommended_model_with("english", &roomy, |_| false).is_none());
        assert!(recommended_model_with("english", &DeviceResources::default(), |_| true).is_none());
    }
}
