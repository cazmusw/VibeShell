//! On-demand systemd/logind and XDG catalogs. Call from a worker, never a GTK event callback.
use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

pub struct Service {
    pub unit: String,
    pub description: String,
    pub active: String,
    pub sub: String,
}
#[derive(Clone, Copy, Debug)]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
    Enable,
    Disable,
}
pub struct Session {
    pub id: String,
    pub uid: String,
    pub user: String,
    pub seat: String,
}
#[path = "disk_health.rs"]
mod disk_health;
pub use disk_health::disk_health;
#[path = "startup_add.rs"]
mod startup_add;
pub use startup_add::add_startup_program;
pub struct Autostart {
    pub icon: Option<String>,
    pub id: String,
    pub name: String,
    pub command: String,
    pub source: PathBuf,
    pub enabled: bool,
}

fn invalid(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, m)
}
pub(crate) fn valid_service(s: &str) -> bool {
    s.len() <= 255
        && !s.starts_with('-')
        && !s.ends_with("@.service")
        && s.strip_suffix(".service").is_some_and(|p| !p.is_empty())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:@-\\x".contains(&b))
}
fn require_user() -> io::Result<()> {
    let source = fs::read_to_string("/proc/self/status")?;
    let ids: Vec<_> = source
        .lines()
        .find_map(|s| s.strip_prefix("Uid:"))
        .unwrap_or("")
        .split_whitespace()
        .collect();
    if ids.len() != 4 || ids[0] == "0" || ids.iter().any(|id| *id != ids[0]) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Start Mosaic as a normal user",
        ));
    }
    Ok(())
}
fn collect(mut r: impl Read) -> io::Result<Vec<u8>> {
    let mut result = Vec::new();
    let mut b = [0u8; 8192];
    loop {
        let n = r.read(&mut b)?;
        if n == 0 {
            break;
        }
        let left = (2 * 1024 * 1024usize).saturating_sub(result.len());
        if left == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "System response exceeds 2 MiB",
            ));
        }
        result.extend_from_slice(&b[..n.min(left)]);
    }
    Ok(result)
}
pub(super) fn command(bin: &str, args: &[&str], timeout: Duration) -> io::Result<String> {
    let path = ["/run/current-system/sw/bin", "/usr/bin", "/bin"]
        .iter()
        .map(|p| Path::new(p).join(bin))
        .find(|p| p.is_file())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{bin} is unavailable")))?;
    let mut child = Command::new(path)
        .args(args)
        .env("LC_ALL", "C")
        .env("SYSTEMD_COLORS", "0")
        .env("SYSTEMD_URLIFY", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let out = thread::spawn(move || collect(stdout));
    let err = thread::spawn(move || collect(stderr));
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("{bin} timed out; refresh to check state"),
            ));
        }
        thread::sleep(Duration::from_millis(20))
    };
    let read = |job: thread::JoinHandle<io::Result<Vec<u8>>>| {
        job.join()
            .map_err(|_| io::Error::other("Output worker stopped"))?
    };
    let output = read(out)?;
    let error = read(err)?;
    if !status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&error)
                .trim()
                .chars()
                .take(2000)
                .collect::<String>(),
        ));
    }
    Ok(String::from_utf8_lossy(&output).into_owned())
}
fn manager(system: bool) -> &'static str {
    if system { "--system" } else { "--user" }
}
fn parse_services(text: &str) -> Vec<Service> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let unit = f.next()?;
            if !valid_service(unit) {
                return None;
            }
            let _load = f.next()?;
            let active = f.next()?;
            let sub = f.next()?;
            Some(Service {
                unit: unit.into(),
                active: active.into(),
                sub: sub.into(),
                description: f.collect::<Vec<_>>().join(" "),
            })
        })
        .collect()
}
pub fn services(system: bool) -> io::Result<Vec<Service>> {
    let text = command(
        "systemctl",
        &[
            manager(system),
            "--no-pager",
            "--no-legend",
            "--plain",
            "--full",
            "--type=service",
            "--all",
            "list-units",
        ],
        Duration::from_secs(8),
    )?;
    let mut loaded: BTreeMap<_, _> = parse_services(&text)
        .into_iter()
        .map(|s| (s.unit.clone(), s))
        .collect();
    if let Ok(files) = command(
        "systemctl",
        &[
            manager(system),
            "--no-pager",
            "--no-legend",
            "--full",
            "--type=service",
            "list-unit-files",
        ],
        Duration::from_secs(8),
    ) {
        for line in files.lines() {
            let mut f = line.split_whitespace();
            let (Some(id), Some(state)) = (f.next(), f.next()) else {
                continue;
            };
            if valid_service(id) {
                loaded.entry(id.to_owned()).or_insert_with(|| Service {
                    unit: id.into(),
                    active: "not loaded".into(),
                    sub: state.into(),
                    description: String::new(),
                });
            }
        }
    }
    Ok(loaded.into_values().collect())
}
#[path = "activation_time.rs"]
mod activation_time;
pub struct UnitFile {
    pub activation_ms: Option<u64>,
    pub unit: String,
    pub state: String,
    pub preset: Option<String>,
}
pub fn unit_files(system: bool) -> io::Result<Vec<UnitFile>> {
    let txt = command(
        "systemctl",
        &[
            manager(system),
            "--no-pager",
            "--no-legend",
            "--full",
            "--type=service",
            "list-unit-files",
        ],
        Duration::from_secs(8),
    )?;
    let times = command(
        "systemd-analyze",
        &[manager(system), "--no-pager", "blame"],
        Duration::from_secs(3),
    )
    .map(|txt| activation_time::measured(&txt))
    .unwrap_or_default();
    Ok(txt
        .lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let unit = f.next()?;
            let state = f.next()?;
            if !valid_service(unit) {
                return None;
            }
            Some(UnitFile {
                activation_ms: times.get(unit).copied(),
                unit: unit.into(),
                state: state.into(),
                preset: f.next().filter(|v| *v != "-").map(str::to_owned),
            })
        })
        .collect())
}
pub(crate) fn service_identity(system: bool, unit: &str) -> io::Result<(i32, String)> {
    if !valid_service(unit) {
        return Err(invalid("Invalid service name"));
    }
    let out = command(
        "systemctl",
        &[
            manager(system),
            "--no-pager",
            "--property=Id,ControlGroup,MainPID",
            "show",
            "--",
            unit,
        ],
        Duration::from_secs(5),
    )?;
    let field = |k: &str| {
        out.lines().find_map(|l| {
            l.split_once('=')
                .filter(|(key, _)| *key == k)
                .map(|(_, v)| v)
        })
    };
    if field("Id") != Some(unit) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Service was renamed or removed",
        ));
    }
    Ok((
        field("MainPID").and_then(|s| s.parse().ok()).unwrap_or(0),
        field("ControlGroup").unwrap_or("").into(),
    ))
}
pub fn service_action(system: bool, unit: &str, action: ServiceAction) -> io::Result<()> {
    require_user()?;
    if !valid_service(unit) {
        return Err(invalid("Invalid service name"));
    }
    let verb = match action {
        ServiceAction::Start => "start",
        ServiceAction::Stop => "stop",
        ServiceAction::Restart => "restart",
        ServiceAction::Enable => "enable",
        ServiceAction::Disable => "disable",
    };
    // Do not use sudo, wrappers or a password prompt in Mosaic. systemctl can
    // request authorization from the user's existing graphical Polkit agent.
    // stdin remains /dev/null; if the session has no agent, return the actual error.
    command(
        "systemctl",
        &[manager(system), "--no-pager", verb, "--", unit],
        Duration::from_secs(45),
    )
    .map(|_| ())
}
pub fn service_detail(system: bool, unit: &str) -> io::Result<String> {
    if !valid_service(unit) {
        return Err(invalid("Invalid service name"));
    }
    let fields = "--property=Id,Description,LoadState,ActiveState,SubState,UnitFileState,MainPID,FragmentPath,User,Group,Requires,Wants,After";
    let mut detail = command(
        "systemctl",
        &[manager(system), "--no-pager", fields, "show", "--", unit],
        Duration::from_secs(8),
    )?;
    let scope = if system { "--unit" } else { "--user-unit" };
    match command(
        "journalctl",
        &[
            "--no-pager",
            "--quiet",
            "--output=short",
            "--lines=12",
            scope,
            unit,
        ],
        Duration::from_secs(5),
    ) {
        Ok(j) if !j.trim().is_empty() => {
            detail.push_str("\nJournal:\n");
            detail.push_str(j.trim_end())
        }
        Ok(_) => {}
        Err(_) => detail.push_str("\nJournal unavailable"),
    }
    Ok(detail)
}
pub fn sessions() -> io::Result<Vec<Session>> {
    let text = command(
        "loginctl",
        &["--no-pager", "--no-legend", "list-sessions"],
        Duration::from_secs(8),
    )?;
    Ok(text
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let id = f.next()?;
            let uid = f.next()?;
            uid.parse::<u32>().ok()?;
            Some(Session {
                id: id.into(),
                uid: uid.into(),
                user: f.next()?.into(),
                seat: f.next().unwrap_or("").into(),
            })
        })
        .collect())
}
fn user_config() -> io::Result<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".config"))
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No user configuration directory"))
}
fn entry_value<'a>(content: &'a str, key: &str) -> Option<&'a str> {
    let mut main = false;
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            main = line == "[Desktop Entry]";
            continue;
        }
        if main
            && let Some((k, v)) = line.split_once('=')
            && k == key
        {
            return Some(v.trim());
        }
    }
    None
}
fn small_file(p: &Path) -> io::Result<String> {
    let meta = fs::metadata(p)?;
    if !meta.is_file() || meta.len() > 262_144 {
        return Err(invalid("Not a regular desktop file within size limit"));
    }
    let mut text = String::new();
    fs::File::open(p)?.take(262_145).read_to_string(&mut text)?;
    if text.len() > 262_144 {
        return Err(invalid("Desktop file too large"));
    }
    Ok(text)
}
fn desktops(dirs: &[PathBuf]) -> io::Result<Vec<Autostart>> {
    let mut groups = BTreeMap::<String, Vec<PathBuf>>::new();
    for dir in dirs {
        let rd = match fs::read_dir(dir) {
            Ok(r) => r,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "desktop") {
                continue;
            }
            let Some(id) = p.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            groups.entry(id).or_default().push(p);
        }
    }
    let mut entries = Vec::new();
    for (id, paths) in groups {
        let Some(first) = paths.first() else { continue };
        let Ok(top) = small_file(first) else { continue };
        if entry_value(&top, "Type").is_some_and(|t| t != "Application") {
            continue;
        }
        let disabled = entry_value(&top, "Hidden").is_some_and(|v| v.eq_ignore_ascii_case("true"));
        // Masking via a minimal per-user Hidden=true file is a standard XDG pattern.
        // Fall back to the subscribed desktop metadata for display only, not for launching.
        let lower = if disabled
            && (entry_value(&top, "Name").is_none() || entry_value(&top, "Exec").is_none())
        {
            paths
                .iter()
                .skip(1)
                .filter_map(|p| small_file(p).ok())
                .find(|s| entry_value(s, "Name").is_some())
        } else {
            None
        };
        let lower = lower.as_deref().unwrap_or("");
        let n = entry_value(&top, "Name")
            .or_else(|| entry_value(lower, "Name"))
            .unwrap_or(&id)
            .to_owned();
        let cmd = entry_value(&top, "Exec")
            .or_else(|| entry_value(lower, "Exec"))
            .unwrap_or("")
            .to_owned();
        entries.push(Autostart {
            id,
            name: n,
            icon: entry_value(&top, "Icon")
                .or_else(|| entry_value(lower, "Icon"))
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
            command: cmd,
            enabled: !disabled,
            source: first.clone(),
        });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    Ok(entries)
}
fn config_dirs() -> io::Result<Vec<PathBuf>> {
    let mut dirs = vec![user_config()?.join("autostart")];
    let config = env::var_os("XDG_CONFIG_DIRS")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into());
    let mut seen = HashSet::from([dirs[0].clone()]);
    dirs.extend(
        env::split_paths(&config)
            .filter(|p| p.is_absolute())
            .map(|p| p.join("autostart"))
            .filter(|p| seen.insert(p.clone())),
    );
    Ok(dirs)
}
pub fn autostart() -> io::Result<Vec<Autostart>> {
    desktops(&config_dirs()?)
}
fn desktop_override(source: &str, enabled: bool) -> io::Result<String> {
    let mut out = String::new();
    let mut main = false;
    let mut found = false;
    let mut written = false;
    let setting = if enabled {
        "Hidden=false\n"
    } else {
        "Hidden=true\n"
    };
    for l in source.lines() {
        let line = l.trim();
        if line.starts_with('[') {
            if main && !written {
                out.push_str(setting);
                written = true
            }
            main = line == "[Desktop Entry]";
            if main && found {
                return Err(invalid("Duplicate Desktop Entry"));
            }
            found |= main;
        }
        if main && line.split_once('=').is_some_and(|(k, _)| k == "Hidden") {
            if !written {
                out.push_str(setting);
                written = true
            }
            continue;
        }
        out.push_str(l);
        out.push('\n');
    }
    if !found {
        return Err(invalid("Missing Desktop Entry"));
    }
    if !written {
        out.push_str(setting)
    }
    Ok(out)
}
pub fn set_autostart(id: &str, enabled: bool) -> io::Result<()> {
    require_user()?;
    set_in(&config_dirs()?, id, enabled)
}
const MANAGED_MASK: &str = "[Desktop Entry]\nHidden=true\nX-Mosaic-ManagedMask=true\n";
fn set_in(dirs: &[PathBuf], id: &str, enabled: bool) -> io::Result<()> {
    if id.is_empty() || id.contains('/') || !id.ends_with(".desktop") {
        return Err(invalid("Invalid desktop file name"));
    }
    let record = desktops(dirs)?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    if record.enabled == enabled {
        return Ok(());
    }
    let dest = dirs
        .first()
        .ok_or_else(|| invalid("No user autostart directory"))?;
    let target = dest.join(id);
    let current = small_file(&record.source)?;
    // Remove only a file written solely as our mask; never delete a vendor file.
    if enabled && record.source == target && current == MANAGED_MASK {
        return fs::remove_file(target);
    }
    let text = if !enabled && record.source != target {
        MANAGED_MASK.to_owned()
    } else if enabled
        && entry_value(&current, "Exec").is_none()
        && entry_value(&current, "DBusActivatable") != Some("true")
    {
        let lower = dirs
            .iter()
            .skip(1)
            .filter_map(|d| small_file(&d.join(id)).ok())
            .find(|s| {
                entry_value(s, "Exec").is_some()
                    || entry_value(s, "DBusActivatable") == Some("true")
            })
            .ok_or_else(|| invalid("The masked entry has no installed launch command"))?;
        desktop_override(&lower, true)?
    } else {
        desktop_override(&current, enabled)?
    };
    fs::create_dir_all(dest)?;
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let temp = dest.join(format!(
        ".mosaic-autostart-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = (|| {
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&temp, dest.join(id))
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
