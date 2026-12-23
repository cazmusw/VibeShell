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
pub(super) fn sample(o: &mut Telemetry, d: &mut Delta, secs: f64) {
    // Powercap reports accumulated microjoules, not instantaneous watts. Baseline,
    // permission failures and wraps have no reported power until the next valid delta.
    for package in entries("/sys/class/powercap") {
        if !package.join("energy_uj").is_file() {
            continue;
        }
        let id = name(&package);
        let Some(energy) = number(package.join("energy_uj")) else {
            continue;
        };
        let label = read(package.join("name")).unwrap_or_else(|| id.clone());
        let power = d
            .rate(&format!("power:energy:{id}"), Some(energy), secs)
            .map(|v| v / 1e6);
        o.gauge(
            format!("power:rapl:{id}"),
            format!("{label} power"),
            "W",
            power,
        );
    }
    if let Some(lines) = read("/proc/net/dev") {
        for l in lines.lines() {
            let Some((id, v)) = l.trim().split_once(':') else {
                continue;
            };
            let id = id.trim();
            let f: Vec<_> = v.split_whitespace().map(str::parse::<u64>).collect();
            if f.len() < 16 {
                continue;
            }
            let n = |i: usize| f[i].as_ref().ok().copied();
            for (i, key, label) in [(0, "rx", "receive"), (8, "tx", "send")] {
                let tag = format!("network:{id}:{key}");
                let val = d.rate(&tag, n(i), secs);
                o.gauge(tag, format!("{id} {label}"), "B/s", val);
                if let Some(v) = n(i) {
                    o.detail("network", format!("{id} total {label}"), bytes(v))
                }
            }
            let p = Path::new("/sys/class/net").join(id);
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
                if let Some(v) = n(i) {
                    o.detail("network", format!("{id} {s}"), v.to_string());
                }
            }
        }
    }
    if let Some(lines) = read("/proc/net/wireless") {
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
    for dev in entries("/sys/block") {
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
        let Some(stats) = read(dev.join("stat")) else {
            continue;
        };
        let n: Vec<_> = stats
            .split_whitespace()
            .take(11)
            .map(str::parse::<u64>)
            .collect();
        if n.len() < 11 {
            continue;
        }
        let number = |i: usize| n[i].as_ref().ok().copied();
        for (idx, id_end, label) in [(2, "read", "read"), (6, "write", "write")] {
            let key = format!("storage:{id}:{id_end}");
            let rate = d.rate(&key, number(idx).and_then(|v| v.checked_mul(512)), secs);
            o.gauge(key, format!("{id} {label}"), "B/s", rate)
        }
        let ops = number(0).zip(number(4)).and_then(|(a, b)| a.checked_add(b));
        let op_delta = d.counter(&format!("storage:{id}:ops"), ops);
        o.gauge(
            format!("storage:{id}:iops"),
            format!("{id} IOPS"),
            "IOPS",
            op_delta.filter(|_| secs > 0.).map(|v| v as f64 / secs),
        );
        let times = number(3).zip(number(7)).and_then(|(a, b)| a.checked_add(b));
        let time_delta = d.counter(&format!("storage:{id}:ticks"), times);
        o.gauge(
            format!("storage:{id}:await"),
            format!("{id} mean I/O time"),
            "ms",
            op_delta
                .zip(time_delta)
                .filter(|(ops, _)| *ops > 0)
                .map(|(ops, ms)| ms as f64 / ops as f64),
        );
        let busy = d
            .rate(&format!("storage:{id}:active"), number(9), secs)
            .map(|ms| (ms / 10.).min(100.));
        o.gauge(
            format!("storage:{id}:busy"),
            format!("{id} active time"),
            "%",
            busy,
        );
    }
}
