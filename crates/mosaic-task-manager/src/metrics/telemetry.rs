//! Native Linux telemetry. No privileges or synthetic fallbacks; all rates use monotonic elapsed time.
use super::{cpu_delta, cpu_fields};
use nvml_wrapper::Nvml;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[path = "hardware.rs"]
mod hardware;
#[path = "io_devices.rs"]
mod io_devices;
#[path = "source_generation.rs"]
mod source_generation;
#[derive(Clone, Debug)]
pub struct Series {
    pub id: String,
    pub label: String,
    pub unit: &'static str,
    pub value: Option<f64>,
    /// Opaque identity of a currently observed device/sensor source. Unknown
    /// identity cannot justify continuous device history across observations.
    pub(crate) generation: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Detail {
    pub section: &'static str,
    pub name: String,
    pub value: String,
}
#[derive(Clone, Debug, Default)]
pub struct Telemetry {
    pub collected_at: Option<Instant>,
    pub series: Vec<Series>,
    pub(crate) physical_disks: super::physical_totals::Rates,
    pub(crate) physical_links: super::physical_totals::Rates,
    pub(crate) battery: super::physical_totals::Battery,
    pub(crate) gpu_peak: Option<u32>,
    pub(crate) primary_gpu: Option<(String, u32, (u64, u64))>,
    pub details: Vec<Detail>,
}
impl Telemetry {
    fn gpu(&mut self, label: &str, busy: Option<u32>, mem: Option<(u64, u64)>) {
        if let Some(value) = busy.filter(|v| *v <= 100) {
            self.gpu_peak = Some(self.gpu_peak.map_or(value, |x| x.max(value)));
            if let Some(mem) = mem
                && self
                    .primary_gpu
                    .as_ref()
                    .is_none_or(|(_, load, _)| *load < value)
            {
                self.primary_gpu = Some((label.to_owned(), value, mem));
            }
        }
    }
    pub(crate) fn gauge(
        &mut self,
        id: impl Into<String>,
        label: impl Into<String>,
        unit: &'static str,
        value: Option<f64>,
    ) {
        self.gauge_generation(id, label, unit, value, None);
    }
    pub(crate) fn gauge_generation(
        &mut self,
        id: impl Into<String>,
        label: impl Into<String>,
        unit: &'static str,
        value: Option<f64>,
        generation: Option<String>,
    ) {
        self.series.push(Series {
            id: id.into(),
            label: label.into(),
            unit,
            value: value.filter(|v| v.is_finite()),
            generation,
        });
    }
    fn tag_source(&mut self, from: usize, generation: Option<String>, valid: bool) {
        for s in &mut self.series[from..] {
            s.generation = generation.clone();
            if !valid {
                s.value = None;
            }
        }
    }
    pub(super) fn detail(
        &mut self,
        section: &'static str,
        name: impl Into<String>,
        value: impl Into<String>,
    ) {
        let value = value.into();
        if !value.is_empty() {
            self.details.push(Detail {
                section,
                name: name.into(),
                value,
            });
        }
    }
}
pub(super) fn read(p: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(p)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}
fn number(p: impl AsRef<Path>) -> Option<u64> {
    read(p)?.parse().ok()
}
fn entries(p: impl AsRef<Path>) -> Vec<PathBuf> {
    let mut a: Vec<_> = fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    a.sort_unstable();
    a
}
fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string()
}
fn bytes(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.2} GiB", n as f64 / (1u64 << 30) as f64)
    } else {
        format!("{:.1} MiB", n as f64 / (1u64 << 20) as f64)
    }
}
fn counters(text: &str) -> HashMap<&str, u64> {
    text.lines()
        .filter_map(|s| {
            let mut f = s.split_whitespace();
            Some((f.next()?.trim_end_matches(':'), f.next()?.parse().ok()?))
        })
        .collect()
}
#[derive(Default)]
struct Delta {
    old: HashMap<String, (u64, Instant)>,
    new: HashMap<String, (u64, Instant)>,
}
impl Delta {
    // Stamp the *same* counter at its observation, not the outer callback.
    // Inventory latency and delays in another sensor must not affect its rate.
    fn delta(&mut self, key: &str, v: Option<u64>, at: Instant) -> Option<(u64, f64)> {
        let v = v?;
        self.new.insert(key.to_owned(), (v, at));
        let (old, when) = self.old.get(key)?;
        let elapsed = at.checked_duration_since(*when)?.as_secs_f64();
        if elapsed <= 0. {
            return None;
        }
        Some((v.checked_sub(*old)?, elapsed))
    }
    fn counter(&mut self, key: &str, v: Option<u64>, at: Instant) -> Option<u64> {
        self.delta(key, v, at).map(|(amount, _)| amount)
    }
    fn rate(&mut self, key: &str, v: Option<u64>, at: Instant) -> Option<f64> {
        self.delta(key, v, at)
            .map(|(amount, secs)| amount as f64 / secs)
    }
    fn advance(&mut self) {
        std::mem::swap(&mut self.old, &mut self.new);
        self.new.clear();
    }
}
#[derive(Default)]
pub(super) struct Collector {
    delta: Delta,
    sources: source_generation::Tracker,
    old_cpu: HashMap<String, (u64, u64)>,
    inventory: Option<(Instant, Vec<Detail>)>,
}
impl Collector {
    pub(super) fn reset_rates(&mut self) {
        self.delta = Delta::default();
        self.old_cpu.clear();
    }
    fn cpu_memory(&mut self, out: &mut Telemetry, cpu_stat: &str, meminfo: &str) {
        let mut next = HashMap::new();
        for l in cpu_stat.lines().take_while(|s| s.starts_with("cpu")) {
            let Some((id, data)) = l.split_once(' ') else {
                continue;
            };
            if id != "cpu"
                && !id
                    .strip_prefix("cpu")
                    .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            {
                continue;
            }
            if let Some(cur) = cpu_fields(data.split_ascii_whitespace()) {
                let val = self
                    .old_cpu
                    .get(id)
                    .and_then(|old| cpu_delta(cur, *old))
                    .filter(|(total, _)| *total > 0)
                    .map(|(total, busy)| 100. * busy as f64 / total as f64);
                out.gauge(
                    format!("cpu:{id}"),
                    if id == "cpu" {
                        "CPU".into()
                    } else {
                        id.to_ascii_uppercase()
                    },
                    "%",
                    val,
                );
                next.insert(id.to_owned(), cur);
            }
        }
        self.old_cpu = next;
        let mem = counters(meminfo);
        let kib = |k: &str| mem.get(k).copied()?.checked_mul(1024);
        let mem_used = kib("MemTotal")
            .zip(kib("MemAvailable"))
            .and_then(|(a, b)| a.checked_sub(b));
        out.gauge(
            "memory:used",
            "Used memory",
            "B",
            mem_used.map(|n| n as f64),
        );
        out.gauge(
            "memory:swap",
            "Used swap",
            "B",
            kib("SwapTotal")
                .zip(kib("SwapFree"))
                .and_then(|(a, b)| a.checked_sub(b))
                .map(|n| n as f64),
        );
        for (id, key, label) in [
            ("available", "MemAvailable", "Available memory"),
            ("cached", "Cached", "Page cache"),
        ] {
            out.gauge(
                format!("memory:{id}"),
                label,
                "B",
                kib(key).map(|n| n as f64),
            );
        }
        for (k, l) in [
            ("MemTotal", "Total"),
            ("MemAvailable", "Available"),
            ("MemFree", "Free"),
            ("Buffers", "Buffers"),
            ("Cached", "Page cache"),
            ("SReclaimable", "Reclaimable slab"),
            ("Shmem", "Shared memory"),
            ("SwapTotal", "Swap total"),
            ("SwapFree", "Swap free"),
        ] {
            if let Some(n) = kib(k) {
                out.detail("memory", l, bytes(n));
            }
        }
    }
    pub(super) fn prepare_inventory(&mut self) {
        if self
            .inventory
            .as_ref()
            .is_none_or(|(p, _)| p.elapsed() >= Duration::from_secs(60))
        {
            let mut out = Telemetry::default();
            hardware::inventory(&mut out);
            io_devices::inventory(&mut out);
            self.inventory = Some((Instant::now(), out.details));
        }
    }
    pub(super) fn sample(
        &mut self,
        nvml: Option<&Nvml>,
        cpu_stat: &str,
        meminfo: &str,
        now: Instant,
    ) -> Telemetry {
        let mut out = Telemetry {
            collected_at: Some(now),
            details: self
                .inventory
                .as_ref()
                .map(|(_, data)| data.clone())
                .unwrap_or_default(),
            ..Telemetry::default()
        };
        self.cpu_memory(&mut out, cpu_stat, meminfo);
        if let Some(vm) = read("/proc/vmstat") {
            let at = Instant::now();
            let vm = counters(&vm);
            for (key, label) in [("pswpin", "Swap in"), ("pswpout", "Swap out")] {
                out.gauge(
                    format!("memory:{key}"),
                    label,
                    "pages/s",
                    self.delta.rate(key, vm.get(key).copied(), at),
                )
            }
        }
        for resource in ["memory", "cpu", "io"] {
            if let Some(psi) = read(format!("/proc/pressure/{resource}")) {
                for (kind, v) in psi.lines().filter_map(|l| {
                    let mut fields = l.split_whitespace();
                    Some((
                        fields.next()?,
                        fields
                            .find_map(|f| f.strip_prefix("avg10="))?
                            .parse::<f64>()
                            .ok()?,
                    ))
                }) {
                    out.gauge(
                        format!("{resource}:psi:{kind}"),
                        format!("{resource} PSI {kind} 10 s"),
                        "%",
                        Some(v),
                    );
                }
            }
        }
        io_devices::sample(&mut out, &mut self.delta, &mut self.sources);
        hardware::sample(&mut out, nvml, &mut self.sources);
        self.sources.advance();
        self.delta.advance();
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_rate_on_baseline_hotplug_reset_or_zero_duration() {
        let mut d = Delta::default();
        let now = Instant::now();
        let at = |s| now + Duration::from_secs(s);
        assert_eq!(d.rate("a", Some(100), at(0)), None);
        d.advance();
        assert_eq!(d.rate("a", Some(150), at(2)), Some(25.));
        assert_eq!(d.rate("new", Some(500), at(2)), None);
        d.advance();
        assert_eq!(d.rate("a", Some(20), at(3)), None);
        assert_eq!(d.rate("new", Some(501), at(2)), None);
        d.advance();
        d.advance();
        assert_eq!(d.rate("a", Some(99), at(4)), None);
    }
    #[test]
    fn proc_values_parse_without_assuming_missing_values_are_zero() {
        let m = counters("MemTotal: 100 kB\nMemFree: 1 kB\nbad value\n");
        assert_eq!(m.get("MemTotal"), Some(&100));
        assert!(!m.contains_key("MemAvailable"));
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    #[test]
    fn memory_curves_use_bytes_and_cpu_is_logical_and_not_stale_on_reappearance() {
        let mut c = Collector::default();
        let sample = |c: &mut Collector, text, mem| {
            let mut tel = Telemetry::default();
            c.cpu_memory(&mut tel, text, mem);
            tel.series
                .into_iter()
                .map(|s| (s.id, s.value))
                .collect::<HashMap<_, _>>()
        };
        let mem = "MemTotal: 1024 kB\nMemAvailable: 600 kB\nCached: 200 kB\nSwapTotal: 40 kB\nSwapFree: 30 kB";
        let a = sample(&mut c, "cpu 10 0 0 10 0 0 0 0\ncpu0 10 0 0 10 0 0 0 0", mem);
        assert_eq!(a["cpu:cpu0"], None);
        assert_eq!(a["memory:used"], Some(424. * 1024.));
        assert_eq!(a["memory:cached"], Some(200. * 1024.));
        assert_eq!(a["memory:available"], Some(600. * 1024.));
        assert_eq!(a["memory:swap"], Some(10. * 1024.));
        let b = sample(&mut c, "cpu 20 0 0 40 0 0 0 0", "MemTotal: 1024 kB");
        assert_eq!(b["cpu:cpu"], Some(25.));
        assert_eq!(b["memory:available"], None);
        assert!(!b.contains_key("cpu:cpu0"));
        let c = sample(&mut c, "cpu 30 0 0 40 0 0 0 0\ncpu0 1 0 0 0 0 0 0 0", mem);
        assert_eq!(c["cpu:cpu0"], None);
    }
    #[test]
    fn gpu_utilization_is_independent_of_vram_and_not_summed_across_cards() {
        let mut t = Telemetry::default();
        t.gpu("card0", Some(70), Some((2, 4)));
        t.gpu("driver", Some(95), None);
        t.gpu("unknown", Some(101), None);
        assert_eq!(t.gpu_peak, Some(95));
        assert_eq!(t.primary_gpu, Some(("card0".into(), 70, (2, 4))));
    }
    #[test]
    fn actual_bounded_cpu_and_memory_sources_collect_without_private_process_data() {
        let stat = fs::read_to_string("/proc/stat").unwrap();
        let memory = fs::read_to_string("/proc/meminfo").unwrap();
        let mut collector = Collector::default();
        let mut first = Telemetry::default();
        collector.cpu_memory(&mut first, &stat, &memory);
        std::thread::sleep(Duration::from_millis(40));
        let mut second = Telemetry::default();
        collector.cpu_memory(
            &mut second,
            &fs::read_to_string("/proc/stat").unwrap(),
            &memory,
        );
        assert!(
            second
                .series
                .iter()
                .any(|s| s.id == "cpu:cpu" && s.value.is_some_and(|v| (0.0..=100.0).contains(&v)))
        );
        assert!(
            second
                .series
                .iter()
                .any(|s| s.id == "memory:available" && s.value.is_some_and(|v| v > 0.))
        );
    }
}
