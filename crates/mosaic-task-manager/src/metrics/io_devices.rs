use super::*;
use std::collections::{BTreeMap, BTreeSet};
fn disk(p: &Path) -> bool {
    p.join("device").exists() && !p.join("partition").exists()
}
fn unescape_mount(s: &str) -> String {
    s.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}
pub(super) fn inventory(o: &mut Telemetry) {
    let mut ids: BTreeMap<String, String> = BTreeMap::new();
    for d in entries("/sys/block").into_iter().filter(|p| disk(p)) {
        let id = name(&d);
        if let Some(v) = read(d.join("dev")) {
            ids.insert(v, id.clone());
        }
        let mut parts = Vec::new();
        for p in entries(&d) {
            if p.join("partition").is_file() {
                parts.push(name(&p));
                if let Some(v) = read(p.join("dev")) {
                    ids.insert(v, id.clone());
                }
            }
        }
        let model = read(d.join("device/model")).unwrap_or_default();
        let kind = if id.starts_with("nvme") {
            "NVMe"
        } else {
            match number(d.join("queue/rotational")) {
                Some(1) => "HDD",
                Some(0) => "non-rotational",
                _ => "block device",
            }
        };
        let capacity = number(d.join("size"))
            .and_then(|n| n.checked_mul(512))
            .map(bytes)
            .unwrap_or_default();
        o.detail(
            "storage",
            &id,
            format!("{model} {kind} {capacity}").trim().to_owned(),
        );
        if !parts.is_empty() {
            o.detail("storage", format!("{id} partitions"), parts.join(", "))
        }
    }
    if let Some(mounts) = read("/proc/self/mountinfo") {
        for line in mounts.lines() {
            let Some((left, right)) = line.split_once(" - ") else {
                continue;
            };
            let mut fields = left.split_whitespace();
            let Some(dev) = fields.nth(2) else { continue };
            let Some(id) = ids.get(dev) else { continue };
            let Some(path) = fields.nth(1).map(unescape_mount) else {
                continue;
            };
            let fs = right.split_whitespace().next().unwrap_or("");
            let space = rustix::fs::statvfs(path.as_str())
                .ok()
                .and_then(|v| v.f_bavail.checked_mul(v.f_frsize))
                .map(|n| format!(", {} available", bytes(n)))
                .unwrap_or_default();
            o.detail(
                "storage",
                format!("{id} mount"),
                format!("{path} ({fs}{space})"),
            );
        }
    }
    let mut addresses: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    if let Ok(text) =
        super::super::catalog::command("ip", &["-o", "addr", "show"], Duration::from_secs(2))
    {
        for l in text.lines() {
            let mut f = l.split_whitespace();
            let _idx = f.next();
            let (Some(dev), Some(k), Some(v)) = (f.next(), f.next(), f.next()) else {
                continue;
            };
            if k == "inet" || k == "inet6" {
                addresses
                    .entry(dev.split('@').next().unwrap_or(dev).to_owned())
                    .or_default()
                    .insert(v.to_owned());
            }
        }
    }
    for p in entries("/sys/class/net") {
        let id = name(&p);
        let kind = if p.join("wireless").is_dir() {
            "Wi-Fi"
        } else if number(p.join("type")) == Some(772) {
            "Loopback"
        } else if p.join("device").exists() {
            "Ethernet / physical"
        } else {
            "Virtual"
        };
        o.detail("network", &id, kind);
        if let Some(v) = read(p.join("address")) {
            o.detail("network", format!("{id} MAC"), v)
        }
        if let Some(v) = addresses.get(&id) {
            o.detail(
                "network",
                format!("{id} IP"),
                v.iter().cloned().collect::<Vec<_>>().join(", "),
            )
        }
    }
}
pub(super) fn sample(o: &mut Telemetry, d: &mut Delta, sources: &mut source_generation::Tracker) {
    sample_from(o, d, sources, Path::new("/proc"), Path::new("/sys"), |_| {
        Instant::now()
    });
}
fn sample_from(
    o: &mut Telemetry,
    d: &mut Delta,
    sources: &mut source_generation::Tracker,
    proc_root: &Path,
    sys_root: &Path,
    mut clock: impl FnMut(&Path) -> Instant,
) {
    // Powercap reports accumulated microjoules, not instantaneous watts. Baseline,
    // permission failures and wraps have no reported power until the next valid delta.
    for package in entries(sys_root.join("class/powercap")) {
        if !package.join("energy_uj").is_file() {
            continue;
        }
        let id = name(&package);
        let source = sources.begin(&package, false);
        let Some(energy) = number(package.join("energy_uj")) else {
            continue;
        };
        let at = clock(&package.join("energy_uj"));
        let label = read(package.join("name")).unwrap_or_else(|| id.clone());
        let generation = source.and_then(|ticket| sources.finish(ticket));
        let power = generation
            .as_ref()
            .and_then(|g| d.rate(&format!("power:energy:{id}@{g}"), Some(energy), at))
            .map(|v| v / 1e6);
        o.gauge_generation(
            format!("power:rapl:{id}"),
            format!("{label} power"),
            "W",
            power,
            generation,
        );
    }
    // bracketing the single /proc/net/dev read with sysfs interface generation
    // checks prevents a hotplug/rename from seeding a new device with old counters.
    let mut before: BTreeMap<_, _> = entries(sys_root.join("class/net"))
        .into_iter()
        .map(|p| {
            (
                name(&p),
                (
                    number(p.join("ifindex")).filter(|v| *v > 0),
                    p.join("device").exists(),
                ),
            )
        })
        .collect();
    if let Some(lines) = read(proc_root.join("net/dev")) {
        let observed_at = clock(&proc_root.join("net/dev"));
        for l in lines.lines() {
            let Some((id, v)) = l.trim().split_once(':') else {
                continue;
            };
            let id = id.trim();
            let p = sys_root.join("class/net").join(id);
            let (generation, was_physical) = before.remove(id).unwrap_or_default();
            let physical = was_physical || p.join("device").exists();
            let stable = generation.filter(|g| number(p.join("ifindex")) == Some(*g));
            let f: Vec<_> = v.split_whitespace().map(str::parse::<u64>).collect();
            if f.len() < 16 {
                if physical {
                    o.physical_links.push(None, None);
                }
                continue;
            }
            let n = |i: usize| f[i].as_ref().ok().copied();
            let counter_id = stable.map(|generation| format!("network:{id}@{generation}"));
            let source = stable.map(|generation| format!("ifindex:{generation}"));
            let mut observed = [None; 2];
            for (slot, (i, key, label)) in [(0, "rx", "receive"), (8, "tx", "send")]
                .into_iter()
                .enumerate()
            {
                let tag = format!("network:{id}:{key}");
                let val = counter_id.as_ref().and_then(|counter_id| {
                    d.rate(&format!("{counter_id}:{key}"), n(i), observed_at)
                });
                observed[slot] = val;
                o.gauge_generation(tag, format!("{id} {label}"), "B/s", val, source.clone());
                if let Some(v) = n(i).filter(|_| stable.is_some()) {
                    o.detail("network", format!("{id} total {label}"), bytes(v))
                }
            }
            if physical {
                o.physical_links.push(observed[0], observed[1]);
            }
            if let Some(v) = read(p.join("operstate")) {
                o.detail("network", format!("{id} state"), v)
            }
            if let Some(speed) = number(p.join("speed")).filter(|v| *v > 0) {
                o.detail("network", format!("{id} link"), format!("{speed} Mbit/s"))
            }
            for (i, s) in [
                (2, "RX errors"),
                (3, "RX dropped"),
                (10, "TX errors"),
                (11, "TX dropped"),
            ] {
                if let Some(v) = n(i).filter(|_| stable.is_some()) {
                    o.detail("network", format!("{id} {s}"), v.to_string());
                }
            }
        }
    }
    if before.values().any(|(_, physical)| *physical) {
        o.physical_links.push(None, None);
    }
    if let Some(lines) = read(proc_root.join("net/wireless")) {
        for l in lines.lines() {
            if let Some((id, raw)) = l.split_once(':')
                && let Some(v) = raw
                    .split_whitespace()
                    .nth(2)
                    .and_then(|x| x.trim_end_matches('.').parse::<f64>().ok())
            {
                // WEXT's legacy driver field can be relative; only label a negative reading as dBm.
                let id = id.trim();
                o.detail(
                    "network",
                    format!("{id} signal"),
                    if v < 0. {
                        format!("{v:.0} dBm")
                    } else {
                        format!("{v:.0} (driver units)")
                    },
                );
            }
        }
    }
    for dev in entries(sys_root.join("block")) {
        let id = name(&dev);
        if id.starts_with("zram") {
            if let Some(text) = read(dev.join("mm_stat")) {
                let fields: Vec<_> = text
                    .split_whitespace()
                    .take(3)
                    .filter_map(|s| s.parse::<u64>().ok())
                    .collect();
                if fields.len() == 3 {
                    o.detail(
                        "memory",
                        format!("{id} original / compressed / allocated"),
                        format!(
                            "{} / {} / {}",
                            bytes(fields[0]),
                            bytes(fields[1]),
                            bytes(fields[2])
                        ),
                    );
                }
            }
            continue;
        }
        if !disk(&dev) {
            continue;
        }
        // diskseq distinguishes hotplug even when the new disk has the same
        // visible name and larger counters; lack of diskseq means no safe rate.
        let generation = number(dev.join("diskseq")).filter(|v| *v > 0);
        let Some(stats) = read(dev.join("stat")) else {
            o.physical_disks.push(None, None);
            continue;
        };
        let observed_at = clock(&dev.join("stat"));
        let stable = generation.filter(|g| number(dev.join("diskseq")) == Some(*g));
        let n: Vec<_> = stats
            .split_whitespace()
            .take(11)
            .map(str::parse::<u64>)
            .collect();
        if n.len() < 11 {
            o.physical_disks.push(None, None);
            continue;
        }
        let counter_id = stable.map(|generation| format!("storage:{id}@{generation}"));
        let source = stable.map(|generation| format!("diskseq:{generation}"));
        let number = |i: usize| n[i].as_ref().ok().copied();
        let mut observed = [None; 2];
        for (slot, (idx, id_end, label)) in [(2, "read", "read"), (6, "write", "write")]
            .into_iter()
            .enumerate()
        {
            let key = format!("storage:{id}:{id_end}");
            let rate = counter_id.as_ref().and_then(|counter_id| {
                d.rate(
                    &format!("{counter_id}:{id_end}"),
                    number(idx).and_then(|v| v.checked_mul(512)),
                    observed_at,
                )
            });
            observed[slot] = rate;
            o.gauge_generation(key, format!("{id} {label}"), "B/s", rate, source.clone())
        }
        o.physical_disks.push(observed[0], observed[1]);
        let ops = number(0).zip(number(4)).and_then(|(a, b)| a.checked_add(b));
        let op_rate = counter_id
            .as_ref()
            .and_then(|counter_id| d.rate(&format!("{counter_id}:iops"), ops, observed_at));
        let op_delta = counter_id
            .as_ref()
            .and_then(|counter_id| d.counter(&format!("{counter_id}:ops"), ops, observed_at));
        o.gauge_generation(
            format!("storage:{id}:iops"),
            format!("{id} IOPS"),
            "IOPS",
            op_rate,
            source.clone(),
        );
        let times = number(3).zip(number(7)).and_then(|(a, b)| a.checked_add(b));
        let time_delta = counter_id
            .as_ref()
            .and_then(|counter_id| d.counter(&format!("{counter_id}:ticks"), times, observed_at));
        o.gauge_generation(
            format!("storage:{id}:await"),
            format!("{id} mean I/O time"),
            "ms",
            op_delta
                .zip(time_delta)
                .filter(|(ops, _)| *ops > 0)
                .map(|(ops, ms)| ms as f64 / ops as f64),
            source.clone(),
        );
        let busy = counter_id
            .as_ref()
            .and_then(|counter_id| d.rate(&format!("{counter_id}:active"), number(9), observed_at))
            .map(|ms| (ms / 10.).min(100.));
        o.gauge_generation(
            format!("storage:{id}:busy"),
            format!("{id} active time"),
            "%",
            busy,
            source,
        );
    }
}

#[cfg(test)]
mod fixture_tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn rates_use_observation_times_and_never_a_frame_start_before_slow_inventory() {
        let base = std::env::temp_dir().join(format!(
            "mosaic-observed-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&base).unwrap();
        let root = Fixture(base);
        let p = root.0.join("proc");
        let s = root.0.join("sys");
        fs::create_dir_all(p.join("net")).unwrap();
        fs::create_dir_all(s.join("class/net/ether/device")).unwrap();
        fs::write(s.join("class/net/ether/ifindex"), "7").unwrap();
        let mut d = Delta::default();
        let mut sources = source_generation::Tracker::default();
        let start = Instant::now();
        for (frame_ms, observed_ms, bytes) in [
            (0, 0, 0),
            (500, 500, 50),
            (1000, 3000, 300),
            (3500, 3500, 350),
        ] {
            let line = format!("{bytes} 0 0 0 0 0 0 0 {bytes} 0 0 0 0 0 0 0");
            fs::write(p.join("net/dev"), format!("ether: {line}\n")).unwrap();
            let mut out = Telemetry::default();
            sample_from(&mut out, &mut d, &mut sources, &p, &s, |_| {
                start + Duration::from_millis(observed_ms)
            });
            d.advance();
            sources.advance();
            assert_eq!(
                out.physical_links.value(),
                (observed_ms > 0).then_some((100, 100)),
                "frame started at {frame_ms}ms, counter sampled at {observed_ms}ms"
            );
        }
    }
    #[test]
    fn changed_or_missing_generation_cannot_establish_a_comparable_baseline() {
        let base = std::env::temp_dir().join(format!(
            "mosaic-replaced-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&base).unwrap();
        let root = Fixture(base);
        let p = root.0.join("proc");
        let s = root.0.join("sys");
        fs::create_dir_all(p.join("net")).unwrap();
        fs::create_dir_all(s.join("class/net/ether/device")).unwrap();
        fs::create_dir_all(s.join("block/ssd/device")).unwrap();
        let n = s.join("class/net/ether/ifindex");
        let k = s.join("block/ssd/diskseq");
        let mut d = Delta::default();
        let mut sources = source_generation::Tracker::default();
        let start = Instant::now();
        let mut sample = |step: u64, generation: Option<u64>, replace: bool| {
            let write_gen = |g: &Path, generation: Option<u64>| {
                if let Some(v) = generation {
                    fs::write(g, v.to_string()).unwrap();
                } else {
                    let _ = fs::remove_file(g);
                }
            };
            write_gen(&n, generation);
            write_gen(&k, generation);
            let sectors = 100 + step * 20;
            let bytes = 200 + step * 30;
            fs::write(
                s.join("block/ssd/stat"),
                format!("2 0 {sectors} 0 3 0 {sectors} 0 0 20 0"),
            )
            .unwrap();
            let line = format!("{bytes} 0 0 0 0 0 0 0 {bytes} 0 0 0 0 0 0 0");
            fs::write(p.join("net/dev"), format!("ether: {line}\n")).unwrap();
            let mut out = Telemetry::default();
            sample_from(&mut out, &mut d, &mut sources, &p, &s, |file| {
                // Simulate identity replacement immediately after reading counters.
                if replace {
                    if file.ends_with("net/dev") {
                        write_gen(&n, Some(2));
                    }
                    if file.ends_with("ssd/stat") {
                        write_gen(&k, Some(2));
                    }
                }
                start + Duration::from_secs(step)
            });
            d.advance();
            sources.advance();
            (out.physical_links.value(), out.physical_disks.value())
        };
        assert_eq!(sample(0, Some(1), false), (None, None));
        assert_eq!(
            sample(1, Some(1), false),
            (Some((30, 30)), Some((10240, 10240)))
        );
        assert_eq!(sample(2, Some(1), true), (None, None));
        assert_eq!(
            sample(3, Some(2), false),
            (None, None),
            "unstable frame cannot seed new generation"
        );
        assert_eq!(
            sample(4, Some(2), false),
            (Some((30, 30)), Some((10240, 10240)))
        );
        assert_eq!(sample(5, None, false), (None, None));
        assert_eq!(
            sample(6, None, false),
            (None, None),
            "missing id must not use a name-only baseline"
        );
    }
    #[test]
    fn physical_sums_share_observations_and_exclude_stacked_networks_partitions_and_resets() {
        use std::{
            os::unix::fs::DirBuilderExt,
            time::{SystemTime, UNIX_EPOCH},
        };
        let base = std::env::temp_dir().join(format!(
            "mosaic-device-sample-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::DirBuilder::new().mode(0o700).create(&base).unwrap();
        let root = Fixture(base);
        let p = root.0.join("proc");
        let s = root.0.join("sys");
        fs::create_dir_all(p.join("net")).unwrap();
        for path in [
            "block/ssd/device",
            "block/ssd1/device",
            "class/net/ether/device",
            "class/net/bridge",
        ] {
            fs::create_dir_all(s.join(path)).unwrap();
        }
        fs::write(s.join("block/ssd1/partition"), "1").unwrap();
        let put = |read: u64, write: u64, rx: u64, tx: u64| {
            let stat = format!("2 0 {read} 0 3 0 {write} 0 0 20 0\n");
            fs::write(s.join("block/ssd/stat"), &stat).unwrap();
            fs::write(s.join("block/ssd1/stat"), &stat).unwrap();
            let line = format!("{rx} 0 0 0 0 0 0 0 {tx} 0 0 0 0 0 0 0");
            fs::write(
                p.join("net/dev"),
                format!("ether: {line}\nbridge: {line}\n"),
            )
            .unwrap();
        };
        let mut d = Delta::default();
        let mut sources = source_generation::Tracker::default();
        let mut step = 0;
        let start = Instant::now();
        let mut go = || {
            let at = start + Duration::from_secs(step * 2);
            step += 1;
            let mut o = Telemetry::default();
            sample_from(&mut o, &mut d, &mut sources, &p, &s, |_| at);
            d.advance();
            sources.advance();
            o
        };
        fs::write(s.join("class/net/ether/ifindex"), "7").unwrap();
        fs::write(s.join("class/net/bridge/ifindex"), "8").unwrap();
        fs::write(s.join("block/ssd/diskseq"), "3").unwrap();
        put(100, 50, 200, 40);
        let first = go();
        assert_eq!(first.physical_disks.value(), None);
        assert_eq!(first.physical_links.value(), None);
        put(104, 56, 260, 50);
        let second = go();
        let source = |t: &Telemetry, id: &str| {
            t.series
                .iter()
                .find(|s| s.id == id)
                .and_then(|s| s.generation.clone())
        };
        assert_eq!(source(&first, "network:ether:rx"), Some("ifindex:7".into()));
        assert_eq!(
            source(&second, "network:ether:rx"),
            Some("ifindex:7".into())
        );
        assert_eq!(
            source(&second, "storage:ssd:read"),
            Some("diskseq:3".into())
        );
        assert_eq!(second.physical_disks.value(), Some((1024, 1536)));
        assert_eq!(second.physical_links.value(), Some((30, 5)));
        assert_eq!(
            second
                .series
                .iter()
                .find(|s| s.id == "network:bridge:rx")
                .unwrap()
                .value,
            Some(30.)
        );
        assert!(!second.series.iter().any(|s| s.id == "storage:ssd1:read"));
        // A newly attached device may reuse the same name with *larger* counters.
        fs::write(s.join("class/net/ether/ifindex"), "9").unwrap();
        fs::write(s.join("block/ssd/diskseq"), "7").unwrap();
        put(408, 60, 9000, 700);
        let swapped = go();
        assert_eq!(
            source(&swapped, "storage:ssd:read"),
            Some("diskseq:7".into())
        );
        assert_eq!(
            source(&swapped, "network:ether:rx"),
            Some("ifindex:9".into())
        );
        assert_eq!(swapped.physical_disks.value(), None, "new disk generation");
        assert_eq!(swapped.physical_links.value(), None, "new link generation");
        put(102, 58, 1, 55);
        let reset = go();
        assert_eq!(reset.physical_disks.value(), None);
        assert_eq!(reset.physical_links.value(), None);
        put(102, 58, 1, 55);
        fs::create_dir_all(s.join("block/plugged/device")).unwrap();
        assert_eq!(go().physical_disks.value(), None);
        fs::write(s.join("block/plugged/diskseq"), "9").unwrap();
        fs::write(s.join("block/plugged/stat"), "0 0 0 0 0 0 0 0 0 0 0").unwrap();
        assert_eq!(go().physical_disks.value(), None);
        assert_eq!(go().physical_disks.value(), Some((0, 0)));
    }
}
