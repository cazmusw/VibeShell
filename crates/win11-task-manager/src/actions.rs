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
        let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else {
            continue;
        };
        let Some(close) = stat.rfind(')') else {
            continue;
        };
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

use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};

pub fn start_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

fn checked_pid(pid: u32) -> Result<Pid, String> {
    if pid <= 1 || pid == std::process::id() || pid > i32::MAX as u32 {
        return Err("Protected process".into());
    }
    Pid::from_raw(pid as i32).ok_or_else(|| tr("not_available").to_string())
}

pub fn terminate(targets: &[(u32, u64)], tree: bool) -> Result<(), String> {
    let mut handles = Vec::new();
    for &(pid, start) in targets {
        let root = pidfd_open(checked_pid(pid)?, PidfdFlags::empty()).map_err(|e| e.to_string())?;
        if start_time(pid) != Some(start) {
            return Err(tr("not_available").into());
        }
        if tree {
            for child in descendants(pid).into_iter().rev().filter(|&p| p != pid) {
                if let Ok(fd) = pidfd_open(checked_pid(child)?, PidfdFlags::empty()) {
                    handles.push(fd);
                }
            }
            if start_time(pid) != Some(start) {
                return Err(tr("not_available").into());
            }
        }
        handles.push(root);
    }
    let mut error = None;
    handles.retain(|fd| match pidfd_send_signal(fd, Signal::TERM) {
        Ok(()) => true,
        Err(e) => {
            if e != rustix::io::Errno::SRCH {
                error.get_or_insert_with(|| e.to_string());
            }
            false
        }
    });
    if !handles.is_empty() {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(900));
            // pidfds cannot be retargeted to a recycled PID.
            for fd in handles {
                let _ = pidfd_send_signal(fd, Signal::KILL);
            }
        });
    }
    error.map_or(Ok(()), Err)
}

// SCHED_BATCH is reversible without CAP_SYS_NICE, unlike increasing nice.
pub fn set_efficiency(pid: u32, on: bool) -> Result<(), String> {
    checked_pid(pid)?;
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).map_err(|e| e.to_string())?;
    let policy = stat
        .rsplit_once(')')
        .and_then(|(_, v)| v.split_whitespace().nth(38));
    if !matches!(policy, Some("0" | "3")) {
        return Err(tr("not_available").into());
    }
    cmd(
        "chrt",
        &[
            if on { "--batch" } else { "--other" },
            "--pid",
            "0",
            &pid.to_string(),
        ],
    )
    .map(|_| ())
}

pub fn set_priority(pid: u32, nice: i32) -> Result<(), String> {
    rustix::process::setpriority_process(Some(checked_pid(pid)?), nice).map_err(|e| e.to_string())
}

pub fn run_task(command: &str, admin: bool) -> Result<(), String> {
    let mut child = if admin {
        Command::new("pkexec")
    } else {
        Command::new("setsid")
    };
    child.args(["sh", "-c", command]);
    launch(child)
}

fn launch(mut command: Command) -> Result<(), String> {
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn open(path: &str) -> Result<(), String> {
    let mut command = Command::new("xdg-open");
    command.arg(path);
    launch(command)
}

pub fn open_file_location(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err(tr("n_a").to_string());
    }
    let p = std::path::Path::new(path);
    let dir = if p.is_dir() {
        p
    } else {
        p.parent().unwrap_or(p)
    };
    open(&dir.to_string_lossy())
}

pub fn search_online(query: &str) -> Result<(), String> {
    let encoded = gtk::glib::Uri::escape_string(query, None, false);
    open(&format!("https://www.google.com/search?q={encoded}"))
}

pub fn service_action(unit: &str, action: &str) -> Result<(), String> {
    if !unit.ends_with(".service") || !matches!(action, "start" | "stop" | "restart") {
        return Err("Invalid service action".into());
    }
    cmd("systemctl", &[action, "--", unit]).map(|_| ())
}

fn parse_services(text: &str) -> Vec<crate::model::ServiceItem> {
    text.split("\n\n")
        .filter_map(|block| {
            let fields: BTreeMap<_, _> = block.lines().filter_map(|l| l.split_once('=')).collect();
            let name = *fields.get("Id")?;
            if !name.ends_with(".service") || fields.get("LoadState") == Some(&"not-found") {
                return None;
            }
            let field = |key| fields.get(key).copied().unwrap_or_default();
            let status = match field("SubState") {
                "running" => tr("running"),
                "dead" => tr("stopped"),
                other => other,
            };
            Some(crate::model::ServiceItem {
                name: name.into(),
                description: field("Description").into(),
                status: status.into(),
                group: field("Slice").into(),
                pid: field("MainPID").parse().unwrap_or_default(),
                start_type: field("UnitFileState").into(),
                active: matches!(field("ActiveState"), "active" | "activating" | "reloading"),
            })
        })
        .collect()
}

pub fn services() -> Result<Vec<crate::model::ServiceItem>, String> {
    cmd(
        "systemctl",
        &[
            "show",
            "--all",
            "--no-pager",
            "--type=service",
            "--property=Id,Description,SubState,ActiveState,LoadState,MainPID,UnitFileState,Slice",
            "*.service",
        ],
    )
    .map(|text| parse_services(&text))
}

pub fn startup_location(item: &StartupItem) -> Result<(), String> {
    let path = match &item.source {
        StartupSource::Desktop {
            user_file,
            system_file,
        } => if user_file.exists() {
            user_file
        } else {
            system_file
        }
        .to_string_lossy()
        .to_string(),
        StartupSource::SystemdUser(unit) => cmd(
            "systemctl",
            &[
                "--user",
                "show",
                "--value",
                "-p",
                "FragmentPath",
                "--",
                unit,
            ],
        )?,
        StartupSource::SystemdSystem(unit) => cmd(
            "systemctl",
            &["show", "--value", "-p", "FragmentPath", "--", unit],
        )?,
    };
    open_file_location(path.trim())
}

pub fn open_accounts() -> Result<(), String> {
    for (binary, page) in [
        ("gnome-control-center", "user-accounts"),
        ("systemsettings", "kcm_users"),
        ("xfce4-settings-manager", ""),
    ] {
        let mut command = Command::new(binary);
        if !page.is_empty() {
            command.arg(page);
        }
        if launch(command).is_ok() {
            return Ok(());
        }
    }
    Err(tr("not_available").into())
}

fn autostart_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
    {
        dirs.push(home.join("autostart"));
    }
    let system = std::env::var_os("XDG_CONFIG_DIRS")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into());
    dirs.extend(
        std::env::split_paths(&system)
            .filter(|p| p.is_absolute())
            .map(|p| p.join("autostart")),
    );
    dirs
}

fn parse_desktop(path: &std::path::Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut section = String::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return map;
    };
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
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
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
            let Some(user_file) = std::env::var_os("XDG_CONFIG_HOME")
                .filter(|p| !p.is_empty())
                .map(std::path::PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config"))
                })
                .map(|p| p.join("autostart").join(&file))
            else {
                continue;
            };
            let impact = startup_impact(&name);
            out.push(StartupItem {
                id: file.clone(),
                name: name.clone(),
                publisher: kv
                    .get("X-Vendor")
                    .or_else(|| kv.get("Vendor"))
                    .cloned()
                    .unwrap_or_default(),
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
    if let Ok(text) = cmd(
        "systemctl",
        &[
            "--user",
            "list-unit-files",
            "--type=service",
            "--no-pager",
            "--no-legend",
        ],
    ) {
        for line in text.lines() {
            let t: Vec<&str> = line.split_whitespace().collect();
            if t.len() < 2 {
                continue;
            }
            let unit = t[0];
            let state = t[1];
            if !unit.ends_with(".service")
                || !matches!(state, "enabled" | "disabled" | "enabled-runtime")
            {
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
                enabled: state.starts_with("enabled"),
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

fn startup_impact(_: &str) -> u8 {
    // No reliable per-application boot measurement is available in XDG.
    0
}

pub fn set_startup_enabled(item: &StartupItem, enabled: bool) -> Result<(), String> {
    match &item.source {
        StartupSource::Desktop {
            user_file,
            system_file,
        } => {
            if let Some(parent) = user_file.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let source = if user_file.exists() {
                user_file
            } else {
                system_file
            };
            let text = std::fs::read_to_string(source).map_err(|e| e.to_string())?;
            let mut out = String::new();
            let mut main = false;
            let mut found = false;
            for line in text.lines() {
                let key = line.trim();
                if key.starts_with('[') {
                    main = key == "[Desktop Entry]";
                }
                if main && key.starts_with("Hidden=") {
                    continue;
                }
                out.push_str(line);
                out.push('\n');
                if key == "[Desktop Entry]" {
                    found = true;
                    if !enabled {
                        out.push_str("Hidden=true\n");
                    }
                }
            }
            if !found {
                return Err("Invalid desktop entry".into());
            }
            gtk::glib::file_set_contents(user_file, out.as_bytes()).map_err(|e| e.to_string())
        }
        StartupSource::SystemdUser(unit) => {
            let action = if enabled { "enable" } else { "disable" };
            cmd("systemctl", &["--user", action, "--", unit]).map(|_| ())
        }
        StartupSource::SystemdSystem(unit) => {
            let action = if enabled { "enable" } else { "disable" };
            match cmd("systemctl", &[action, unit]) {
                Ok(_) => Ok(()),
                Err(e) => cmd("pkexec", &["systemctl", action, unit])
                    .map(|_| ())
                    .map_err(|_| e),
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

// Disconnect locks the graphical session and preserves unsaved work.
pub fn session(uid: u32, lock: bool) -> Result<(), String> {
    let user = uid.to_string();
    let display = cmd(
        "loginctl",
        &["show-user", &user, "-p", "Display", "--value"],
    )?;
    let id = display.trim();
    if id.is_empty() || id.starts_with('-') {
        return Err(tr("not_available").into());
    }
    let owner = cmd("loginctl", &["show-session", id, "-p", "User", "--value"])?;
    if owner.trim() != user {
        return Err(tr("not_available").into());
    }
    cmd(
        "loginctl",
        &[if lock { "lock-session" } else { "activate" }, id],
    )
    .map(|_| ())
}

pub fn open_services() -> Result<(), String> {
    for name in [
        "xdg-terminal-exec",
        "alacritty",
        "kitty",
        "konsole",
        "xterm",
    ] {
        let mut command = Command::new(name);
        if name != "xdg-terminal-exec" {
            command.arg("-e");
        }
        command.args([
            "sh",
            "-c",
            "systemctl list-units --all --type=service --no-pager | less",
        ]);
        if launch(command).is_ok() {
            return Ok(());
        }
    }
    Err(tr("not_available").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn systemd_properties_are_order_independent() {
        let items = parse_services(
            "MainPID=55\nDescription=Test service=1\nId=a.service\nSubState=running\nActiveState=active\n\nId=b.service\nMainPID=0\nSubState=dead\n",
        );
        assert_eq!(items.len(), 2);
        assert!(items[0].active);
        assert_eq!(items[0].description, "Test service=1");
        assert_eq!(items[0].pid, 55);
        assert_eq!(items[1].pid, 0);
        assert!(!items[1].active);
    }

    #[test]
    fn reject_protected_targets() {
        for p in [0, 1, std::process::id(), u32::MAX] {
            assert!(checked_pid(p).is_err());
        }
    }

    #[test]
    fn xdg_override_preserves_other_sections() {
        let temp = std::env::temp_dir().join(format!("tm-test-{}", std::process::id()));
        std::fs::create_dir(&temp).unwrap();
        let path = temp.join("test.desktop");
        let system = temp.join("base.desktop");
        let original =
            "[Desktop Entry]\nName=Test\nExec=true\n[Desktop Action Open]\nHidden=false\n";
        std::fs::write(&system, original).unwrap();
        let item = StartupItem {
            source: StartupSource::Desktop {
                user_file: path.clone(),
                system_file: system.clone(),
            },
            id: "test".into(),
            name: "Test".into(),
            publisher: String::new(),
            kind: String::new(),
            command: String::new(),
            enabled: true,
            impact: 0,
            description: String::new(),
        };
        set_startup_enabled(&item, false).unwrap();
        assert_eq!(parse_desktop(&path)["Hidden"], "true");
        set_startup_enabled(&item, true).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert_eq!(std::fs::read_to_string(&system).unwrap(), original);
        std::fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn signals_only_the_test_child() {
        let mut child = Command::new("sleep").arg("3").spawn().unwrap();
        let pid = child.id();
        let start = start_time(pid).unwrap();
        assert!(terminate(&[(pid, start + 1)], false).is_err());
        assert!(child.try_wait().unwrap().is_none());
        terminate(&[(pid, start)], false).unwrap();
        assert!(!child.wait().unwrap().success());
    }
}

#[cfg(test)]
mod scheduling_tests {
    use super::*;
    #[test]
    #[ignore = "uses chrt on a temporary child"]
    fn batch_round_trip() {
        let mut child = Command::new("sleep").arg("4").spawn().unwrap();
        let pid = child.id();
        let policy = || {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .unwrap()
                .rsplit_once(')')
                .unwrap()
                .1
                .split_whitespace()
                .nth(38)
                .unwrap()
                .to_string()
        };
        set_efficiency(pid, true).unwrap();
        assert_eq!(policy(), "3");
        set_efficiency(pid, false).unwrap();
        assert_eq!(policy(), "0");
        set_priority(pid, 15).unwrap();
        assert_eq!(
            rustix::process::getpriority_process(Some(checked_pid(pid).unwrap())).unwrap(),
            15
        );
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
