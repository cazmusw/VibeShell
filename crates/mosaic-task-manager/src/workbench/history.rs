use crate::{
    locale::t,
    processes::{self, Identity, Process},
};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[derive(Clone, Default, PartialEq)]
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
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum HistoryKey {
    Name(String),
    Desktop(String),
}
impl HistoryKey {
    fn value(&self) -> &str {
        match self {
            Self::Name(s) | Self::Desktop(s) => s,
        }
    }
    fn label(&self) -> String {
        match self {
            Self::Desktop(id) => id.clone(),
            Self::Name(n) => format!("{} · {}", n, t("по имени", "by name")),
        }
    }
}
#[derive(Clone, Default, PartialEq)]
pub struct HistoryRow {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub desktop: bool,
    usage: Usage,
}
impl HistoryRow {
    /// 1 = observed time, 2 = CPU time, 3 = total I/O, 4/5 = observed TCP RX/TX,
    /// 6/7 = average/peak resident memory in KiB, 8 = observed process GPU utilization.
    pub fn value(&self, col: usize) -> Option<f64> {
        let v = &self.usage;
        match col {
            1 => Some(v.seconds),
            2 => v.cpu_valid.then_some(v.cpu_seconds),
            3 => v.io_valid.then_some(v.bytes as f64),
            4 => v.tcp_bytes.map(|n| n.0 as f64),
            5 => v.tcp_bytes.map(|n| n.1 as f64),
            6 => (v.rss_weight > 0.).then(|| v.rss_sum / v.rss_weight),
            7 => (v.rss_weight > 0.).then_some(v.peak as f64),
            8 => (v.gpu_weight > 0.).then(|| v.gpu_sum / v.gpu_weight),
            _ => None,
        }
        .filter(|v| v.is_finite())
    }
}
#[derive(Clone, Default, PartialEq)]
pub struct Summary {
    pub rows: Vec<HistoryRow>,
    pub from_day: u64,
    pub started: Option<u64>,
    pub gaps: Vec<(u64, Option<u64>)>,
    pub older_gaps: usize,
}
#[derive(Default)]
struct Coverage {
    started: Option<u64>,
    last: Option<u64>,
    gaps: VecDeque<(u64, Option<u64>)>,
    older_gaps: usize,
}
impl Coverage {
    fn interrupt(&mut self) {
        if let Some(last) = self.last.take() {
            if self.gaps.len() == 12 {
                self.gaps.pop_front();
                self.older_gaps += 1;
            }
            self.gaps.push_back((last, None));
        }
    }
    fn observe(&mut self, now: u64, missed: bool) {
        if missed {
            self.interrupt();
        }
        if let Some((from, end)) = self.gaps.back_mut()
            && end.is_none()
        {
            *end = Some(now.max(*from));
        }
        self.started.get_or_insert(now);
        self.last = Some(now);
    }
}
type Rows = BTreeMap<(u64, HistoryKey), Usage>;
#[derive(Default)]
pub struct Recorder {
    coverage: Coverage,
    rows: Rows,
    pub(crate) icons: crate::table::Icons,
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
            self.coverage = Coverage::default();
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
            self.break_history();
            return Ok(());
        }
        Ok(())
    }
    pub fn break_history(&mut self) {
        self.coverage.interrupt();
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
        if let Ok(wall) = SystemTime::now().duration_since(UNIX_EPOCH) {
            self.coverage.observe(wall.as_secs(), dt > 12.);
        }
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
        let mut current: BTreeMap<(bool, &str), Sample> = BTreeMap::new();
        for p in rows.iter().filter(|p| p.own) {
            let Some(&Counters {
                ticks: was,
                io: was_io,
                tcp: was_tcp,
            }) = previous.get(&p.identity)
            else {
                continue;
            };
            let key = self
                .icons
                .resolve(p)
                .filter(|app| {
                    app.id.len() <= 180
                        && app.id.ends_with(".desktop")
                        && !app.id.contains('/')
                        && !app.id.chars().any(char::is_control)
                })
                .map_or((false, p.name.as_str()), |app| (true, app.id.as_str()));
            let x = current.entry(key).or_default();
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
            (desktop, name),
            Sample {
                ticks,
                ram,
                io,
                gpu,
                tcp,
            },
        ) in current
        {
            if name.len() > 180 {
                continue;
            }
            let key = (
                today,
                if desktop {
                    HistoryKey::Desktop(name.into())
                } else {
                    HistoryKey::Name(name.into())
                },
            );
            if self.rows.len() >= 16_384 && !self.rows.contains_key(&key) {
                continue;
            }
            let v = self.rows.entry(key).or_default();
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
    pub fn summary(&self, days: u64, query: &str) -> Summary {
        let today = day();
        let mut map: BTreeMap<&HistoryKey, Usage> = BTreeMap::new();
        for ((d, name), u) in &self.rows {
            if *d > today || today - *d >= days || !name.value().to_lowercase().contains(query) {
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
        let rows = map
            .into_iter()
            .map(|(key, usage)| {
                let desktop = matches!(key, HistoryKey::Desktop(_));
                let app = desktop.then(|| self.icons.by_id(key.value())).flatten();
                HistoryRow {
                    id: key.value().to_owned(),
                    name: app.map_or_else(|| key.label(), |a| a.name.clone()),
                    desktop,
                    icon: app.and_then(|a| a.icon.clone()),
                    usage,
                }
            })
            .collect();
        Summary {
            rows,
            from_day: today.saturating_sub(days.saturating_sub(1)),
            started: self.coverage.started,
            gaps: self.coverage.gaps.iter().copied().collect(),
            older_gaps: self.coverage.older_gaps,
        }
    }
}
fn persist(path: &Path, rows: &Rows) -> std::io::Result<()> {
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
            let name = n.value().replace(['\n', '\r', '\t'], " ");
            writeln!(
                out,
                "{d}\t{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}{}",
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
                v.tcp_bytes.map(|v| v.1.to_string()).unwrap_or_default(),
                if matches!(n, HistoryKey::Desktop(_)) {
                    "\tdesktop-id"
                } else {
                    ""
                }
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
fn load(path: &Path) -> std::io::Result<Rows> {
    let mut text = String::new();
    fs::File::open(path)?
        .take(4_000_000)
        .read_to_string(&mut text)?;
    let mut result = BTreeMap::new();
    for line in text.lines().take(16_384) {
        let p = line.split('\t').collect::<Vec<_>>();
        if !matches!(p.len(), 12 | 14 | 15)
            || p[1].len() > 180
            || p.len() == 15
                && (p[14] != "desktop-id"
                    || !p[1].ends_with(".desktop")
                    || p[1].contains('/')
                    || p[1].chars().any(char::is_control))
        {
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
                (
                    day,
                    if p.len() == 15 {
                        HistoryKey::Desktop(p[1].into())
                    } else {
                        HistoryKey::Name(p[1].into())
                    },
                ),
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
    fn legacy_name_and_desktop_id_are_separate_and_round_trip_without_private_details() {
        let root = std::env::temp_dir().join(format!("mosaic-history-key-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let path = root.join("history");
        fs::write(
            &path,
            "1\torg.Viewer.desktop\t3\t1\t3\t1\t3\t2\ttrue\ttrue\t0\t0\n",
        )
        .unwrap();
        let mut rows = load(&path).unwrap();
        assert!(rows.contains_key(&(1, HistoryKey::Name("org.Viewer.desktop".into()))));
        rows.insert(
            (1, HistoryKey::Desktop("org.Viewer.desktop".into())),
            Usage {
                seconds: 8.,
                ..Usage::default()
            },
        );
        persist(&path, &rows).unwrap();
        let restored = load(&path).unwrap();
        assert_eq!(restored.len(), 2);
        assert_eq!(
            restored[&(1, HistoryKey::Desktop("org.Viewer.desktop".into()))].seconds,
            8.
        );
        assert_eq!(
            restored[&(1, HistoryKey::Name("org.Viewer.desktop".into()))].seconds,
            3.
        );
        fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn failed_sample_and_quick_pause_do_not_accrue_time_or_counters_across_gap() {
        let mut recorder = Recorder::default();
        let now = Instant::now();
        let mut p = crate::table::stress::fixture(8);
        p.gpu_busy_pct = Some(20);
        p.rss_kib = Some(500);
        let name = HistoryKey::Name(p.name.clone());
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
#[cfg(test)]
mod presentation_tests {
    use super::*;
    #[test]
    fn separate_unknown_from_measured_zero_and_keep_all_rows_in_a_period() {
        let mut r = Recorder::default();
        for n in 0..530 {
            r.rows.insert(
                (day(), HistoryKey::Name(format!("fixture-{n}"))),
                Usage::default(),
            );
        }
        r.rows.insert(
            (day(), HistoryKey::Desktop("org.fixture.desktop".into())),
            Usage {
                cpu_valid: true,
                io_valid: true,
                tcp_bytes: Some((0, 0)),
                ..Default::default()
            },
        );
        let view = r.summary(1, "");
        assert_eq!(view.from_day, day());
        assert_eq!(view.rows.len(), 531);
        let known = view
            .rows
            .iter()
            .find(|r| r.id == "org.fixture.desktop")
            .unwrap();
        assert_eq!(known.value(2), Some(0.));
        assert_eq!(known.value(3), Some(0.));
        assert_eq!(known.value(4), Some(0.));
        assert_eq!(
            view.rows
                .iter()
                .find(|r| r.id == "fixture-0")
                .unwrap()
                .value(2),
            None
        );
    }
    #[test]
    fn missing_intervals_have_explicit_session_only_endpoints() {
        let mut c = Coverage::default();
        c.observe(100, false);
        c.observe(103, false);
        c.interrupt();
        c.interrupt();
        c.observe(111, false);
        c.observe(150, true);
        assert_eq!(c.started, Some(100));
        assert_eq!(
            c.gaps.into_iter().collect::<Vec<_>>(),
            vec![(103, Some(111)), (111, Some(150))]
        );
    }
}
