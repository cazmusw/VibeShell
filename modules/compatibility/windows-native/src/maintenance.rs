//! Maintenance plans and reversible retirement of one exact, reviewed v1
//! environment. Metadata is never passed to a shell. The caller of approved()
//! must hold the environment guard before using the returned argument vector.
use super::lifecycle::{
    check_prefix, child_file, digest, dir_at, fdpath, inode, local_rel, lock_environment, pathstr,
    read_bounded, rename_new, stamp, uuid, valid_id, Stamp,
};
use super::{backup, check_file, exact_dir, open, schema, R};
use rusqlite::{params, Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::{
    ffi::{OsStrExt, OsStringExt},
    fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
};
use std::path::{Path, PathBuf};
const LIMIT: usize = 4096;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Row {
    id: String,
    name: String,
    status: String,
    executable: PathBuf,
    config: String,
    runner: String,
    arguments: String,
    cwd: String,
    uninstall: String,
    version: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct App {
    row: Row,
    prefix: String,
    path: PathBuf,
    legacy: bool,
}
fn app(db: &Connection, id: &str) -> R<App> {
    if !valid_id(id) {
        return Err("invalid app UUID".into());
    }
    Ok(db.query_row("SELECT a.id,a.name,a.status,a.executable,a.config,a.runner,a.arguments,a.cwd,a.uninstall,a.version,p.id,p.path,p.legacy FROM applications a JOIN prefixes p ON a.prefix=p.id WHERE a.id=?1",[id],|r|{
        Ok(App{row:Row{id:r.get(0)?,name:r.get(1)?,status:r.get(2)?,executable:PathBuf::from(r.get::<_,String>(3)?),config:r.get(4)?,runner:r.get(5)?,arguments:r.get(6)?,cwd:r.get(7)?,uninstall:r.get(8)?,version:r.get(9)?},prefix:r.get(10)?,path:PathBuf::from(r.get::<_,String>(11)?),legacy:r.get(12)?})
    })?)
}
fn applications(db: &Connection, prefix: &str) -> R<Vec<Row>> {
    let mut st=db.prepare("SELECT id,name,status,executable,config,runner,arguments,cwd,uninstall,version FROM applications WHERE prefix=?1 ORDER BY id LIMIT 4097")?;
    let rows = st
        .query_map([prefix], |r| {
            Ok(Row {
                id: r.get(0)?,
                name: r.get(1)?,
                status: r.get(2)?,
                executable: PathBuf::from(r.get::<_, String>(3)?),
                config: r.get(4)?,
                runner: r.get(5)?,
                arguments: r.get(6)?,
                cwd: r.get(7)?,
                uninstall: r.get(8)?,
                version: r.get(9)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if rows.len() > LIMIT || rows.iter().any(|r| !valid_id(&r.id)) {
        return Err("invalid or oversized environment membership".into());
    }
    Ok(rows)
}
fn normal_relative(path: &Path) -> bool {
    path.components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
        && path
            .as_os_str()
            .as_bytes()
            .split(|b| *b == b'/')
            .all(|s| !s.is_empty() && s != b"." && s != b"..")
}
fn main_target(row: &App, dir: &File) -> R<Option<Stamp>> {
    let rel = row
        .row
        .executable
        .strip_prefix(&row.path)
        .map_err(|_| "application not in registered environment")?;
    if !normal_relative(rel) || !rel.starts_with("drive_c") || rel.components().count() < 2 {
        return Err("not an installed C: target".into());
    }
    match child_file(dir, rel) {
        Ok(f) => Ok(Some(stamp(&f)?)),
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}
fn guid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 38
        && b[0] == b'{'
        && b[37] == b'}'
        && b[1..37].iter().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                *c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}
fn msi_arg(raw: &str) -> Option<&str> {
    let split = raw.find(char::is_whitespace)?;
    let exe = &raw[..split];
    if !exe.eq_ignore_ascii_case("msiexec") && !exe.eq_ignore_ascii_case("msiexec.exe") {
        return None;
    }
    let rest = raw[split..].trim_start();
    let opt = rest.get(..2)?;
    if !opt.eq_ignore_ascii_case("/i") && !opt.eq_ignore_ascii_case("/x") {
        return None;
    }
    let value = rest[2..].trim_start();
    guid(value).then_some(value)
}
fn exe_arg(raw: &str) -> Option<(&str, Option<&str>)> {
    let (path, rest) = if let Some(stripped) = raw.strip_prefix('"') {
        let i = stripped.find('"')?;
        (&stripped[..i], &stripped[i + 1..])
    } else {
        let lower = raw.to_ascii_lowercase();
        let i = lower.match_indices(".exe").find_map(|(i, _)| {
            let end = i + 4;
            (end == raw.len() || raw.as_bytes()[end].is_ascii_whitespace()).then_some(end)
        })?;
        (&raw[..i], &raw[i..])
    };
    if !path.to_ascii_lowercase().ends_with(".exe") || path.contains('"') {
        return None;
    }
    let rest = rest.trim();
    if rest.is_empty() {
        Some((path, None))
    } else if rest.eq_ignore_ascii_case("/uninstall") || rest.eq_ignore_ascii_case("--uninstall") {
        Some((path, Some(rest)))
    } else {
        None
    }
}
#[derive(Serialize)]
struct Uninstall {
    app: App,
    operation: &'static str,
    command: Vec<String>,
    main_stamp: Option<Stamp>,
    uninstaller_stamp: Option<Stamp>,
    prefix_inode: (u64, u64),
    runner_family: Option<String>,
    database_id: (u64, u64),
}
fn review(db: &Connection, data: &Path, id: &str, repair: bool) -> R<Uninstall> {
    use rusqlite::OptionalExtension;
    let app = app(db, id)?;
    if !known_status(&app.row.status) || app.row.status == "removed" || !valid_id(&app.prefix) {
        return Err("retired or removed application has no runnable uninstaller".into());
    }
    let dir = check_prefix(data, &app.path)?;
    let parent = main_target(&app, &dir)?;
    let raw = app.row.uninstall.trim();
    if raw.len() > 8192
        || raw
            .chars()
            .any(|c| c.is_control() && !c.is_whitespace() || matches!(c, '\n' | '\r'))
    {
        return Err("invalid uninstaller registration".into());
    }
    let mut uninstaller_stamp = None;
    let command = if let Some(g) = msi_arg(raw) {
        vec![
            "msiexec".to_owned(),
            if repair { "/f" } else { "/x" }.to_owned(),
            g.to_owned(),
        ]
    } else {
        if repair {
            return Err("repair requires recognized MSI registration".into());
        }
        let (target, optional) =
            exe_arg(raw).ok_or("unrecognized uninstall command; never executed")?;
        let rel = local_rel(target).ok_or("uninstaller target not local C:")?;
        let path = app.path.join(rel.clone());
        if path.parent() != app.row.executable.parent() {
            return Err("uninstaller not verified sibling of the application".into());
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !name.starts_with("unins") && !name.starts_with("uninst") && optional.is_none() {
            return Err("not an explicitly registered uninstaller".into());
        }
        let file = child_file(&dir, &rel)?;
        let original = stamp(&file)?;
        let classified = super::classifier::inspect_pinned(&path, &file)?;
        if classified["kind"] == "unsupported" || stamp(&file)? != original {
            return Err("unsupported or changed uninstaller".into());
        }
        uninstaller_stamp = Some(original);
        let mut argv = vec![pathstr(&path)?.to_owned()];
        if let Some(flag) = optional {
            argv.push(flag.to_owned());
        }
        argv
    };
    let family = db
        .query_row(
            "SELECT runner FROM prefix_runner WHERE prefix=?1",
            [&app.prefix],
            |r| r.get(0),
        )
        .optional()?;
    Ok(Uninstall {
        app,
        operation: if repair { "repair" } else { "uninstall" },
        command,
        main_stamp: parent,
        uninstaller_stamp,
        prefix_inode: inode(&dir)?,
        runner_family: family,
        database_id: check_file(&data.join("mosaic/windows/applications.db"))?,
    })
}
fn token<T: Serialize>(v: &T) -> R<String> {
    Ok(digest(&serde_json::to_vec(v)?))
}
pub(crate) fn preview(db: &Connection, data: &Path, id: &str, repair: bool) -> R<Value> {
    let reviewed = review(db, data, id, repair)?;
    let approval = token(&reviewed)?;
    Ok(
        json!({"application":id,"name":reviewed.app.row.name,"version":reviewed.app.row.version,"prefix":reviewed.app.prefix,
        "prefix_path":reviewed.app.path,"operation":reviewed.operation,"command":reviewed.command,"approval":approval,
        "warning":"The original uninstaller can access user data; a compatibility prefix is not a security sandbox"}),
    )
}
pub(crate) fn approved(
    db: &Connection,
    data: &Path,
    id: &str,
    repair: bool,
    approval: &str,
) -> R<Vec<OsString>> {
    let reviewed = review(db, data, id, repair)?;
    if token(&reviewed)? != approval {
        return Err("uninstall/repair plan changed; review again".into());
    }
    Ok(reviewed.command.into_iter().map(OsString::from).collect())
}
fn no_mounts(path: &Path) -> R<()> {
    let bytes = fs::read("/proc/self/mountinfo")?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("mount inventory exceeds limit".into());
    }
    for line in bytes.split(|b| *b == b'\n') {
        if line.is_empty() {
            continue;
        }
        let escaped = line
            .split(|b| *b == b' ')
            .nth(4)
            .ok_or("invalid mount inventory")?;
        let mut name = Vec::new();
        let mut i = 0;
        while i < escaped.len() {
            if escaped[i] == b'\\' {
                let b = escaped.get(i + 1..i + 4).ok_or("invalid mount escape")?;
                if !b.iter().all(|b| matches!(*b, b'0'..=b'7')) {
                    return Err("invalid mount escape".into());
                }
                let c = u16::from(b[0] - b'0') * 64
                    + u16::from(b[1] - b'0') * 8
                    + u16::from(b[2] - b'0');
                name.push(u8::try_from(c)?);
                i += 4;
            } else {
                name.push(escaped[i]);
                i += 1;
            }
        }
        let mount = PathBuf::from(OsString::from_vec(name));
        if mount.starts_with(path) {
            return Err("environment or descendant is a mount or bind mount; no moves".into());
        }
    }
    Ok(())
}
fn known_status(s: &str) -> bool {
    matches!(
        s,
        "ready"
            | "installed"
            | "installer-finished"
            | "needs-discovery"
            | "failed"
            | "cancelled"
            | "uninstall-returned"
            | "removed"
    )
}
#[derive(Serialize)]
struct Retirement {
    selected: App,
    rows: Vec<Row>,
    directory_identity: Option<(u64, u64)>,
    database_id: (u64, u64),
    reason: Option<&'static str>,
}
fn retire_plan(db: &Connection, data: &Path, id: &str) -> R<Retirement> {
    let root = data.join("mosaic/windows");
    let selected = app(db, id)?;
    if !valid_id(&selected.prefix) {
        return Err("invalid prefix UUID".into());
    }
    let rows = applications(db, &selected.prefix)?;
    let mut reason = None;
    let mut directory_identity = None;
    if selected.legacy {
        reason = Some("legacy environment cannot be retired automatically");
    } else if selected.path != root.join("prefixes").join(&selected.prefix) {
        reason = Some("not an active private managed environment");
    } else if rows.iter().any(|r| !known_status(&r.status)) {
        reason = Some("environment contains an unknown or active operation state");
    } else if rows
        .iter()
        .any(|r| r.id != id && !matches!(r.status.as_str(), "removed" | "installer-finished"))
    {
        reason = Some("shared environment contains another active application");
    } else {
        let dir = check_prefix(data, &selected.path)?;
        if dir.metadata()?.mode() & 0o077 != 0 {
            return Err("environment directory is not private".into());
        }
        no_mounts(&selected.path)?;
        directory_identity = Some(inode(&dir)?);
    }
    Ok(Retirement {
        selected,
        rows,
        directory_identity,
        database_id: check_file(&root.join("applications.db"))?,
        reason,
    })
}
fn summary(rows: &[Row]) -> Vec<Value> {
    rows.iter()
        .map(|r| json!({"id":r.id,"name":r.name,"status":r.status,"executable":r.executable}))
        .collect()
}
fn retire_preview(plan: &Retirement) -> R<Value> {
    Ok(
        json!({"id":plan.selected.row.id,"prefix":plan.selected.path,"applications":summary(&plan.rows),"eligible":plan.reason.is_none(),
      "reason":plan.reason,"approval":if plan.reason.is_none(){Some(token(plan)?)}else{None},
      "action":"Move the entire single managed environment to private backups; no recursive delete",
      "data":"Includes all files and settings within this environment (including saves); external installers and desktop entries are not removed."}),
    )
}
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct SavedStatus {
    id: String,
    status: String,
}
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Journal {
    kind: String,
    id: String,
    prefix: String,
    origin: PathBuf,
    destination: PathBuf,
    db_backup: PathBuf,
    directory_identity: (u64, u64),
    database_id: (u64, u64),
    original: Vec<SavedStatus>,
}
fn journal_dir(root: &Path, id: &str) -> R<PathBuf> {
    if !valid_id(id) {
        return Err("invalid retirement journal ID".into());
    }
    Ok(root.join("backups").join(format!("retirement-{id}")))
}
fn journal_write(root: &Path, record: &Journal) -> R<()> {
    let dir = journal_dir(root, &record.id)?;
    let backup_root = root.join("backups");
    exact_dir(&backup_root, true)?;
    let parent = dir_at(&backup_root)?;
    let name = dir.file_name().ok_or("journal directory name missing")?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(fdpath(&parent).join(name))?;
    let anchor = dir_at(&dir)?;
    let path = fdpath(&anchor).join("journal.json");
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    out.write_all(&serde_json::to_vec(record)?)?;
    out.sync_all()?;
    anchor.sync_all()?;
    parent.sync_all()?;
    Ok(())
}
fn journal_read(root: &Path, id: &str) -> R<Journal> {
    let dir = journal_dir(root, id)?;
    exact_dir(&dir, true)?;
    let parent = dir_at(&dir)?;
    let p = fdpath(&parent).join("journal.json");
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(p)?;
    let m = f.metadata()?;
    if m.mode() & 0o077 != 0 {
        return Err("journal not private".into());
    }
    let saved: Journal = serde_json::from_slice(&read_bounded(&f, 2 * 1024 * 1024)?)?;
    if saved.kind != "mosaic-retirement-v1"
        || saved.id != id
        || !valid_id(&saved.prefix)
        || saved.origin != root.join("prefixes").join(&saved.prefix)
        || saved.destination != dir.join("environment")
        || saved.original.is_empty()
        || saved.original.len() > LIMIT
        || saved
            .original
            .iter()
            .any(|s| !valid_id(&s.id) || !known_status(&s.status))
        || !saved.original.windows(2).all(|s| s[0].id < s[1].id)
    {
        return Err("untrusted retirement journal".into());
    }
    Ok(saved)
}
fn check_parent_now(path: &Path, pinned: &File) -> R<()> {
    let live = dir_at(path.parent().ok_or("move parent missing")?)?;
    if inode(&live)? != inode(pinned)?
        || super::lifecycle::mount(&live)? != super::lifecycle::mount(pinned)?
    {
        return Err("move parent replaced during scope check".into());
    }
    Ok(())
}
fn move_exact(
    from: &Path,
    to: &Path,
    expected: (u64, u64),
    recheck: impl FnOnce() -> R<()>,
) -> R<()> {
    let from_dir = dir_at(from.parent().ok_or("source parent missing")?)?;
    let to_dir = dir_at(to.parent().ok_or("destination parent missing")?)?;
    let name = fdpath(&from_dir).join(from.file_name().ok_or("source name missing")?);
    let dest = fdpath(&to_dir).join(to.file_name().ok_or("destination name missing")?);
    for d in [&from_dir, &to_dir] {
        if d.metadata()?.mode() & 0o077 != 0 {
            return Err("move parent must be private".into());
        }
    }
    if inode(&super::lifecycle::openat(
        &from_dir,
        from.file_name().ok_or("source name missing")?,
        libc::O_DIRECTORY | libc::O_RDONLY,
    )?)? != expected
        || inode(&dir_at(from)?)? != expected
    {
        return Err("environment identity changed before move".into());
    }
    if from_dir.metadata()?.dev() != to_dir.metadata()?.dev() {
        return Err("no cross-filesystem environment moves".into());
    }
    no_mounts(from)?;
    recheck()?;
    // The state query can take time. Verify the pinned source and both
    // namespace parents again immediately before rename.
    check_parent_now(from, &from_dir)?;
    check_parent_now(to, &to_dir)?;
    if inode(&super::lifecycle::openat(
        &from_dir,
        from.file_name().ok_or("source name missing")?,
        libc::O_DIRECTORY | libc::O_RDONLY,
    )?)? != expected
    {
        return Err("environment identity changed during scope check".into());
    }
    no_mounts(from)?;
    rename_new(&name, &dest)?;
    from_dir.sync_all()?;
    to_dir.sync_all()?;
    if inode(&super::lifecycle::openat(
        &to_dir,
        to.file_name().ok_or("destination name missing")?,
        libc::O_DIRECTORY | libc::O_RDONLY,
    )?)? != expected
        || inode(&dir_at(to)?)? != expected
    {
        return Err("moved object identity changed; review journal; no database changes".into());
    }
    Ok(())
}
use std::io::Read;
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
fn verify_inactive_scope(provider: &Path, data: &Path, id: &str, deadline: Instant) -> R<()> {
    if !valid_id(id) || !provider.is_absolute() {
        return Err("scope provider or registered UUID unavailable".into());
    }
    let unit = format!("mosaic-windows-{id}.scope");
    let runtime = format!("/run/user/{}", super::uid());
    // Bind to the normal per-UID session bus, not an arbitrary inherited bus
    // address, command name, shell, or PATH. XDG data is also used by our
    // independently compiled fixture provider, never to choose the executable.
    let mut child = Command::new(provider)
        .env_clear()
        .env("XDG_RUNTIME_DIR", &runtime)
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={runtime}/bus"),
        )
        .env("XDG_DATA_HOME", data)
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .env("SYSTEMD_COLORS", "0")
        .env("SYSTEMD_BUS_TIMEOUT", "3s")
        .args([
            "--user",
            "show",
            "--property=LoadState",
            "--property=ActiveState",
            "--no-pager",
            &unit,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let result = (|| -> R<()> {
        let mut out = child.stdout.take().ok_or("scope response unavailable")?;
        let fd = out.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err("cannot bound scope response".into());
        }
        let mut bytes = Vec::new();
        let mut eof = false;
        let mut status = None;
        loop {
            let mut chunk = [0; 128];
            match out.read(&mut chunk) {
                Ok(0) => eof = true,
                Ok(n) => {
                    bytes.extend_from_slice(&chunk[..n]);
                    if bytes.len() > 256 {
                        return Err("invalid or oversized scope response".into());
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => return Err(e.into()),
            }
            if status.is_none() {
                status = child.try_wait()?
            }
            if eof && status.is_some() {
                break;
            }
            if Instant::now() >= deadline {
                return Err("scope check timed out; data preserved".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let status = status.ok_or("scope exit status unavailable")?;
        if !status.success() {
            return Err("user scope state unavailable; data preserved".into());
        }
        let output = std::str::from_utf8(&bytes)?;
        let mut lines: Vec<_> = output.lines().collect();
        lines.sort_unstable();
        if !matches!(
            lines.as_slice(),
            ["ActiveState=inactive", "LoadState=loaded"]
                | ["ActiveState=inactive", "LoadState=not-found"]
        ) {
            return Err(format!("scope {id} active or unverified; data preserved").into());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
fn inactive_scopes(data: &Path, rows: &[Row]) -> R<()> {
    let provider = Path::new(
        option_env!("MOSAIC_WINDOWS_SYSTEMCTL")
            .ok_or("trusted scope checker unavailable; data preserved")?,
    );
    if !provider.is_absolute() || rows.is_empty() || rows.len() > 128 {
        return Err("cannot verify every registered environment scope; data preserved".into());
    }
    let overall = Instant::now() + Duration::from_secs(20);
    for row in rows {
        if Instant::now() >= overall {
            return Err("environment scope verification timed out".into());
        }
        verify_inactive_scope(
            provider,
            data,
            &row.id,
            overall.min(Instant::now() + Duration::from_secs(3)),
        )?;
    }
    Ok(())
}

fn retire(data: &Path, id: &str, approval: &str) -> R<Value> {
    let root = data.join("mosaic/windows");
    let file = root.join("applications.db");
    let mut db = open(&file, true)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    schema(&tx)?;
    let plan = retire_plan(&tx, data, id)?;
    if plan.reason.is_some() || token(&plan)? != approval {
        return Err("retirement no longer eligible or preview changed".into());
    }
    let _guard = lock_environment(&root, &plan.selected.prefix)?;
    inactive_scopes(data, &plan.rows)?;
    let saved = backup(&open(&file, false)?, &root)?;
    if token(&retire_plan(&tx, data, id)?)? != approval {
        return Err("retirement identity changed".into());
    }
    let uuid = uuid()?;
    let destination = journal_dir(&root, &uuid)?.join("environment");
    let record = Journal {
        kind: "mosaic-retirement-v1".to_owned(),
        id: uuid.clone(),
        prefix: plan.selected.prefix.clone(),
        origin: plan.selected.path,
        destination,
        database_id: plan.database_id,
        directory_identity: plan.directory_identity.ok_or("directory missing")?,
        db_backup: PathBuf::from(saved["backup"].as_str().ok_or("backup path missing")?),
        original: plan
            .rows
            .into_iter()
            .map(|r| SavedStatus {
                id: r.id,
                status: r.status,
            })
            .collect(),
    };
    journal_write(&root, &record)?;
    let result = (|| -> R<()> {
        move_exact(
            &record.origin,
            &record.destination,
            record.directory_identity,
            || inactive_scopes(data, &applications(&tx, &record.prefix)?),
        )?;
        if check_file(&file)? != record.database_id {
            return Err("database replaced after move".into());
        }
        let n = tx.execute(
            "UPDATE applications SET status='retired' WHERE prefix=?1",
            [&record.prefix],
        )?;
        if n != record.original.len() {
            return Err("environment membership changed".into());
        }
        let n = tx.execute(
            "UPDATE prefixes SET path=?1 WHERE id=?2 AND path=?3",
            params![
                pathstr(&record.destination)?,
                record.prefix,
                pathstr(&record.origin)?
            ],
        )?;
        if n != 1 {
            return Err("environment path changed".into());
        }
        tx.commit()?;
        Ok(())
    })();
    if let Err(e) = result {
        return Err(format!(
            "{e}; files not deleted; recover via --restore-preview {}",
            record.id
        )
        .into());
    }
    Ok(json!({"backup":record.destination,"database_backup":record.db_backup,"journal":uuid}))
}
#[derive(Serialize)]
struct Restore {
    record: Journal,
    rows: Vec<Row>,
    database_path: PathBuf,
    at_origin: bool,
    at_backup: bool,
    database_before: bool,
    database_after: bool,
    reason: Option<&'static str>,
}
fn directory_match(path: &Path, expected: (u64, u64)) -> R<Option<bool>> {
    match path.symlink_metadata() {
        Ok(_) => match dir_at(path) {
            Ok(d) => Ok(Some(inode(&d)? == expected)),
            Err(_) => Ok(Some(false)),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn restore_plan(db: &Connection, data: &Path, journal: &str) -> R<Restore> {
    let root = data.join("mosaic/windows");
    let record = journal_read(&root, journal)?;
    let (database_path, legacy): (String, bool) = db.query_row(
        "SELECT path,legacy FROM prefixes WHERE id=?1",
        [&record.prefix],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let database_path = PathBuf::from(database_path);
    let rows = applications(db, &record.prefix)?;
    let same_members = rows.len() == record.original.len()
        && rows.iter().zip(&record.original).all(|(r, s)| r.id == s.id);
    let before = same_members
        && database_path == record.origin
        && rows
            .iter()
            .zip(&record.original)
            .all(|(r, s)| r.status == s.status);
    let after = same_members
        && database_path == record.destination
        && rows.iter().all(|r| r.status == "retired");
    let origin = directory_match(&record.origin, record.directory_identity)?;
    let backup = directory_match(&record.destination, record.directory_identity)?;
    let at_origin = origin == Some(true) && backup.is_none();
    let at_backup = backup == Some(true) && origin.is_none();
    let mut reason = None;
    if record.database_id != check_file(&root.join("applications.db"))? || legacy {
        reason = Some("database or environment identity changed")
    } else if !before && !after {
        reason = Some("registered environment membership or state changed")
    } else if !at_origin && !at_backup {
        reason = Some("source/backup path occupied or replaced; preserve both")
    } else {
        no_mounts(if at_origin {
            &record.origin
        } else {
            &record.destination
        })?;
    }
    Ok(Restore {
        record,
        rows,
        database_path,
        at_origin,
        at_backup,
        database_before: before,
        database_after: after,
        reason,
    })
}
fn restore(data: &Path, journal: &str, approval: &str) -> R<Value> {
    let root = data.join("mosaic/windows");
    let file = root.join("applications.db");
    let mut db = open(&file, true)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    schema(&tx)?;
    let plan = restore_plan(&tx, data, journal)?;
    if plan.reason.is_some() || token(&plan)? != approval {
        return Err("restore preview changed or is unsafe".into());
    }
    let _guard = lock_environment(&root, &plan.record.prefix)?;
    if plan.at_origin && plan.database_before {
        return Ok(json!({"restored":true,"changed":false,"path":plan.record.origin}));
    }
    inactive_scopes(data, &plan.rows)?;
    let saved = backup(&open(&file, false)?, &root)?;
    if token(&restore_plan(&tx, data, journal)?)? != approval {
        return Err("restore state changed".into());
    }
    let r = plan.record;
    if plan.at_backup {
        move_exact(&r.destination, &r.origin, r.directory_identity, || {
            inactive_scopes(data, &plan.rows)
        })?;
    } else {
        inactive_scopes(data, &plan.rows)?;
    }
    if check_file(&file)? != r.database_id {
        return Err("database replaced; journal retained for recovery".into());
    }
    if plan.database_after {
        let n = tx.execute(
            "UPDATE prefixes SET path=?1 WHERE id=?2 AND path=?3",
            params![pathstr(&r.origin)?, r.prefix, pathstr(&r.destination)?],
        )?;
        if n != 1 {
            return Err("registered prefix changed; review journal".into());
        }
        for s in &r.original {
            let n = tx.execute(
                "UPDATE applications SET status=?1 WHERE id=?2 AND prefix=?3 AND status='retired'",
                params![s.status, s.id, r.prefix],
            )?;
            if n != 1 {
                return Err("application state changed; review journal".into());
            }
        }
    }
    tx.commit()?;
    Ok(json!({"restored":true,"changed":true,"path":r.origin,"database_backup":saved["backup"]}))
}
pub(crate) fn command(args: &[String]) -> R<Value> {
    let Some((cmd, rest)) = args.split_first() else {
        return Err("maintenance action required".into());
    };
    let (id, approval) = match rest {
        [id] if matches!(
            cmd.as_str(),
            "--uninstall-preview"
                | "--repair-preview"
                | "--retire-preview"
                | "--restore-preview"
                | "--leftovers-id"
                | "--restore-file-preview"
        ) =>
        {
            (id.as_str(), None)
        }
        [id, confirm, flag, approval]
            if matches!(
                cmd.as_str(),
                "--retire-id" | "--restore-id" | "--cleanup-id" | "--restore-file-id"
            ) && confirm == "--confirm"
                && flag == "--approved-plan" =>
        {
            (id.as_str(), Some(approval.as_str()))
        }
        _ => {
            return Err(
                "unknown maintenance action, missing review or explicit confirmation".into(),
            )
        }
    };
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or("XDG data home unavailable")?;
    let root = data.join("mosaic/windows");
    exact_dir(&root, true)?;
    if let Some(approval) = approval {
        return match cmd.as_str() {
            "--retire-id" => retire(&data, id, approval),
            "--restore-id" => restore(&data, id, approval),
            "--cleanup-id" => cleanup(&data, id, approval),
            "--restore-file-id" => restore_file(&data, id, approval),
            _ => Err("invalid approved action".into()),
        };
    }
    let file = root.join("applications.db");
    let mut db = open(&file, false)?;
    let tx = db.transaction()?;
    schema(&tx)?;
    let result = match cmd.as_str() {
        "--uninstall-preview" | "--repair-preview" => {
            let plan = preview(&tx, &data, id, cmd == "--repair-preview")?;
            let _validated = approved(
                &tx,
                &data,
                id,
                cmd == "--repair-preview",
                plan["approval"].as_str().ok_or("approval missing")?,
            )?;
            plan
        }
        "--leftovers-id" => {
            let p = leftover_plan(&tx, &data, id)?;
            json!({"file":p.app.row.executable,"size":p.proof.size,"approval":token(&p)?,"action":"Move only the verified managed file to private backups; no recursive deletion"})
        }
        "--restore-file-preview" => {
            let p = restore_file_plan(&tx, &data, id)?;
            json!({"eligible":p.reason.is_none(),"reason":p.reason,"approval":if p.reason.is_none(){Some(token(&p)?)}else{None},"source":p.journal.source,"backup":p.journal.destination})
        }
        "--retire-preview" => retire_preview(&retire_plan(&tx, &data, id)?)?,
        "--restore-preview" => {
            let p = restore_plan(&tx, &data, id)?;
            json!({"eligible":p.reason.is_none(),"reason":p.reason,"approval":if p.reason.is_none(){Some(token(&p)?)}else{None},
            "origin":p.record.origin,"backup":p.record.destination,"applications":summary(&p.rows),"at_origin":p.at_origin,"at_backup":p.at_backup,"database_before":p.database_before,"database_after":p.database_after})
        }
        _ => return Err("unknown maintenance preview".into()),
    };
    tx.commit()?;
    Ok(result)
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Proof {
    size: u64,
    sha256: String,
}
fn file_proof(f: &File) -> R<Proof> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Seek, SeekFrom};
    let begin = stamp(f)?;
    let m = f.metadata()?;
    if m.len() > 128 * 1024 * 1024 {
        return Err("recorded leftover exceeds safe hashing limit".into());
    }
    let mut read = f.try_clone()?;
    read.seek(SeekFrom::Start(0))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut bytes = 0u64;
    loop {
        let n = read.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > m.len() {
            return Err("file grew during hashing".into());
        }
        hash.update(&buffer[..n]);
    }
    if bytes != m.len() || stamp(f)? != begin {
        return Err("file changed while hashing".into());
    }
    Ok(Proof {
        size: bytes,
        sha256: hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
    })
}
fn owned_proof(db: &Connection, id: &str, path: &Path) -> R<Proof> {
    let p: String = db.query_row(
        "SELECT proof FROM owned WHERE id=?1 AND executable=?2",
        params![id, pathstr(path)?],
        |r| r.get(0),
    )?;
    let p: Proof = serde_json::from_str(&p)?;
    if p.sha256.len() != 64 || p.sha256.bytes().any(|b| !b.is_ascii_hexdigit()) {
        return Err("invalid executable ownership proof".into());
    }
    Ok(p)
}
fn leftover_source(app: &App, data: &Path) -> R<(File, File)> {
    use super::lifecycle::{openat, same_mount, subdir};
    let rel = app.row.executable.strip_prefix(&app.path)?;
    let c: Vec<_> = rel.components().collect();
    if !normal_relative(rel)
        || c.len() < 4
        || c[0].as_os_str() != "drive_c"
        || !c[1].as_os_str().to_str().is_some_and(|s| {
            s.eq_ignore_ascii_case("program files") || s.eq_ignore_ascii_case("program files (x86)")
        })
        || !rel
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    {
        return Err("only a recorded Program Files executable is eligible".into());
    }
    let base = check_prefix(data, &app.path)?;
    let parent = subdir(&base, rel.parent().ok_or("source parent missing")?)?;
    let f = openat(
        &parent,
        rel.file_name().ok_or("source filename missing")?,
        libc::O_NONBLOCK | libc::O_RDONLY,
    )?;
    same_mount(&base, &f)?;
    stamp(&f)?;
    Ok((parent, f))
}
#[derive(Serialize)]
struct Leftover {
    app: App,
    rows: Vec<Row>,
    database_id: (u64, u64),
    proof: Proof,
    source_stamp: Stamp,
    file_identity: (u64, u64),
    parent_identity: (u64, u64),
}
fn leftover_plan(db: &Connection, data: &Path, id: &str) -> R<Leftover> {
    let root = data.join("mosaic/windows");
    let app = app(db, id)?;
    if !valid_id(&app.prefix)
        || app.legacy
        || app.path != root.join("prefixes").join(&app.prefix)
        || !matches!(app.row.status.as_str(), "removed" | "uninstall-returned")
    {
        return Err("uninstaller must return before reviewing managed leftovers".into());
    }
    let rows = applications(db, &app.prefix)?;
    if rows
        .iter()
        .any(|r| r.id != id && !matches!(r.status.as_str(), "removed" | "installer-finished"))
    {
        return Err("shared or active environment; no cleanup".into());
    }
    let n:i64=db.query_row("SELECT count(*) FROM applications WHERE executable=?1 AND id!=?2 AND status NOT IN('retired','removed')",params![pathstr(&app.row.executable)?,id],|r|r.get(0))?;
    if n != 0 {
        return Err("executable used by another application".into());
    }
    let expected = owned_proof(db, id, &app.row.executable)?;
    let (parent, f) = leftover_source(&app, data)?;
    let source_stamp = stamp(&f)?;
    let actual = file_proof(&f)?;
    if actual != expected || source_stamp != stamp(&f)? {
        return Err("recorded executable changed; nothing removed".into());
    }
    Ok(Leftover {
        app,
        rows,
        database_id: check_file(&root.join("applications.db"))?,
        proof: expected,
        source_stamp,
        file_identity: inode(&f)?,
        parent_identity: inode(&parent)?,
    })
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LeftoverJournal {
    kind: String,
    id: String,
    app: String,
    prefix: String,
    prefix_path: PathBuf,
    source: PathBuf,
    destination: PathBuf,
    original_status: String,
    proof: Proof,
    file_identity: (u64, u64),
    parent_identity: (u64, u64),
    database_id: (u64, u64),
    database_backup: PathBuf,
}
fn leftover_dir(root: &Path, id: &str) -> R<PathBuf> {
    if !valid_id(id) {
        return Err("invalid leftover journal ID".into());
    }
    Ok(root.join("backups").join(format!("leftover-{id}")))
}
fn leftover_journal_write(root: &Path, journal: &LeftoverJournal) -> R<()> {
    let dir = leftover_dir(root, &journal.id)?;
    let base = root.join("backups");
    exact_dir(&base, true)?;
    let anchor = dir_at(&base)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(fdpath(&anchor).join(dir.file_name().ok_or("journal directory name missing")?))?;
    let d = dir_at(&dir)?;
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(fdpath(&d).join("journal.json"))?;
    f.write_all(&serde_json::to_vec(journal)?)?;
    f.sync_all()?;
    d.sync_all()?;
    anchor.sync_all()?;
    Ok(())
}
fn leftover_journal_read(root: &Path, id: &str) -> R<LeftoverJournal> {
    let dir = leftover_dir(root, id)?;
    exact_dir(&dir, true)?;
    let d = dir_at(&dir)?;
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(fdpath(&d).join("journal.json"))?;
    if f.metadata()?.mode() & 0o077 != 0 {
        return Err("journal not private".into());
    }
    let r: LeftoverJournal = serde_json::from_slice(&read_bounded(&f, 2 * 1024 * 1024)?)?;
    if r.kind != "mosaic-leftover-v1"
        || r.id != id
        || !valid_id(&r.app)
        || !valid_id(&r.prefix)
        || r.prefix_path != root.join("prefixes").join(&r.prefix)
        || !r.source.starts_with(r.prefix_path.join("drive_c"))
        || !normal_relative(r.source.strip_prefix(&r.prefix_path)?)
        || r.destination != dir.join("file")
        || !matches!(r.original_status.as_str(), "removed" | "uninstall-returned")
    {
        return Err("untrusted leftover journal".into());
    }
    Ok(r)
}
fn file_match(path: &Path, id: (u64, u64), proof: &Proof) -> R<Option<bool>> {
    use super::lifecycle::{openat, same_mount};
    let parent = dir_at(path.parent().ok_or("file parent missing")?)?;
    let leaf = path.file_name().ok_or("file name missing")?;
    match openat(&parent, leaf, libc::O_NONBLOCK | libc::O_RDONLY) {
        Ok(f) => {
            if inode(&f)? != id || same_mount(&parent, &f).is_err() {
                return Ok(Some(false));
            }
            Ok(Some(file_proof(&f).is_ok_and(|p| &p == proof)))
        }
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
        {
            Ok(None)
        }
        Err(_) => Ok(Some(false)),
    }
}
fn move_file(
    from: &Path,
    to: &Path,
    j: &LeftoverJournal,
    recheck: impl FnOnce() -> R<()>,
) -> R<()> {
    use super::lifecycle::{openat, same_mount};
    let from_dir = dir_at(from.parent().ok_or("missing source parent")?)?;
    let to_dir = dir_at(to.parent().ok_or("missing destination parent")?)?;
    let origin_is_from = from == j.source;
    if inode(if origin_is_from { &from_dir } else { &to_dir })? != j.parent_identity {
        return Err("original parent directory replaced".into());
    }
    let a = from.file_name().ok_or("missing file name")?;
    let b = to.file_name().ok_or("missing destination name")?;
    let f = openat(&from_dir, a, libc::O_RDONLY | libc::O_NONBLOCK)?;
    same_mount(&from_dir, &f)?;
    let proof_stamp = stamp(&f)?;
    if inode(&f)? != j.file_identity || file_proof(&f)? != j.proof || stamp(&f)? != proof_stamp {
        return Err("leftover identity or bytes changed".into());
    }
    if from_dir.metadata()?.dev() != to_dir.metadata()?.dev() {
        return Err("no cross-filesystem leftover move".into());
    }
    recheck()?;
    check_parent_now(from, &from_dir)?;
    check_parent_now(to, &to_dir)?;
    let reopened = openat(&from_dir, a, libc::O_RDONLY | libc::O_NONBLOCK)?;
    same_mount(&from_dir, &reopened)?;
    if stamp(&f)? != proof_stamp || stamp(&reopened)? != proof_stamp {
        return Err("file changed during scope check".into());
    }
    rename_new(&fdpath(&from_dir).join(a), &fdpath(&to_dir).join(b))?;
    from_dir.sync_all()?;
    to_dir.sync_all()?;
    let moved = openat(&to_dir, b, libc::O_RDONLY | libc::O_NONBLOCK)?;
    let cur_parent = dir_at(to.parent().ok_or("destination parent missing")?)?;
    if inode(&cur_parent)? != inode(&to_dir)?
        || inode(&moved)? != j.file_identity
        || file_proof(&moved)? != j.proof
    {
        return Err("moved object changed; journal retained".into());
    }
    Ok(())
}
fn cleanup(data: &Path, id: &str, approval: &str) -> R<Value> {
    let root = data.join("mosaic/windows");
    let file = root.join("applications.db");
    let mut db = open(&file, true)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    schema(&tx)?;
    let plan = leftover_plan(&tx, data, id)?;
    if token(&plan)? != approval {
        return Err("leftover review changed".into());
    }
    let _guard = lock_environment(&root, &plan.app.prefix)?;
    inactive_scopes(data, &plan.rows)?;
    let backup = backup(&open(&file, false)?, &root)?;
    if token(&leftover_plan(&tx, data, id)?)? != approval {
        return Err("leftover source changed".into());
    }
    let journal = uuid()?;
    let r = LeftoverJournal {
        kind: "mosaic-leftover-v1".to_owned(),
        id: journal.clone(),
        app: id.to_owned(),
        prefix: plan.app.prefix,
        prefix_path: plan.app.path,
        source: plan.app.row.executable,
        destination: leftover_dir(&root, &journal)?.join("file"),
        original_status: plan.app.row.status,
        proof: plan.proof,
        file_identity: plan.file_identity,
        parent_identity: plan.parent_identity,
        database_id: plan.database_id,
        database_backup: PathBuf::from(backup["backup"].as_str().ok_or("backup path missing")?),
    };
    leftover_journal_write(&root, &r)?;
    let result = (|| -> R<()> {
        move_file(&r.source, &r.destination, &r, || {
            inactive_scopes(data, &applications(&tx, &r.prefix)?)
        })?;
        if check_file(&file)? != r.database_id {
            return Err("catalog replaced".into());
        }
        let n = tx.execute(
            "UPDATE applications SET status='removed' WHERE id=?1 AND prefix=?2 AND executable=?3",
            params![id, r.prefix, pathstr(&r.source)?],
        )?;
        if n != 1 {
            return Err("leftover registration changed".into());
        }
        tx.commit()?;
        Ok(())
    })();
    if let Err(e) = result {
        return Err(format!(
            "{e}; files not deleted; recover via --restore-file-preview {}",
            r.id
        )
        .into());
    }
    Ok(
        json!({"backup":r.destination,"journal":journal,"database_backup":r.database_backup,"bytes_moved":r.proof.size,"bytes_reclaimed":0}),
    )
}
#[derive(Serialize)]
struct RestoreFile {
    journal: LeftoverJournal,
    app: App,
    rows: Vec<Row>,
    at_source: bool,
    at_backup: bool,
    reason: Option<&'static str>,
}
fn restore_file_plan(db: &Connection, data: &Path, id: &str) -> R<RestoreFile> {
    let root = data.join("mosaic/windows");
    let r = leftover_journal_read(&root, id)?;
    let app = app(db, &r.app)?;
    let rows = applications(db, &app.prefix)?;
    let mut reason = None;
    if r.database_id != check_file(&root.join("applications.db"))?
        || app.prefix != r.prefix
        || app.path != r.prefix_path
        || app.row.executable != r.source
        || app.legacy
        || !matches!(app.row.status.as_str(), "removed" | "uninstall-returned")
        || owned_proof(db, &r.app, &r.source)? != r.proof
    {
        reason = Some("catalog, environment or application state changed")
    }
    let prefix = check_prefix(data, &r.prefix_path)?;
    let parent = dir_at(r.source.parent().ok_or("source parent missing")?)?;
    if inode(&parent)? != r.parent_identity {
        return Err("original parent changed".into());
    }
    super::lifecycle::same_mount(&prefix, &parent)?;
    let from = file_match(&r.source, r.file_identity, &r.proof)?;
    let to = file_match(&r.destination, r.file_identity, &r.proof)?;
    let at_source = from == Some(true) && to.is_none();
    let at_backup = to == Some(true) && from.is_none();
    if !at_source && !at_backup {
        reason = Some("source or backup occupied/replaced; preserve both")
    }

    Ok(RestoreFile {
        journal: r,
        app,
        rows,
        at_source,
        at_backup,
        reason,
    })
}
fn restore_file(data: &Path, id: &str, approval: &str) -> R<Value> {
    let root = data.join("mosaic/windows");
    let file = root.join("applications.db");
    let mut db = open(&file, true)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    schema(&tx)?;
    let p = restore_file_plan(&tx, data, id)?;
    if p.reason.is_some() || token(&p)? != approval {
        return Err("file restore preview changed or unsafe".into());
    }
    let _guard = lock_environment(&root, &p.journal.prefix)?;
    if p.at_source && p.app.row.status == p.journal.original_status {
        return Ok(json!({"restored":true,"changed":false,"path":p.journal.source}));
    }
    inactive_scopes(data, &p.rows)?;
    let snap = backup(&open(&file, false)?, &root)?;
    if token(&restore_file_plan(&tx, data, id)?)? != approval {
        return Err("file restore state changed".into());
    }
    let r = p.journal;
    if p.at_backup {
        move_file(&r.destination, &r.source, &r, || {
            inactive_scopes(data, &p.rows)
        })?;
    } else {
        inactive_scopes(data, &p.rows)?;
    }
    if check_file(&file)? != r.database_id {
        return Err("catalog replaced; journal retained".into());
    }
    let n = tx.execute(
        "UPDATE applications SET status=?1 WHERE id=?2 AND prefix=?3",
        params![r.original_status, r.app, r.prefix],
    )?;
    if n != 1 {
        return Err("file registration changed; journal retained".into());
    }
    tx.commit()?;
    Ok(json!({"restored":true,"changed":true,"path":r.source,"database_backup":snap["backup"]}))
}
