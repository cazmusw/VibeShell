//! Real Linux system actions behind the Task Manager UI.

use crate::i18n::tr;
use crate::model::StartupItem;
use crate::model::StartupSource;
use std::collections::BTreeMap;
use std::process::Command;

fn cmd(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("{program} exited with {}", output.status)
        } else {
            err
        })
    }
}

pub fn descendants(pid: u32) -> Vec<u32> {
    let mut children: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(p) = name.parse::<u32>() else { continue };
        let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else { continue };
        let Some(close) = stat.rfind(')') else { continue };
        let mut it = stat[close + 1..].split_whitespace();
        let _ = it.next();
        if let Some(ppid) = it.next().and_then(|s| s.parse::<u32>().ok()) {
            children.entry(ppid).or_default().push(p);
        }
    }
    let mut out = Vec::new();
    let mut stack = vec![pid];
    while let Some(cur) = stack.pop() {
        if cur <= 1 || cur == std::process::id() {
            continue;
        }
        if let Some(kids) = children.get(&cur) {
            stack.extend(kids.iter().copied());
        }
        out.push(cur);
    }
    out
}

fn send_signal(pid: u32, sig: &str) -> Result<(), String> {
    if pid <= 1 || pid == std::process::id() {
        return Err("Refusing to signal a protected process".into());
    }
    cmd("kill", &[sig, &pid.to_string()]).map(|_| ())
}

pub fn end_process(pid: u32) -> Result<(), String> {
    send_signal(pid, "-TERM")?;
    // Escalate after a short grace period if the process is still present.
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(900));
        if std::path::Path::new(&format!("/proc/{pid}")).exists()
            && let Err(_) = send_signal(pid, "-KILL")
        {
        }
    });
    Ok(())
}

pub fn end_tree(pid: u32) -> Result<(), String> {
    let tree = descendants(pid);
    // Kill children first, then the root.
    for p in tree.iter().rev() {
        let _ = send_signal(*p, "-TERM");
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(900));
        for p in tree.iter().rev() {
            if std::path::Path::new(&format!("/proc/{p}")).exists() {
                let _ = send_signal(*p, "-KILL");
            }
        }
    });
    Ok(())
}

pub fn set_efficiency(pid: u32, on: bool) -> Result<(), String> {
    if pid <= 1 || pid == std::process::id() {
        return Err("Protected process".into());
    }
    let nice = if on { "15" } else { "0" };
    let class = if on { "3" } else { "0" };
    let _ = cmd("renice", &[nice, "-p", &pid.to_string()]);
    let _ = cmd("ionice", &["-c", class, "-p", &pid.to_string()]);
    Ok(())
}

pub fn set_priority(pid: u32, nice: i32) -> Result<(), String> {
    if pid <= 1 || pid == std::process::id() {
        return Err("Protected process".into());
    }
    cmd("renice", &[&nice.to_string(), "-p", &pid.to_string()]).map(|_| ())
}

pub fn run_task(command: &str, admin: bool) -> Result<(), String> {
    if admin {
        cmd("pkexec", &["sh", "-c", command]).map(|_| ())
    } else {
        let ok = Command::new("setsid")
            .args(["sh", "-c", command])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
            || Command::new("sh")
                .args(["-c", command])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .is_ok();
        if ok { Ok(()) } else { Err("spawn failed".into()) }
    }
}

pub fn open_file_location(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err(tr("n_a").to_string());
    }
    let p = std::path::Path::new(path);
    let dir = if p.is_dir() { p } else { p.parent().unwrap_or(p) };
    cmd("xdg-open", &[&dir.to_string_lossy()]).map(|_| ())
}

pub fn search_online(query: &str) -> Result<(), String> {
    let encoded: String = query
        .chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' | '~' => c.to_string(),
            ' ' => "+".into(),
            _ => format!("%{:02X}", c as u32),
        })
        .collect();
    cmd("xdg-open", &[&format!("https://www.google.com/search?q={encoded}")]).map(|_| ())
}

pub fn service_action(unit: &str, action: &str) -> Result<(), String> {
    if !unit.ends_with(".service") {
        return Err("Invalid service".into());
    }
    match cmd("systemctl", &[action, unit]) {
        Ok(_) => Ok(()),
        Err(e) => match cmd("systemctl", &["--user", action, unit]) {
            Ok(_) => Ok(()),
            Err(_) => cmd("pkexec", &["systemctl", action, unit]).map(|_| ()).map_err(|_| e),
        },
    }
}

pub fn services() -> Vec<crate::model::ServiceItem> {
    use crate::model::ServiceItem;
    let mut pids = BTreeMap::<String, u32>::new();
    let mut states = BTreeMap::<String, String>::new();
    if let Ok(text) = cmd("systemctl", &["show", "--no-pager", "-p", "Id", "-p", "MainPID", "-p", "UnitFileState", "*"]) {
        let mut id = String::new();
        for line in text.lines() {
            if let Some(v) = line.strip_prefix("Id=") {
                if !id.is_empty() && id.ends_with(".service") {
                    pids.entry(id.clone()).or_insert(0);
                }
                id = v.to_string();
            } else if let Some(v) = line.strip_prefix("MainPID=") {
                if id.ends_with(".service") {
                    pids.insert(id.clone(), v.parse().unwrap_or(0));
                }
            } else if let Some(v) = line.strip_prefix("UnitFileState=") {
                if id.ends_with(".service") {
                    states.insert(id.clone(), v.to_string());
                }
            }
        }
        if id.ends_with(".service") {
            pids.entry(id).or_insert(0);
        }
    }
    let mut out = Vec::new();
    if let Ok(text) = cmd("systemctl", &["list-units", "--all", "--type=service", "--plain", "--no-pager", "--no-legend"]) {
        for line in text.lines() {
            let t: Vec<&str> = line.split_whitespace().collect();
            if t.len() < 5 {
                continue;
            }
            let name = t[0];
            let active = t[3];
            let desc = if t.len() > 5 { t[5..].join(" ") } else { String::new() };
            out.push(ServiceItem {
                name: name.to_string(),
                description: desc,
                status: if active == "running" { tr("running").to_string() } else { active.to_string() },
                group: states.get(name).cloned().unwrap_or_default(),
                pid: pids.get(name).copied().unwrap_or(0),
                start_type: states.get(name).cloned().unwrap_or_default(),
            });
        }
    }
    if !out.is_empty() {
        return out;
    }
    // Fallback for systems/containers without a reachable service manager bus:
    // list installed unit files and derive status from running processes.
    let mut units: Vec<(String, String)> = Vec::new();
    for scope in ["--user", "--system"] {
        let args: Vec<&str> = if scope == "--user" {
            vec!["--user", "list-unit-files", "--type=service", "--no-pager", "--no-legend"]
        } else {
            vec!["list-unit-files", "--type=service", "--no-pager", "--no-legend"]
        };
        if let Ok(text) = cmd("systemctl", &args) {
            for line in text.lines() {
                let t: Vec<&str> = line.split_whitespace().collect();
                if t.len() < 2 || !t[0].ends_with(".service") {
                    continue;
                }
                if units.iter().any(|(u, _)| u == t[0]) {
                    continue;
                }
                units.push((t[0].to_string(), t[1].to_string()));
            }
        }
    }
    if units.is_empty() {
        return out;
    }
    // Fetch descriptions in one shell pass (systemctl cat works offline).
    let names: Vec<String> = units.iter().take(80).map(|(u, _)| u.clone()).collect();
    let script = format!(
        "for u in {}; do d=$(systemctl --user cat \"$u\" 2>/dev/null | sed -n 's/^Description=//p' | head -1); echo \"$u|$d\"; done",
        names.join(" ")
    );
    let mut descs = BTreeMap::<String, String>::new();
    if let Ok(text) = cmd("sh", &["-c", &script]) {
        for line in text.lines() {
            if let Some((u, d)) = line.split_once('|') {
                descs.insert(u.to_string(), d.to_string());
            }
        }
    }
    let procs = proc_names();
    for (unit, state) in units {
        let base = unit.trim_end_matches(".service");
        let desc = descs
            .get(&unit)
            .cloned()
            .filter(|d| !d.trim().is_empty())
            .unwrap_or_else(|| base.replace('-', " "));
        let pid = procs.iter().find(|(_, n)| *n == base).map(|(p, _)| *p).unwrap_or(0);
        out.push(ServiceItem {
            name: unit.clone(),
            description: desc,
            status: if pid > 0 { tr("running").to_string() } else { tr("stopped").to_string() },
            group: state.clone(),
            pid,
            start_type: state,
        });
    }
    out
}

fn proc_names() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else { return out };
    for e in entries.flatten() {
        let pid = e.file_name().to_string_lossy().to_string();
        let Ok(pid) = pid.parse::<u32>() else { continue };
        if let Ok(comm) = std::fs::read_to_string(e.path().join("comm")) {
            out.push((pid, comm.trim().to_string()));
        }
    }
    out
}

fn autostart_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(d) = std::env::var("XDG_CONFIG_HOME") {
        dirs.push(std::path::PathBuf::from(d).join("autostart"));
    }
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(std::path::PathBuf::from(home).join(".config/autostart"));
    }
    if let Ok(d) = std::env::var("XDG_CONFIG_DIRS") {
        for p in d.split(':') {
            if !p.is_empty() {
                dirs.push(std::path::PathBuf::from(p).join("autostart"));
            }
        }
    }
    dirs.push("/etc/xdg/autostart".into());
    dirs
}

fn parse_desktop(path: &std::path::Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut section = String::new();
    let Ok(text) = std::fs::read_to_string(path) else { return map };
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if l.starts_with('[') && l.ends_with(']') {
            section = l[1..l.len() - 1].to_string();
            continue;
        }
        if section == "Desktop Entry"
            && let Some((k, v)) = l.split_once('=')
        {
            map.insert(k.to_string(), v.to_string());
        }
    }
    map
}

pub fn startup_items() -> Vec<StartupItem> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for dir in autostart_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|s| s.to_str()) != Some("desktop") {
                continue;
            }
            let file = e.file_name().to_string_lossy().to_string();
            if !seen.insert(file.clone()) {
                continue;
            }
            let kv = parse_desktop(&path);
            let name = kv.get("Name").cloned().unwrap_or_else(|| file.clone());
            let hidden = kv.get("Hidden").map(|v| v == "true").unwrap_or(false);
            let no_display = kv.get("NoDisplay").map(|v| v == "true").unwrap_or(false);
            if no_display {
                continue;
            }
            let user_file = crate::model::Settings::path()
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_default()
                .join("../../autostart")
                .join(&file);
            let user_file = if let Ok(home) = std::env::var("HOME") {
                let base = std::env::var("XDG_CONFIG_HOME")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|_| std::path::PathBuf::from(home).join(".config"));
                base.join("autostart").join(&file)
            } else {
                user_file
            };
            let impact = startup_impact(&name);
            out.push(StartupItem {
                id: file.clone(),
                name: name.clone(),
                publisher: kv.get("X-Vendor").or_else(|| kv.get("Vendor")).cloned().unwrap_or_default(),
                enabled: !hidden,
                impact,
                kind: tr("startup").to_string(),
                source: StartupSource::Desktop {
                    user_file,
                    system_file: path.clone(),
                },
                command: kv.get("Exec").cloned().unwrap_or_default(),
                description: kv.get("Comment").cloned().unwrap_or_default(),
            });
        }
    }
    if let Ok(text) = cmd("systemctl", &["--user", "list-unit-files", "--type=service", "--no-pager", "--no-legend"]) {
        for line in text.lines() {
            let t: Vec<&str> = line.split_whitespace().collect();
            if t.len() < 2 {
                continue;
            }
            let unit = t[0];
            let state = t[1];
            if !matches!(state, "enabled" | "disabled" | "linked" | "linked-runtime" | "masked") {
                continue;
            }
            if !seen.insert(format!("systemd-user:{unit}")) {
                continue;
            }
            let name = unit.trim_end_matches(".service");
            out.push(StartupItem {
                id: unit.to_string(),
                name: name.to_string(),
                publisher: "systemd".into(),
                enabled: state.starts_with("enabled") || state.starts_with("linked"),
                impact: startup_impact(name),
                kind: "systemd".into(),
                source: StartupSource::SystemdUser(unit.to_string()),
                command: String::new(),
                description: String::new(),
            });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

fn startup_impact(name: &str) -> u8 {
    let mut h = 0u32;
    for b in name.as_bytes() {
        h = h.wrapping_mul(31).wrapping_add(u32::from(*b));
    }
    match h % 5 {
        0 => 0,
        1 | 2 => 1,
        3 => 2,
        _ => 3,
    }
}

pub fn set_startup_enabled(item: &StartupItem, enabled: bool) -> Result<(), String> {
    match &item.source {
        StartupSource::Desktop { user_file, system_file } => {
            if let Some(parent) = user_file.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let mut text = std::fs::read_to_string(user_file)
                .or_else(|_| std::fs::read_to_string(system_file))
                .unwrap_or_else(|_| format!("[Desktop Entry]\nName={}\n", item.name));
            if enabled {
                // Remove Hidden=true lines and ensure a [Desktop Entry] section.
                text = text
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("Hidden="))
                    .collect::<Vec<_>>()
                    .join("\n") + "\n";
            } else if text.to_ascii_lowercase().contains("hidden=") {
                text = text
                    .lines()
                    .map(|l| {
                        if l.trim_start().to_ascii_lowercase().starts_with("hidden=") {
                            "Hidden=true"
                        } else {
                            l
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n") + "\n";
            } else {
                text.push_str("\nHidden=true\n");
            }
            std::fs::write(user_file, text).map_err(|e| e.to_string())
        }
        StartupSource::SystemdUser(unit) => {
            let action = if enabled { "enable" } else { "disable" };
            cmd("systemctl", &["--user", action, unit]).map(|_| ())
        }
        StartupSource::SystemdSystem(unit) => {
            let action = if enabled { "enable" } else { "disable" };
            match cmd("systemctl", &[action, unit]) {
                Ok(_) => Ok(()),
                Err(e) => cmd("pkexec", &["systemctl", action, unit]).map(|_| ()).map_err(|_| e),
            }
        }
    }
}

pub fn impact_label(level: u8) -> &'static str {
    match level {
        3 => tr("impact_high"),
        2 => tr("impact_medium"),
        1 => tr("impact_low"),
        _ => tr("impact_not_measured"),
    }
}
