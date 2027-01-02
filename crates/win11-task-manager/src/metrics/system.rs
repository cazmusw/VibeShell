//! Hardware discovery and system-wide metric sampling from /proc and /sys.

use crate::model::{CpuInfo, DiskDevice, GpuDevice, MemInfo, NetDevice, SystemMetrics};
use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

const HISTORY: usize = 60;

pub struct SystemSampler {
    discovery: Instant,
    memory: VecDeque<f64>,
    pub cpu_prev: Vec<[u64; 8]>,
    pub cpu_base: CpuInfo,
    pub disk_prev: BTreeMap<String, [u64; 5]>,
    pub disk_meta: BTreeMap<String, (String, String, String, u64)>, // model, mount, kind, capacity
    pub net_prev: BTreeMap<String, [u64; 2]>,
    pub net_meta: BTreeMap<String, NetDevice>,
    pub gpus: Vec<GpuDevice>,
    pub nvidia_processes: std::collections::HashMap<u32, crate::model::GpuUsage>,
    pub history_steps: usize,
    fraction: f64,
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
    let current_mhz = base_mhz;
    let base_mhz = read_trim("/sys/devices/system/cpu/cpu0/cpufreq/base_frequency")
        .and_then(|v| v.parse::<u64>().ok())
        .map(|khz| khz / 1000)
        .unwrap_or(base_mhz);
    CpuInfo {
        current_mhz,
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
                    if !v.is_empty()
                        && !model
                            .to_ascii_lowercase()
                            .starts_with(&v.to_ascii_lowercase())
                    {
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
            out.insert(
                name.to_string(),
                (name.to_string(), mp, kind.to_string(), capacity),
            );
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
            if name == "lo"
                || name.starts_with("veth")
                || name.starts_with("docker")
                || name.starts_with("br-")
            {
                continue;
            }
            let dir = e.path();
            let wireless =
                dir.join("wireless").exists() || name.starts_with("wl") || name.starts_with("wlan");
            let kind = if wireless { "Wi-Fi" } else { "Ethernet" };
            let mut speed = read_trim(&dir.join("speed").to_string_lossy())
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|v| *v > 0 && *v < 100_000)
                .unwrap_or(0);
            let mut ssid = String::new();
            if wireless {
                if let Ok(output) = std::process::Command::new("iw")
                    .args(["dev", &name, "link"])
                    .output()
                {
                    let text = String::from_utf8_lossy(&output.stdout);
                    if let Some(line) = text.lines().find(|l| l.trim_start().starts_with("SSID:")) {
                        ssid = line
                            .trim_start()
                            .trim_start_matches("SSID:")
                            .trim()
                            .to_string();
                    }
                }
            }
            if wireless
                && (speed == 0 || ssid.is_empty())
                && let Ok(output) = std::process::Command::new("nmcli")
                    .env("LC_ALL", "C")
                    .args([
                        "-t",
                        "--escape",
                        "no",
                        "-f",
                        "IN-USE,RATE,SSID",
                        "dev",
                        "wifi",
                        "list",
                        "ifname",
                        &name,
                        "--rescan",
                        "no",
                    ])
                    .output()
                && let Some(line) = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .find_map(|s| s.strip_prefix("*:"))
                && let Some((rate, network)) = line.split_once(':')
            {
                if speed == 0 {
                    speed = rate
                        .split_whitespace()
                        .next()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or_default();
                }
                ssid = network.to_string();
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
                            ipv4 = it
                                .next()
                                .unwrap_or("")
                                .split('/')
                                .next()
                                .unwrap_or("")
                                .into();
                        } else if tok == "inet6" && ipv6.is_empty() {
                            ipv6 = it
                                .next()
                                .unwrap_or("")
                                .split('/')
                                .next()
                                .unwrap_or("")
                                .into();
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
    let has_real = out.keys().any(|k| {
        k != "lo" && !k.starts_with("veth") && !k.starts_with("docker") && !k.starts_with("br-")
    });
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
                        ipv4 = it
                            .next()
                            .unwrap_or("")
                            .split('/')
                            .next()
                            .unwrap_or("")
                            .into();
                    } else if tok == "inet6" && ipv6.is_empty() {
                        ipv6 = it
                            .next()
                            .unwrap_or("")
                            .split('/')
                            .next()
                            .unwrap_or("")
                            .into();
                    }
                }
            }
        }
        let display = if wireless || is_lo {
            if wireless {
                "Wi-Fi".to_string()
            } else {
                "Ethernet".to_string()
            }
        } else {
            format!("{kind} {name}")
        };
        out.insert(
            name.clone(),
            NetDevice {
                id: name,
                name: display,
                kind: kind.to_string(),
                link_mbps: 0,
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
        let Some((iface, rest)) = line.split_once(':') else {
            continue;
        };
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
        ("8086", "9a68") => "Intel UHD Graphics for 11th Gen".into(),
        ("8086", "9a49") => "Intel Iris Xe Graphics".into(),
        ("8086", "a7af") => "Intel Arc Graphics".into(),
        ("1002", "73bf") => "AMD Radeon RX 6900 XT".into(),
        _ => format!("{vendor_name} GPU ({d})"),
    };
    (vendor_name.to_string(), model)
}

fn discover_gpus() -> Vec<GpuDevice> {
    let mut gpus = Vec::new();
    let mut cards: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/sys/class/drm") {
        cards = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|name| {
                name.starts_with("card") && name[4..].chars().all(|c| c.is_ascii_digit())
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
        gpus.push(GpuDevice {
            pci: std::fs::canonicalize(&dev_dir)
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                .unwrap_or_default(),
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
            pci: String::new(),
            id: "gpu0".into(),
            name: crate::i18n::tr("not_available").into(),
            vendor: "Virtual".into(),
            driver: String::new(),
            vram_total: 0,
            vram_used: 0,
            util_pct: 0.0,
            history: VecDeque::with_capacity(HISTORY),
            engines: [0.0; 4],
        });
    }
    gpus
}

impl SystemSampler {
    pub fn new() -> Self {
        let cpu_base = cpu_info();
        let (mut cpu_prev, cores) = parse_stat_lines();
        cpu_prev.extend(cores);
        let disk_meta = disk_meta();
        let disk_prev = parse_diskstats();
        let net_meta = net_meta();
        let net_prev = parse_net_dev();
        let gpus = discover_gpus();
        Self {
            discovery: Instant::now(),
            memory: VecDeque::new(),
            cpu_prev,
            cpu_base,
            disk_prev,
            disk_meta,
            net_prev,
            net_meta,
            gpus,
            nvidia_processes: Default::default(),
            history_steps: 1,
            fraction: 0.0,
            last: Instant::now(),
            disk_history_cache: BTreeMap::new(),
            net_history_cache: BTreeMap::new(),
        }
    }

    pub fn sample(&mut self) -> SystemMetrics {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64().max(0.05);
        self.last = now;
        // The chart spans sixty seconds at all update speeds. Each rate is
        // an average over the preceding interval, including manual refreshes.
        self.fraction += dt;
        self.history_steps = (self.fraction.floor() as usize).min(HISTORY);
        self.fraction = self.fraction.fract();
        let steps = self.history_steps;

        if self.discovery.elapsed().as_secs() >= 15 {
            self.discovery = now;
            self.disk_meta = disk_meta();
            self.net_meta = net_meta();
        }
        let mut speeds = (0..self.cpu_base.logical)
            .filter_map(|i| {
                read_trim(&format!(
                    "/sys/devices/system/cpu/cpu{i}/cpufreq/scaling_cur_freq"
                ))?
                .parse::<u64>()
                .ok()
            })
            .peekable();
        if speeds.peek().is_some() {
            let (total, count) = speeds.fold((0, 0), |(sum, n), v| (sum + v, n + 1));
            self.cpu_base.current_mhz = total / count / 1000;
        }
        // CPU
        let (agg, cores) = parse_stat_lines();
        let mut total_pct = 0.0;
        if let Some(prev) = self.cpu_prev.first() {
            if let Some(cur) = agg.first() {
                let idle = cur[3]
                    .saturating_add(cur[4])
                    .saturating_sub(prev[3] + prev[4]);
                let all: u64 = cur
                    .iter()
                    .zip(prev.iter())
                    .map(|(a, b)| a.saturating_sub(*b))
                    .sum();
                if all > 0 {
                    total_pct =
                        ((all.saturating_sub(idle)) as f64 / all as f64 * 100.0).clamp(0.0, 100.0);
                }
            }
        }
        let per_core: Vec<f64> = cores
            .iter()
            .zip(self.cpu_prev.iter().skip(1))
            .map(|(cur, prev)| {
                let idle = cur[3]
                    .saturating_add(cur[4])
                    .saturating_sub(prev[3] + prev[4]);
                let all: u64 = cur
                    .iter()
                    .zip(prev.iter())
                    .map(|(a, b)| a.saturating_sub(*b))
                    .sum();
                if all > 0 {
                    ((all.saturating_sub(idle)) as f64 / all as f64 * 100.0).clamp(0.0, 100.0)
                } else {
                    0.0
                }
            })
            .collect();
        self.cpu_prev = agg;
        self.cpu_prev.extend(cores);
        self.cpu_base.total_pct = total_pct;
        if !per_core.is_empty() {
            self.cpu_base.per_core = per_core;
        }
        if self.cpu_base.avg_history.is_empty() {
            for _ in 0..HISTORY {
                self.cpu_base
                    .history
                    .push_back(self.cpu_base.per_core.clone());
                self.cpu_base.avg_history.push_back(total_pct);
            }
        }
        push(
            steps,
            &mut self.cpu_base.history,
            self.cpu_base.per_core.clone(),
        );
        push(steps, &mut self.cpu_base.avg_history, total_pct);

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
        let available = mi
            .get("MemAvailable")
            .copied()
            .unwrap_or_else(|| get("MemFree") + get("Buffers") + get("Cached"))
            .min(total);
        let used = total.saturating_sub(available);
        let swap_total = get("SwapTotal");
        let swap_free = get("SwapFree");
        let swap_used = swap_total.saturating_sub(swap_free);
        let cached = get("Cached")
            .saturating_add(get("SReclaimable"))
            .saturating_sub(get("Shmem"));
        let mem_pct = if total > 0 {
            used as f64 / total as f64 * 100.0
        } else {
            0.0
        };
        let mut mem = MemInfo {
            total,
            available,
            used,
            committed: get("Committed_AS"),
            commit_limit: get("CommitLimit"),
            cached,
            swap_total,
            swap_used,
            speed_mhz: None,
            history: std::mem::take(&mut self.memory),
        };
        warm(&mut mem.history, mem_pct, HISTORY);
        push(steps, &mut mem.history, mem_pct);
        self.memory.clone_from(&mem.history);

        // Disks
        let cur_disks = parse_diskstats();
        let mut disks = Vec::new();
        for (name, (model, mount, kind, capacity)) in &self.disk_meta {
            let cur = cur_disks.get(name).copied().unwrap_or([0; 5]);
            let prev = self.disk_prev.get(name).copied().unwrap_or(cur);
            let read_bps = cur[0].saturating_sub(prev[0]) as f64 * 512.0 / dt;
            let write_bps = cur[2].saturating_sub(prev[2]) as f64 * 512.0 / dt;
            let active_pct =
                (cur[4].saturating_sub(prev[4]) as f64 / (dt * 1000.0) * 100.0).clamp(0.0, 100.0);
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
            push(steps, &mut d.read_hist, read_bps);
            push(steps, &mut d.write_hist, write_bps);
            push(steps, &mut d.active_hist, active_pct);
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
            push(steps, &mut n.rx_hist, n.rx_bps);
            push(steps, &mut n.tx_hist, n.tx_bps);
            nets.push(n);
        }
        self.net_prev = cur_net;

        // GPU
        let mut nvidia_active = false;
        for gpu in &mut self.gpus {
            let dir = format!("/sys/class/drm/{}/device", gpu.id);
            let suspended =
                read_trim(&format!("{dir}/power/runtime_status")).as_deref() == Some("suspended");
            gpu.util_pct = if suspended {
                0.0
            } else {
                read_trim(&format!("{dir}/gpu_busy_percent"))
                    .and_then(|v| v.parse::<f64>().ok())
                    .unwrap_or(f64::NAN)
                    .clamp(0., 100.)
            };
            if gpu.vendor == "NVIDIA" {
                nvidia_active |= !suspended;
                if !suspended {
                    gpu.vram_total = 0;
                    gpu.vram_used = 0;
                }
            } else {
                gpu.vram_used = read_trim(&format!("{dir}/mem_info_vram_used"))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_default();
            }
        }
        self.nvidia_processes.clear();
        if nvidia_active {
            self.nvidia_processes = super::gpu::nvidia(&mut self.gpus);
        }
        let uptime_sec = read_trim("/proc/uptime")
            .and_then(|s| {
                s.split_whitespace()
                    .next()
                    .and_then(|v| v.parse::<f64>().ok())
            })
            .unwrap_or(0.0) as u64;
        self.disk_history_cache.clear();
        for d in &disks {
            self.disk_history_cache.insert(
                d.id.clone(),
                [
                    d.read_hist.clone(),
                    d.write_hist.clone(),
                    d.active_hist.clone(),
                ],
            );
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
            gpus: Vec::new(), // Filled after DRM client counters have arrived.
            uptime_sec,
            processes: 0,
            threads: 0,
            handles: 0,
        }
    }

    // Commit one sample per device, using the global driver reading when
    // available. Never insert an artificial zero before the DRM fallback.
    pub fn finish_gpu_sample(&mut self, totals: &crate::model::GpuUsage) {
        for gpu in &mut self.gpus {
            if !gpu.util_pct.is_finite() {
                gpu.util_pct = totals.device_peak(&gpu.pci).unwrap_or(f64::NAN);
            }
            if gpu.util_pct.is_finite() {
                let steps = if gpu.history.is_empty() {
                    1
                } else {
                    self.history_steps
                };
                push(steps, &mut gpu.history, gpu.util_pct);
            }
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
    while dq.len() < count {
        dq.push_back(value);
    }
}

fn push<T: Clone>(steps: usize, dq: &mut VecDeque<T>, value: T) {
    if steps == 0
        && let Some(last) = dq.back_mut()
    {
        *last = value;
        return;
    }
    for _ in 0..steps.min(HISTORY) {
        if dq.len() >= HISTORY {
            dq.pop_front();
        }
        dq.push_back(value.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_uses_seconds_and_bounds_long_pauses() {
        let mut history = VecDeque::from([1; HISTORY]);
        push(4, &mut history, 2);
        push(0, &mut history, 3);
        assert_eq!(history.len(), HISTORY);
        assert_eq!(history[55], 1);
        assert_eq!(history[56], 2);
        assert_eq!(history[59], 3);
        push(300, &mut history, 4);
        assert_eq!(history, VecDeque::from([4; HISTORY]));
    }

    #[test]
    fn disk_list_excludes_partitions() {
        for name in ["sda", "nvme0n1", "mmcblk1", "vda"] {
            assert!(is_physical_disk(name));
        }
        for name in ["nvme0n1p2", "sda1", "loop0", "zram0", "mmcblk0p3"] {
            assert!(!is_physical_disk(name));
        }
    }
}
