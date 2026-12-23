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
use std::{collections::HashMap, fs, io, path::Path, time::Instant};

type Pair = (u64, u64);
type Counters = HashMap<String, Pair>;

#[derive(Default)]
pub struct Load {
    pub telemetry: Telemetry,
    pub cpu: Option<u32>,
    pub memory: Option<Pair>,
    pub disk: Option<Pair>,
    pub network: Option<Pair>,
    pub gpu: Option<(String, u32, Pair)>,
}

struct Reading {
    at: Instant,
    cpu: Option<Pair>,
    disk: Counters,
    network: Counters,
}

#[derive(Default)]
pub struct Sampler {
    tcp: process_tcp::TcpTracker,
    drm: process_drm::DrmTracker,
    telemetry: telemetry::Collector,
    last: Option<Reading>,
    gpu: Option<Option<Nvml>>,
    pub rows: Vec<Process>,
}

fn cpu_ticks(text: &str) -> Option<Pair> {
    let mut fields = text.split_ascii_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    // Guest times already contribute to user/nice.
    let mut total = 0;
    let mut idle = 0;
    for i in 0..8 {
        let n = fields.next()?.parse::<u64>().ok()?;
        total += n;
        if matches!(i, 3 | 4) {
            idle += n;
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

fn devices(path: &str, read: impl Fn(&Path) -> Option<Pair>) -> Counters {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.join("device").exists() {
                return None;
            }
            Some((
                entry.file_name().to_string_lossy().into_owned(),
                read(&path)?,
            ))
        })
        .collect()
}

fn number(path: impl AsRef<Path>) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn disks() -> Counters {
    devices("/sys/block", |path| {
        let text = fs::read_to_string(path.join("stat")).ok()?;
        let mut fields = text.split_whitespace();
        // Whole disks only, in 512-byte sectors.
        Some((
            fields.nth(2)?.parse::<u64>().ok()? * 512,
            fields.nth(3)?.parse::<u64>().ok()? * 512,
        ))
    })
}

fn network() -> Counters {
    devices("/sys/class/net", |path| {
        Some((
            number(path.join("statistics/rx_bytes"))?,
            number(path.join("statistics/tx_bytes"))?,
        ))
    })
}

fn gpu(nvml: Option<&Nvml>) -> Option<(String, u32, Pair)> {
    if let Some(api) = nvml
        && let Ok(device) = api.device_by_index(0)
        && let Ok(load) = device.utilization_rates()
        && let Ok(mem) = device.memory_info()
    {
        return Some((
            device.name().unwrap_or_else(|_| "NVIDIA".into()),
            load.gpu,
            (mem.used, mem.total),
        ));
    }
    fs::read_dir("/sys/class/drm")
        .ok()?
        .flatten()
        .find_map(|entry| {
            if !entry.file_name().to_string_lossy().starts_with("card") {
                return None;
            }
            let path = entry.path().join("device");
            Some((
                "AMD".into(),
                number(path.join("gpu_busy_percent"))? as u32,
                (
                    number(path.join("mem_info_vram_used"))?,
                    number(path.join("mem_info_vram_total"))?,
                ),
            ))
        })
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

fn aggregate(now: &Counters, old: &Counters, secs: f64) -> Option<Pair> {
    now.iter()
        .filter_map(|(name, &value)| rates(value, *old.get(name)?, secs))
        .reduce(|(r, w), (a, b)| (r.saturating_add(a), w.saturating_add(b)))
}

// Tenths of a percent, relative to all logical CPUs.
fn percent(ticks: u64, total: u64) -> Option<u32> {
    Some(
        (ticks
            .saturating_mul(1000)
            .saturating_add(total / 2)
            .checked_div(total)?)
        .min(1000) as u32,
    )
}

fn cpu_delta(now: Pair, old: Pair) -> Option<Pair> {
    let total = now.0.checked_sub(old.0)?;
    let idle = now.1.checked_sub(old.1)?;
    Some((total, total.checked_sub(idle)?))
}

impl Sampler {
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
        let cpu_stat = fs::read_to_string("/proc/stat").unwrap_or_default();
        let meminfo = fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let now = Instant::now();
        let mut load = Load {
            telemetry: self
                .telemetry
                .sample(nvml.as_ref(), &cpu_stat, &meminfo, now),
            gpu: gpu(nvml.as_ref()),
            memory: memory(&meminfo),
            ..Load::default()
        };
        let current = Reading {
            at: now,
            cpu: cpu_ticks(&cpu_stat),
            disk: disks(),
            network: network(),
        };
        let mut rows = processes::snapshot()?;
        process_gpu::enrich(&mut rows, nvml.as_ref());
        if let Some(status) = self.drm.sample(&mut rows, now) {
            load.telemetry
                .detail("gpu", "Own DRM client accounting", status);
        }
        if let Some(status) = self.tcp.sample(&mut rows, now) {
            load.telemetry
                .detail("network", "Own processes: observed TCP", status);
        }
        if let Some(old) = &self.last {
            let secs = current.at.duration_since(old.at).as_secs_f64();
            let delta = current.cpu.zip(old.cpu).and_then(|(a, b)| cpu_delta(a, b));
            load.cpu = delta.and_then(|(total, busy)| percent(busy, total));
            load.disk = aggregate(&current.disk, &old.disk, secs);
            load.network = aggregate(&current.network, &old.network, secs);
            let previous: HashMap<_, _> = self.rows.iter().map(|p| (p.identity, p)).collect();
            for row in &mut rows {
                if let Some(prev) = previous.get(&row.identity) {
                    row.cpu = delta
                        .and_then(|(total, _)| percent(row.ticks.checked_sub(prev.ticks)?, total));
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
        let old = Counters::from([("a".into(), (100, 50))]);
        let now = Counters::from([("a".into(), (140, 90)), ("b".into(), (50000, 50000))]);
        assert_eq!(aggregate(&now, &old, 2.), Some((20, 20)));
    }
}
