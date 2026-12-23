//! A read-only view of mounted layers. The report never includes filenames, commands or window titles.
use super::*;
use serde::Serialize;
use std::time::Instant;

#[derive(Default, Serialize)]
struct Record {
    connector: String,
    kind: &'static str,
    state: &'static str,
    reason: &'static str,
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<f64>,
    frame_ms: Option<f64>,
    decoder_pid: Option<u32>,
    decoder_processes: Option<u32>,
    decoder_rss_bytes: Option<u64>,
    decoder_cpu_percent: Option<f64>,
}
#[derive(Serialize)]
struct Snapshot {
    schema_version: u32,
    output_count: usize,
    outputs: Vec<Record>,
}
#[derive(Clone, Copy)]
struct Sample {
    start: u64,
    ticks: u64,
    time: Instant,
}
fn process_stat(text: &str) -> Option<(u32, u64, u64)> {
    let fields: Vec<_> = text.rsplit_once(')')?.1.split_ascii_whitespace().collect();
    Some((
        fields.get(1)?.parse().ok()?,
        fields.get(19)?.parse().ok()?,
        fields
            .get(11)?
            .parse::<u64>()
            .ok()?
            .checked_add(fields.get(12)?.parse().ok()?)?,
    ))
}
#[derive(Clone, Copy)]
struct Reading {
    usage: Sample,
    rss: Option<u64>,
}

fn own_tree(pid: u32, multiprocess: bool, now: Instant) -> Option<BTreeMap<u32, Reading>> {
    let owner = std::process::id();
    let stat = |p: u32| {
        std::fs::read_to_string(format!("/proc/{p}/stat"))
            .ok()
            .and_then(|v| process_stat(&v))
    };
    let (parent, root_start, _) = stat(pid)?;
    if parent != owner {
        return None;
    }
    let mut result = BTreeMap::new();
    let mut todo = vec![(pid, owner)];
    let mut visits = 0usize;
    while let Some((id, expected_parent)) = todo.pop() {
        visits += 1;
        if visits > 128 {
            return None;
        } // Never report an incomplete tree as its total.
        if result.contains_key(&id) {
            continue;
        }
        let Some((actual, start, ticks)) = stat(id) else {
            continue;
        };
        if actual != expected_parent {
            continue;
        }
        let dir = PathBuf::from(format!("/proc/{id}"));
        let rss = std::fs::read_to_string(dir.join("status"))
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|line| line.starts_with("VmRSS:"))?
                    .split_ascii_whitespace()
                    .nth(1)?
                    .parse::<u64>()
                    .ok()?
                    .checked_mul(1024)
            });
        let mut children = std::collections::BTreeSet::new();
        if multiprocess {
            for task in std::fs::read_dir(dir.join("task"))
                .ok()?
                .take(512)
                .flatten()
            {
                if let Ok(c) = std::fs::read_to_string(task.path().join("children")) {
                    children.extend(
                        c.split_ascii_whitespace()
                            .filter_map(|s| s.parse::<u32>().ok()),
                    );
                }
            }
        }
        if !matches!(stat(id),Some((p,s,_)) if p==actual && start==s) {
            continue;
        }
        result.insert(
            id,
            Reading {
                usage: Sample {
                    start,
                    ticks,
                    time: now,
                },
                rss,
            },
        );
        todo.extend(children.into_iter().map(|child| (child, id)));
    }
    if !matches!(stat(pid),Some((p,s,_)) if p==owner && s==root_start) || !result.contains_key(&pid)
    {
        None
    } else {
        Some(result)
    }
}

fn enrich(outputs: &mut [Record]) {
    static PREVIOUS: std::sync::OnceLock<Mutex<BTreeMap<u32, Sample>>> = std::sync::OnceLock::new();
    let Ok(mut previous) = PREVIOUS.get_or_init(Default::default).lock() else {
        return;
    };
    let old = std::mem::take(&mut *previous);
    let mut cached = BTreeMap::new();
    let now = Instant::now();
    for row in outputs {
        let Some(pid) = row.decoder_pid else { continue };
        let result = if let Some(v) = cached.get(&pid) {
            *v
        } else {
            let Some(tree) = own_tree(pid, matches!(row.kind, "web" | "scene2d"), now) else {
                continue;
            };
            let rss = tree
                .values()
                .try_fold(0u64, |sum, r| sum.checked_add(r.rss?));
            let cpu = tree
                .iter()
                .map(|(id, r)| {
                    let prev = old.get(id).filter(|o| o.start == r.usage.start)?;
                    let dt = now.saturating_duration_since(prev.time).as_secs_f64();
                    let hz = rustix::param::clock_ticks_per_second();
                    (hz > 0 && (0.15..=30.).contains(&dt)).then(|| {
                        100. * r.usage.ticks.saturating_sub(prev.ticks) as f64 / (hz as f64 * dt)
                    })
                })
                .sum::<Option<f64>>();
            let count = u32::try_from(tree.len()).ok();
            for (p, r) in tree {
                // A faster, second client must not reset the sampling baseline for everybody.
                let short = old.get(&p).filter(|o| {
                    o.start == r.usage.start
                        && now.saturating_duration_since(o.time).as_millis() < 150
                });
                previous.insert(p, short.copied().unwrap_or(r.usage));
            }
            let v = (rss, cpu, count);
            cached.insert(pid, v);
            v
        };
        (
            row.decoder_rss_bytes,
            row.decoder_cpu_percent,
            row.decoder_processes,
        ) = result;
    }
}
impl Wallpapers {
    pub(crate) async fn runtime_snapshot(&self) -> Result<String, crate::ipc::ApiError> {
        let mut rows = Vec::new();
        {
            let layers = self.layers.borrow();
            for mon in self.monitors.borrow().iter() {
                let Some(name) = mon.connector() else {
                    continue;
                };
                let mut row = Record {
                    connector: name.to_string(),
                    kind: "none",
                    state: "idle",
                    reason: "no_wallpaper",
                    ..Default::default()
                };
                if let Some(out) = layers.get(name.as_str()) {
                    let (kind, size, speed, pid) = out.playback.metrics();
                    row.kind = if kind == "color" && selected_path(&out.preference).is_some() {
                        "unavailable"
                    } else {
                        kind
                    };
                    row.decoder_pid = pid;
                    if let Some((w, h)) = size {
                        row.width = Some(w);
                        row.height = Some(h);
                    }
                    if let Some((fps, ms)) = speed {
                        row.fps = Some(fps);
                        row.frame_ms = Some(ms);
                    }
                    row.reason = self.pause_reason(name.as_str(), &out.preference);
                    row.state = if row.kind == "unavailable" {
                        row.reason = "no_frames";
                        "unavailable"
                    } else if matches!(kind, "color" | "image") {
                        row.reason = "";
                        "static"
                    } else if !row.reason.is_empty() {
                        "paused"
                    } else if speed.is_some() || pid.is_some() {
                        "running"
                    } else {
                        row.reason = "no_frames";
                        "idle"
                    };
                }
                rows.push(row);
            }
        }
        let mut rows = gio::spawn_blocking(move || {
            enrich(&mut rows);
            rows
        })
        .await
        .map_err(|_| crate::ipc::ApiError::Failed("renderer probe unavailable".into()))?;
        rows.sort_by(|a, b| a.connector.cmp(&b.connector));
        toml::to_string(&Snapshot {
            schema_version: 1,
            output_count: rows.len(),
            outputs: rows,
        })
        .map_err(|_| crate::ipc::ApiError::Failed("cannot encode renderer snapshot".into()))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stat_handles_spaces_and_parens() {
        let mut f = vec!["0"; 24];
        f[0] = "S";
        f[1] = "123";
        f[11] = "7";
        f[12] = "4";
        f[19] = "999";
        assert_eq!(
            process_stat(&format!("1 (x (x)) {}", f.join(" "))),
            Some((123, 999, 11))
        );
        assert_eq!(process_stat("broken"), None);
    }
}
