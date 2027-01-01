//! On-demand systemd/logind and XDG catalogs. Call from a worker, never a GTK event callback.
use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub struct Service {
    pub main_pid: Option<i32>,
    pub file_state: Option<String>,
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
                main_pid: None,
                file_state: None,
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
    let files = command(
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
    )
    .ok();
    // A single, read-only request against the same manager. MainPID=0 is not a real PID.
    let pids = command(
        "systemctl",
        &[
            manager(system),
            "--no-pager",
            "--property=Id,MainPID",
            "show",
            "--",
            "*.service",
        ],
        Duration::from_secs(5),
    )
    .ok();
    Ok(service_rows(&text, files.as_deref(), pids.as_deref()))
}
fn service_rows(list: &str, files: Option<&str>, pids: Option<&str>) -> Vec<Service> {
    let mut rows: BTreeMap<_, _> = parse_services(list)
        .into_iter()
        .map(|r| (r.unit.clone(), r))
        .collect();
    if let Some(text) = pids {
        for block in text.split("\n\n") {
            let field = |key| {
                block
                    .lines()
                    .filter_map(|line| line.split_once('='))
                    .find_map(|(k, v)| (k == key).then_some(v))
            };
            if let Some(r) = field("Id").and_then(|k| rows.get_mut(k)) {
                r.main_pid = field("MainPID")
                    .and_then(|v| v.parse::<i32>().ok())
                    .filter(|v| *v > 0);
            }
        }
    }
    for line in files.unwrap_or_default().lines() {
        let mut fields = line.split_whitespace();
        let (Some(id), Some(state)) = (fields.next(), fields.next()) else {
            continue;
        };
        if valid_service(id) {
            rows.entry(id.to_owned())
                .or_insert_with(|| Service {
                    unit: id.into(),
                    active: "not loaded".into(),
                    sub: String::new(),
                    description: String::new(),
                    main_pid: None,
                    file_state: None,
                })
                .file_state = Some(state.into());
        }
    }
    rows.into_values().collect()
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
    service_action_using(system, unit, action, command)
}
fn service_action_using(
    system: bool,
    unit: &str,
    action: ServiceAction,
    run: impl FnOnce(&str, &[&str], Duration) -> io::Result<String>,
) -> io::Result<()> {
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
    run(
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
    let fields = "--property=Id,Description,LoadState,ActiveState,SubState,UnitFileState,MainPID,FragmentPath,User,Group,Requires,Wants,After,Triggers,TriggeredBy";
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
    // Nonblocking open prevents a concurrently substituted FIFO from hanging a worker.
    let file = fs::File::from(rustix::fs::open(
        p,
        rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::empty(),
    )?);
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > 262_144 {
        return Err(invalid("Not a regular desktop file within size limit"));
    }
    let mut text = String::new();
    file.take(262_145).read_to_string(&mut text)?;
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
            && top == startup_restore::MASK
            && first.parent() == dirs.first().map(PathBuf::as_path)
        {
            startup_restore::original_text(&dirs[0], &id).ok()
        } else if disabled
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
    let default_eol = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let setting = if enabled {
        "Hidden=false"
    } else {
        "Hidden=true"
    };
    for raw in source.split_inclusive('\n') {
        let line = raw.trim();
        let eol = if raw.ends_with("\r\n") {
            "\r\n"
        } else if raw.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        if line.starts_with('[') {
            if main && !written {
                if !out.ends_with('\n') {
                    out.push_str(default_eol);
                }
                out.push_str(setting);
                out.push_str(default_eol);
                written = true;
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
                out.push_str(eol);
                written = true;
            }
            continue;
        }
        out.push_str(raw);
    }
    if !found {
        return Err(invalid("Missing Desktop Entry"));
    }
    if !written {
        if !out.ends_with('\n') {
            out.push_str(default_eol);
        }
        out.push_str(setting);
        out.push_str(default_eol);
    }
    Ok(out)
}
// A pre-existing Hidden=true override may contain local metadata and comments. Fill
// only missing Desktop Entry keys from the installed original, never replace local
// content just to obtain a launch command. Existing line endings remain untouched.
fn restore_launch_fields(local: &str, vendor: &str) -> io::Result<String> {
    let enabled = desktop_override(local, true)?;
    fn main_fields(text: &str) -> Vec<(&str, &str)> {
        let mut main = false;
        let mut result = Vec::new();
        for raw in text.lines() {
            let line = raw.trim();
            if line.starts_with('[') {
                if main {
                    break;
                }
                main = line == "[Desktop Entry]";
            } else if main
                && !line.starts_with('#')
                && let Some((key, _)) = line.split_once('=')
            {
                result.push((key, line));
            }
        }
        result
    }
    let mut existing = main_fields(&enabled)
        .into_iter()
        .map(|(key, _)| key.to_owned())
        .collect::<HashSet<_>>();
    let eol = if local.contains("\r\n") { "\r\n" } else { "\n" };
    let mut missing = String::new();
    for (key, line) in main_fields(vendor) {
        if existing.insert(key.to_owned()) {
            missing.push_str(line);
            missing.push_str(eol);
        }
    }
    let mut offset = 0;
    let mut main = false;
    let mut end = enabled.len();
    for raw in enabled.split_inclusive('\n') {
        let line = raw.trim();
        if line.starts_with('[') {
            if main {
                end = offset;
                break;
            }
            main = line == "[Desktop Entry]";
        }
        offset += raw.len();
    }
    let mut joined = enabled[..end].to_owned();
    if !missing.is_empty() {
        if !joined.ends_with('\n') {
            joined.push_str(eol);
        }
        joined.push_str(&missing);
    }
    joined.push_str(&enabled[end..]);
    Ok(joined)
}
pub fn set_autostart(id: &str, enabled: bool) -> io::Result<()> {
    require_user()?;
    set_in(&config_dirs()?, id, enabled)
}
#[path = "startup_restore.rs"]
mod startup_restore;
const MANAGED_MASK: &str = "[Desktop Entry]\nHidden=true\nX-Mosaic-ManagedMask=true\n";
fn set_in(dirs: &[PathBuf], id: &str, enabled: bool) -> io::Result<()> {
    set_in_with(dirs, id, enabled, || {})
}
fn set_in_with(
    dirs: &[PathBuf],
    id: &str,
    enabled: bool,
    before_mutation: impl FnOnce(),
) -> io::Result<()> {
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
    let current = startup_restore::Snapshot::read(
        &record.source,
        record
            .source
            .parent()
            .ok_or_else(|| invalid("Missing entry directory"))?,
    )?;
    let now_enabled =
        !entry_value(&current.text, "Hidden").is_some_and(|v| v.eq_ignore_ascii_case("true"));
    if now_enabled != record.enabled {
        return Err(io::Error::other("Autostart changed; refresh"));
    }
    if record.source == target {
        if enabled && current.text == startup_restore::MASK {
            return startup_restore::restore(dest, id, &current, before_mutation);
        }
        if !enabled {
            return startup_restore::mask(dest, id, &current, before_mutation);
        }
        if current.is_link() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "This disabled entry is a declarative link. Enable it in the source configuration.",
            ));
        }
        if current.text == MANAGED_MASK {
            return startup_restore::remove_mask(dest, id, &current, before_mutation);
        }
    }
    let text = if !enabled && record.source != target {
        MANAGED_MASK.to_owned()
    } else if enabled
        && entry_value(&current.text, "Exec").is_none()
        && entry_value(&current.text, "DBusActivatable") != Some("true")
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
        restore_launch_fields(&current.text, &lower)?
    } else {
        desktop_override(&current.text, enabled)?
    };
    if record.source == target {
        startup_restore::replace(dest, id, &current, &text, before_mutation)
    } else {
        startup_restore::create(dest, id, &text, before_mutation)
    }
}
#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
