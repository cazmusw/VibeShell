//! /proc process enumeration, Linux desktop-app classification and process grouping.

use super::gpu::Counters as DrmCounters;
use crate::model::{Category, GpuUsage, GroupRow, ProcessSample};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct DesktopEntry {
    pub name: String,
    pub exec_name: String,
    pub icon: String,
    pub comment: String,
    pub vendor: String,
    pub wm_class: String,
    pub no_display: bool,
    pub hidden: bool,
}

#[derive(Clone, Debug)]
struct PrevProc {
    cpu_ticks: u64,
    read_bytes: u64,
    write_bytes: u64,
    start: u64,
    engines: DrmCounters,
}

pub struct ProcessTracker {
    prev: HashMap<u32, PrevProc>,
    prev_time: std::time::Instant,
    pub desktop: HashMap<String, DesktopEntry>,
    users: HashMap<u32, String>,
    pub interval: f64,
    round: u32,
    cache: HashMap<u32, DescriptorCache>,
    sockets: HashMap<(u32, u64), (u64, u64)>,
}

impl ProcessTracker {
    pub fn new() -> Self {
        Self {
            prev: HashMap::new(),
            prev_time: std::time::Instant::now(),
            desktop: load_desktop_entries(),
            users: load_users(),
            sockets: HashMap::new(),
            interval: 0.0,
            round: 0,
            cache: HashMap::new(),
        }
    }

    pub fn user_name(&mut self, uid: u32) -> String {
        self.users
            .get(&uid)
            .cloned()
            .unwrap_or_else(|| uid.to_string())
    }

    pub fn sample(&mut self, logical_cpus: usize) -> Vec<ProcessSample> {
        self.round = self.round.wrapping_add(1);
        let hz = rustix::param::clock_ticks_per_second() as f64;
        let now = std::time::Instant::now();
        let dt = now.duration_since(self.prev_time).as_secs_f64().max(0.08);
        self.prev_time = now;
        self.interval = dt;
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        let mut raw: BTreeMap<u32, RawProc> = BTreeMap::new();
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(pid) = name.parse::<u32>() else {
                continue;
            };
            if let Some(r) = read_proc(
                pid,
                &self.desktop,
                self.cache.entry(pid).or_default(),
                self.round,
            ) {
                raw.insert(pid, r);
            }
        }

        let mut clients = HashSet::new();
        let traffic = tcp_rates(&mut self.sockets, dt);
        let mut out = Vec::with_capacity(raw.len());
        let mut seen = HashSet::new();
        let divisor = (hz * dt * logical_cpus.max(1) as f64).max(1.0);
        for (&pid, r) in &raw {
            seen.insert(pid);
            let prev = self.prev.get(&pid).filter(|p| p.start == r.starttime);
            let cpu_ticks = r.utime.saturating_add(r.stime);
            let cpu = if let Some(p) = prev {
                cpu_ticks.saturating_sub(p.cpu_ticks) as f64 / divisor * 100.0
            } else {
                0.0
            };
            let cpu = cpu.clamp(0.0, 100.0);
            let disk_read = prev
                .map(|p| r.read_bytes.saturating_sub(p.read_bytes) as f64 / dt)
                .unwrap_or(0.0);
            let disk_write = prev
                .map(|p| r.write_bytes.saturating_sub(p.write_bytes) as f64 / dt)
                .unwrap_or(0.0);
            let (net_rx, net_tx) = traffic.get(&pid).copied().unwrap_or_default();
            let gpu = prev
                .map(|p| r.engines.delta(&p.engines, &mut clients))
                .unwrap_or_default();
            let category = classify(r, &raw, &self.desktop);
            let user = self.user_name(r.uid);
            let (display_name, description, publisher) =
                if let Some(d) = self.desktop.get(&r.exe_name) {
                    (d.name.clone(), d.comment.clone(), d.vendor.clone())
                } else if let Some(d) = self.desktop.get(&r.comm) {
                    (d.name.clone(), d.comment.clone(), d.vendor.clone())
                } else {
                    (
                        pretty_name(&r.exe_name, &r.comm),
                        String::new(),
                        String::new(),
                    )
                };
            let mem_private = r.resident_anon;
            out.push(ProcessSample {
                arch: r.arch.clone(),
                sid: r.sid,
                pid,
                ppid: r.ppid,
                uid: r.uid,
                user,
                name: display_name,
                comm: r.comm.clone(),
                exe: r.exe.clone(),
                cmdline: r.cmdline.clone(),
                description,
                publisher,
                state: r.state,
                cpu,
                cpu_time: cpu_ticks as f64 / hz,
                mem_rss: r.rss,
                mem_private,
                disk_read,
                disk_write,
                net_rx,
                net_tx,
                gpu,
                threads: r.threads,
                handles: r.handles,
                nice: r.nice,
                start_time: r.starttime,
                category,
                efficiency: r.batch,
            });
            self.prev.insert(
                pid,
                PrevProc {
                    cpu_ticks,
                    read_bytes: r.read_bytes,
                    write_bytes: r.write_bytes,
                    start: r.starttime,
                    engines: r.engines.clone(),
                },
            );
        }
        self.cache.retain(|pid, _| seen.contains(pid));
        self.prev.retain(|k, _| seen.contains(k));
        out
    }
}

#[derive(Clone, Debug)]
struct RawProc {
    batch: bool,
    arch: String,
    sid: u32,
    engines: DrmCounters,
    pid: u32,
    ppid: u32,
    uid: u32,
    comm: String,
    exe_name: String,
    exe: String,
    cmdline: String,
    state: char,
    utime: u64,
    stime: u64,
    starttime: u64,
    threads: u32,
    nice: i32,
    rss: u64,
    resident_anon: u64,
    read_bytes: u64,
    write_bytes: u64,
    handles: u32,
    environ_gui: bool,
}

fn elf_arch(pid: u32) -> Option<&'static str> {
    use std::io::Read;
    let mut buf = [0; 20];
    std::fs::File::open(format!("/proc/{pid}/exe"))
        .ok()?
        .read_exact(&mut buf)
        .ok()?;
    if &buf[..4] != b"\x7fELF" {
        return None;
    }
    match u16::from_le_bytes([buf[18], buf[19]]) {
        3 => Some("x86"),
        62 => Some("x64"),
        183 => Some("ARM64"),
        40 => Some("ARM"),
        _ => None,
    }
}

fn read_proc(
    pid: u32,
    desktop: &HashMap<String, DesktopEntry>,
    cache: &mut DescriptorCache,
    round: u32,
) -> Option<RawProc> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let comm = stat[open + 1..close].to_string();
    let t: Vec<&str> = stat[close + 1..].split_whitespace().collect();
    if t.len() < 22 {
        return None;
    }
    let parse = |i: usize| t.get(i).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let state = t[0].chars().next().unwrap_or('S');
    let ppid = parse(1) as u32;
    let utime = parse(11);
    let stime = parse(12);
    let nice = t[16].parse().unwrap_or_default();
    let threads = parse(17) as u32;
    let starttime = parse(19);
    let page_size = rustix::param::page_size() as u64;
    let rss = parse(21) * page_size;

    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let mut uid = 0u32;
    let mut status_threads = 0u32;
    let mut anonymous = None;
    let mut status_rss = 0u64;
    for line in status.lines() {
        if let Some((k, v)) = line.split_once(':') {
            match k {
                "Uid" => {
                    uid = v
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0)
                }
                "Threads" => status_threads = v.trim().parse().unwrap_or(0),
                "RssAnon" => {
                    anonymous = v
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse::<u64>().ok())
                        .map(|n| n * 1024)
                }
                "VmRSS" => {
                    status_rss = v
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0)
                        * 1024
                }
                _ => {}
            }
        }
    }
    let rss = if status_rss > 0 { status_rss } else { rss };
    let threads = if status_threads > 0 {
        status_threads
    } else {
        threads.max(1)
    };

    let exe = std::fs::read_link(format!("/proc/{pid}/exe"))
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline"))
        .map(|v| {
            v.split(|&b| b == 0)
                .filter(|s| !s.is_empty())
                .map(|s| String::from_utf8_lossy(s).to_string())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let mut exe_name = std::path::Path::new(&exe)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| comm.clone());
    if exe_name.is_empty() {
        exe_name = cmdline
            .split_whitespace()
            .next()
            .map(|s| {
                std::path::Path::new(s)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| s.to_string())
            })
            .unwrap_or_else(|| comm.clone());
    }
    if desktop.contains_key(&comm) && !desktop.contains_key(&exe_name) {
        exe_name = comm.clone();
    }

    let mut read_bytes = 0u64;
    let mut write_bytes = 0u64;
    if let Ok(io) = std::fs::read_to_string(format!("/proc/{pid}/io")) {
        for line in io.lines() {
            if let Some((k, v)) = line.split_once(':') {
                let n = v.trim().parse::<u64>().unwrap_or(0);
                match k.trim() {
                    "read_bytes" => read_bytes = n,
                    "write_bytes" => write_bytes = n,
                    _ => {}
                }
            }
        }
    }
    // RssAnon is a cheap resident-memory estimate. Reading smaps_rollup
    // walks every page table and stalls sampling on large applications.
    let resident_anon = anonymous.unwrap_or(rss);
    if cache.start != starttime || cache.exe != exe || (pid.wrapping_add(round)) % 8 == 0 {
        if cache.start != starttime || cache.exe != exe {
            cache.arch = elf_arch(pid).unwrap_or("—").into();
        }
        cache.start = starttime;
        cache.exe.clone_from(&exe);
        cache.scan(pid);
        cache.gui = std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|bytes| {
            bytes
                .split(|&b| b == 0)
                .any(|s| s.starts_with(b"DISPLAY=") || s.starts_with(b"WAYLAND_DISPLAY="))
        });
    }
    let environ_gui = cache.gui;
    let handles = std::fs::metadata(format!("/proc/{pid}/fd"))
        .ok()
        .map(|m| m.len() as u32)
        .filter(|n| *n > 0)
        .unwrap_or(cache.count);
    let engines = cache.engines();
    Some(RawProc {
        batch: parse(38) == 3,
        arch: cache.arch.clone(),
        sid: parse(3) as u32,
        engines,
        pid,
        ppid,
        uid,
        comm,
        exe_name,
        exe,
        cmdline,
        state,
        utime,
        stime,
        starttime,
        threads,
        nice,
        rss,
        resident_anon,
        read_bytes,
        write_bytes,
        handles,
        environ_gui,
    })
}

// ss -O prints one line per socket. Use kernel TCP counters, never
// distribute unrelated interface traffic among listening processes.
type Counters = HashMap<(u32, u64), (u64, u64)>;

fn parse_tcp(text: &str) -> Counters {
    let mut out = Counters::new();
    for line in text.lines() {
        let Some(pid) = line
            .rsplit_once("pid=")
            .and_then(|(_, v)| v.split(',').next()?.parse().ok())
        else {
            continue;
        };
        let number = |name: &str| {
            line.split_whitespace()
                .find_map(|s| s.strip_prefix(name)?.parse::<u64>().ok())
        };
        if let Some(ino) = number("ino:").filter(|i| *i != 0) {
            out.insert(
                (pid, ino),
                (
                    number("bytes_received:").unwrap_or(0),
                    number("bytes_sent:").unwrap_or(0),
                ),
            );
        }
    }
    out
}

fn tcp_rates(prev: &mut Counters, dt: f64) -> HashMap<u32, (f64, f64)> {
    let mut rates = HashMap::new();
    let cur = std::process::Command::new("ss")
        .arg("-HtinpeO")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_tcp(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();
    for (key, &(rx, tx)) in &cur {
        if let Some(&(a, b)) = prev.get(key) {
            let entry = rates.entry(key.0).or_insert((0.0, 0.0));
            entry.0 += rx.saturating_sub(a) as f64 / dt;
            entry.1 += tx.saturating_sub(b) as f64 / dt;
        }
    }
    *prev = cur;
    rates
}

#[derive(Default)]
struct DescriptorCache {
    start: u64,
    exe: String,
    gui: bool,
    arch: String,
    count: u32,
    drm: Vec<std::path::PathBuf>,
}

impl DescriptorCache {
    // Stagger descriptor discovery. Only DRM counters need per-tick reads.
    fn scan(&mut self, pid: u32) {
        self.drm.clear();
        self.count = 0;
        if let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) {
            for fd in fds.flatten() {
                self.count += 1;
                if std::fs::read_link(fd.path()).is_ok_and(|p| p.starts_with("/dev/dri")) {
                    self.drm.push(
                        std::path::PathBuf::from(format!("/proc/{pid}/fdinfo"))
                            .join(fd.file_name()),
                    );
                }
            }
        }
    }

    fn engines(&self) -> DrmCounters {
        let mut counters = DrmCounters::default();
        for path in &self.drm {
            if let Ok(text) = std::fs::read_to_string(path) {
                counters.read(&text);
            }
        }
        counters
    }
}

fn load_users() -> HashMap<u32, String> {
    let mut out = HashMap::new();
    if let Ok(text) = std::fs::read_to_string("/etc/passwd") {
        for line in text.lines() {
            let mut it = line.split(':');
            let name = it.next().unwrap_or("");
            let _ = it.next();
            if let Some(uid) = it.next().and_then(|s| s.parse::<u32>().ok()) {
                out.insert(uid, name.to_string());
            }
        }
    }
    out
}

fn desktop_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(d) = std::env::var("XDG_DATA_HOME") {
        dirs.push(std::path::PathBuf::from(d).join("applications"));
    }
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(std::path::PathBuf::from(home).join(".local/share/applications"));
    }
    if let Ok(d) = std::env::var("XDG_DATA_DIRS") {
        for p in d.split(':') {
            if !p.is_empty() {
                dirs.push(std::path::PathBuf::from(p).join("applications"));
            }
        }
    }
    dirs.push("/usr/share/applications".into());
    dirs.push("/usr/local/share/applications".into());
    dirs.push("/run/current-system/sw/share/applications".into());
    dirs.push("/var/lib/snapd/desktop/applications".into());
    dirs
}

pub fn load_desktop_entries() -> HashMap<String, DesktopEntry> {
    let mut out = HashMap::new();
    for dir in desktop_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|s| s.to_str()) != Some("desktop") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let mut section = String::new();
            let mut name = String::new();
            let mut exec = String::new();
            let mut icon = String::new();
            let mut comment = String::new();
            let mut vendor = String::new();
            let mut wm_class = String::new();
            let mut no_display = false;
            let mut hidden = false;
            for line in text.lines() {
                let l = line.trim();
                if l.is_empty() || l.starts_with('#') {
                    continue;
                }
                if l.starts_with('[') && l.ends_with(']') {
                    section = l[1..l.len() - 1].to_string();
                    continue;
                }
                if section != "Desktop Entry" {
                    continue;
                }
                let Some((k, v)) = l.split_once('=') else {
                    continue;
                };
                match k {
                    "Name" => name = v.to_string(),
                    "Exec" => exec = v.to_string(),
                    "Icon" => icon = v.to_string(),
                    "Comment" => comment = v.to_string(),
                    "Vendor" | "X-Vendor" => vendor = v.to_string(),
                    "StartupWMClass" => wm_class = v.to_string(),
                    "NoDisplay" => no_display = v == "true",
                    "Hidden" => hidden = v == "true",
                    _ => {}
                }
            }
            if name.is_empty() || no_display || hidden {
                continue;
            }
            let mut it = exec.split_whitespace();
            let mut first = it.next().unwrap_or("");
            while first.contains('=') && !first.starts_with('/') {
                first = it.next().unwrap_or("");
            }
            let first = first.trim_matches('"').trim_matches('\'');
            let exec_name = std::path::Path::new(first)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if exec_name.is_empty() {
                continue;
            }
            let entry = DesktopEntry {
                name: name.clone(),
                exec_name: exec_name.clone(),
                icon,
                comment,
                vendor,
                wm_class: wm_class.clone(),
                no_display,
                hidden,
            };
            out.entry(exec_name).or_insert_with(|| entry.clone());
            if !wm_class.is_empty() {
                let wmc = wm_class.clone();
                out.entry(wm_class).or_insert_with(|| DesktopEntry {
                    exec_name: wmc,
                    ..entry.clone()
                });
            }
        }
    }
    out
}

fn pretty_name(exe_name: &str, comm: &str) -> String {
    let base = if !exe_name.is_empty() && exe_name != comm {
        exe_name
    } else {
        comm
    };
    if base.is_empty() {
        return "—".into();
    }
    let mut s = base.to_string();
    for suffix in [".exe", ".bin", "-bin", ".so", ".py"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.to_string();
        }
    }
    let mut chars = s.chars();
    if let Some(first) = chars.next() {
        first.to_uppercase().collect::<String>() + chars.as_str()
    } else {
        s
    }
}

const SYSTEM_EXE: &[&str] = &[
    "systemd",
    "systemd-journald",
    "systemd-logind",
    "systemd-udevd",
    "systemd-resolved",
    "systemd-networkd",
    "systemd-timesyncd",
    "dbus-daemon",
    "dbus-broker",
    "pipewire",
    "pipewire-pulse",
    "wireplumber",
    "polkitd",
    "rtkit-daemon",
    "accounts-daemon",
    "udisksd",
    "upowerd",
    "cron",
    "crond",
    "atd",
    "sshd",
    "login",
    "gdm",
    "sddm",
    "labwc",
    "mosaic-shell",
    "mosaic-services",
    "Xwayland",
    "Xorg",
    "gnome-shell",
    "plasmashell",
    "sway",
    "hyprland",
    "kwin_wayland",
    "xdg-desktop-portal",
    "xdg-desktop-portal-gtk",
    "xdg-desktop-portal-wlr",
    "gvfsd",
    "tracker-miner",
    "fwupd",
    "bottom",
    "top",
    "init",
    "kworker",
    "ksoftirqd",
    "migration",
    "rcu",
    "irq",
    "watchdog",
    "cgroup",
    "kcompactd",
    "kswapd",
    "jbd2",
    "nix-daemon",
    "containerd",
    "dockerd",
    "NetworkManager",
    "wpa_supplicant",
    "iwd",
    "avahi-daemon",
    "cupsd",
    "nscd",
    "haveged",
    "thermald",
    "tuned",
    "irqbalance",
];

fn classify(
    p: &RawProc,
    all: &BTreeMap<u32, RawProc>,
    desktop: &HashMap<String, DesktopEntry>,
) -> Category {
    if p.uid == 0 || p.ppid == 0 || p.state == 'Z' {
        return Category::Windows;
    }
    let base = p.exe_name.to_ascii_lowercase();
    let comm = p.comm.to_ascii_lowercase();
    for s in SYSTEM_EXE {
        let sl = s.to_ascii_lowercase();
        if base.starts_with(&sl) || comm.starts_with(&sl) {
            return Category::Windows;
        }
    }
    if desktop.contains_key(&p.exe_name) || desktop.contains_key(&p.comm) {
        return Category::App;
    }
    if p.environ_gui {
        // GUI session helpers vs real applications
        if base.contains("portal")
            || base.contains("gvfs")
            || base.contains("dbus")
            || base.contains("at-spi")
        {
            return Category::Background;
        }
        return Category::App;
    }
    let _ = all;
    Category::Background
}

pub fn build_groups(processes: &[ProcessSample]) -> Vec<GroupRow> {
    let by_pid: HashMap<u32, usize> = processes
        .iter()
        .enumerate()
        .map(|(i, p)| (p.pid, i))
        .collect();
    let mut all: Vec<GroupRow> = Vec::new();
    let mut app_groups: BTreeMap<u32, GroupRow> = BTreeMap::new();
    // Background and Windows processes are grouped by executable name.
    let mut other_groups: BTreeMap<(u8, u32, String), GroupRow> = BTreeMap::new();

    let cat_ord = |c: Category| match c {
        Category::App => 0u8,
        Category::Background => 1,
        Category::Windows => 2,
    };

    for (idx, p) in processes.iter().enumerate() {
        if p.category == Category::App {
            // Walk up to the topmost App ancestor.
            let mut root_idx = idx;
            let mut hops = 0;
            let mut cur = p.ppid;
            while hops < 24 && cur > 1 {
                if let Some(&parent_pos) = by_pid.get(&cur) {
                    if processes[parent_pos].category == Category::App
                        && processes[parent_pos].uid == p.uid
                        && processes[parent_pos].exe == p.exe
                    {
                        root_idx = parent_pos;
                    } else {
                        break;
                    }
                    cur = processes[parent_pos].ppid;
                } else {
                    break;
                }
                hops += 1;
            }
            let root = &processes[root_idx];
            let key = format!("app:{}:{}:{}", root.pid, root.start_time, root.name);
            let group = app_groups.entry(root.pid).or_insert_with(|| GroupRow {
                key: key.clone(),
                category: Category::App,
                label: root.name.clone(),
                count: 0,
                children: Vec::new(),
                expanded: false,
                cpu: 0.0,
                mem: 0,
                disk: 0.0,
                net: 0.0,
                gpu: 0.0,
                efficiency: false,
                pid: root.pid,
                uid: root.uid,
                representative: root_idx,
            });
            group.count += 1;
            group.children.push(idx);
            group.cpu += p.cpu;
            group.mem += p.mem_private;
            group.disk += p.disk_total();
            group.net += p.net_total();
            group.efficiency |= p.efficiency;
            if idx == root_idx {
                group.representative = idx;
                group.label = root.name.clone();
            }
        } else {
            let label = if p.name.is_empty() {
                p.comm.clone()
            } else {
                p.name.clone()
            };
            let key = format!("{}:{}:{}", cat_ord(p.category), p.uid, label);
            let group = other_groups
                .entry((cat_ord(p.category), p.uid, label.clone()))
                .or_insert_with(|| GroupRow {
                    key: key.clone(),
                    category: p.category,
                    label: label.clone(),
                    count: 0,
                    children: Vec::new(),
                    expanded: false,
                    cpu: 0.0,
                    mem: 0,
                    disk: 0.0,
                    net: 0.0,
                    gpu: 0.0,
                    efficiency: false,
                    pid: p.pid,
                    uid: p.uid,
                    representative: idx,
                });
            group.count += 1;
            group.children.push(idx);
            group.cpu += p.cpu;
            group.mem += p.mem_private;
            group.disk += p.disk_total();
            group.net += p.net_total();
            group.efficiency |= p.efficiency;
        }
    }
    all.extend(app_groups.into_values());
    all.extend(other_groups.into_values());
    for group in &mut all {
        group.gpu = if group.children.len() == 1 {
            processes[group.representative].gpu.peak()
        } else {
            GpuUsage::combine(group.children.iter().map(|&i| &processes[i])).peak()
        };
    }
    all.sort_by_cached_key(|g| (cat_ord(g.category), g.label.to_lowercase()));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tcp_uses_socket_owner_and_byte_counters() {
        let sockets = parse_tcp(
            "ESTAB users:((app,pid=42,fd=8)) ino:711 bytes_sent:20 bytes_received:390\nESTAB ino:13 bytes_received:600",
        );
        assert_eq!(sockets.len(), 1);
        assert_eq!(sockets[&(42, 711)], (390, 20));
    }
    #[test]
    fn concurrent_engines_are_not_added() {
        let mut usage = GpuUsage::default();
        usage.add("A", "render", 40.0);
        usage.add("A", "render", 25.0);
        usage.add("A", "video", 60.0);
        usage.add("B", "render", 42.0);
        assert_eq!(usage.peak(), 65.0);
        usage.add("A", "render", 55.0);
        assert_eq!(usage.peak(), 100.0);
    }
}
