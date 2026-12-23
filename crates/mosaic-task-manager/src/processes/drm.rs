//! Optional kernel DRM fdinfo data for clients opened by an explicitly inspected local user process.
use super::{Identity, ProcessFiles, status_field};
use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub(crate) struct Key {
    pub device: String,
    driver: String,
    id: u64,
}
#[derive(Clone, Copy, Debug, Default)]
struct Counter {
    ns: Option<u64>,
    busy: Option<u64>,
    total: Option<u64>,
    capacity: u64,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Client {
    engines: BTreeMap<String, Counter>,
    resident: BTreeMap<String, u64>,
    allocated: BTreeMap<String, u64>,
}
pub(crate) type Clients = BTreeMap<Key, Client>;
fn token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}
fn amount(text: &str) -> Option<u64> {
    let mut f = text.split_whitespace();
    let v = f.next()?.parse::<u64>().ok()?;
    let scale = match f.next() {
        None | Some("B") => 1,
        Some("KiB") => 1024,
        Some("MiB") => 1024 * 1024,
        _ => return None,
    };
    if f.next().is_some() {
        return None;
    }
    v.checked_mul(scale)
}
fn parse(text: &str) -> Option<(Key, Client)> {
    let mut driver = None;
    let mut device = None;
    let mut id = None;
    let mut c = Client::default();
    for l in text.lines() {
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        let v = v.trim();
        match k {
            "drm-driver" if token(v) => driver = Some(v),
            "drm-pdev" if token(v) => device = Some(v),
            "drm-client-id" => id = v.parse().ok(),
            _ => {
                if let Some(engine) = k.strip_prefix("drm-engine-capacity-").filter(|v| token(v)) {
                    if let Ok(n) = v.parse::<u64>() {
                        c.engines.entry(engine.into()).or_default().capacity = n;
                    }
                } else if let Some(engine) = k.strip_prefix("drm-engine-").filter(|v| token(v)) {
                    if let Some(ns) = v.strip_suffix(" ns").and_then(|n| n.trim().parse().ok()) {
                        c.engines.entry(engine.into()).or_default().ns = Some(ns);
                    }
                } else if let Some(engine) =
                    k.strip_prefix("drm-total-cycles-").filter(|v| token(v))
                {
                    c.engines.entry(engine.into()).or_default().total = v.parse().ok();
                } else if let Some(engine) = k.strip_prefix("drm-cycles-").filter(|v| token(v)) {
                    c.engines.entry(engine.into()).or_default().busy = v.parse().ok();
                } else if let Some(region) = k
                    .strip_prefix("drm-resident-")
                    .or_else(|| k.strip_prefix("drm-memory-"))
                    .filter(|v| token(v))
                {
                    if let Some(n) = amount(v) {
                        c.resident.insert(region.into(), n);
                    }
                } else if let Some(region) = k.strip_prefix("drm-total-").filter(|v| token(v))
                    && let Some(n) = amount(v)
                {
                    c.allocated.insert(region.into(), n);
                }
            }
        }
    }
    let driver = driver?;
    let key = Key {
        driver: driver.into(),
        device: device.unwrap_or(driver).into(),
        id: id?,
    };
    Some((key, c))
}
pub(crate) fn capture(id: Identity, deadline: Instant, budget: &mut usize) -> io::Result<Clients> {
    let f = ProcessFiles::open(id.pid)?;
    let check = || -> io::Result<()> {
        if Identity::from(&f.stat()?) != id {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        let b = f.read("status")?;
        let st = String::from_utf8_lossy(&b);
        let owner = rustix::process::getuid().as_raw();
        if owner == 0
            || !status_field(&st, "Uid:").is_some_and(|s| {
                let v: Vec<_> = s.split_whitespace().collect();
                v.len() == 4 && v.iter().all(|n| n.parse::<u32>() == Ok(owner))
            })
        {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        Ok(())
    };
    check()?;
    let mut out = Clients::new();
    let dir = fs::read_dir(format!("/proc/{}/fd", id.pid))?;
    for (i, e) in dir.enumerate() {
        if i >= 8192 || *budget == 0 || Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "DRM descriptor scan budget reached",
            ));
        }
        *budget -= 1;
        let e = e?;
        let Some(fd) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if !f.is_drm_fd(fd) {
            continue;
        }
        if let Ok(bytes) = f.read(&format!("fdinfo/{fd}"))
            && let Ok(txt) = std::str::from_utf8(&bytes)
            && let Some((key, client)) = parse(txt)
        {
            out.entry(key).or_insert(client);
        }
    }
    check()?;
    Ok(out)
}
pub(crate) fn resident_vram(clients: &Clients) -> Option<u64> {
    // Regions named memory/system/GTT are not dedicated video RAM. Multiple distinct clients
    // on one device can share GEM objects, so do not sum overlapping buffers as unique VRAM.
    let mut devices = std::collections::BTreeSet::new();
    let mut total = 0u64;
    let mut have = false;
    for (k, c) in clients {
        if !devices.insert((&k.device, &k.driver)) {
            return None;
        }
        let mut present = false;
        for (region, bytes) in &c.resident {
            if ["vram", "local", "lmem"].iter().any(|prefix| {
                region
                    .to_ascii_lowercase()
                    .strip_prefix(prefix)
                    .is_some_and(|tail| tail.bytes().all(|b| b.is_ascii_digit()))
            }) {
                total = total.checked_add(*bytes)?;
                present = true;
            }
        }
        if !present {
            return None;
        }
        have = true;
    }
    have.then_some(total)
}
#[derive(Default)]
pub(crate) struct EngineHistory {
    previous: HashMap<(Key, String), (Instant, Counter)>,
}
impl EngineHistory {
    pub(crate) fn update(
        &mut self,
        clients: &Clients,
        at: Instant,
    ) -> BTreeMap<(Key, String), f64> {
        let mut result = BTreeMap::new();
        let mut next = HashMap::new();
        for (k, c) in clients {
            for (engine, current) in &c.engines {
                let key = (k.clone(), engine.clone());
                let mut replace = true;
                if let Some(&(t, old)) = self.previous.get(&key) {
                    let elapsed = at.saturating_duration_since(t);
                    let cap = current.capacity.max(1);
                    if elapsed > Duration::ZERO
                        && elapsed <= Duration::from_secs(60)
                        && old.capacity == current.capacity
                    {
                        let fraction = if let (Some(a), Some(b)) = (current.ns, old.ns) {
                            if a < b {
                                replace = false;
                                None
                            } else {
                                Some((a - b) as f64 / elapsed.as_nanos() as f64 / cap as f64)
                            }
                        } else if let (Some(bn), Some(bp), Some(tn), Some(tp)) =
                            (current.busy, old.busy, current.total, old.total)
                        {
                            if bn < bp || tn < tp {
                                replace = false;
                                None
                            } else if tn == tp {
                                None
                            } else {
                                Some((bn - bp) as f64 / (tn - tp) as f64 / cap as f64)
                            }
                        } else {
                            None
                        };
                        if let Some(f) =
                            fraction.filter(|f| f.is_finite() && (0.0..=1.05).contains(f))
                        {
                            result.insert(key.clone(), (f * 100.).min(100.));
                        }
                    }
                }
                next.insert(
                    key.clone(),
                    if replace {
                        (at, *current)
                    } else {
                        self.previous[&key]
                    },
                );
            }
        }
        self.previous = next;
        result
    }
}
pub fn gpu_details(id: Identity) -> io::Result<String> {
    let first = capture(id, Instant::now() + Duration::from_secs(1), &mut 8192)?;
    if first.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No kernel DRM client counters for this process",
        ));
    }
    let mut h = EngineHistory::default();
    h.update(&first, Instant::now());
    std::thread::sleep(Duration::from_millis(170));
    let second = capture(id, Instant::now() + Duration::from_secs(1), &mut 8192)?;
    let usage = h.update(&second, Instant::now());
    let mut text = Vec::new();
    for (k, c) in second {
        text.push(format!("{} · {} · DRM client {}", k.driver, k.device, k.id));
        for (engine, counts) in &c.engines {
            let pct = usage
                .get(&(k.clone(), engine.clone()))
                .map(|v| format!("{v:.1}%"))
                .unwrap_or_else(|| "—".into());
            text.push(format!(
                "  {engine}: {pct}{}",
                counts.ns.map(|v| format!("; {v} ns")).unwrap_or_default()
            ));
        }
        for (region, n) in c.resident {
            text.push(format!("  drm-resident-{region}: {n} B"));
        }
        for (region, n) in c.allocated {
            text.push(format!("  drm-total-{region}: {n} B"));
        }
    }
    if text.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "DRM clients changed during inspection",
        ));
    }
    Ok(text.join("\n"))
}
#[cfg(test)]
pub(crate) fn test_clients(s: &str) -> Clients {
    parse(s).into_iter().collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(ns: u64) -> (Key, Client) {
        parse(&format!("drm-driver:\ti915\ndrm-pdev: 0000:03:00.0\ndrm-client-id: 7\ndrm-engine-render: {ns} ns\ndrm-engine-capacity-render: 2\ndrm-resident-local0: 4 MiB\ndrm-total-memory: 9 MiB\n")).unwrap()
    }
    #[test]
    fn gpu_regions_and_client_ids_are_not_interchangeable() {
        let (k, c) = fixture(10);
        let mut m = Clients::from([(k.clone(), c.clone())]);
        m.entry(k.clone()).or_insert(c.clone());
        assert_eq!(resident_vram(&m), Some(4 * 1024 * 1024));
        let mut other = k;
        other.id += 1;
        m.insert(other, c);
        assert_eq!(resident_vram(&m), None);
        let (_, m) = parse(
            "drm-driver: xe\ndrm-client-id: 3\ndrm-resident-system: 3 KiB\ndrm-total-local0: 9 MiB",
        )
        .unwrap();
        assert!(!m.resident.contains_key("local0"));
    }
    #[test]
    fn reports_measured_engine_load_and_holds_a_regressed_counter() {
        let t = Instant::now();
        let mut h = EngineHistory::default();
        assert!(
            h.update(&Clients::from([fixture(5_000_000_000)]), t)
                .is_empty()
        );
        assert!(
            h.update(
                &Clients::from([fixture(2_000_000_000)]),
                t + Duration::from_secs(1)
            )
            .is_empty()
        );
        let observed = h.update(
            &Clients::from([fixture(7_000_000_000)]),
            t + Duration::from_secs(2),
        );
        assert_eq!(observed.values().next(), Some(&50.));
    }
}
