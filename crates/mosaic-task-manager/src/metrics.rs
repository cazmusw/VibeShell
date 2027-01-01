#[path = "metrics/catalog.rs"]
pub mod catalog;
#[path = "metrics/telemetry.rs"]
mod telemetry;
pub use telemetry::Telemetry;
#[path = "metrics/process_drm.rs"]
mod process_drm;
#[path = "metrics/process_gpu.rs"]
mod process_gpu;
#[path = "metrics/process_tcp.rs"]
mod process_tcp;

use crate::processes::{self, Process};
use nvml_wrapper::Nvml;
use std::{
    collections::HashMap,
    fs, io,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

type Pair = (u64, u64);
#[path = "metrics/physical_totals.rs"]
mod physical_totals;
#[path = "metrics/search_index.rs"]
mod search_index;
pub(crate) use search_index::MAX_KEYS as SEARCH_INDEX_LIMIT;

#[derive(Default)]
pub struct Load {
    pub telemetry: Telemetry,
    pub cpu: Option<u32>,
    pub memory: Option<Pair>,
    pub disk: Option<Pair>,
    pub network: Option<Pair>,
    pub gpu: Option<(String, u32, Pair)>,
    /// Busiest reported GPU. A missing VRAM counter does not invalidate utilization.
    pub gpu_busy_percent: Option<u32>,
    /// System battery discharge, not wall power nor a per-process estimate.
    pub power_watts: Option<f64>,
    pub power_estimated: bool,
}

struct Reading {
    at: Instant,
    cpu: Option<Pair>,
}

#[derive(Default)]
pub struct Sampler {
    tcp: process_tcp::TcpTracker,
    drm: process_drm::DrmTracker,
    telemetry: telemetry::Collector,
    last: Option<Reading>,
    gpu: Option<Option<Nvml>>,
    pub rows: Vec<Process>,
    index: Option<search_index::Index<processes::Identity>>,
    pub search_index: Arc<HashMap<processes::Identity, Arc<str>>>,
    users: processes::Users,
}

fn cpu_ticks(text: &str) -> Option<Pair> {
    let mut fields = text.split_ascii_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    cpu_fields(fields)
}

fn cpu_fields<'a>(mut fields: impl Iterator<Item = &'a str>) -> Option<Pair> {
    // Guest times already contribute to user/nice.
    let mut total = 0u64;
    let mut idle = 0u64;
    for i in 0..8 {
        let n = fields.next()?.parse::<u64>().ok()?;
        total = total.checked_add(n)?;
        if matches!(i, 3 | 4) {
            idle = idle.checked_add(n)?;
        }
    }
    Some((total, idle))
}

fn memory(text: &str) -> Option<Pair> {
    let kib = |key: &str| {
        text.lines()
            .find_map(|s| s.strip_prefix(key))?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()
    };
    let total = kib("MemTotal:")?;
    if total == 0 {
        return None;
    }
    Some((total.checked_sub(kib("MemAvailable:")?)?, total))
}

fn rates(now: Pair, old: Pair, secs: f64) -> Option<Pair> {
    if secs <= 0.0 {
        return None;
    }
    Some((
        (now.0.checked_sub(old.0)? as f64 / secs) as u64,
        (now.1.checked_sub(old.1)? as f64 / secs) as u64,
    ))
}

// Tenths of a percent, relative to all logical CPUs.
fn percent(ticks: u64, total: u64) -> Option<u32> {
    let normalized =
        (u128::from(ticks) * 1000 + u128::from(total / 2)).checked_div(u128::from(total))?;
    Some(normalized.min(1000) as u32)
}

// Tenths of a percent *per core* from the same process counter and sampling window.
fn core_rate(ticks: u64, seconds: f64, hz: Option<u64>) -> Option<u32> {
    let hz = hz.filter(|v| *v > 0)?;
    (seconds.is_finite() && seconds > 0.)
        .then(|| (ticks as f64 * 1000. / hz as f64 / seconds).round() as u32)
}
fn cpu_delta(now: Pair, old: Pair) -> Option<Pair> {
    let total = now.0.checked_sub(old.0)?;
    let idle = now.1.checked_sub(old.1)?;
    Some((total, total.checked_sub(idle)?))
}

impl Sampler {
    /// A pause, discontinuity or manual-only snapshot invalidates rate baselines,
    /// but must never detach a TCP/DRM worker or reset inventory, NVML or search caches.
    pub fn reset_rates(&mut self) {
        self.last = None;
        self.telemetry.reset_rates();
        self.tcp.reset_rates();
        self.drm.reset_rates();
    }
    /// Drain obsolete private reports while paused or in manual mode without
    /// collecting any process/hardware data or admitting new background workers.
    pub fn discard_obsolete(&mut self) -> bool {
        let tcp = self.tcp.discard_obsolete();
        let drm = self.drm.discard_obsolete();
        tcp || drm
    }
    /// Search for command lines is optional. Disable drops all local metadata.
    pub fn set_search_index(&mut self, enabled: bool) {
        if enabled && self.index.is_none() {
            self.index = Some(search_index::Index::default());
        } else if !enabled && self.index.take().is_some() {
            self.search_index = Arc::default();
        }
    }
    pub fn set_drm_accounting(&mut self, enabled: bool) {
        self.drm.enabled(enabled);
    }
    pub fn set_tcp_accounting(&mut self, enabled: bool) {
        self.tcp.enabled(enabled);
    }
    pub fn sample(&mut self) -> io::Result<(Load, Vec<Process>)> {
        let nvml = self.gpu.get_or_insert_with(|| {
            let path = Path::new("/run/opengl-driver/lib/libnvidia-ml.so.1");
            if path.exists() {
                Nvml::builder().lib_path(path.as_os_str()).init().ok()
            } else {
                Nvml::init().ok()
            }
        });
        // Inventory may query ip or mounted filesystems and NVML can block.
        // Refresh slow sources before starting any comparable process/CPU samples.
        self.telemetry.prepare_inventory();
        let meminfo = fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let cpu_stat = fs::read_to_string("/proc/stat").unwrap_or_default();
        let now = Instant::now();
        // Keep the process snapshot adjacent to the aggregate CPU observation.
        // Dynamic device sensors are sampled afterwards, on their own clocks.
        let mut rows = self.users.snapshot(now)?;
        let mut load = Load {
            telemetry: self
                .telemetry
                .sample(nvml.as_ref(), &cpu_stat, &meminfo, now),
            memory: memory(&meminfo),
            ..Load::default()
        };
        let current = Reading {
            at: now,
            cpu: cpu_ticks(&cpu_stat),
        };
        if let Some(index) = &mut self.index {
            let from = Instant::now();
            index.update(
                rows.iter().filter(|p| p.own).map(|p| p.identity),
                now,
                128,
                || from.elapsed() >= Duration::from_millis(8),
                processes::search_text,
            );
            self.search_index = index.snapshot();
        }
        load.disk = load.telemetry.physical_disks.value();
        load.network = load.telemetry.physical_links.value();
        load.gpu_busy_percent = load.telemetry.gpu_peak;
        load.gpu = load.telemetry.primary_gpu.take();
        if let Some((w, estimate)) = load.telemetry.battery.value() {
            load.power_watts = Some(w);
            load.power_estimated = estimate;
        }
        process_gpu::enrich(&mut rows, nvml.as_ref());
        let accounting_at = Instant::now();
        if let Some(status) = self.drm.sample(&mut rows, accounting_at) {
            load.telemetry
                .detail("gpu", "Own DRM client accounting", status);
        }
        if let Some(status) = self.tcp.sample(&mut rows, accounting_at) {
            load.telemetry
                .detail("network", "Own processes: observed TCP", status);
        }
        if let Some(old) = &self.last {
            let secs = current.at.duration_since(old.at).as_secs_f64();
            let delta = current.cpu.zip(old.cpu).and_then(|(a, b)| cpu_delta(a, b));
            load.cpu = delta.and_then(|(total, busy)| percent(busy, total));

            let tick_rate = processes::ticks_per_second();
            // Both snapshots are sorted by PID; one merge walk needs no transient map.
            let mut previous = self.rows.iter().peekable();
            for row in &mut rows {
                while previous
                    .peek()
                    .is_some_and(|p| p.identity.pid < row.identity.pid)
                {
                    previous.next();
                }
                if let Some(prev) = previous.peek().filter(|p| p.identity == row.identity) {
                    row.cpu = delta
                        .and_then(|(total, _)| percent(row.ticks.checked_sub(prev.ticks)?, total));
                    row.cpu_core = row
                        .ticks
                        .checked_sub(prev.ticks)
                        .and_then(|ticks| core_rate(ticks, secs, tick_rate));
                    row.read_write_bps = row.io.zip(prev.io).and_then(|(a, b)| rates(a, b, secs));
                    row.disk = row.read_write_bps.map(|(r, w)| r.saturating_add(w));
                }
            }
        }
        load.telemetry
            .detail("cpu", "Processes", rows.len().to_string());
        load.telemetry.detail(
            "cpu",
            "Threads",
            rows.iter()
                .map(|p| u64::from(p.threads))
                .sum::<u64>()
                .to_string(),
        );
        self.last = Some(current);
        Ok((load, std::mem::replace(&mut self.rows, rows)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_core_percentage_is_separate_from_whole_machine_and_not_capped_at_one_core() {
        assert_eq!(core_rate(220, 2., Some(100)), Some(1100));
        assert_eq!(core_rate(100, 1., None), None);
        assert_eq!(core_rate(100, 0., Some(100)), None);
        assert_eq!(core_rate(0, 1., Some(100)), Some(0));
    }
    #[test]
    fn large_monotonic_cpu_deltas_do_not_saturate_before_division() {
        assert_eq!(percent(u64::MAX / 2, u64::MAX), Some(500));
    }
    #[test]
    fn cpu_ignores_guest_and_counts_wait_as_idle() {
        assert_eq!(cpu_ticks("cpu 10 5 7 50 10 4 6 8 10 3"), Some((100, 60)));
        assert_eq!(cpu_delta((200, 95), (100, 60)), Some((100, 65)));
        assert_eq!(percent(65, 100), Some(650));
        assert_eq!(percent(10, 3200), Some(3));
        assert_eq!(percent(0, 0), None);
    }
    #[test]
    fn memory_uses_available_and_rates_ignore_resets_and_hotplug() {
        assert_eq!(
            memory("MemTotal: 100 kB\nMemFree: 3 kB\nMemAvailable: 60 kB"),
            Some((40, 100))
        );
        assert_eq!(rates((0, 5), (100, 1), 2.), None);
        assert_eq!(rates((140, 90), (100, 50), 2.), Some((20, 20)));
        assert_eq!(cpu_ticks("cpu 18446744073709551615 1 0 0 0 0 0 0"), None);
    }
}
