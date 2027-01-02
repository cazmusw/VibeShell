//! Sidecar ledger: no changes to applications.db or existing environment schema.
//! Explicit registrations only. All selected source operations pin the parent,
//! leaf and identity; no directory traversal, execution, or permanent fallback.
use super::{uid, R};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::{env, fs};
const LIMIT: usize = 4096;
fn uuid() -> R<String> {
    let s = fs::read_to_string("/proc/sys/kernel/random/uuid")?;
    let s = s.trim();
    if s.len() != 36 || !s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return Err("UUID unavailable".into());
    }
    Ok(s.to_owned())
}
fn absolute(p: &Path) -> R<()> {
    if !p.is_absolute()
        || p.as_os_str()
            .as_bytes()
            .split(|&b| b == b'/')
            .skip(1)
            .any(|s| s.is_empty() || s == b"." || s == b"..")
    {
        return Err("expected absolute normalized path".into());
    }
    Ok(())
}
fn openat(dir: &File, name: &std::ffi::OsStr, flags: i32) -> R<File> {
    let n = CString::new(name.as_bytes())?;
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            n.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}
fn dir_at(path: &Path) -> R<File> {
    absolute(path)?;
    let mut d = File::open("/")?;
    for c in path.components() {
        if let Component::Normal(s) = c {
            d = openat(&d, s, libc::O_DIRECTORY | libc::O_RDONLY)?;
        }
    }
    Ok(d)
}
fn fdpath(d: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", d.as_raw_fd()))
}
fn private(d: &File) -> R<()> {
    let m = d.metadata()?;
    if m.uid() != uid() || m.mode() & 0o077 != 0 {
        return Err("directory must be private and user-owned".into());
    }
    Ok(())
}
fn sub(d: &File, name: &str, create: bool) -> R<File> {
    if create {
        match fs::DirBuilder::new()
            .mode(0o700)
            .create(fdpath(d).join(name))
        {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    let sub = openat(d, name.as_ref(), libc::O_DIRECTORY | libc::O_RDONLY)?;
    private(&sub)?;
    Ok(sub)
}
fn noreplace(from: &Path, to: &Path) -> R<()> {
    let a = CString::new(from.as_os_str().as_bytes())?;
    let b = CString::new(to.as_os_str().as_bytes())?;
    if unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    } == -1
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}
fn lock(f: &File) -> R<()> {
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == -1 {
        return Err("file or download ledger is busy".into());
    }
    Ok(())
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stamp {
    dev: u64,
    ino: u64,
    len: u64,
    blocks: u64,
    mt: (i64, i64),
    ct: (i64, i64),
    mode: u32,
}
fn stamp(f: &File) -> R<Stamp> {
    let m = f.metadata()?;
    if !m.is_file() || m.uid() != uid() || m.nlink() != 1 {
        return Err("not an owned single-link regular file".into());
    }
    Ok(Stamp {
        dev: m.dev(),
        ino: m.ino(),
        len: m.len(),
        blocks: m.blocks(),
        mt: (m.mtime(), m.mtime_nsec()),
        ct: (m.ctime(), m.ctime_nsec()),
        mode: m.mode(),
    })
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    revision: String,
    producer_token: Option<String>,
    path: PathBuf,
    kind: String,
    state: String,
    origin: String,
    parts: String,
    app: String,
    stamp: Stamp,
    folder: (u64, u64),
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    version: u32,
    rows: BTreeMap<String, Row>,
}
struct Store {
    data: PathBuf,
    home: PathBuf,
    root: File,
    _lock: File,
    ledger: Ledger,
}
impl Store {
    fn open() -> R<Self> {
        let home = PathBuf::from(env::var_os("HOME").ok_or("missing HOME")?);
        let data = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));
        let dat = dir_at(&data)?;
        let mosaic = match openat(&dat, "mosaic".as_ref(), libc::O_DIRECTORY | libc::O_RDONLY) {
            Ok(m) => m,
            Err(e)
                if e.downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
            {
                sub(&dat, "mosaic", true)?
            }
            Err(e) => return Err(e),
        };
        let m = mosaic.metadata()?;
        if m.uid() != uid() || m.mode() & 0o022 != 0 {
            return Err("unsafe Mosaic data folder".into());
        }
        let root = sub(&mosaic, "windows", true)?;
        let l = openat(
            &root,
            "download-history.lock".as_ref(),
            libc::O_CREAT | libc::O_RDWR | libc::O_NONBLOCK,
        )?;
        if stamp(&l)?.mode & 0o077 != 0 {
            return Err("unsafe ledger lock".into());
        };
        lock(&l)?;
        let p = fdpath(&root).join("download-history-v1.json");
        let ledger = match p.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ledger {
                version: 1,
                rows: BTreeMap::new(),
            },
            Err(e) => return Err(e.into()),
            Ok(_) => {
                let f = openat(
                    &root,
                    "download-history-v1.json".as_ref(),
                    libc::O_RDONLY | libc::O_NONBLOCK,
                )?;
                let m = stamp(&f)?;
                if m.len > 8 * 1024 * 1024 || m.mode & 0o077 != 0 {
                    return Err("unsafe history".into());
                }
                serde_json::from_reader(f.take(8 * 1024 * 1024 + 1))?
            }
        };
        if ledger.version != 1 || ledger.rows.len() > LIMIT {
            return Err("unsupported download ledger".into());
        }
        Ok(Store {
            home,
            data,
            root,
            _lock: l,
            ledger,
        })
    }
    fn save(&self) -> R<()> {
        let bytes = serde_json::to_vec(&self.ledger)?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err("ledger size limit".into());
        }
        let rp = fdpath(&self.root);
        let p = rp.join(format!(".pending-{}", uuid()?));
        let mut f = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&p)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        fs::rename(&p, rp.join("download-history-v1.json"))?;
        self.root.sync_all()?;
        Ok(())
    }
    fn managed(&self, p: &Path) -> bool {
        p.starts_with(self.data.join("mosaic/windows/downloads"))
    }
    fn source(&self, p: &Path) -> R<(File, File)> {
        absolute(p)?;
        if !(self.managed(p) || p.starts_with(self.home.join("Downloads"))) {
            return Err(
                "outside managed downloads or explicitly selected Downloads directory".into(),
            );
        }
        let d = dir_at(p.parent().ok_or("no parent")?)?;
        let m = d.metadata()?;
        if m.uid() != uid() || m.mode() & 0o022 != 0 {
            return Err("source directory is not user-controlled".into());
        }
        let f = openat(
            &d,
            p.file_name().ok_or("no file name")?,
            libc::O_RDONLY | libc::O_NONBLOCK,
        )?;
        stamp(&f)?;
        Ok((d, f))
    }
    fn verify(&self, r: &Row) -> R<(File, File)> {
        let (d, f) = self.source(&r.path)?;
        let m = d.metadata()?;
        if (m.dev(), m.ino()) != r.folder || stamp(&f)? != r.stamp {
            return Err("file identity or metadata changed; kept".into());
        }
        Ok((d, f))
    }
    fn related_active(&self, r: &Row) -> bool {
        self.ledger.rows.values().any(|o| {
            matches!(o.state.as_str(), "active" | "cancel-requested")
                && ((!r.parts.is_empty() && o.parts == r.parts)
                    || (!r.app.is_empty() && o.app == r.app))
        })
    }
    fn operation_locks(&self, r: &Row, portable: bool) -> R<Vec<File>> {
        if self.related_active(r) {
            return Err(
                "associated installer or program has an active operation; file kept".into(),
            );
        }
        let catalog = self.data.join("mosaic/windows/applications.db");
        match catalog.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
        let db = super::open(&catalog, false)?;
        super::schema(&db)?;
        let mut query=db.prepare("SELECT a.id,a.prefix,a.executable,a.status,p.legacy FROM applications a JOIN prefixes p ON p.id=a.prefix WHERE (a.executable=?1 OR a.id=?2) AND a.status NOT IN ('retired','removed') ORDER BY a.prefix,a.id LIMIT 129")?;
        let path = r.path.to_str().ok_or("path encoding")?;
        let mut rows = query.query(rusqlite::params![path, r.app])?;
        let mut leases = vec![];
        let mut prefixes = std::collections::BTreeSet::new();
        let mut count = 0;
        while let Some(row) = rows.next()? {
            count += 1;
            let id: String = row.get(0)?;
            let prefix: String = row.get(1)?;
            let exe: String = row.get(2)?;
            let status: String = row.get(3)?;
            let legacy: i64 = row.get(4)?;
            let valid_id = |s: &str| {
                s.len() == 36
                    && s.bytes().enumerate().all(|(i, b)| {
                        if [8, 13, 18, 23].contains(&i) {
                            b == b'-'
                        } else {
                            b.is_ascii_hexdigit()
                        }
                    })
            };
            if count > 128 || legacy != 0 || !valid_id(&id) || !valid_id(&prefix) {
                return Err("cannot verify legacy environment scope; file kept".into());
            }
            if exe == path
                && !(status == "installer-finished" && r.kind == "installer"
                    || portable && r.kind == "portable")
            {
                return Err("registered application; not a verified inactive installer or confirmed portable executable".into());
            }
            if matches!(status.as_str(), "running" | "installing") {
                return Err("catalog operation still active".into());
            }
            let locks = sub(&self.root, ".locks", false)?;
            let mut keys = vec![id.clone(), format!("{id}.launch")];
            if prefixes.insert(prefix.clone()) {
                keys.push(format!("env-{prefix}"))
            }
            for key in keys {
                let f = openat(
                    &locks,
                    key.as_ref(),
                    libc::O_CREAT | libc::O_RDWR | libc::O_NONBLOCK,
                )?;
                if stamp(&f)?.mode & 0o077 != 0 {
                    return Err("unsafe operation lock".into());
                }
                lock(&f)?;
                leases.push(f);
            }
            let systemctl = option_env!("MOSAIC_WINDOWS_SYSTEMCTL")
                .ok_or("scope check unavailable; file kept")?;
            if !Path::new(systemctl).is_absolute() {
                return Err("untrusted scope checker".into());
            }
            let o = std::process::Command::new(systemctl)
                .env("SYSTEMD_BUS_TIMEOUT", "5s")
                .args(["--user", "is-active", &format!("mosaic-windows-{id}.scope")])
                .output()?;
            if !matches!(o.status.code(), Some(3 | 4))
                || !matches!(o.stdout.as_slice(), b"inactive\n" | b"unknown\n")
            {
                return Err("application scope active or unverified; file kept".into());
            }
        }
        Ok(leases)
    }
    fn eligible(r: &Row) -> bool {
        matches!(
            r.state.as_str(),
            "installed" | "unused" | "completed" | "cancelled" | "failed"
        )
    }
    fn describe(&self, id: &str, r: &Row) -> Value {
        let ok = self.verify(r).is_ok();
        let eligible = ok && Self::eligible(r) && !self.related_active(r);
        json!({"id":id,"approval":format!("{}:{}",id,r.revision),"name":r.path.file_name().and_then(|n|n.to_str()),"path":r.path,"origin":r.origin,"kind":r.kind,"scope":if self.managed(&r.path){"managed"}else{"external"},"relatedApp":r.app,"partGroup":r.parts,"size":r.stamp.len,"allocatedBytes":r.stamp.blocks.saturating_mul(512),"mtime":r.stamp.mt.0,"state":r.state,"identityMatches":ok,"eligible":eligible,"suggested":eligible&&self.managed(&r.path)&&((r.kind=="installer"&&r.state=="installed")||(r.kind=="temporary"&&r.state=="unused")),"portableWarning":matches!(r.kind.as_str(),"portable"|"unknown"),"trashAfterInstallDefault":false})
    }
}
fn encoded(p: &Path) -> String {
    let mut o = String::new();
    for &b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            o.push(b as char)
        } else {
            o.push_str(&format!("%{b:02X}"))
        }
    }
    o
}
fn date() -> R<String> {
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm = std::mem::MaybeUninit::uninit();
    let mut b = [0i8; 32];
    if unsafe { libc::localtime_r(&t, tm.as_mut_ptr()) }.is_null()
        || unsafe {
            libc::strftime(
                b.as_mut_ptr(),
                32,
                c"%Y-%m-%dT%H:%M:%S".as_ptr(),
                tm.as_ptr(),
            )
        } == 0
    {
        return Err("local time unavailable".into());
    }
    Ok(unsafe { CStr::from_ptr(b.as_ptr()) }.to_str()?.into())
}
#[derive(Debug)]
struct TrashUnavailable(String);
impl std::fmt::Display for TrashUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for TrashUnavailable {}
struct Trash {
    files: File,
    info: File,
    name: String,
}
impl Trash {
    fn prepare(data: &Path, r: &Row) -> R<Self> {
        let d = dir_at(data)?;
        let trash = sub(&d, "Trash", true)?;
        let files = sub(&trash, "files", true)?;
        let info = sub(&trash, "info", true)?;
        if files.metadata()?.dev() != r.stamp.dev {
            return Err("different filesystem: trash unavailable, original kept".into());
        }
        let name = format!("mosaic-{}", uuid()?);
        let p = fdpath(&info).join(format!("{name}.trashinfo"));
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(p)?;
        writeln!(
            f,
            "[Trash Info]\nPath={}\nDeletionDate={}",
            encoded(&r.path),
            date()?
        )?;
        f.sync_all()?;
        info.sync_all()?;
        Ok(Self { files, info, name })
    }
    fn discard(&self) {
        let _ = fs::remove_file(fdpath(&self.info).join(format!("{}.trashinfo", self.name)));
    }
}
fn remove(s: &Store, r: &Row, permanent: bool, portable: bool) -> R<Value> {
    remove_checked(s, r, permanent, portable, || Ok(()))
}
fn remove_checked(
    s: &Store,
    r: &Row,
    permanent: bool,
    portable: bool,
    before_move: impl FnOnce() -> R<()>,
) -> R<Value> {
    if !Store::eligible(r) {
        return Err("active, cancellation pending, or already finished; file kept".into());
    }
    if matches!(r.kind.as_str(), "portable" | "unknown") && !portable {
        return Err("portable program requires separate portable confirmation".into());
    }
    let (d, f) = s.verify(r)?;
    lock(&f)?;
    let _active_locks = s.operation_locks(r, portable)?;
    let original = fdpath(&d).join(r.path.file_name().ok_or("missing name")?);
    let stage = format!(".mosaic-transfer-{}", uuid()?);
    let stage_dir = fdpath(&d).join(&stage);
    fs::DirBuilder::new().mode(0o700).create(&stage_dir)?;
    let hold = sub(&d, &stage, false)?;
    let held = fdpath(&hold).join("entry");
    let t = if permanent {
        None
    } else {
        match Trash::prepare(&s.data, r) {
            Ok(t) => Some(t),
            Err(e) => {
                let _ = fs::remove_dir(&stage_dir);
                return Err(Box::new(TrashUnavailable(format!(
                    "Trash unavailable: {e}; original kept"
                ))));
            }
        }
    };
    let recovery = fdpath(&hold).join("recovery.json");
    let mut rec = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&recovery)?;
    serde_json::to_writer(
        &mut rec,
        &json!({"version":1,"originalPath":r.path,"originalStamp":r.stamp,"stagedName":"entry","trashName":t.as_ref().map(|t|&t.name)}),
    )?;
    rec.sync_all()?;
    hold.sync_all()?;
    d.sync_all()?;
    let moved = (|| -> R<()> {
        s.verify(r)?;
        before_move()?;
        noreplace(&original, &held)?;
        let mut now = stamp(&openat(
            &hold,
            "entry".as_ref(),
            libc::O_RDONLY | libc::O_NONBLOCK,
        )?)?;
        now.ct = r.stamp.ct; // rename itself changes ctime
        if now != r.stamp {
            return Err("source exchanged during removal".into());
        }
        // Revalidate containing path after the move, before committing.
        let dm = dir_at(r.path.parent().ok_or("missing parent")?)?.metadata()?;
        if (dm.dev(), dm.ino()) != r.folder {
            return Err("parent changed".into());
        }
        if let Some(tr) = &t {
            noreplace(&held, &fdpath(&tr.files).join(&tr.name))?;
        } else {
            fs::remove_file(&held)?;
        }
        Ok(())
    })();
    if let Err(e) = moved {
        if let Some(tr) = &t {
            tr.discard()
        }
        if held.symlink_metadata().is_ok() && noreplace(&held, &original).is_err() {
            return Err(format!(
                "{e}; preserved original in {}/entry",
                r.path.parent().unwrap().join(stage).display()
            )
            .into());
        }
        let _ = fs::remove_file(&recovery);
        let _ = fs::remove_dir(&stage_dir);
        return Err(e);
    }
    let _ = fs::remove_file(&recovery);
    let _ = fs::remove_dir(&stage_dir);
    Ok(
        json!({"ok":true,"outcome":if permanent{"deleted"}else{"trashed"},"trashedBytes":if permanent{0}else{r.stamp.len},"unlinkedBytes":if permanent{r.stamp.len}else{0},"freedBytes":if permanent{Value::Null}else{json!(0)}}),
    )
}
fn valid(v: &str, max: usize) -> bool {
    v.len() <= max && !v.chars().any(|c| c.is_control())
}
pub fn run(args: &[String]) -> R<Value> {
    let (verb, rest) = args.split_first().ok_or("missing downloads command")?;
    let mut s = Store::open()?;
    let args: Vec<&str> = rest.iter().map(String::as_str).collect();
    match (verb.as_str(), args.as_slice()) {
        ("record", [p, kind, state, origin, parts, app]) => {
            if !matches!(
                *kind,
                "installer" | "portable" | "temporary" | "part" | "unknown"
            ) || !matches!(
                *state,
                "active" | "installed" | "unused" | "completed" | "failed" | "cancelled"
            ) || ![(*p, 4096), (*origin, 512), (*parts, 128), (*app, 128)]
                .iter()
                .all(|(a, n)| valid(a, *n))
                || origin.contains(['?', '#', '@'])
            {
                return Err("invalid registration; use a source label without credentials".into());
            }
            let p = Path::new(p);
            let (d, f) = s.source(p)?;
            let st = stamp(&f)?;
            let dm = d.metadata()?;
            if *kind == "installer"
                && super::classifier::inspect_pinned(p, &f)
                    .ok()
                    .is_none_or(|v| v["kind"] != "installer")
            {
                return Err(
                    "installer classification not confirmed; record as portable or unknown".into(),
                );
            }
            if *state == "active" {
                if let Some((id, r)) = s.ledger.rows.iter_mut().find(|(_, r)| {
                    r.path == p
                        && r.stamp == st
                        && r.folder == (dm.dev(), dm.ino())
                        && Store::eligible(r)
                }) {
                    let id = id.clone();
                    let token = uuid()?;
                    r.state = "active".into();
                    r.kind = (*kind).into();
                    r.revision = uuid()?;
                    r.producer_token = Some(token.clone());
                    s.save()?;
                    return Ok(json!({"id":id,"producerToken":token}));
                }
            }
            if s.ledger.rows.len() >= LIMIT
                || s.ledger
                    .rows
                    .values()
                    .any(|r| r.path == p && !matches!(r.state.as_str(), "trashed" | "deleted"))
            {
                return Err("record limit or path already tracked; review original record".into());
            }
            let id = uuid()?;
            let token = if *state == "active" {
                Some(uuid()?)
            } else {
                None
            };
            s.ledger.rows.insert(
                id.clone(),
                Row {
                    revision: uuid()?,
                    producer_token: token.clone(),
                    path: p.into(),
                    kind: (*kind).into(),
                    state: (*state).into(),
                    origin: (*origin).into(),
                    parts: (*parts).into(),
                    app: (*app).into(),
                    stamp: st,
                    folder: (dm.dev(), dm.ino()),
                },
            );
            s.save()?;
            Ok(json!({"id":id,"producerToken":token}))
        }
        ("list", [q, order]) if q.len() <= 256 && matches!(*order, "name" | "date" | "size") => {
            let q = q.to_lowercase();
            let mut rows: Vec<_> = s
                .ledger
                .rows
                .iter()
                .map(|(i, r)| s.describe(i, r))
                .filter(|r| {
                    [
                        "name",
                        "path",
                        "origin",
                        "kind",
                        "relatedApp",
                        "partGroup",
                        "state",
                    ]
                    .iter()
                    .any(|k| r[*k].as_str().unwrap_or("").to_lowercase().contains(&q))
                })
                .collect();
            rows.sort_by(|a, b| {
                match *order {
                    "size" => b["size"].as_u64().cmp(&a["size"].as_u64()),
                    "date" => b["mtime"].as_i64().cmp(&a["mtime"].as_i64()),
                    _ => a["name"].as_str().cmp(&b["name"].as_str()),
                }
                .then(a["id"].as_str().cmp(&b["id"].as_str()))
            });
            Ok(json!(rows))
        }
        ("folder", [id]) => {
            let r = s.ledger.rows.get(*id).ok_or("unknown download")?;
            s.verify(r)?;
            Ok(json!({"uri":format!("file://{}",encoded(r.path.parent().unwrap()))}))
        }
        ("cancel", [id]) => {
            let r = s.ledger.rows.get_mut(*id).ok_or("unknown download")?;
            if r.state != "active" {
                return Err("not active".into());
            }
            r.state = "cancel-requested".into();
            r.revision = uuid()?;
            s.save()?;
            Ok(json!({"requested":true,"cancelled":false,"fileRemoved":false}))
        }
        ("settle", [id, token, next]) => {
            let r = s.ledger.rows.get(*id).ok_or("unknown download")?;
            if r.producer_token.as_deref() != Some(*token)
                || !matches!(r.state.as_str(), "active" | "cancel-requested")
                || !matches!(
                    *next,
                    "completed"
                        | "failed"
                        | "cancelled"
                        | "installed"
                        | "unused"
                        | "needs-verification"
                )
            {
                return Err("invalid producer state transition".into());
            }
            // Cooperative writer must close its file before acknowledging completion.
            let (_d, f) = s.source(&r.path)?;
            lock(&f)?;
            let st = stamp(&f)?;
            let dm = _d.metadata()?;
            if (dm.dev(), dm.ino()) != r.folder || (st.dev, st.ino) != (r.stamp.dev, r.stamp.ino) {
                return Err("download replaced".into());
            }
            if *next == "installed"
                && (r.kind != "installer"
                    || super::classifier::inspect_pinned(&r.path, &f)
                        .ok()
                        .is_none_or(|v| v["kind"] != "installer"))
            {
                return Err("installer classification changed; still protected".into());
            }
            let r = s.ledger.rows.get_mut(*id).unwrap();
            r.stamp = st;
            r.producer_token = None;
            r.revision = uuid()?;
            r.state = (*next).into();
            s.save()?;
            Ok(json!({"state":next,"fileRemoved":false}))
        }
        ("preview", ids) if !ids.is_empty() && ids.len() <= 128 => {
            let rows = ids
                .iter()
                .map(|id| {
                    s.ledger
                        .rows
                        .get(*id)
                        .map(|r| s.describe(id, r))
                        .ok_or("unknown download")
                })
                .collect::<Result<Vec<_>, _>>()?;
            let bytes = rows
                .iter()
                .filter(|v| v["eligible"] == true)
                .filter_map(|v| v["size"].as_u64())
                .map(u128::from)
                .sum::<u128>();
            Ok(json!({"rows":rows,"freedByTrash":0,"eligibleLogicalBytes":bytes.to_string()}))
        }
        ("hide" | "trash" | "permanent", [confirmation, ids @ ..])
            if !ids.is_empty() && ids.len() <= 128 =>
        {
            let per = verb == "permanent";
            if ids.iter().collect::<std::collections::BTreeSet<_>>().len() != ids.len() {
                return Err("duplicate selection".into());
            }
            let portable = matches!(
                *confirmation,
                "--confirm-portable" | "--confirm-permanent-portable"
            );
            if !(per
                && matches!(
                    *confirmation,
                    "--confirm-permanent" | "--confirm-permanent-portable"
                )
                || !per && matches!(*confirmation, "--confirm" | "--confirm-portable"))
            {
                return Err("separate confirmation required".into());
            }
            let mut results = vec![];
            for approved in ids {
                let (id, revision) = approved.split_once(':').unwrap_or((approved, ""));
                let res = (|| -> R<Value> {
                    let r = s.ledger.rows.get(id).ok_or("unknown download")?;
                    if revision != r.revision {
                        return Err("selection changed or preview missing".into());
                    }
                    if verb == "hide" {
                        if matches!(r.state.as_str(), "active" | "cancel-requested") {
                            return Err("active; cannot hide".into());
                        }
                        s.ledger.rows.remove(id);
                        s.save()?;
                        return Ok(json!({"ok":true,"outcome":"hidden","fileRemoved":false}));
                    }
                    let v = remove(&s, r, per, portable)?;
                    s.ledger.rows.get_mut(id).unwrap().state =
                        v["outcome"].as_str().unwrap().into();
                    if let Err(e) = s.save() {
                        return Ok(
                            json!({"ok":false,"outcome":v,"warning":format!("file action committed; history not saved: {e}")}),
                        );
                    }
                    Ok(v)
                })();
                let mut v = res.unwrap_or_else(|e| json!({"ok":false,"reason":e.to_string(),"canOfferPermanent":e.is::<TrashUnavailable>()}));
                v["id"] = json!(id);
                results.push(v)
            }
            Ok(json!({"results":results,"freedBytes":if per{Value::Null}else{json!(0)}}))
        }
        _ => Err("invalid downloads arguments".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_atomic_editor_save_keeps_both_files() -> R<()> {
        let temp = env::temp_dir().join(format!("mosaic-download-edit-{}", uuid()?));
        let path = temp.join("Downloads");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&path)?;
        let p = path.join("tool.exe");
        let old = path.join("previous.exe");
        let edited = path.join("save.tmp");
        fs::write(&p, b"first version")?;
        fs::write(&edited, b"other version")?;
        let root = dir_at(&temp)?;
        let lockfile = root.try_clone()?;
        let s = Store {
            home: temp.clone(),
            data: temp.clone(),
            root,
            _lock: lockfile,
            ledger: Ledger {
                version: 1,
                rows: BTreeMap::new(),
            },
        };
        let (d, f) = s.source(&p)?;
        let md = d.metadata()?;
        let r = Row {
            path: p.clone(),
            kind: "temporary".into(),
            state: "unused".into(),
            origin: "synthetic".into(),
            parts: "".into(),
            app: "".into(),
            stamp: stamp(&f)?,
            revision: uuid()?,
            producer_token: None,
            folder: (md.dev(), md.ino()),
        };
        let result = remove_checked(&s, &r, true, false, || {
            fs::rename(&p, &old)?;
            fs::rename(&edited, &p)?;
            Ok(())
        });
        assert!(result.unwrap_err().to_string().contains("exchanged"));
        assert_eq!(fs::read(&old)?, b"first version");
        assert_eq!(fs::read(&p)?, b"other version");
        assert_eq!(path.read_dir()?.count(), 2);
        fs::remove_dir_all(temp)?;
        Ok(())
    }
}
