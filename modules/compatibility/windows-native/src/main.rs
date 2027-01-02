//! Native companion to the v1 Windows catalog with guarded managed-launch candidate.
mod classifier;
mod downloads;
mod lifecycle;
mod maintenance;
mod managed_launch;
use rusqlite::{
    backup::{Backup, StepResult},
    limits::Limit,
    types::ValueRef,
    Connection, OpenFlags,
};
use serde_json::{json, Map, Value};
use std::{
    env,
    error::Error,
    fs::{self, File, OpenOptions},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
type R<T> = Result<T, Box<dyn Error>>;
const DB_LIMIT: u64 = 128 * 1024 * 1024;
const MAX_RES: usize = 32 * 1024 * 1024;
fn uid() -> u32 {
    unsafe { libc::getuid() }
}
fn exact_dir(path: &Path, private: bool) -> R<()> {
    let m = path.symlink_metadata()?;
    if !path.is_absolute()
        || fs::canonicalize(path)? != path
        || !m.is_dir()
        || m.uid() != uid()
        || (private && m.mode() & 0o077 != 0)
    {
        return Err("unexpected catalog directory identity or permissions".into());
    }
    Ok(())
}
fn check_file(p: &Path) -> R<(u64, u64)> {
    let s = p.symlink_metadata()?;
    if !s.is_file()
        || s.uid() != uid()
        || s.nlink() != 1
        || s.mode() & 0o077 != 0
        || s.len() > DB_LIMIT
    {
        return Err("unsafe or oversized catalog file".into());
    }
    Ok((s.dev(), s.ino()))
}
fn open(p: &Path, write: bool) -> R<Connection> {
    let id = check_file(p)?;
    for ext in ["-wal", "-shm", "-journal"] {
        let mut path = p.as_os_str().to_os_string();
        path.push(ext);
        let side = PathBuf::from(path);
        match side.symlink_metadata() {
            Ok(_) => {
                check_file(&side)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        };
    }
    let mode = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let conn = Connection::open_with_flags(
        p,
        mode | OpenFlags::SQLITE_OPEN_NOFOLLOW | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    if check_file(p)? != id {
        return Err("catalog replaced while opening".into());
    }
    conn.busy_timeout(Duration::from_secs(8))?;
    conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, 2 * 1024 * 1024);
    conn.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA temp_store=MEMORY;",
    )?;
    if !write {
        conn.execute_batch("PRAGMA query_only=ON")?
    }
    Ok(conn)
}
fn schema(db: &Connection) -> R<()> {
    let v: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if v != 1 {
        return Err("unsupported catalog schema; original unchanged".into());
    }
    // Compare the entire SQL definition, not just table names: user_version=1
    // alone does not exclude added triggers, cascades or executable views.
    let mut st =
        db.prepare("SELECT sql FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*' ORDER BY name")?;
    let mut rows = st.query([])?;
    let mut expected = include_str!("schema-v1.sql")
        .trim_end()
        .trim_end_matches(';')
        .split(";\n");
    while let Some(row) = rows.next()? {
        let actual: String = row.get(0)?;
        if Some(actual.as_str()) != expected.next() {
            return Err("unknown v1 catalog layout; nothing changed".into());
        }
    }
    if expected.next().is_some() {
        return Err("incomplete v1 catalog".into());
    }
    Ok(())
}
fn require_app(db: &Connection, id: &str) -> R<()> {
    if id.len() > 128
        || !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM applications WHERE id=?1)",
            [id],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err("unknown Windows application".into());
    }
    Ok(())
}
fn rows(db: &Connection, q: &str, id: Option<&str>) -> R<Value> {
    let mut st = db.prepare(q)?;
    let names: Vec<_> = st.column_names().into_iter().map(str::to_owned).collect();
    let mut rs = st.query(rusqlite::params_from_iter(id))?;
    let mut out = Vec::new();
    let mut bytes = 0;
    while let Some(row) = rs.next()? {
        let mut obj = Map::new();
        for (i, key) in names.iter().enumerate() {
            let v = match row.get_ref(i)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(i) => json!(i),
                ValueRef::Real(v) => json!(v),
                ValueRef::Text(s) => Value::String(std::str::from_utf8(s)?.to_owned()),
                ValueRef::Blob(_) => return Err("unexpected BLOB in v1 display fields".into()),
            };
            bytes += key.len()
                + match &v {
                    Value::String(s) => s.len(),
                    _ => 24,
                };
            if bytes > MAX_RES {
                return Err("catalog response exceeds size limit; no partial response".into());
            }
            obj.insert(key.clone(), v);
        }
        out.push(Value::Object(obj));
        if out.len() > 65536 {
            return Err("catalog response exceeds row limit".into());
        }
    }
    Ok(Value::Array(out))
}
fn folder(db: &Connection, data: &Path, id: &str) -> R<Value> {
    let name: String = db.query_row(
        "SELECT p.path FROM prefixes p JOIN applications a ON a.prefix=p.id WHERE a.id=?1",
        [id],
        |r| r.get(0),
    )?;
    let path = Path::new(&name);
    let bases = [
        "mosaic/windows/prefixes",
        "mosaic-shell/windows-wine",
        "mosaic-shell/windows-proton",
    ]
    .map(|p| data.join(p));
    if !bases.iter().any(|b| path.parent() == Some(b.as_path())) {
        return Err("unknown Windows environment root".into());
    }
    exact_dir(path, false)?;
    let c = path.join("drive_c");
    exact_dir(&c, false)?;
    let mut uri = String::from("file://");
    for &b in c.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            uri.push(b as char)
        } else {
            uri.push_str(&format!("%{b:02X}"))
        }
    }
    Ok(json!({"uri":uri}))
}
fn config(raw: &str) -> R<Value> {
    if raw.len() > 256 * 1024 {
        return Err("configuration too large".into());
    }
    let mut obj: Map<String, Value> = serde_json::from_str(raw)?;
    for (k, v) in &obj {
        let one = |list: &[&str]| v.as_str().is_some_and(|s| list.contains(&s));
        let bounded = |v: &Value, n| {
            v.as_str()
                .is_some_and(|s| s.chars().count() <= n && !s.contains('\0'))
        };
        let ok = match k.as_str() {
            "runner" => one(&[
                "auto",
                "ge-proton",
                "wineland",
                "wine-stable",
                "wine-staging",
            ]),
            "dxvk" | "vkd3d" => one(&["default", "off"]),
            "display" => one(&["auto", "wayland", "xwayland"]),
            "logging" => one(&["default", "debug", "quiet"]),
            "arguments" => v
                .as_array()
                .is_some_and(|a| a.len() <= 64 && a.iter().all(|v| bounded(v, 2048))),
            "environment" => v.as_object().is_some_and(|o| {
                o.iter().all(|(k, v)| {
                    ["LANG", "LC_ALL", "TZ", "DXVK_HUD", "WINEDEBUG"].contains(&k.as_str())
                        && bounded(v, 256)
                })
            }),
            "cwd" => v.as_str().is_some_and(|s| {
                s.is_empty() || (Path::new(s).is_absolute() && Path::new(s).is_dir())
            }),
            "desktop" => v
                .as_str()
                .and_then(|s| s.split_once('x'))
                .is_some_and(|(x, y)| {
                    [x, y].into_iter().all(|n| {
                        (3..=4).contains(&n.len())
                            && !n.starts_with('0')
                            && n.bytes().all(|b| b.is_ascii_digit())
                    })
                }),
            _ => false,
        };
        if !ok {
            return Err(format!("invalid or unsupported setting: {k}").into());
        }
    }
    obj.entry("runner").or_insert(json!("auto"));
    Ok(Value::Object(obj))
}
fn backup(source: &Connection, root: &Path) -> R<Value> {
    let base = root.join("backups");
    exact_dir(&base, true)?;
    let token = fs::read_to_string("/proc/sys/kernel/random/uuid")?;
    let token = token.trim();
    if token.len() != 36 || !token.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') {
        return Err("no random backup ID".into());
    }
    let dir = base.join(format!("catalog-{token}"));
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    // Fixed private filenames. Nothing incomplete is named applications.db or reported as a backup.
    let tmp = dir.join("pending.sqlite");
    let finalp = dir.join("applications.db");
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let mut dest = open(&tmp, true)?;
    let start = Instant::now();
    {
        let bk = Backup::new(source, &mut dest)?;
        loop {
            if start.elapsed() > Duration::from_secs(30) {
                return Err("catalog backup timed out; original unchanged".into());
            }
            match bk.step(128)? {
                StepResult::Done => break,
                StepResult::More => {}
                _ => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }
    drop(dest);
    let check = open(&tmp, false)?;
    schema(&check)?;
    let ok: String = check.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
    if ok != "ok" || check.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err("catalog backup integrity check failed".into());
    }
    drop(check);
    file.sync_all()?;
    lifecycle::rename_new(&tmp, &finalp)?;
    File::open(&dir)?.sync_all()?;
    File::open(&base)?.sync_all()?;
    Ok(json!({"backup":finalp,"scope":"database-only"}))
}
fn run_args(mut args: Vec<String>) -> R<Value> {
    if let [cmd, sep, path] = args.as_slice() {
        if cmd == "--inspect" && sep == "--" {
            return classifier::inspect(Path::new(path));
        }
    }
    if args.first().is_some_and(|x| x == "--downloads") {
        return downloads::run(&args[1..]);
    }
    if args
        .first()
        .is_some_and(|x| matches!(x.as_str(), "--identity" | "--identity-preview"))
    {
        return lifecycle::identity_command(&args);
    }
    if args.first().is_some_and(|x| x == "--maintenance") {
        return maintenance::command(&args[1..]);
    }
    let mut confirmed = false;
    let mut spec = None;
    let mut approved = None;
    let mut pos = Vec::new();
    let mut it = args.drain(..);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--confirm" if !confirmed => confirmed = true,
            "--approved-plan" if approved.is_none() => {
                approved = Some(it.next().ok_or("missing approved plan")?)
            }
            "--configuration" if spec.is_none() => {
                spec = Some(it.next().ok_or("missing configuration")?)
            }
            _ => pos.push(arg),
        }
    }
    let (cmd, id) = match pos.as_slice() {
        [s] if [
            "--list",
            "--backup-catalog",
            "--init-catalog",
            "--migrate-preview",
            "--migrate",
        ]
        .contains(&s.as_str()) =>
        {
            (s.as_str(), None)
        }
        [s, id]
            if [
                "--folder-id",
                "--logs-id",
                "--config-id",
                "--rollback-id",
                "--rescan-preview",
                "--rescan-id",
                "--shortcut-id",
            ]
            .contains(&s.as_str()) =>
        {
            (s.as_str(), Some(id.as_str()))
        }
        _ => return Err("unknown command or invalid arguments".into()),
    };
    let write = matches!(cmd, "--config-id" | "--rollback-id");
    if (write
        || matches!(
            cmd,
            "--backup-catalog" | "--init-catalog" | "--migrate" | "--rescan-id" | "--shortcut-id"
        ))
        != confirmed
        || (cmd == "--config-id") != spec.is_some()
    {
        return Err("confirmation/configuration does not match the operation".into());
    }
    if matches!(cmd, "--migrate" | "--rescan-id") != approved.is_some() {
        return Err("review and approve this operation first".into());
    }
    let cfg = spec.as_deref().map(config).transpose()?;
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or("XDG data home unavailable")?;
    if !data.is_absolute() {
        return Err("XDG data home must be absolute".into());
    }
    if cmd == "--shortcut-id" {
        return lifecycle::shortcut(&data, id.ok_or("app ID missing")?);
    }
    if matches!(
        cmd,
        "--init-catalog" | "--migrate-preview" | "--migrate" | "--rescan-preview" | "--rescan-id"
    ) {
        return lifecycle::run(&data, cmd, id, approved.as_deref());
    }
    let root = data.join("mosaic/windows");
    let file = root.join("applications.db");
    if cmd == "--list"
        && matches!(file.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
    {
        return Ok(json!([]));
    }
    exact_dir(&root, true)?;
    let mut connection = open(&file, write)?;
    let transaction = connection.transaction_with_behavior(if write {
        rusqlite::TransactionBehavior::Immediate
    } else {
        rusqlite::TransactionBehavior::Deferred
    })?;
    let db = &transaction;
    schema(db)?;
    if let Some(id) = id {
        require_app(db, id)?;
    }
    let v=match (cmd,id){
        ("--list",None)=>rows(db,"SELECT a.*,p.path AS prefix_path,p.legacy AS legacy FROM applications a JOIN prefixes p ON p.id=a.prefix ORDER BY a.name COLLATE NOCASE,a.id",None)?,
        ("--logs-id",Some(id))=>rows(db,"SELECT at,event FROM events WHERE app=?1 ORDER BY seq DESC LIMIT 50",Some(id))?,
        ("--folder-id",Some(id))=>folder(db,&data,id)?,
        ("--backup-catalog",None)=>backup(db,&root)?,
        ("--config-id",Some(id))=>{let cfg=cfg.ok_or("missing settings")?;db.execute("UPDATE applications SET previous=config,config=?1,runner=?2 WHERE id=?3",rusqlite::params![cfg.to_string(),cfg["runner"].as_str(),id])?;json!({"saved":true})}
        ("--rollback-id",Some(id))=>{let prev:Option<String>=db.query_row("SELECT previous FROM applications WHERE id=?1",[id],|r|r.get(0))?;if let Some(raw)=prev{let validated=config(&raw)?;db.execute("UPDATE applications SET config=previous, previous=NULL,runner=?1 WHERE id=?2",rusqlite::params![validated["runner"].as_str(),id])?;}json!({"restored":true})}
        _=>return Err("invalid command".into())};
    transaction.commit()?;
    Ok(v)
}
fn main() {
    let args: R<Vec<String>> = env::args_os()
        .skip(1)
        .map(|a| a.into_string().map_err(|_| "invalid UTF-8 argument".into()))
        .collect();
    let result = args.and_then(|mut args| {
        if args.first().is_some_and(|x| x == "--managed") {
            args.remove(0);
            managed_launch::dispatch(args)
        } else {
            println!("{}", run_args(args)?);
            Ok(0)
        }
    });
    match result {
        Ok(status) => std::process::exit(status),
        Err(e) => {
            eprintln!("Mosaic Windows: {e}");
            std::process::exit(2)
        }
    }
}
