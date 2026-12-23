//! Native Linux telemetry. No privileges or synthetic fallbacks; all rates use monotonic elapsed time.
use super::{cpu_delta, cpu_ticks};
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
#[derive(Clone, Debug)]
pub struct Series {
    pub id: String,
    pub label: String,
    pub unit: &'static str,
    pub value: Option<f64>,
}
#[derive(Clone, Debug)]
pub struct Detail {
    pub section: &'static str,
    pub name: String,
    pub value: String,
}
#[derive(Clone, Debug, Default)]
pub struct Telemetry {
    pub series: Vec<Series>,
    pub details: Vec<Detail>,
}
impl Telemetry {
    fn gauge(
        &mut self,
        id: impl Into<String>,
        label: impl Into<String>,
        unit: &'static str,
        value: Option<f64>,
    ) {
        self.series.push(Series {
            id: id.into(),
            label: label.into(),
            unit,
            value: value.filter(|v| v.is_finite()),
        });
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
    old: HashMap<String, u64>,
    new: HashMap<String, u64>,
}
impl Delta {
    fn counter(&mut self, key: &str, v: Option<u64>) -> Option<u64> {
        let v = v?;
        self.new.insert(key.to_owned(), v);
        v.checked_sub(*self.old.get(key)?)
    }
    fn rate(&mut self, key: &str, v: Option<u64>, elapsed: f64) -> Option<f64> {
        self.counter(key, v)
            .filter(|_| elapsed > 0.)
            .map(|d| d as f64 / elapsed)
    }
    fn advance(&mut self) {
        std::mem::swap(&mut self.old, &mut self.new);
        self.new.clear();
    }
}
#[derive(Default)]
pub(super) struct Collector {
    at: Option<Instant>,
    delta: Delta,
    old_cpu: HashMap<String, (u64, u64)>,
    inventory: Option<(Instant, Vec<Detail>)>,
}
impl Collector {
    pub(super) fn sample(
        &mut self,
        nvml: Option<&Nvml>,
        cpu_stat: &str,
        meminfo: &str,
        now: Instant,
    ) -> Telemetry {
        let elapsed = self
            .at
            .replace(now)
            .map(|p| now.saturating_duration_since(p).as_secs_f64())
            .unwrap_or_default();
        let mut out = Telemetry::default();
        if self
            .inventory
            .as_ref()
            .is_none_or(|(p, _)| now.saturating_duration_since(*p) >= Duration::from_secs(60))
        {
            hardware::inventory(&mut out);
            io_devices::inventory(&mut out);
            self.inventory = Some((now, out.details.clone()));
        } else if let Some((_, cache)) = &self.inventory {
            out.details = cache.clone()
        }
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
            if let Some(cur) = cpu_ticks(&format!("cpu {data}")) {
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
        if let Some(vm) = read("/proc/vmstat") {
            let vm = counters(&vm);
            for (key, label) in [("pswpin", "Swap in"), ("pswpout", "Swap out")] {
                out.gauge(
                    format!("memory:{key}"),
                    label,
                    "pages/s",
                    self.delta.rate(key, vm.get(key).copied(), elapsed),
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
        io_devices::sample(&mut out, &mut self.delta, elapsed);
        hardware::sample(&mut out, nvml);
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
        assert_eq!(d.rate("a", Some(100), 1.), None);
        d.advance();
        assert_eq!(d.rate("a", Some(150), 2.), Some(25.));
        assert_eq!(d.rate("new", Some(500), 1.), None);
        d.advance();
        assert_eq!(d.rate("a", Some(20), 1.), None);
        assert_eq!(d.rate("new", Some(501), 0.), None);
        d.advance();
        d.advance();
        assert_eq!(d.rate("a", Some(99), 1.), None);
    }
    #[test]
    fn proc_values_parse_without_assuming_missing_values_are_zero() {
        let m = counters("MemTotal: 100 kB\nMemFree: 1 kB\nbad value\n");
        assert_eq!(m.get("MemTotal"), Some(&100));
        assert!(!m.contains_key("MemAvailable"));
    }
}
