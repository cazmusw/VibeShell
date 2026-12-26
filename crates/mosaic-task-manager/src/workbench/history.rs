use crate::{
    locale::t,
    processes::{self, Identity, Process},
};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[derive(Clone, Default)]
pub struct Usage {
    pub seconds: f64,
    pub cpu_seconds: f64,
    pub rss_sum: f64,
    pub rss_weight: f64,
    pub peak: u64,
    pub bytes: u64,
    pub io_valid: bool,
    pub tcp_bytes: Option<(u64, u64)>,
    pub cpu_valid: bool,
    pub gpu_sum: f64,
    pub gpu_weight: f64,
}
#[derive(Clone, Copy)]
struct Counters {
    ticks: u64,
    io: Option<(u64, u64)>,
    tcp: Option<(u64, u64)>,
}
fn net_add(lhs: Option<(u64, u64)>, rhs: Option<(u64, u64)>) -> Option<(u64, u64)> {
    match (lhs, rhs) {
        (Some((a, b)), Some((c, d))) => Some((a.saturating_add(c), b.saturating_add(d))),
        (v, None) | (None, v) => v,
    }
}
#[derive(Default)]
pub struct Recorder {
    pub rows: BTreeMap<(u64, String), Usage>,
    last: Option<Instant>,
    saved: Option<Instant>,
    ready: bool,
    dirty: bool,
    epoch: u64,
    previous: HashMap<Identity, Counters>,
}
fn path() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| gtk::glib::home_dir().join(".local/state"))
        .join("mosaic-task-manager/app-history-v1.tsv")
}
pub fn day() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 86_400
}
impl Recorder {
    pub fn maintain(&mut self, enabled: bool, epoch: u64) -> std::io::Result<()> {
        let path = path();
        if !self.ready {
            match load(&path) {
                Ok(rows) => self.rows = rows,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            self.ready = true;
        }
        if self.epoch != epoch {
            self.rows.clear();
            self.dirty = false;
            self.previous.clear();
            self.epoch = epoch;
            self.last = None;
            if let Err(e) = fs::remove_file(&path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(e);
            }
        }
        let today = day();
        self.rows.retain(|(d, _), _| *d <= today && today - *d < 7);
        if !enabled {
            if self.dirty {
                persist(&path, &self.rows)?;
                self.saved = None;
                self.dirty = false;
            }
            self.last = None;
            self.previous.clear();
            return Ok(());
        }
        Ok(())
    }
    pub fn break_history(&mut self) {
        self.last = None;
        self.previous.clear();
    }
    pub fn observe_at(
        &mut self,
        epoch: u64,
        rows: &[Process],
        now: Instant,
    ) -> std::io::Result<()> {
        self.maintain(true, epoch)?;
        self.accumulate(day(), rows, now);
        if self.dirty
            && self
                .saved
                .is_none_or(|s| now.saturating_duration_since(s) >= Duration::from_secs(30))
        {
            persist(&path(), &self.rows)?;
            self.saved = Some(now);
            self.dirty = false;
        }
        Ok(())
    }
    fn accumulate(&mut self, today: u64, rows: &[Process], now: Instant) {
        let dt = self
            .last
            .replace(now)
            .map(|p| now.saturating_duration_since(p).as_secs_f64())
            .unwrap_or_default();
        let previous = std::mem::replace(
            &mut self.previous,
            rows.iter()
                .filter(|p| p.own)
                .map(|p| {
                    (
                        p.identity,
                        Counters {
                            ticks: p.ticks,
                            io: p.io,
                            tcp: p.tcp_observed_bytes,
                        },
                    )
                })
                .collect(),
        );
        if dt == 0. || dt > 12. {
            return;
        }
        #[derive(Default)]
        struct Sample {
            ticks: Option<u64>,
            ram: Option<u64>,
            io: Option<u64>,
            gpu: Option<u32>,
            tcp: Option<(u64, u64)>,
        }
        let mut current: BTreeMap<&str, Sample> = BTreeMap::new();
        for p in rows.iter().filter(|p| p.own) {
            let Some(&Counters {
                ticks: was,
                io: was_io,
                tcp: was_tcp,
            }) = previous.get(&p.identity)
            else {
                continue;
            };
            let x = current.entry(p.name.as_str()).or_default();
            if let Some(ticks) = p.ticks.checked_sub(was) {
                x.ticks = Some(x.ticks.unwrap_or(0).saturating_add(ticks));
            }
            if let Some(rss) = p.rss_kib {
                x.ram = Some(x.ram.unwrap_or(0).saturating_add(rss));
            }
            if let Some(((r, w), (br, bw))) = p.io.zip(was_io)
                && let Some(n) = r
                    .checked_sub(br)
                    .zip(w.checked_sub(bw))
                    .map(|(r, w)| r.saturating_add(w))
            {
                x.io = Some(x.io.unwrap_or(0).saturating_add(n));
            }
            if let Some(((rx, tx), (a, b))) = p.tcp_observed_bytes.zip(was_tcp) {
                x.tcp = net_add(x.tcp, rx.checked_sub(a).zip(tx.checked_sub(b)));
            }
            if let Some(g) = p.gpu_busy_pct {
                x.gpu = Some(x.gpu.unwrap_or(0).max(g));
            }
        }
        let hz = processes::ticks_per_second();
        for (
            name,
            Sample {
                ticks,
                ram,
                io,
                gpu,
                tcp,
            },
        ) in current
        {
            if name.len() > 180
                || self.rows.len() >= 16_384 && !self.rows.contains_key(&(today, name.to_owned()))
            {
                continue;
            }
            let v = self.rows.entry((today, name.to_owned())).or_default();
            self.dirty = true;
            v.seconds += dt;
            v.tcp_bytes = net_add(v.tcp_bytes, tcp);
            if let Some((ticks, hz)) = ticks.zip(hz) {
                v.cpu_seconds += ticks as f64 / hz as f64;
                v.cpu_valid = true;
            }
            if let Some(gpu) = gpu {
                v.gpu_sum += f64::from(gpu) * dt;
                v.gpu_weight += dt;
            }
            if let Some(r) = ram {
                v.rss_sum += r as f64 * dt;
                v.rss_weight += dt;
                v.peak = v.peak.max(r);
            }
            if let Some(io) = io {
                v.bytes = v.bytes.saturating_add(io);
                v.io_valid = true;
            }
        }
    }
    pub fn summary(&self, days: u64, query: &str) -> String {
        let today = day();
        let mut map: BTreeMap<&str, Usage> = BTreeMap::new();
        for ((d, name), u) in &self.rows {
            if *d > today || today - *d >= days || !name.to_lowercase().contains(query) {
                continue;
            }
            let x = map.entry(name).or_default();
            x.seconds += u.seconds;
            x.tcp_bytes = net_add(x.tcp_bytes, u.tcp_bytes);
            x.cpu_seconds += u.cpu_seconds;
            x.rss_sum += u.rss_sum;
            x.rss_weight += u.rss_weight;
            x.peak = x.peak.max(u.peak);
            x.bytes = x.bytes.saturating_add(u.bytes);
            x.cpu_valid |= u.cpu_valid;
            x.io_valid |= u.io_valid;
            x.gpu_sum += u.gpu_sum;
            x.gpu_weight += u.gpu_weight;
        }
        let mut ordered = map.into_iter().collect::<Vec<_>>();
        ordered.sort_by(|a, b| b.1.cpu_seconds.total_cmp(&a.1.cpu_seconds));
        if ordered.is_empty() {
            return t("За этот период записей нет.", "No samples for this period.").to_owned();
        }
        ordered
            .iter()
            .take(500)
            .map(|(name, v)| {
                format!(
                    "{name}  ·  {:.0} {}  ·  CPU {}  ·  {} {}  ·  {} {}  ·  I/O {}  ·  GPU {}  ·  TCP {}",
                    v.seconds,
                    t("с", "s"),
                    if v.cpu_valid {
                        format!("{:.1} s", v.cpu_seconds)
                    } else {
                        "—".into()
                    },
                    t("средняя RAM", "mean RAM"),
                    if v.rss_weight > 0. {
                        format!("{:.1} MiB", v.rss_sum / v.rss_weight / 1024.)
                    } else {
                        "—".into()
                    },
                    t("пик", "peak"),
                    if v.rss_weight > 0. {
                        format!("{:.1} MiB", v.peak as f64 / 1024.)
                    } else {
                        "—".into()
                    },
                    if v.io_valid {
                        format!("{:.1} MiB", v.bytes as f64 / 1048576.)
                    } else {
                        "—".into()
                    },
                    if v.gpu_weight > 0. {
                        format!("{:.1}%", v.gpu_sum / v.gpu_weight)
                    } else {
                        "—".into()
                    }, v.tcp_bytes.map_or_else(|| "—".into(), |(rx,tx)|format!("↓ {} ↑ {}",super::quick::fmt(rx as f64,"B"),super::quick::fmt(tx as f64,"B")))
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}
fn persist(path: &Path, rows: &BTreeMap<(u64, String), Usage>) -> std::io::Result<()> {
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".history-{}-{}.tmp",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let mut out = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let res = (|| {
        for ((d, n), v) in rows {
            let name = n.replace(['\n', '\r', '\t'], " ");
            writeln!(
                out,
                "{d}\t{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                v.seconds,
                v.cpu_seconds,
                v.rss_sum,
                v.rss_weight,
                v.peak,
                v.bytes,
                v.io_valid,
                v.cpu_valid,
                v.gpu_sum,
                v.gpu_weight,
                v.tcp_bytes.map(|v| v.0.to_string()).unwrap_or_default(),
                v.tcp_bytes.map(|v| v.1.to_string()).unwrap_or_default()
            )?;
        }
        out.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}
fn load(path: &Path) -> std::io::Result<BTreeMap<(u64, String), Usage>> {
    let mut text = String::new();
    fs::File::open(path)?
        .take(4_000_000)
        .read_to_string(&mut text)?;
    let mut result = BTreeMap::new();
    for line in text.lines().take(16_384) {
        let p = line.split('\t').collect::<Vec<_>>();
        if !matches!(p.len(), 12 | 14) || p[1].len() > 180 {
            continue;
        }
        if let (
            Ok(day),
            Ok(seconds),
            Ok(cpu_seconds),
            Ok(rss_sum),
            Ok(rss_weight),
            Ok(peak),
            Ok(bytes),
        ) = (
            p[0].parse(),
            p[2].parse(),
            p[3].parse(),
            p[4].parse(),
            p[5].parse(),
            p[6].parse(),
            p[7].parse(),
        ) {
            result.insert(
                (day, p[1].to_owned()),
                Usage {
                    seconds,
                    cpu_seconds,
                    rss_sum,
                    rss_weight,
                    peak,
                    bytes,
                    io_valid: p[8] == "true",
                    tcp_bytes: p
                        .get(12)
                        .and_then(|v| v.parse().ok())
                        .zip(p.get(13).and_then(|v| v.parse().ok())),
                    cpu_valid: p[9] == "true",
                    gpu_sum: p[10].parse().unwrap_or_default(),
                    gpu_weight: p[11].parse().unwrap_or_default(),
                },
            );
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_sample_and_quick_pause_do_not_accrue_time_or_counters_across_gap() {
        let mut recorder = Recorder::default();
        let now = Instant::now();
        let mut p = crate::table::stress::fixture(8);
        p.gpu_busy_pct = Some(20);
        p.rss_kib = Some(500);
        let name = p.name.clone();
        let mut accept = |rec: &mut Recorder, secs: u64, ticks: u64| {
            p.ticks = ticks;
            rec.accumulate(
                123,
                std::slice::from_ref(&p),
                now + Duration::from_secs(secs),
            );
        };
        accept(&mut recorder, 0, 10);
        accept(&mut recorder, 1, 20);
        recorder.break_history(); // collection returned an error, never observe stale previous rows
        accept(&mut recorder, 3, 200);
        assert_eq!(recorder.rows[&(123, name.clone())].seconds, 1.);
        recorder.break_history(); // quick Pause -> resume
        accept(&mut recorder, 4, 300);
        accept(&mut recorder, 5, 310);
        let v = &recorder.rows[&(123, name)];
        assert_eq!(v.seconds, 2.);
        assert_eq!(v.rss_weight, 2.);
        assert_eq!(v.rss_sum, 1000.);
        assert_eq!(v.gpu_weight, 2.);
        assert_eq!(v.gpu_sum, 40.);
        assert!(recorder.dirty);
        if let Some(hz) = processes::ticks_per_second() {
            assert!((v.cpu_seconds - 20. / hz as f64).abs() < 1e-8);
        }
    }
}
