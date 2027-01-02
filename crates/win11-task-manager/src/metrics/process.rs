//! /proc process enumeration, Linux desktop-app classification and process grouping.

use crate::model::{Category, GroupRow, ProcessSample};
use std::collections::{BTreeMap, HashMap, HashSet};

const HZ: f64 = 100.0;
const HISTORY: usize = 60;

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
    net_rx: u64,
    net_tx: u64,
}

pub struct ProcessTracker {
    prev: HashMap<u32, PrevProc>,
    prev_time: std::time::Instant,
    pub desktop: HashMap<String, DesktopEntry>,
    users: HashMap<u32, String>,
    pub efficiency: HashSet<u32>,
    net_history: BTreeMap<u32, [VecDeque<f64>; 2]>,
    pub last_net_total: f64,
}

use std::collections::VecDeque;

impl ProcessTracker {
    pub fn new() -> Self {
        Self {
            prev: HashMap::new(),
            prev_time: std::time::Instant::now(),
            desktop: load_desktop_entries(),
            users: load_users(),
            efficiency: HashSet::new(),
            net_history: BTreeMap::new(),
            last_net_total: 0.0,
        }
    }

    pub fn user_name(&mut self, uid: u32) -> String {
        self.users.get(&uid).cloned().unwrap_or_else(|| uid.to_string())
    }

    pub fn sample(&mut self, logical_cpus: usize, total_mem: u64, global_net_bps: f64) -> Vec<ProcessSample> {
        let now = std::time::Instant::now();
        let dt = now.duration_since(self.prev_time).as_secs_f64().max(0.08);
        self.prev_time = now;
        self.last_net_total = global_net_bps;

        let mut uid_map = BTreeMap::<u32, Vec<u32>>::new();
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        let mut raw: BTreeMap<u32, RawProc> = BTreeMap::new();
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(pid) = name.parse::<u32>() else { continue };
            if let Some(r) = read_proc(pid, &self.desktop) {
                uid_map.entry(r.uid).or_default().push(pid);
                raw.insert(pid, r);
            }
        }

        // Socket inodes -> pids for network attribution
        let mut sock_owner = HashMap::<u32, u32>::new();
        let active_inodes = active_tcp_inodes();
        for (&pid, r) in &raw {
            if !active_inodes.is_empty() {
                let fd_dir = format!("/proc/{pid}/fd");
                if let Ok(fds) = std::fs::read_dir(&fd_dir) {
                    let mut count = 0u32;
                    for fd in fds.flatten() {
                        if let Ok(target) = std::fs::read_link(fd.path()) {
                            let s = target.to_string_lossy();
                            if let Some(ino) = s.strip_prefix("socket:[").and_then(|x| x.strip_suffix(']'))
                                && let Ok(num) = ino.parse::<u64>()
                                && active_inodes.contains(&num)
                            {
                                count += 1;
                            }
                        }
                    }
                    if count > 0 {
                        sock_owner.insert(pid, count);
                    }
                }
            }
            let _ = r;
        }
        let total_sockets: u32 = sock_owner.values().sum::<u32>();

        let mut out = Vec::with_capacity(raw.len());
        let mut seen = HashSet::new();
        let divisor = (HZ * dt * logical_cpus.max(1) as f64).max(1.0);
        for (&pid, r) in &raw {
            seen.insert(pid);
            let prev = self.prev.get(&pid);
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
            let share = sock_owner.get(&pid).copied().unwrap_or(0u32);
            let net_rx = if total_sockets > 0 && share > 0 {
                global_net_bps * 0.55 * (share as f64 / total_sockets as f64)
            } else {
                0.0
            };
            let net_tx = if total_sockets > 0 && share > 0 {
                global_net_bps * 0.45 * (share as f64 / total_sockets as f64)
            } else {
                0.0
            };
            let category = classify(r, &raw, &self.desktop);
            let user = self.user_name(r.uid);
            let (display_name, description, publisher) =
                if let Some(d) = self.desktop.get(&r.exe_name) {
                    (d.name.clone(), d.comment.clone(), d.vendor.clone())
                } else if let Some(d) = self.desktop.get(&r.comm) {
                    (d.name.clone(), d.comment.clone(), d.vendor.clone())
                } else {
                    (pretty_name(&r.exe_name, &r.comm), String::new(), String::new())
                };
            let mem_private = if r.pss > 0 { r.pss } else { r.rss };
            let _ = total_mem;
            out.push(ProcessSample {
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
                cpu_time: cpu_ticks as f64 / HZ,
                mem_rss: r.rss,
                mem_private,
                disk_read,
                disk_write,
                net_rx,
                net_tx,
                gpu: 0.0,
                threads: r.threads,
                handles: r.handles,
                nice: r.nice,
                start_time: r.starttime,
                category,
                efficiency: self.efficiency.contains(&pid),
            });
            self.prev.insert(
                pid,
                PrevProc {
                    cpu_ticks,
                    read_bytes: r.read_bytes,
                    write_bytes: r.write_bytes,
                    net_rx: 0,
                    net_tx: 0,
                },
            );
        }
        self.prev.retain(|k, _| seen.contains(k));
        self.net_history.retain(|k, _| seen.contains(k));

        // Attribute GPU VRAM / engine usage from fdinfo where available.
        let gpu_usage = read_fdinfo_gpu();
        for p in &mut out {
            if let Some(u) = gpu_usage.get(&p.pid) {
                p.gpu = *u;
            }
            let h = self.net_history.entry(p.pid).or_insert([VecDeque::new(), VecDeque::new()]);
            if h[0].len() >= HISTORY {
                h[0].pop_front();
                h[1].pop_front();
            }
            h[0].push_back(p.net_rx);
            h[1].push_back(p.net_tx);
        }
        out.sort_by_key(|p| p.pid);
        out
    }
}

#[derive(Clone, Debug)]
struct RawProc {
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
    pss: u64,
    read_bytes: u64,
    write_bytes: u64,
    handles: u32,
    environ_gui: bool,
}

fn read_proc(pid: u32, desktop: &HashMap<String, DesktopEntry>) -> Option<RawProc> {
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
    let nice = parse(16) as i32;
    let threads = parse(17) as u32;
    let starttime = parse(19);
    let page_size = 4096u64;
    let rss = parse(21) * page_size;

    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let mut uid = 0u32;
    let mut status_threads = 0u32;
    let mut status_rss = 0u64;
    for line in status.lines() {
        if let Some((k, v)) = line.split_once(':') {
            match k {
                "Uid" => uid = v.split_whitespace().next().and_then(|s| s.parse().ok()).unwrap_or(0),
                "Threads" => status_threads = v.trim().parse().unwrap_or(0),
                "VmRSS" => status_rss = v.split_whitespace().next().and_then(|s| s.parse().ok()).unwrap_or(0) * 1024,
                _ => {}
            }
        }
    }
    let rss = if status_rss > 0 { status_rss } else { rss };
    let threads = if status_threads > 0 { status_threads } else { threads.max(1) };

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
            .map(|s| std::path::Path::new(s).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| s.to_string()))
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
    let mut pss = 0u64;
    if let Ok(rollup) = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")) {
        for line in rollup.lines() {
            if let Some(rest) = line.strip_prefix("Pss:") {
                pss = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0)
                    * 1024;
                break;
            }
        }
    }
    let handles = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .map(|d| d.count() as u32)
        .unwrap_or(0);
    let environ_gui = std::fs::read(format!("/proc/{pid}/environ"))
        .map(|bytes| {
            bytes
                .windows(6)
                .any(|w| w == b"DISPLAY" || w == b"WAYLAND")
                || bytes.windows(15).any(|w| w == b"XDG_CURRENT_DES")
        })
        .unwrap_or(false);
    Some(RawProc {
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
        pss,
        read_bytes,
        write_bytes,
        handles,
        environ_gui,
    })
}

fn active_tcp_inodes() -> HashSet<u64> {
    let mut out = HashSet::new();
    for path in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(text) = std::fs::read_to_string(path) else { continue };
        for line in text.lines().skip(1) {
            let t: Vec<&str> = line.split_whitespace().collect();
            if t.len() > 9 && t[3] == "0A" {
                if let Ok(ino) = t[9].parse::<u64>() {
                    out.insert(ino);
                }
            }
        }
    }
    out
}

fn read_fdinfo_gpu() -> HashMap<u32, f64> {
    let mut out = HashMap::new();
    let Ok(pids) = std::fs::read_dir("/proc") else { return out };
    for e in pids.flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
        let Ok(fds) = std::fs::read_dir(e.path().join("fdinfo")) else { continue };
        let mut max_active = 0u64;
        let mut total = 0u64;
        let mut found = false;
        for fd in fds.flatten() {
            let Ok(text) = std::fs::read_to_string(fd.path()) else { continue };
            if !text.contains("drm-driver") {
                continue;
            }
            found = true;
            for line in text.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim().starts_with("drm-active-") {
                        max_active = max_active.max(v.trim().parse::<u64>().unwrap_or(0));
                    } else if k.trim().starts_with("drm-total-") {
                        total = total.max(v.trim().parse::<u64>().unwrap_or(0));
                    }
                }
            }
        }
        if found && total > 0 {
            out.insert(pid, (max_active as f64 / total as f64 * 100.0).clamp(0.0, 100.0));
        }
    }
    out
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
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|s| s.to_str()) != Some("desktop") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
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
                let Some((k, v)) = l.split_once('=') else { continue };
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
    "systemd", "systemd-journald", "systemd-logind", "systemd-udevd", "systemd-resolved",
    "systemd-networkd", "systemd-timesyncd", "dbus-daemon", "dbus-broker", "pipewire",
    "pipewire-pulse", "wireplumber", "polkitd", "rtkit-daemon", "accounts-daemon",
    "udisksd", "upowerd", "cron", "crond", "atd", "sshd", "login", "gdm", "sddm",
    "labwc", "mosaic-shell", "mosaic-services", "Xwayland", "Xorg", "gnome-shell",
    "plasmashell", "sway", "hyprland", "kwin_wayland", "xdg-desktop-portal",
    "xdg-desktop-portal-gtk", "xdg-desktop-portal-wlr", "gvfsd", "tracker-miner",
    "fwupd", "bottom", "top", "init", "kworker", "ksoftirqd", "migration", "rcu",
    "irq", "watchdog", "cgroup", "kcompactd", "kswapd", "jbd2", "nix-daemon",
    "containerd", "dockerd", "NetworkManager", "wpa_supplicant", "iwd", "avahi-daemon",
    "cupsd", "nscd", "haveged", "thermald", "tuned", "irqbalance",
];

fn classify(p: &RawProc, all: &BTreeMap<u32, RawProc>, desktop: &HashMap<String, DesktopEntry>) -> Category {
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
        if base.contains("portal") || base.contains("gvfs") || base.contains("dbus") || base.contains("at-spi") {
            return Category::Background;
        }
        return Category::App;
    }
    let _ = all;
    Category::Background
}

pub fn build_groups(
    processes: &[ProcessSample],
    expanded: &HashSet<String>,
) -> (Vec<GroupRow>, BTreeMap<Category, usize>, BTreeMap<Category, usize>) {
    let by_pid: HashMap<u32, usize> = processes.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
    let mut all: Vec<GroupRow> = Vec::new();
    let mut app_groups: BTreeMap<u32, GroupRow> = BTreeMap::new();
    // Background and Windows processes are grouped by executable name.
    let mut other_groups: BTreeMap<(u8, String), GroupRow> = BTreeMap::new();
    let mut sums = BTreeMap::<Category, usize>::new();

    let cat_ord = |c: Category| match c {
        Category::App => 0u8,
        Category::Background => 1,
        Category::Windows => 2,
    };

    for (idx, p) in processes.iter().enumerate() {
        *sums.entry(p.category).or_default() += 1;
        if p.category == Category::App {
            // Walk up to the topmost App ancestor.
            let mut root_idx = idx;
            let mut hops = 0;
            let mut cur = p.ppid;
            while hops < 24 && cur > 1 {
                if let Some(&parent_pos) = by_pid.get(&cur) {
                    if processes[parent_pos].category == Category::App {
                        root_idx = parent_pos;
                    }
                    cur = processes[parent_pos].ppid;
                } else {
                    break;
                }
                hops += 1;
            }
            let root = &processes[root_idx];
            let key = format!("app:{}:{}", root.pid, root.name);
            let is_expanded = expanded.contains(&key);
            let group = app_groups.entry(root.pid).or_insert_with(|| GroupRow {
                key: key.clone(),
                category: Category::App,
                label: root.name.clone(),
                count: 0,
                children: Vec::new(),
                expanded: is_expanded,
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
            group.mem += p.mem_private.max(p.mem_rss / 2);
            group.disk += p.disk_total();
            group.net += p.net_total();
            group.gpu += p.gpu;
            group.efficiency |= p.efficiency;
            if idx == root_idx {
                group.representative = idx;
                group.label = root.name.clone();
            }
        } else {
            let label = if p.name.is_empty() { p.comm.clone() } else { p.name.clone() };
            let key = format!("{}:{}", cat_ord(p.category), label);
            let is_expanded = expanded.contains(&key);
            let group = other_groups.entry((cat_ord(p.category), label.clone())).or_insert_with(|| GroupRow {
                key: key.clone(),
                category: p.category,
                label: label.clone(),
                count: 0,
                children: Vec::new(),
                expanded: is_expanded,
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
            group.mem += p.mem_private.max(p.mem_rss / 2);
            group.disk += p.disk_total();
            group.net += p.net_total();
            group.gpu += p.gpu;
            group.efficiency |= p.efficiency;
        }
    }
    all.extend(app_groups.into_values());
    all.extend(other_groups.into_values());
    all.sort_by(|a, b| {
        cat_ord(a.category)
            .cmp(&cat_ord(b.category))
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    let mut counts = BTreeMap::<Category, usize>::new();
    for g in &all {
        *counts.entry(g.category).or_default() += 1;
    }
    (all, counts, sums)
}

pub fn group_summary(section: Category, processes: &[ProcessSample]) -> (f64, u64, f64, f64, f64) {
    let mut cpu = 0.0;
    let mut mem = 0;
    let mut disk = 0.0;
    let mut net = 0.0;
    let mut gpu = 0.0;
    for p in processes.iter().filter(|p| p.category == section) {
        cpu += p.cpu;
        mem += p.mem_private.max(p.mem_rss / 2);
        disk += p.disk_total();
        net += p.net_total();
        gpu += p.gpu;
    }
    (cpu, mem, disk, net, gpu)
}
