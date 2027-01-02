//! Conservative, nonexecuting v1 catalog migration. All discoveries remain
//! metadata until an explicit, current plan is approved.
use super::{backup, exact_dir, open, schema, uid, R};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CString, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::{
    ffi::OsStrExt,
    fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
};
use std::path::{Component, Path, PathBuf};
const CANDIDATES: usize = 512;
const SCAN_LIMIT: usize = 16384;
pub(crate) fn uuid() -> R<String> {
    let s = fs::read_to_string("/proc/sys/kernel/random/uuid")?
        .trim()
        .to_owned();
    if !valid_id(&s) {
        return Err("UUID generation failed".into());
    }
    Ok(s)
}
pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit() && !b.is_ascii_uppercase()
            }
        })
}
fn missing(err: &(dyn std::error::Error + 'static)) -> bool {
    err.downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::NotFound)
}
pub(crate) fn pathstr(path: &Path) -> R<&str> {
    path.to_str().ok_or_else(|| "non-UTF8 catalog path".into())
}
fn normalized(p: &Path) -> bool {
    p.is_absolute()
        && !p
            .as_os_str()
            .as_bytes()
            .split(|b| *b == b'/')
            .skip(1)
            .any(|s| s.is_empty() || s == b"." || s == b"..")
}
pub(crate) fn openat(dir: &File, name: &OsStr, flags: i32) -> R<File> {
    let name = CString::new(name.as_bytes())?;
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd == -1 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}
pub(crate) fn dir_at(path: &Path) -> R<File> {
    if !normalized(path) {
        return Err("absolute canonical path required".into());
    }
    let mut d = File::open("/")?;
    for c in path.components() {
        if let Component::Normal(s) = c {
            d = openat(&d, s, libc::O_DIRECTORY | libc::O_RDONLY)?
        }
    }
    if d.metadata()?.uid() != uid() {
        return Err("directory not owned by current user".into());
    }
    Ok(d)
}
pub(crate) fn fdpath(d: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", d.as_raw_fd()))
}
pub(crate) fn inode(f: &File) -> R<(u64, u64)> {
    let m = f.metadata()?;
    Ok((m.dev(), m.ino()))
}
pub(crate) fn mount(f: &File) -> R<u64> {
    fs::read_to_string(format!("/proc/self/fdinfo/{}", f.as_raw_fd()))?
        .lines()
        .find_map(|s| s.strip_prefix("mnt_id:"))
        .ok_or("mount ID unavailable")?
        .trim()
        .parse()
        .map_err(Into::into)
}
pub(crate) fn same_mount(root: &File, f: &File) -> R<()> {
    if root.metadata()?.dev() != f.metadata()?.dev() || mount(root)? != mount(f)? {
        return Err("mounted or bind-mounted path refused".into());
    }
    Ok(())
}
pub(crate) fn subdir(root: &File, rel: &Path) -> R<File> {
    let mut d = root.try_clone()?;
    for c in rel.components() {
        let Component::Normal(name) = c else {
            return Err("invalid relative directory".into());
        };
        d = openat(&d, name, libc::O_DIRECTORY | libc::O_RDONLY)?;
        same_mount(root, &d)?;
        if d.metadata()?.uid() != uid() {
            return Err("unowned profile directory".into());
        }
    }
    Ok(d)
}
pub(crate) fn child_file(root: &File, rel: &Path) -> R<File> {
    let parent = subdir(root, rel.parent().ok_or("source parent missing")?)?;
    let f = openat(
        &parent,
        rel.file_name().ok_or("source name missing")?,
        libc::O_RDONLY | libc::O_NONBLOCK,
    )?;
    same_mount(root, &f)?;
    stamp(&f)?;
    Ok(f)
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Stamp {
    dev: u64,
    ino: u64,
    len: u64,
    mt: (i64, i64),
    ct: (i64, i64),
    mode: u32,
}
pub(crate) fn stamp(f: &File) -> R<Stamp> {
    let m = f.metadata()?;
    if !m.is_file() || m.uid() != uid() || m.nlink() != 1 {
        return Err("unowned or nonunique regular file".into());
    }
    Ok(Stamp {
        dev: m.dev(),
        ino: m.ino(),
        len: m.len(),
        mt: (m.mtime(), m.mtime_nsec()),
        ct: (m.ctime(), m.ctime_nsec()),
        mode: m.mode(),
    })
}
fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}
pub(crate) fn digest(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}
pub(crate) fn sample(f: &File) -> R<(String, Stamp)> {
    let mut read = f.try_clone()?;
    let start = stamp(f)?;
    let mut bytes = Vec::new();
    read.seek(SeekFrom::Start(0))?;
    read.by_ref().take(65536).read_to_end(&mut bytes)?;
    if start.len > 65536 {
        read.seek(SeekFrom::Start(65536.max(start.len - 65536)))?;
        read.by_ref().take(65536).read_to_end(&mut bytes)?;
    }
    if stamp(f)? != start {
        return Err("changed executable".into());
    }
    let mtime = i128::from(start.mt.0) * 1_000_000_000 + i128::from(start.mt.1);
    Ok((
        format!(
            "{}:{}:{}:{}:{}",
            start.dev,
            start.ino,
            start.len,
            mtime,
            digest(&bytes)
        ),
        start,
    ))
}
pub(crate) fn read_bounded(f: &File, limit: u64) -> R<Vec<u8>> {
    let mut read = f.try_clone()?;
    let s = stamp(f)?;
    if s.len > limit {
        return Err("profile source too large".into());
    }
    let mut out = Vec::new();
    read.by_ref().take(limit + 1).read_to_end(&mut out)?;
    if out.len() as u64 != s.len || stamp(f)? != s {
        return Err("profile source changed during read".into());
    }
    Ok(out)
}
pub(crate) fn rename_new(old: &Path, new: &Path) -> R<()> {
    let old = CString::new(old.as_os_str().as_bytes())?;
    let new = CString::new(new.as_os_str().as_bytes())?;
    if unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            old.as_ptr(),
            libc::AT_FDCWD,
            new.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    } != 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}
pub(crate) fn private_child(d: &File, name: &str) -> R<File> {
    match fs::DirBuilder::new()
        .mode(0o700)
        .create(fdpath(d).join(name))
    {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    };
    let child = openat(d, OsStr::new(name), libc::O_DIRECTORY | libc::O_RDONLY)?;
    let m = child.metadata()?;
    if m.uid() != uid() || m.mode() & 0o077 != 0 {
        return Err("catalog directory is not private".into());
    }
    Ok(child)
}
fn init_catalog(data: &Path) -> R<Value> {
    let d = dir_at(data)?;
    let mosaic = match openat(&d, "mosaic".as_ref(), libc::O_DIRECTORY | libc::O_RDONLY) {
        Ok(x) => {
            if x.metadata()?.uid() != uid() {
                return Err("unowned mosaic directory".into());
            }
            x
        }
        Err(e) if missing(e.as_ref()) => private_child(&d, "mosaic")?,
        Err(e) => return Err(e),
    };
    let root = private_child(&mosaic, "windows")?;
    let actual = data.join("mosaic/windows");
    let file = actual.join("applications.db");
    match file.symlink_metadata() {
        Ok(_) => {
            let mut db = open(&file, false)?;
            let tx = db.transaction()?;
            schema(&tx)?;
            tx.commit()?;
            return Ok(json!({"initialized":false}));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let no_orphans = || -> R<()> {
        for suffix in ["-wal", "-shm", "-journal"] {
            match actual
                .join(format!("applications.db{suffix}"))
                .symlink_metadata()
            {
                Ok(_) => {
                    return Err("existing orphan SQLite sidecar; manual recovery required".into())
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    };
    no_orphans()?;
    for k in ["prefixes", "icons", "backups", "manifests"] {
        private_child(&root, k)?;
    }
    let tmp = actual.join(format!("pending-{}.sqlite", uuid()?));
    let out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)?;
    let db = open(&tmp, true)?;
    db.execute_batch("BEGIN IMMEDIATE;")?;
    // Schema definitions are the actual v1 definitions. Tables precede indexes.
    let sql = include_str!("schema-v1.sql");
    for def in sql
        .trim_end()
        .trim_end_matches(';')
        .split(";\n")
        .filter(|s| s.starts_with("CREATE TABLE "))
    {
        db.execute(def, [])?;
    }
    for def in sql
        .trim_end()
        .trim_end_matches(';')
        .split(";\n")
        .filter(|s| s.starts_with("CREATE INDEX "))
    {
        db.execute(def, [])?;
    }
    db.execute_batch("PRAGMA user_version=1; COMMIT;")?;
    schema(&db)?;
    let clean: String = db.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
    if clean != "ok" {
        return Err("new database failed integrity_check".into());
    }
    drop(db);
    out.sync_all()?;
    let anchor = dir_at(&actual)?;
    if inode(&root)? != inode(&anchor)? {
        return Err("catalog root replaced".into());
    }
    // Publish only if the previous catalog is absent, never overwrite a database.
    let dir = fdpath(&root);
    let to = dir.join("applications.db");
    let from = dir.join(tmp.file_name().ok_or("new catalog name")?);
    no_orphans()?;
    rename_new(&from, &to)?;
    root.sync_all()?;
    Ok(json!({"initialized":true}))
}
fn reg_unescape(s: &str) -> String {
    let mut chars = s.chars().peekable();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == '\\' && matches!(chars.peek(), Some('\\' | '"')) {
            out.push(chars.next().unwrap());
        } else {
            out.push(c)
        }
    }
    out
}
fn registry(bytes: &[u8]) -> R<Vec<BTreeMap<String, String>>> {
    let mut records = Vec::new();
    let mut current = None;
    let fields = [
        "DisplayName",
        "DisplayVersion",
        "Publisher",
        "DisplayIcon",
        "UninstallString",
        "EstimatedSize",
        "WindowsInstaller",
    ];
    for raw in bytes.split(|b| *b == b'\n') {
        if raw.len() > 65536 {
            continue;
        }
        let line = String::from_utf8_lossy(raw);
        let l = line.trim();
        if let Some(stripped) = l.strip_prefix('[') {
            if let Some(record) = current.take() {
                records.push(record);
            }
            if let Some((key, _)) = stripped.split_once(']') {
                let key = reg_unescape(key).to_ascii_lowercase();
                let parts: Vec<_> = key.split('\\').collect();
                for base in [
                    "software\\microsoft\\windows\\currentversion\\uninstall",
                    "software\\wow6432node\\microsoft\\windows\\currentversion\\uninstall",
                ] {
                    if let Some((pre, _)) = key.rsplit_once('\\') {
                        if pre == base && parts.last().is_some_and(|v| !v.is_empty()) {
                            current = Some(BTreeMap::new());
                            break;
                        }
                    }
                }
            }
        } else if let Some(record) = current.as_mut() {
            if let Some((key, value)) = l.split_once('=') {
                let key = key.trim_matches('"');
                if fields.contains(&key) {
                    if let Some(raw) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
                        record.insert(
                            key.to_owned(),
                            reg_unescape(raw).chars().take(8192).collect(),
                        );
                    } else if matches!(key, "EstimatedSize" | "WindowsInstaller") {
                        if let Some(d) = value
                            .strip_prefix("dword:")
                            .filter(|s| !s.is_empty() && s.len() <= 8)
                            .and_then(|s| u32::from_str_radix(s, 16).ok())
                        {
                            record.insert(key.to_owned(), d.to_string());
                        }
                    }
                }
            }
        }
        if records.len() > 8192 {
            return Err("registry count limit".into());
        }
    }
    if let Some(record) = current {
        records.push(record);
    }
    Ok(records)
}
pub(crate) fn local_rel(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim().trim_matches('"');
    let path = raw.replace('/', "\\");
    if !path
        .get(..3)
        .is_some_and(|s| s.eq_ignore_ascii_case("c:\\"))
    {
        return None;
    }
    let mut out = PathBuf::from("drive_c");
    for part in path[3..].split('\\') {
        if part.is_empty()
            || matches!(part, "." | "..")
            || part.ends_with('.')
            || part.ends_with(' ')
            || part
                .chars()
                .any(|c| c.is_control() || ":*?<>|\"".contains(c))
        {
            return None;
        }
        out.push(part);
    }
    Some(out)
}
fn is_app(rel: &Path) -> bool {
    let mut parts = rel.components();
    if parts.next() != Some(Component::Normal("drive_c".as_ref())) {
        return false;
    }
    let allowed = match parts
        .next()
        .and_then(|x| x.as_os_str().to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("program files" | "program files (x86)") => true,
        Some("users") => {
            parts.next().is_some()
                && parts.next().is_some_and(|c| {
                    c.as_os_str()
                        .to_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case("appdata"))
                })
        }
        _ => false,
    };
    let file = rel
        .file_name()
        .and_then(|x| x.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    allowed && file.ends_with(".exe") && !file.starts_with("unins") && !file.starts_with("uninst")
}
#[derive(Clone, Serialize, PartialEq, Eq)]
struct Entry {
    prefix: PathBuf,
    existing_prefix: Option<String>,
    executable: PathBuf,
    existing_app: Option<String>,
    signature: String,
    stamp: Stamp,
    name: String,
    version: String,
    publisher: String,
    icon: String,
    uninstall: String,
    size: Option<i64>,
    origin: PathBuf,
    origin_sha256: String,
    origin_stamp: Stamp,
}
struct Scan<'a> {
    db: &'a Connection,
    path: PathBuf,
    dir: File,
    prefix: Option<String>,
    list: BTreeMap<PathBuf, Entry>,
    seen: usize,
    remaining_bytes: u64,
}
impl Scan<'_> {
    fn entry(
        &mut self,
        rel: PathBuf,
        meta: &BTreeMap<String, String>,
        origin: &Path,
        origin_hash: &str,
        origin_stamp: &Stamp,
    ) -> R<()> {
        let file = rel
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let executable =
            file.ends_with(".exe") && !file.starts_with("unins") && !file.starts_with("uninst");
        if !executable
            || (origin
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
                && !is_app(&rel))
            || self.list.contains_key(&rel)
        {
            return Ok(());
        }
        let f = match child_file(&self.dir, &rel) {
            Ok(f) => f,
            Err(_) => return Ok(()),
        };
        let (sig, stamp) = sample(&f)?;
        let abs = self.path.join(&rel);
        let class = match super::classifier::inspect_pinned(&abs, &f) {
            Ok(c) => c,
            Err(_) => return Ok(()),
        };
        if class["kind"] != "choice" {
            return Ok(());
        }
        if stamp != self::stamp(&f)? {
            return Err("target changed during detection".into());
        }
        let p = pathstr(&abs)?;
        let mut stmt = self
            .db
            .prepare("SELECT id,prefix,status FROM applications WHERE executable=?1 ORDER BY id")?;
        let rows: Vec<(String, String, String)> = stmt
            .query_map([p], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        // Never pick the first match: a different environment or retired app
        // is not implicit authority for reassignment.
        if rows.len() > 1
            || rows.first().is_some_and(|(_, id, state)| {
                self.prefix.as_ref() != Some(id) || state == "retired"
            })
        {
            return Err("ambiguous or retired application identity; review the registered environment explicitly".into());
        }
        let get = |key: &str| meta.get(key).cloned().unwrap_or_default();
        let name = meta
            .get("DisplayName")
            .filter(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(|| rel.file_stem().unwrap_or_default().to_string_lossy().into());
        self.list.insert(
            rel,
            Entry {
                prefix: self.path.clone(),
                existing_prefix: self.prefix.clone(),
                executable: abs,
                existing_app: rows.first().map(|r| r.0.clone()),
                signature: sig,
                stamp,
                name,
                version: get("DisplayVersion"),
                publisher: get("Publisher"),
                icon: get("DisplayIcon"),
                uninstall: get("UninstallString"),
                size: get("EstimatedSize")
                    .parse::<u32>()
                    .ok()
                    .map(|n| i64::from(n) * 1024),
                origin: self.path.join(origin),
                origin_sha256: origin_hash.to_owned(),
                origin_stamp: origin_stamp.clone(),
            },
        );
        if self.list.len() > CANDIDATES {
            return Err("profile candidate limit".into());
        }
        Ok(())
    }
    fn registry(&mut self) -> R<()> {
        for name in ["system.reg", "user.reg"] {
            let path = Path::new(name);
            let src = match child_file(&self.dir, path) {
                Ok(f) => f,
                Err(e) if missing(e.as_ref()) => continue,
                Err(e) => return Err(e),
            };
            let original = stamp(&src)?;
            let raw = read_bounded(&src, (64 * 1024 * 1024).min(self.remaining_bytes))?;
            self.remaining_bytes -= raw.len() as u64;
            let source_hash = digest(&raw);
            if stamp(&src)? != original {
                return Err("registry changed".into());
            }
            for meta in registry(&raw)? {
                if meta.get("DisplayName").is_none_or(|s| s.is_empty()) {
                    continue;
                }
                if let Some(icon) = meta.get("DisplayIcon") {
                    let value = icon
                        .rsplit_once(',')
                        .filter(|(_, n)| n.parse::<i32>().is_ok())
                        .map(|(x, _)| x)
                        .unwrap_or(icon);
                    if let Some(rel) = local_rel(value) {
                        self.entry(rel, &meta, path, &source_hash, &original)?;
                    }
                }
            }
        }
        Ok(())
    }
    fn links(&mut self, path: &Path, depth: u32) -> R<()> {
        let dir = match subdir(&self.dir, path) {
            Ok(d) => d,
            Err(_) => return Ok(()),
        };
        if depth > 10 {
            return Err("shortcut directory too deep".into());
        }
        for entry in fs::read_dir(fdpath(&dir))? {
            self.seen += 1;
            if self.seen > SCAN_LIMIT {
                return Err("shortcut scan limit".into());
            }
            let entry = entry?;
            let rel = path.join(entry.file_name());
            let ft = entry.file_type()?;
            if ft.is_dir() {
                self.links(&rel, depth + 1)?
            } else if ft.is_file()
                && rel
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("lnk"))
            {
                let src = match child_file(&self.dir, &rel) {
                    Ok(f) => f,
                    Err(_) => continue,
                };
                let original = stamp(&src)?;
                let raw = read_bounded(&src, (1024 * 1024).min(self.remaining_bytes))?;
                self.remaining_bytes -= raw.len() as u64;
                let source_hash = digest(&raw);
                if stamp(&src)? != original {
                    return Err("shortcut changed".into());
                }
                if let Some(p) =
                    super::classifier::shortcut_target(&raw).and_then(|x| local_rel(&x))
                {
                    let meta = BTreeMap::from([(
                        "DisplayName".to_owned(),
                        rel.file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    )]);
                    self.entry(p, &meta, &rel, &source_hash, &original)?;
                }
            }
        }
        Ok(())
    }
    fn discover(&mut self) -> R<()> {
        self.registry()?;
        self.links(
            Path::new("drive_c/ProgramData/Microsoft/Windows/Start Menu/Programs"),
            0,
        )?;
        if let Ok(users) = subdir(&self.dir, Path::new("drive_c/users")) {
            for (i, u) in fs::read_dir(fdpath(&users))?.enumerate() {
                if i >= 128 {
                    return Err("user directory limit".into());
                }
                let u = u?;
                if u.file_type()?.is_dir() {
                    let p = Path::new("drive_c/users").join(u.file_name());
                    for d in [
                        "Desktop",
                        "AppData/Roaming/Microsoft/Windows/Start Menu/Programs",
                    ] {
                        self.links(&p.join(d), 0)?;
                    }
                }
            }
        }
        Ok(())
    }
}
#[derive(Serialize, PartialEq, Eq)]
struct Plan {
    entries: Vec<Entry>,
    prefixes: Vec<(PathBuf, Option<String>, (u64, u64))>,
}
pub(crate) fn check_prefix(data: &Path, path: &Path) -> R<File> {
    let bases = [
        "mosaic/windows/prefixes",
        "mosaic-shell/windows-wine",
        "mosaic-shell/windows-proton",
    ]
    .map(|p| data.join(p));
    if !bases.iter().any(|p| path.parent() == Some(p.as_path())) {
        return Err("unregistered or retired environment location".into());
    }
    dir_at(path)
}
fn plan(data: &Path, db: &Connection, id: Option<&str>) -> R<Plan> {
    let mut paths = BTreeSet::new();
    if let Some(id) = id {
        let path:String=db.query_row("SELECT p.path FROM prefixes p JOIN applications a ON a.prefix=p.id WHERE a.id=?1 AND a.status!='retired'",[id],|r|r.get(0))?;
        paths.insert(PathBuf::from(path));
    } else {
        for family in ["windows-wine", "windows-proton"] {
            let base = data.join("mosaic-shell").join(family);
            let dir = match dir_at(&base) {
                Ok(d) => d,
                Err(e) if missing(e.as_ref()) => continue,
                Err(e) => return Err(e),
            };
            for (n, item) in fs::read_dir(fdpath(&dir))?.enumerate() {
                if n >= SCAN_LIMIT {
                    return Err("legacy profile scan limit".into());
                }
                let item = item?;
                let name = item.file_name();
                let bytes = name.as_bytes();
                if item.file_type()?.is_dir()
                    && bytes.len() == 64
                    && bytes
                        .iter()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                {
                    paths.insert(base.join(name));
                }
            }
        }
    }
    let mut result = Plan {
        entries: vec![],
        prefixes: vec![],
    };
    if paths.len() > 128 {
        return Err("too many legacy profiles to review".into());
    }
    let mut budget = 128 * 1024 * 1024;
    let mut remaining_entries = 0;
    for path in paths {
        let dir = check_prefix(data, &path)?;
        let prefix: Option<String> = db
            .query_row(
                "SELECT id FROM prefixes WHERE path=?1",
                [pathstr(&path)?],
                |r| r.get(0),
            )
            .optional()?;
        if prefix.as_ref().is_some_and(|p| !valid_id(p)) {
            return Err("invalid registered environment ID".into());
        }
        result
            .prefixes
            .push((path.clone(), prefix.clone(), inode(&dir)?));
        let mut scan = Scan {
            db,
            path,
            dir,
            prefix,
            list: BTreeMap::new(),
            seen: remaining_entries,
            remaining_bytes: budget,
        };
        scan.discover()?;
        budget = scan.remaining_bytes;
        remaining_entries = scan.seen;
        result.entries.extend(scan.list.into_values());
        if result.entries.len() > CANDIDATES {
            return Err("migration candidate count exceeded".into());
        }
    }
    Ok(result)
}
pub fn run(data: &Path, cmd: &str, id: Option<&str>, approved: Option<&str>) -> R<Value> {
    if cmd == "--init-catalog" {
        return init_catalog(data);
    }
    let root = data.join("mosaic/windows");
    exact_dir(&root, true)?;
    let file = root.join("applications.db");
    let write = matches!(cmd, "--migrate" | "--rescan-id");
    let mut db = open(&file, write)?;
    let tx = db.transaction_with_behavior(if write {
        TransactionBehavior::Immediate
    } else {
        TransactionBehavior::Deferred
    })?;
    schema(&tx)?;
    let plan1 = plan(data, &tx, id)?;
    let database_id = super::check_file(&file)?;
    let action = if id.is_some() { "rescan" } else { "migration" };
    let approval = digest(&serde_json::to_vec(&(action, id, database_id, &plan1))?);
    if !write {
        return Ok(
            json!({"approval":approval,"entries":plan1.entries,"prefixes":plan1.prefixes,"action":"Import registered local application metadata, no file moves"}),
        );
    }
    if approved != Some(approval.as_str()) {
        return Err("migration preview changed; approve the new plan".into());
    }
    if plan1.entries.iter().all(|e| e.existing_app.is_some())
        && plan1.prefixes.iter().all(|(_, p, _)| p.is_some())
    {
        return Ok(
            json!({"added":0,"imported":plan1.entries.len(),"preserved":plan1.entries.len(),"backup":null}),
        );
    }
    let guards: Vec<_> = plan1
        .prefixes
        .iter()
        .filter_map(|(_, p, _)| p.as_ref())
        .map(|p| lock_environment(&root, p))
        .collect::<R<_>>()?;
    // While this IMMEDIATE transaction excludes competing writers, take a
    // consistent read-only snapshot of the pre-write database in a second connection.
    let other = open(&file, false)?;
    let snap = backup(&other, &root)?;
    drop(other);
    let plan2 = plan(data, &tx, id)?;
    if plan2 != plan1 || super::check_file(&file)? != database_id {
        return Err("profile changed before import; original unchanged".into());
    }
    for (p, _, expected) in &plan1.prefixes {
        if inode(&check_prefix(data, p)?)? != *expected {
            return Err("profile replaced".into());
        }
    }
    for en in &plan1.entries {
        let d = check_prefix(data, &en.prefix)?;
        let rel = en.executable.strip_prefix(&en.prefix)?;
        let src = en.origin.strip_prefix(&en.prefix)?;
        if sample(&child_file(&d, rel)?)? != (en.signature.clone(), en.stamp.clone())
            || stamp(&child_file(&d, src)?)? != en.origin_stamp
        {
            return Err("target or source replaced during import".into());
        }
    }
    let mut prefids = BTreeMap::new();
    for (p, known, _) in &plan1.prefixes {
        let path = pathstr(p)?;
        let ident = if let Some(id) = known {
            id.clone()
        } else {
            let id = uuid()?;
            tx.execute("INSERT INTO prefixes VALUES(?1,?2,1)", params![id, path])?;
            id
        };
        prefids.insert(p.clone(), ident);
    }
    let mut added = 0;
    for en in &plan1.entries {
        if en.existing_app.is_some() {
            continue;
        }
        let pref = prefids.get(&en.prefix).ok_or("missing selected profile")?;
        let id = uuid()?;
        tx.execute("INSERT INTO applications(id,prefix,executable,signature,name,version,publisher,icon,uninstall,size,installed,status,cwd) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,unixepoch(),'installed',?11)",
            params![id,pref,pathstr(&en.executable)?,en.signature,en.name,en.version,en.publisher,en.icon,en.uninstall,en.size,pathstr(en.executable.parent().ok_or("missing working directory")?)?])?;
        added += 1;
    }
    tx.commit()?;
    drop(guards);
    Ok(
        json!({"added":added,"imported":plan1.entries.len(),"backup":snap["backup"],"preserved":plan1.entries.len()-added}),
    )
}

#[derive(Clone, Serialize, PartialEq, Eq)]
struct Candidate {
    id: String,
    prefix: String,
    path: PathBuf,
    executable: PathBuf,
    signature: String,
    state: String,
}
#[derive(Serialize, PartialEq, Eq)]
pub(crate) struct IdentityPlan {
    path: PathBuf,
    signature: String,
    stamp: Stamp,
    classification: Value,
    candidates: Vec<Candidate>,
    choice: Option<String>,
    prefix_path: Option<PathBuf>,
    prefix_inode: Option<(u64, u64)>,
    reuse: Option<Candidate>,
    legacy_paths: Vec<PathBuf>,
}
pub(crate) fn external_source(path: &Path) -> R<File> {
    if !normalized(path) {
        return Err("select an absolute file path".into());
    }
    let parent = dir_at(path.parent().ok_or("source parent missing")?)?;
    let f = openat(
        &parent,
        path.file_name().ok_or("source file name missing")?,
        libc::O_NONBLOCK | libc::O_RDONLY,
    )?;
    stamp(&f)?;
    Ok(f)
}
pub(crate) fn identity_plan(
    data: &Path,
    db: &Connection,
    path: &Path,
    choice: Option<&str>,
) -> R<IdentityPlan> {
    let source = external_source(path)?;
    let (signature, original) = sample(&source)?;
    let classification = super::classifier::inspect_pinned(path, &source)?;
    if classification["kind"] == "unsupported" {
        return Err("unsupported image cannot be registered as a runnable application".into());
    }
    if stamp(&source)? != original {
        return Err("source changed".into());
    }
    let mut statement=db.prepare("SELECT a.id,a.prefix,p.path,a.executable,a.signature,a.status FROM applications a JOIN prefixes p ON a.prefix=p.id WHERE a.status!='retired' AND (a.executable=?1 OR a.signature=?2) ORDER BY a.id LIMIT 513")?;
    let raw: Vec<Candidate> = statement
        .query_map(params![pathstr(path)?, signature], |r| {
            Ok(Candidate {
                id: r.get(0)?,
                prefix: r.get(1)?,
                path: PathBuf::from(r.get::<_, String>(2)?),
                executable: PathBuf::from(r.get::<_, String>(3)?),
                signature: r.get(4)?,
                state: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    if raw.len() > 512 {
        return Err("too many candidate application identities".into());
    }
    let mut candidates = vec![];
    for candidate in raw {
        // A copy or hardlink at a second live location is a distinct application.
        if candidate.executable != path {
            match candidate.executable.symlink_metadata() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                _ => continue,
            }
        }
        if !valid_id(&candidate.id) || !valid_id(&candidate.prefix) {
            return Err("invalid app/environment UUID".into());
        }
        check_prefix(data, &candidate.path)?;
        candidates.push(candidate);
    }
    let mut relation = db.prepare("SELECT id,path FROM prefixes ORDER BY id LIMIT 4097")?;
    let rows: Vec<(String, String)> = relation
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    if rows.len() > 4096 {
        return Err("catalog environment limit".into());
    }
    let containing: Vec<_> = rows.iter().filter(|(_, p)| path.starts_with(p)).collect();
    if containing.is_empty()
        && [
            "mosaic/windows/prefixes",
            "mosaic-shell/windows-wine",
            "mosaic-shell/windows-proton",
        ]
        .iter()
        .any(|r| path.starts_with(data.join(r)))
    {
        return Err(
            "unregistered environment; preview migration before registering its program".into(),
        );
    }
    if containing.len() > 1 {
        return Err("overlapping environments; cannot choose implicitly".into());
    }
    if path.starts_with(data.join("mosaic/windows/backups")) {
        return Err("retired paths are not runnable environments".into());
    }
    // Legacy path derived exactly as old code does, to surface rather than silently duplicate.
    let key = digest(path.as_os_str().as_bytes());
    let mut legacy_paths = Vec::new();
    for family in ["windows-wine", "windows-proton"] {
        let p = data.join("mosaic-shell").join(family).join(&key);
        if p.symlink_metadata().is_ok() {
            check_prefix(data, &p)?;
            legacy_paths.push(p);
        }
    }
    let mut prefix_path = None;
    let mut prefix_inode = None;
    let mut reuse = None;
    if let Some(selected) = choice {
        if selected == "new" {
            if !containing.is_empty() {
                return Err(
                    "a file inside a registered environment must not be assigned to a new one"
                        .into(),
                );
            }
        } else {
            if !valid_id(selected) {
                return Err("invalid environment ID".into());
            }
            let raw = rows
                .iter()
                .find(|(id, _)| id == selected)
                .ok_or("selected environment unknown")?;
            if containing.first().is_some_and(|(id, _)| id != selected) {
                return Err("source belongs to a different registered environment".into());
            }
            let p = PathBuf::from(&raw.1);
            prefix_inode = Some(inode(&check_prefix(data, &p)?)?);
            prefix_path = Some(p);
            let mut matching = candidates.iter().filter(|c| c.prefix == selected);
            reuse = matching.next().cloned();
            if matching.next().is_some() {
                return Err("multiple matching applications in selected environment".into());
            }
        }
    }
    Ok(IdentityPlan {
        path: path.to_owned(),
        signature,
        stamp: original,
        classification,
        candidates,
        choice: choice.map(str::to_owned),
        prefix_path,
        prefix_inode,
        reuse,
        legacy_paths,
    })
}
pub(crate) fn lock_environment(root: &Path, prefix: &str) -> R<File> {
    if !valid_id(prefix) {
        return Err("invalid environment lock identity".into());
    }
    let dir = private_child(&dir_at(root)?, ".locks")?;
    let p = fdpath(&dir).join(format!("env-{prefix}"));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(p)?;
    let m = file.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.uid() != uid() || m.mode() & 0o077 != 0 {
        return Err("unsafe environment lock".into());
    }
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err("environment is busy".into());
    }
    Ok(file)
}
pub(crate) fn identity_run(
    data: &Path,
    path: &Path,
    choice: Option<&str>,
    approved: Option<&str>,
) -> R<Value> {
    let root = data.join("mosaic/windows");
    exact_dir(&root, true)?;
    let file = root.join("applications.db");
    let mut db = open(&file, approved.is_some())?;
    let tx = db.transaction_with_behavior(if approved.is_some() {
        TransactionBehavior::Immediate
    } else {
        TransactionBehavior::Deferred
    })?;
    schema(&tx)?;
    let plan = identity_plan(data, &tx, path, choice)?;
    let database_id = super::check_file(&file)?;
    let token = digest(&serde_json::to_vec(&("identity", database_id, &plan))?);
    let Some(approval) = approved else {
        return Ok(
            json!({"action":if choice.is_none(){"choose-environment"}else{"register"},"approval":choice.map(|_|token),
          "candidates":plan.candidates,"legacy_paths":plan.legacy_paths,"selected":plan.choice,"classification":plan.classification}),
        );
    };
    if choice.is_none() || approval != token {
        return Err("identity preview changed or no explicit choice".into());
    }
    let selected = choice.ok_or("choose existing or new environment")?;
    let _guard = if selected != "new" {
        Some(lock_environment(&root, selected)?)
    } else {
        None
    };
    let other = open(&file, false)?;
    let snap = backup(&other, &root)?;
    drop(other);
    let check = identity_plan(data, &tx, path, choice)?;
    if check != plan || super::check_file(&file)? != database_id {
        return Err("source or environment changed; review again".into());
    }
    let prefix = if selected == "new" {
        let prefid = uuid()?;
        let base = root.join("prefixes");
        exact_dir(&base, true)?;
        let dir = dir_at(&base)?;
        let p = base.join(&prefid);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(fdpath(&dir).join(&prefid))?;
        dir.sync_all()?;
        tx.execute(
            "INSERT INTO prefixes VALUES(?1,?2,0)",
            params![prefid, pathstr(&p)?],
        )?;
        prefid
    } else {
        selected.to_owned()
    };
    let ident = if let Some(row) = &plan.reuse {
        // Preserve the stable UUID and every other field, including runner and history.
        tx.execute(
            "UPDATE applications SET executable=?1,cwd=?2,signature=?3 WHERE id=?4 AND prefix=?5",
            params![
                pathstr(path)?,
                pathstr(path.parent().ok_or("source parent missing")?)?,
                plan.signature,
                row.id,
                prefix
            ],
        )?;
        row.id.clone()
    } else {
        let ident = uuid()?;
        tx.execute("INSERT INTO applications(id,prefix,executable,signature,name,cwd) VALUES(?1,?2,?3,?4,?5,?6)",
          params![ident,prefix,pathstr(path)?,plan.signature,path.file_stem().and_then(|s|s.to_str()).ok_or("invalid app name")?,pathstr(path.parent().ok_or("source parent missing")?)?])?;
        ident
    };
    tx.commit()?;
    Ok(json!({"id":ident,"prefix":prefix,"backup":snap["backup"],"reused":plan.reuse.is_some()}))
}
pub fn identity_command(args: &[String]) -> R<Value> {
    let cmd = args.first().ok_or("missing identity command")?;
    let write = cmd == "--identity";
    let mut it = args[1..].iter();
    let mut confirmed = false;
    let mut choice = None;
    let mut approved = None;
    let mut path = None;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--confirm" if !confirmed => confirmed = true,
            "--environment" if choice.is_none() => {
                choice = Some(it.next().ok_or("environment ID missing")?.as_str())
            }
            "--new-environment" if choice.is_none() => choice = Some("new"),
            "--approved-plan" if approved.is_none() => {
                approved = Some(it.next().ok_or("approval missing")?.as_str())
            }
            "--" => {
                path = Some(Path::new(it.next().ok_or("file path missing")?));
                if it.next().is_some() {
                    return Err("unexpected file arguments".into());
                }
                break;
            }
            _ => return Err("invalid identity command; no ambiguous options accepted".into()),
        }
    }
    if write != confirmed || write != approved.is_some() || write && choice.is_none() {
        return Err("explicit environment choice and confirmation required".into());
    }
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or("XDG data home unavailable")?;
    identity_run(&data, path.ok_or("file path required")?, choice, approved)
}

/// Publish a UUID-only desktop entry; a customized/symlinked pre-existing
/// file remains untouched. Not a shell launch, and no secret-bearing arguments.
pub fn shortcut(data: &Path, id: &str) -> R<Value> {
    use std::io::Write;
    if !valid_id(id) {
        return Err("invalid app ID".into());
    }
    let root = data.join("mosaic/windows");
    exact_dir(&root, true)?;
    let file = root.join("applications.db");
    let mut db = open(&file, false)?;
    let tx = db.transaction()?;
    schema(&tx)?;
    let name: String = tx.query_row(
        "SELECT name FROM applications WHERE id=?1 AND status!='retired'",
        [id],
        |r| r.get(0),
    )?;
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(240)
        .collect();
    let name = name.trim().replace('\\', "\\\\");
    let body=format!("[Desktop Entry]\nType=Application\nName={}\nExec=mosaic-umu-run --launch-id {id}\nIcon=application-x-executable\nTerminal=false\nCategories=Utility;\n",if name.is_empty(){"Windows"}else{&name});
    let datafd = dir_at(data)?;
    let apps = match openat(
        &datafd,
        "applications".as_ref(),
        libc::O_DIRECTORY | libc::O_RDONLY,
    ) {
        Ok(d) => d,
        Err(e) if missing(e.as_ref()) => private_child(&datafd, "applications")?,
        Err(e) => return Err(e),
    };
    let m = apps.metadata()?;
    if m.uid() != uid() || m.mode() & 0o022 != 0 {
        return Err("unexpected desktop-entry directory ownership or permissions".into());
    }
    let name = format!("mosaic-windows-{id}.desktop");
    let anchor = fdpath(&apps);
    let path = anchor.join(&name);
    match openat(&apps, name.as_ref(), libc::O_RDONLY | libc::O_NONBLOCK) {
        Ok(old) => {
            if read_bounded(&old, 16 * 1024)? != body.as_bytes() {
                return Err("existing desktop entry differs; preserved".into());
            }
        }
        Err(e) if missing(e.as_ref()) => {
            let tmp = anchor.join(format!("pending-{}.desktop", uuid()?));
            let mut f = OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&tmp)?;
            f.write_all(body.as_bytes())?;
            f.sync_all()?;
            // No clobber: another user operation could have created this entry.
            rename_new(&tmp, &path)?;
            apps.sync_all()?;
        }
        Err(e) => return Err(e),
    }
    let finaldir = data.join("applications");
    if inode(&dir_at(&finaldir)?)? != inode(&apps)? {
        return Err("desktop entry directory replaced".into());
    }
    tx.commit()?;
    Ok(json!({"path":finaldir.join(name)}))
}
