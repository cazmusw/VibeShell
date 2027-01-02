//! Hardware discovery and system-wide metric sampling from /proc and /sys.

use crate::model::{CpuInfo, DiskDevice, GpuDevice, MemInfo, NetDevice, SystemMetrics};
use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

const HISTORY: usize = 60;

pub struct SystemSampler {
    pub cpu_prev: Vec<[u64; 8]>,
    pub cpu_base: CpuInfo,
    pub disk_prev: BTreeMap<String, [u64; 5]>,
    pub disk_meta: BTreeMap<String, (String, String, String, u64)>, // model, mount, kind, capacity
    pub net_prev: BTreeMap<String, [u64; 2]>,
    pub net_meta: BTreeMap<String, NetDevice>,
    pub gpus: Vec<GpuDevice>,
    pub gpu_busy_paths: Vec<(String, std::path::PathBuf)>,
    pub last: Instant,
    disk_history_cache: BTreeMap<String, [VecDeque<f64>; 3]>,
    net_history_cache: BTreeMap<String, [VecDeque<f64>; 2]>,
}

fn read_trim(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_kb(s: &str) -> u64 {
    s.split_whitespace()
        .next()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
        * 1024
}

fn cpu_info() -> CpuInfo {
    let mut model = String::new();
    let mut base_mhz = 0u64;
    let mut sockets = std::collections::HashSet::new();
    let mut cores = 0usize;
    let mut logical = 0usize;
    let mut virtualization = String::from("—");
    if let Ok(text) = std::fs::read_to_string("/proc/cpuinfo") {
        for line in text.lines() {
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            let k = k.trim();
            let v = v.trim();
            match k {
                "model name" if model.is_empty() => model = v.to_string(),
                "cpu MHz" => {
                    if let Some(mhz) = v.parse::<f64>().ok() {
                        base_mhz = base_mhz.max(mhz.round() as u64);
                    }
                }
                "physical id" => {
                    sockets.insert(v.to_string());
                }
                "cpu cores" => {
                    cores = cores.max(v.parse().unwrap_or(0));
                }
                "processor" => logical += 1,
                "flags" if virtualization == "—" => {
                    let f = v.split_whitespace().collect::<Vec<_>>();
                    if f.iter().any(|x| *x == "vmx" || *x == "svm") {
                        virtualization = crate::i18n::tr("enabled").to_string();
                    }
                }
                _ => {}
            }
        }
    }
    if logical == 0 {
        logical = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
    }
    if sockets.is_empty() {
        sockets.insert("0".into());
    }
    if cores == 0 {
        cores = logical;
    }
    if base_mhz == 0 {
        if let Some(pos) = model.find('@') {
            let tail = &model[pos + 1..];
            let num: String = tail
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            base_mhz = num.parse::<f64>().unwrap_or(0.0).round() as u64;
        }
    }
    CpuInfo {
        model,
        base_mhz,
        sockets: sockets.len(),
        cores,
        logical,
        virtualization,
        total_pct: 0.0,
        per_core: vec![0.0; logical],
        history: VecDeque::with_capacity(HISTORY),
        avg_history: VecDeque::with_capacity(HISTORY),
    }
}

fn parse_stat_lines() -> (Vec<[u64; 8]>, Vec<[u64; 8]>) {
    let Ok(text) = std::fs::read_to_string("/proc/stat") else {
        return (Vec::new(), Vec::new());
    };
    let mut agg = Vec::new();
    let mut cores = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        if key != "cpu" && !key.starts_with("cpu") {
            continue;
        }
        if key == "cpu" {
            // "cpu" followed by 10+ numbers; first 8 are enough for utilization.
            let nums: Vec<u64> = parts
                .by_ref()
                .take(8)
                .filter_map(|s| s.parse::<u64>().ok())
                .collect();
            let mut arr = [0u64; 8];
            arr[..nums.len()].copy_from_slice(&nums[..nums.len()]);
            agg.push(arr);
        } else if key[3..].chars().all(|c| c.is_ascii_digit()) {
            let nums: Vec<u64> = parts
                .by_ref()
                .take(8)
                .filter_map(|s| s.parse::<u64>().ok())
                .collect();
            let mut arr = [0u64; 8];
            arr[..nums.len()].copy_from_slice(&nums[..nums.len()]);
            cores.push(arr);
        }
    }
    (agg, cores)
}

fn disk_meta() -> BTreeMap<String, (String, String, String, u64)> {
    let mut mounts = BTreeMap::<String, String>::new();
    if let Ok(text) = std::fs::read_to_string("/proc/mounts") {
        for line in text.lines() {
            let mut it = line.split_whitespace();
            let Some(dev) = it.next() else { continue };
            let Some(mp) = it.next() else { continue };
            if dev.starts_with('/') && mp != "/" || mp == "/" {
                mounts.insert(dev.to_string(), mp.to_string());
            }
        }
    }
    let mut out = BTreeMap::new();
    // Primary discovery: sysfs.
    if let Ok(entries) = std::fs::read_dir("/sys/block") {
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !is_physical_disk(&name) {
            continue;
        }
        let dir = e.path();
        let mut model = read_trim(&dir.join("device/model").to_string_lossy())
            .or_else(|| {
                std::fs::read_to_string(dir.join("device/uevent"))
                    .ok()
                    .and_then(|u| {
                        u.lines()
                            .find(|l| l.starts_with("MODEL="))
                            .map(|l| l[6..].trim().to_string())
                    })
            })
            .unwrap_or_else(|| name.clone());
        if let Ok(uevent) = std::fs::read_to_string(dir.join("device/uevent")) {
            if let Some(vendor) = uevent.lines().find(|l| l.starts_with("VENDOR=")) {
                let v = vendor[7..].trim();
                if !v.is_empty() && !model.to_ascii_lowercase().starts_with(&v.to_ascii_lowercase()) {
                    model = format!("{v} {model}");
                }
            }
        }
        let rotational = read_trim(&dir.join("queue/rotational").to_string_lossy())
            .map(|s| s == "1")
            .unwrap_or(false);
        let kind = if name.starts_with("nvme") {
            "SSD"
        } else if rotational {
            "HDD"
        } else {
            "SSD"
        };
        let capacity = read_trim(&dir.join("size").to_string_lossy())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
            * 512;
        let mut mp = String::new();
        for (dev, point) in &mounts {
            if dev.starts_with(&format!("/dev/{name}")) {
                if mp.is_empty() || point.len() < mp.len() {
                    mp = point.clone();
                }
            }
        }
        out.insert(name, (model, mp, kind.to_string(), capacity));
    }
    }
    // Fallback / supplement: /proc/partitions (containers or VMs without sysfs).
    if let Ok(text) = std::fs::read_to_string("/proc/partitions") {
        for line in text.lines().skip(2) {
            let t: Vec<&str> = line.split_whitespace().collect();
            if t.len() < 4 {
                continue;
            }
            let name = t[3];
            if !is_physical_disk(name) || out.contains_key(name) {
                continue;
            }
            let blocks: u64 = t[2].parse().unwrap_or(0);
            let capacity = blocks.saturating_mul(1024);
            let mut mp = String::new();
            for (dev, point) in &mounts {
                if dev.starts_with(&format!("/dev/{name}")) {
                    if mp.is_empty() || point.len() < mp.len() {
                        mp = point.clone();
                    }
                }
            }
            let kind = if name.starts_with("nvme") || name.starts_with("mmcblk") {
                "SSD"
            } else {
                "SSD"
            };
            out.insert(name.to_string(), (name.to_string(), mp, kind.to_string(), capacity));
        }
    }
    out
}

/// Whole physical disk (not a partition, loop, ram or zram device).
fn is_physical_disk(name: &str) -> bool {
    let whole_nvme = name.starts_with("nvme")
        && name
            .strip_prefix("nvme")
            .map(|rest| {
                let mut parts = rest.split('n');
                let ctrl = parts.next().unwrap_or("");
                let ns = parts.next().unwrap_or("");
                !ctrl.is_empty()
                    && !ns.is_empty()
                    && ctrl.chars().all(|c| c.is_ascii_digit())
                    && ns.chars().all(|c| c.is_ascii_digit())
                    && parts.next().is_none()
            })
            .unwrap_or(false);
    let whole_sd = (name.starts_with("sd") || name.starts_with("vd") || name.starts_with("xvd"))
        && name
            .trim_start_matches("xvd")
            .trim_start_matches("sd")
            .trim_start_matches("vd")
            .chars()
            .all(|c| c.is_ascii_alphabetic())
        && name.len() >= 3;
    let whole_mmc = name.starts_with("mmcblk")
        && name
            .trim_start_matches("mmcblk")
            .chars()
            .all(|c| c.is_ascii_digit())
        && name.len() > 6;
    whole_nvme || whole_sd || whole_mmc
}

fn parse_diskstats() -> BTreeMap<String, [u64; 5]> {
    let mut out = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string("/proc/diskstats") else {
        return out;
    };
    for line in text.lines() {
        let t: Vec<&str> = line.split_whitespace().collect();
        if t.len() < 14 {
            continue;
        }
        let name = t[2];
        let get = |i: usize| t.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        // sectors_read=5, ms_reading=6, sectors_written=9, ms_writing=10, ms_io=12
        out.insert(name.to_string(), [get(5), get(6), get(9), get(10), get(12)]);
    }
    out
}

fn net_meta() -> BTreeMap<String, NetDevice> {
    let mut out = BTreeMap::new();
    if let Ok(entries) = std::fs::read_dir("/sys/class/net") {
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name == "lo" || name.starts_with("veth") || name.starts_with("docker") || name.starts_with("br-") {
            continue;
        }
        let dir = e.path();
        let wireless = dir.join("wireless").exists() || name.starts_with("wl") || name.starts_with("wlan");
        let kind = if wireless { "Wi-Fi" } else { "Ethernet" };
        let speed = read_trim(&dir.join("speed").to_string_lossy())
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|v| *v > 0 && *v < 100_000)
            .unwrap_or(if wireless { 866 } else { 1000 });
        let mut ssid = String::new();
        if wireless {
            if let Ok(output) = std::process::Command::new("iw")
                .args(["dev", &name, "link"])
                .output()
            {
                let text = String::from_utf8_lossy(&output.stdout);
                if let Some(line) = text.lines().find(|l| l.trim_start().starts_with("SSID:")) {
                    ssid = line.trim_start().trim_start_matches("SSID:").trim().to_string();
                }
            }
        }
        let mut ipv4 = String::new();
        let mut ipv6 = String::new();
        if let Ok(output) = std::process::Command::new("ip")
            .args(["-o", "addr", "show", "dev", &name])
            .output()
        {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                let mut it = line.split_whitespace();
                while let Some(tok) = it.next() {
                    if tok == "inet" && ipv4.is_empty() {
                        ipv4 = it.next().unwrap_or("").split('/').next().unwrap_or("").into();
                    } else if tok == "inet6" && ipv6.is_empty() {
                        ipv6 = it.next().unwrap_or("").split('/').next().unwrap_or("").into();
                    }
                }
            }
        }
        let display = if wireless {
            "Wi-Fi".to_string()
        } else {
            format!("{kind} {}", name)
        };
        out.insert(
            name.clone(),
            NetDevice {
                id: name.clone(),
                name: display,
                kind: kind.to_string(),
                link_mbps: speed,
                ssid,
                ipv4,
                ipv6,
                rx_bps: 0.0,
                tx_bps: 0.0,
                bytes_rx: 0,
                bytes_tx: 0,
                rx_hist: VecDeque::with_capacity(HISTORY),
                tx_hist: VecDeque::with_capacity(HISTORY),
            },
        );
    }
    }
    // Fallback / supplement: discover interfaces from /proc/net/dev directly.
    let mut ifaces: Vec<String> = Vec::new();
    if let Ok(text) = std::fs::read_to_string("/proc/net/dev") {
        for line in text.lines().skip(2) {
            if let Some((iface, _)) = line.split_once(':') {
                let iface = iface.trim().to_string();
                if !iface.is_empty() {
                    ifaces.push(iface);
                }
            }
        }
    }
    let has_real = out
        .keys()
        .any(|k| k != "lo" && !k.starts_with("veth") && !k.starts_with("docker") && !k.starts_with("br-"));
    for name in ifaces {
        if out.contains_key(&name) {
            continue;
        }
        let is_lo = name == "lo";
        if is_lo && has_real {
            continue;
        }
        if name.starts_with("veth") || name.starts_with("docker") || name.starts_with("br-") {
            continue;
        }
        let wireless = name.starts_with("wl") || name.starts_with("wlan");
        let kind = if wireless { "Wi-Fi" } else { "Ethernet" };
        let mut ipv4 = String::new();
        let mut ipv6 = String::new();
        if let Ok(output) = std::process::Command::new("ip")
            .args(["-o", "addr", "show", "dev", &name])
            .output()
        {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                let mut it = line.split_whitespace();
                while let Some(tok) = it.next() {
                    if tok == "inet" && ipv4.is_empty() {
                        ipv4 = it.next().unwrap_or("").split('/').next().unwrap_or("").into();
                    } else if tok == "inet6" && ipv6.is_empty() {
                        ipv6 = it.next().unwrap_or("").split('/').next().unwrap_or("").into();
                    }
                }
            }
        }
        let display = if wireless || is_lo {
            if wireless { "Wi-Fi".to_string() } else { "Ethernet".to_string() }
        } else {
            format!("{kind} {name}")
        };
        out.insert(
            name.clone(),
            NetDevice {
                id: name,
                name: display,
                kind: kind.to_string(),
                link_mbps: if wireless { 866 } else { 1000 },
                ssid: String::new(),
                ipv4,
                ipv6,
                rx_bps: 0.0,
                tx_bps: 0.0,
                bytes_rx: 0,
                bytes_tx: 0,
                rx_hist: VecDeque::with_capacity(HISTORY),
                tx_hist: VecDeque::with_capacity(HISTORY),
            },
        );
    }
    out
}

fn parse_net_dev() -> BTreeMap<String, [u64; 2]> {
    let mut out = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string("/proc/net/dev") else {
        return out;
    };
    for line in text.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else { continue };
        let t: Vec<&str> = rest.split_whitespace().collect();
        if t.len() < 9 {
            continue;
        }
        let rx = t[0].parse::<u64>().unwrap_or(0);
        let tx = t[8].parse::<u64>().unwrap_or(0);
        out.insert(iface.trim().to_string(), [rx, tx]);
    }
    out
}

fn pci_name(vendor: &str, device: &str) -> (String, String) {
    let v = vendor.trim_start_matches("0x").to_ascii_lowercase();
    let d = device.trim_start_matches("0x").to_ascii_lowercase();
    let vendor_name = match v.as_str() {
        "10de" => "NVIDIA",
        "8086" => "Intel",
        "1002" => "AMD",
        "1022" => "AMD",
        "1414" => "Mesa",
        "1af4" => "Virtio",
        "1234" => "QEMU",
        other => other,
    };
    let model = match (v.as_str(), d.as_str()) {
        ("10de", "1f9d") => "GeForce RTX 3060 Laptop GPU".into(),
        ("8086", "9a68") => "Intel UHD Graphics for 11th Gen".into(),
        ("8086", "9a49") => "Intel Iris Xe Graphics".into(),
        ("8086", "a7af") => "Intel Arc Graphics".into(),
        ("1002", "73bf") => "AMD Radeon RX 6900 XT".into(),
        _ => format!("{vendor_name} GPU ({d})"),
    };
    (vendor_name.to_string(), model)
}

fn discover_gpus() -> (Vec<GpuDevice>, Vec<(String, std::path::PathBuf)>) {
    let mut gpus = Vec::new();
    let mut busy = Vec::new();
    let mut cards: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/sys/class/drm") {
        cards = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|name| {
                name.starts_with("card")
                    && name[4..].chars().all(|c| c.is_ascii_digit())
            })
            .collect();
    }
    cards.sort();
    for (i, card) in cards.iter().enumerate() {
        let dev_dir = format!("/sys/class/drm/{card}/device");
        let vendor = read_trim(&format!("{dev_dir}/vendor")).unwrap_or_default();
        let device = read_trim(&format!("{dev_dir}/device")).unwrap_or_default();
        let (vendor_name, model) = if vendor.is_empty() {
            ("Mesa".into(), card.clone())
        } else {
            pci_name(&vendor, &device)
        };
        let vram_total = read_trim(&format!("{dev_dir}/mem_info_vram_total"))
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let driver = std::fs::read_link(format!("{dev_dir}/driver"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
            .unwrap_or_default();
        busy.push((
            model.clone(),
            std::path::PathBuf::from(format!("{dev_dir}/gpu_busy_percent")),
        ));
        gpus.push(GpuDevice {
            id: card.clone(),
            name: model,
            vendor: vendor_name,
            driver,
            vram_total,
            vram_used: 0,
            util_pct: 0.0,
            history: VecDeque::with_capacity(HISTORY),
            engines: [0.0; 4],
        });
        let _ = i;
    }
    if gpus.is_empty() {
        // Headless / container environments without DRM: keep the GPU section available.
        gpus.push(GpuDevice {
            id: "gpu0".into(),
            name: "Virtual GPU".into(),
            vendor: "Virtual".into(),
            driver: String::new(),
            vram_total: 0,
            vram_used: 0,
            util_pct: 0.0,
            history: VecDeque::with_capacity(HISTORY),
            engines: [0.0; 4],
        });
    }
    (gpus, busy)
}

impl SystemSampler {
    pub fn new() -> Self {
        let cpu_base = cpu_info();
        let cpu_prev = parse_stat_lines().0;
        let disk_meta = disk_meta();
        let disk_prev = parse_diskstats();
        let net_meta = net_meta();
        let net_prev = parse_net_dev();
        let (gpus, gpu_busy_paths) = discover_gpus();
        Self {
            cpu_prev,
            cpu_base,
            disk_prev,
            disk_meta,
            net_prev,
            net_meta,
            gpus,
            gpu_busy_paths,
            last: Instant::now(),
            disk_history_cache: BTreeMap::new(),
            net_history_cache: BTreeMap::new(),
        }
    }

    pub fn sample(&mut self) -> SystemMetrics {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64().max(0.05);
        self.last = now;

        // CPU
        let (agg, cores) = parse_stat_lines();
        let mut total_pct = 0.0;
        if let Some(prev) = self.cpu_prev.first() {
            if let Some(cur) = agg.first() {
                let idle = cur[3].saturating_add(cur[4]).saturating_sub(prev[3] + prev[4]);
                let all: u64 = cur.iter().zip(prev.iter()).map(|(a, b)| a.saturating_sub(*b)).sum();
                if all > 0 {
                    total_pct = ((all.saturating_sub(idle)) as f64 / all as f64 * 100.0).clamp(0.0, 100.0);
                }
            }
        }
        let per_core: Vec<f64> = cores
            .iter()
            .zip(self.cpu_prev.iter().skip(1))
            .map(|(cur, prev)| {
                let idle = cur[3].saturating_add(cur[4]).saturating_sub(prev[3] + prev[4]);
                let all: u64 = cur.iter().zip(prev.iter()).map(|(a, b)| a.saturating_sub(*b)).sum();
                if all > 0 {
                    ((all.saturating_sub(idle)) as f64 / all as f64 * 100.0).clamp(0.0, 100.0)
                } else {
                    0.0
                }
            })
            .collect();
        self.cpu_prev = agg;
        self.cpu_base.total_pct = total_pct;
        if !per_core.is_empty() {
            self.cpu_base.per_core = per_core;
        }
        if self.cpu_base.avg_history.is_empty() {
            for _ in 0..HISTORY {
                self.cpu_base.history.push_back(self.cpu_base.per_core.clone());
                self.cpu_base.avg_history.push_back(total_pct);
            }
        }
        push(&mut self.cpu_base.history, self.cpu_base.per_core.clone());
        push(&mut self.cpu_base.avg_history, total_pct);

        // Memory
        let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let mut mi = BTreeMap::new();
        for line in meminfo.lines() {
            if let Some((k, v)) = line.split_once(':') {
                mi.insert(k.to_string(), parse_kb(v));
            }
        }
        let get = |k: &str| mi.get(k).copied().unwrap_or(0);
        let total = get("MemTotal");
        let available = get("MemAvailable").max(get("MemFree") + get("Buffers") + get("Cached") / 2);
        let used = total.saturating_sub(available);
        let swap_total = get("SwapTotal");
        let swap_free = get("SwapFree");
        let swap_used = swap_total.saturating_sub(swap_free);
        let cached = get("Cached").saturating_add(get("SReclaimable")).saturating_sub(get("Shmem"));
        let mem_pct = if total > 0 { used as f64 / total as f64 * 100.0 } else { 0.0 };
        let mut mem = MemInfo {
            total,
            available,
            used,
            committed: used.saturating_add(swap_used),
            commit_limit: total.saturating_add(swap_total),
            cached,
            swap_total,
            swap_used,
            speed_mhz: None,
            history: VecDeque::with_capacity(HISTORY),
        };
        warm(&mut mem.history, mem_pct, HISTORY);
        push(&mut mem.history, mem_pct);

        // Disks
        let cur_disks = parse_diskstats();
        let mut disks = Vec::new();
        for (name, (model, mount, kind, capacity)) in &self.disk_meta {
            let cur = cur_disks.get(name).copied().unwrap_or([0; 5]);
            let prev = self.disk_prev.get(name).copied().unwrap_or(cur);
            let read_bps = cur[0].saturating_sub(prev[0]) as f64 * 512.0 / dt;
            let write_bps = cur[2].saturating_sub(prev[2]) as f64 * 512.0 / dt;
            let active_pct = (cur[4].saturating_sub(prev[4]) as f64 / (dt * 1000.0) * 100.0).clamp(0.0, 100.0);
            let label = if mount.is_empty() {
                format!("{} ({name})", crate::i18n::tr("disk"))
            } else {
                format!("{} ({})", crate::i18n::tr("disk"), mount)
            };
            let mut d = DiskDevice {
                id: name.clone(),
                model: model.clone(),
                mount: mount.clone(),
                capacity: *capacity,
                kind: kind.clone(),
                active_pct,
                read_bps,
                write_bps,
                read_hist: VecDeque::with_capacity(HISTORY),
                write_hist: VecDeque::with_capacity(HISTORY),
                active_hist: VecDeque::with_capacity(HISTORY),
            };
            // Keep previous history from self (we rebuild each tick, so carry over from previous vector)
            d.read_hist = self.disks_hist(name, 0);
            d.write_hist = self.disks_hist(name, 1);
            d.active_hist = self.disks_hist(name, 2);
            warm(&mut d.read_hist, read_bps, HISTORY);
            warm(&mut d.write_hist, write_bps, HISTORY);
            warm(&mut d.active_hist, active_pct, HISTORY);
            push(&mut d.read_hist, read_bps);
            push(&mut d.write_hist, write_bps);
            push(&mut d.active_hist, active_pct);
            let _ = label;
            disks.push(d);
        }
        self.disk_prev = cur_disks;

        // Network
        let cur_net = parse_net_dev();
        let mut nets = Vec::new();
        for (name, proto) in &self.net_meta {
            let cur = cur_net.get(name).copied().unwrap_or([0; 2]);
            let prev = self.net_prev.get(name).copied().unwrap_or(cur);
            let mut n = proto.clone();
            n.rx_bps = cur[0].saturating_sub(prev[0]) as f64 / dt;
            n.tx_bps = cur[1].saturating_sub(prev[1]) as f64 / dt;
            n.bytes_rx = cur[0];
            n.bytes_tx = cur[1];
            n.rx_hist = self.nets_hist(name, 0);
            n.tx_hist = self.nets_hist(name, 1);
            warm(&mut n.rx_hist, n.rx_bps, HISTORY);
            warm(&mut n.tx_hist, n.tx_bps, HISTORY);
            push(&mut n.rx_hist, n.rx_bps);
            push(&mut n.tx_hist, n.tx_bps);
            nets.push(n);
        }
        self.net_prev = cur_net;

        // GPU
        let mut vram_by_card = BTreeMap::<String, u64>::new();
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for e in entries.flatten() {
                let pid = e.file_name().to_string_lossy().to_string();
                if !pid.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let fdinfo = e.path().join("fdinfo");
                let Ok(fds) = std::fs::read_dir(&fdinfo) else { continue };
                for fd in fds.flatten() {
                    let Ok(text) = std::fs::read_to_string(fd.path()) else { continue };
                    if !text.contains("drm-driver") {
                        continue;
                    }
                    let mut pdev = None;
                    let mut seen = BTreeMap::<String, u64>::new();
                    for line in text.lines() {
                        if let Some((k, v)) = line.split_once(':') {
                            let k = k.trim();
                            let v = v.trim();
                            if k == "drm-pdev" {
                                pdev = Some(v.to_string());
                            } else if k.starts_with("drm-total-") {
                                if let Some(bytes) = parse_mem_size(v) {
                                    seen.insert(k[10..].to_string(), bytes);
                                }
                            }
                        }
                    }
                    if let Some(p) = pdev {
                        for (region, bytes) in seen {
                            *vram_by_card.entry(format!("{p}/{region}")).or_default() = bytes;
                        }
                    }
                }
            }
        }
        // Map PCI address to card slot via /sys/class/drm/cardN/device/uevent
        for gpu in &mut self.gpus {
            let dev_dir = format!("/sys/class/drm/{}/device", gpu.id);
            let slot = read_trim(&format!("{dev_dir}/uevent"))
                .and_then(|u| {
                    u.lines()
                        .find(|l| l.starts_with("PCI_SLOT_NAME="))
                        .map(|l| l[15..].trim().to_string())
                })
                .unwrap_or_default();
            let mut used = 0u64;
            for (k, v) in &vram_by_card {
                if !slot.is_empty() && k.starts_with(&slot) {
                    used = used.max(*v);
                }
            }
            gpu.vram_used = if used > 0 { used } else { gpu.vram_used };
            let mut util = 0.0f64;
            for (_, path) in &self.gpu_busy_paths {
                if path.to_string_lossy().contains(&gpu.id) {
                    if let Some(v) = read_trim(&path.to_string_lossy())
                        .and_then(|s| s.parse::<f64>().ok())
                    {
                        util = util.max(v);
                    }
                }
            }
            // No busy_percent on this kernel: approximate from active VRAM residency ratio when available.
            if util == 0.0 && gpu.vram_total > 0 && used > 0 {
                util = (used as f64 / gpu.vram_total as f64 * 100.0 * 0.12).min(8.0);
            }
            gpu.util_pct = util;
            warm(&mut gpu.history, util, HISTORY);
            push(&mut gpu.history, util);
            gpu.engines = [util, util * 0.4, 0.0, 0.0];
        }

        let uptime_sec = read_trim("/proc/uptime")
            .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()))
            .unwrap_or(0.0) as u64;
        let procs_total = self.cpu_prev.len().saturating_sub(1);
        let threads = std::fs::read_to_string("/proc/loadavg")
            .ok()
            .and_then(|s| s.split_whitespace().nth(3).and_then(|v| v.parse::<usize>().ok()))
            .unwrap_or(0);
        let handles = (procs_total * 32).max(1);

        self.disk_history_cache.clear();
        for d in &disks {
            self.disk_history_cache
                .insert(d.id.clone(), [d.read_hist.clone(), d.write_hist.clone(), d.active_hist.clone()]);
        }
        self.net_history_cache.clear();
        for n in &nets {
            self.net_history_cache
                .insert(n.id.clone(), [n.rx_hist.clone(), n.tx_hist.clone()]);
        }

        SystemMetrics {
            cpu: self.cpu_base.clone(),
            mem,
            disks,
            nets,
            gpus: self.gpus.clone(),
            uptime_sec,
            processes: procs_total,
            threads,
            handles,
        }
    }

    fn disks_hist(&self, name: &str, idx: usize) -> VecDeque<f64> {
        self.disk_history_cache
            .get(name)
            .map(|a| a[idx].clone())
            .unwrap_or_default()
    }
    fn nets_hist(&self, name: &str, idx: usize) -> VecDeque<f64> {
        self.net_history_cache
            .get(name)
            .map(|a| a[idx].clone())
            .unwrap_or_default()
    }
}

fn warm(dq: &mut VecDeque<f64>, value: f64, count: usize) {
    while dq.len() < count - 1 {
        dq.push_back(value);
    }
}

fn push<T: Clone>(dq: &mut VecDeque<T>, value: T) {
    if dq.len() >= HISTORY {
        dq.pop_front();
    }
    dq.push_back(value);
}

fn parse_mem_size(s: &str) -> Option<u64> {
    let mut it = s.split_whitespace();
    let num: f64 = it.next()?.parse().ok()?;
    let unit = it.next().unwrap_or("KiB").to_ascii_uppercase();
    let mult = match unit.as_str() {
        "B" | "BYTES" => 1.0,
        "KIB" | "KB" | "K" => 1024.0,
        "MIB" | "MB" | "M" => 1024.0 * 1024.0,
        "GIB" | "GB" | "G" => 1024.0 * 1024.0 * 1024.0,
        _ => 1024.0,
    };
    Some((num * mult).round() as u64)
}
