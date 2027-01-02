//! The legacy events.jsonl format is an audit display, not permission to run or restore anything.
use mosaic_updater_core::project::{digest_bytes, receipt_object};
use mosaic_updater_storage::open_directory;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Error, ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
use std::path::{Component, Path};
const STAGES: &[&str] = &[
    "prepared",
    "checked",
    "built",
    "cancelled",
    "check-failed",
    "build-failed",
    "changed",
    "activation-blocked",
    "recovery-blocked",
];
const WINDOW: u64 = 65_536;
fn deny() -> Error {
    Error::from_raw_os_error(libc::EPERM)
}
fn private(f: &File) -> io::Result<()> {
    let m = f.metadata()?;
    if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(deny());
    }
    Ok(())
}
fn openat(dir: &File, name: &CStr, flags: i32) -> io::Result<File> {
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            0o600,
        )
    };
    if fd < 0 {
        Err(Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}
fn event_file(root: &Path, state: &Path, write: bool) -> io::Result<File> {
    if unsafe { libc::geteuid() } == 0
        || !root.is_absolute()
        || !state.is_absolute()
        || state.starts_with(root)
        || state.starts_with("/etc/nixos")
    {
        return Err(deny());
    }
    let project = File::from(open_directory(root)?).metadata()?;
    let suffix = state
        .join("mosaic-updater")
        .join("transactions")
        .join(digest_bytes(root.as_os_str().as_bytes()));
    let mut dir = File::from(open_directory(Path::new("/"))?);
    for c in suffix.components().skip(1) {
        let Component::Normal(name) = c else {
            return Err(deny());
        };
        let m = dir.metadata()?;
        if (m.dev(), m.ino()) == (project.dev(), project.ino()) {
            return Err(deny());
        }
        let n = CString::new(name.as_bytes()).map_err(|_| deny())?;
        let flags = libc::O_DIRECTORY | libc::O_RDONLY;
        dir = match openat(&dir, &n, flags) {
            Ok(f) => f,
            Err(e) if write && e.kind() == ErrorKind::NotFound => {
                if unsafe { libc::mkdirat(dir.as_raw_fd(), n.as_ptr(), 0o700) } != 0
                    && Error::last_os_error().kind() != ErrorKind::AlreadyExists
                {
                    return Err(Error::last_os_error());
                }
                openat(&dir, &n, flags)?
            }
            Err(e) => return Err(e),
        };
    }
    private(&dir)?;
    let m = dir.metadata()?;
    if (m.dev(), m.ino()) == (project.dev(), project.ino()) {
        return Err(deny());
    }
    let flags = if write {
        libc::O_WRONLY | libc::O_APPEND | libc::O_CREAT
    } else {
        libc::O_RDONLY
    };
    let f = openat(&dir, c"events.jsonl", flags)?;
    private(&f)?;
    let m = f.metadata()?;
    if !m.is_file() || m.nlink() != 1 {
        return Err(deny());
    }
    Ok(f)
}
fn hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn timestamp(s: &str) -> bool {
    s.len() == 25
        && s.ends_with("+00:00")
        && s.bytes().take(19).enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            10 => b == b'T',
            13 | 16 => b == b':',
            _ => b.is_ascii_digit(),
        })
}
fn valid(r: &Value) -> bool {
    r.as_object().is_some_and(|o| o.len() == 3)
        && r["time"].as_str().is_some_and(timestamp)
        && r["stage"].as_str().is_some_and(|s| STAGES.contains(&s))
        && r["plan_id"].as_str().is_some_and(hash)
}
pub(super) fn read(root: &Path, state: &Path) -> Result<Vec<Value>, String> {
    let mut f = match event_file(root, state, false) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(_) => return Err("Cannot read the private project history".into()),
    };
    let n = f.metadata().map_err(|_| "History unavailable")?.len();
    let start = n.saturating_sub(WINDOW);
    f.seek(SeekFrom::Start(start))
        .map_err(|_| "History seek failed")?;
    let mut bytes = Vec::new();
    f.take(WINDOW)
        .read_to_end(&mut bytes)
        .map_err(|_| "History read failed")?;
    let mut rows = VecDeque::with_capacity(200);
    for line in bytes.split(|&b| b == b'\n').skip(usize::from(start > 0)) {
        if line.len() > 512 {
            continue;
        }
        if let Ok(v) = receipt_object(line) {
            if valid(&v) {
                if rows.len() == 200 {
                    rows.pop_front();
                }
                rows.push_back(v)
            }
        }
    }
    Ok(rows.into_iter().rev().collect())
}
pub(super) fn append(root: &Path, state: &Path, id: &str, stage: &str) -> Result<(), String> {
    if !hash(id) || !STAGES.contains(&stage) {
        return Err("Invalid history record".into());
    }
    let now = gtk::glib::DateTime::now_utc()
        .and_then(|d| d.format("%Y-%m-%dT%H:%M:%S+00:00"))
        .map_err(|_| "Cannot read the clock")?;
    let r = json!({"time":now.as_str(),"stage":stage,"plan_id":id});
    if !valid(&r) {
        return Err("Invalid history record".into());
    }
    let row = format!("{r}\n");
    let mut f =
        event_file(root, state, true).map_err(|_| "Cannot open the private project history")?;
    if f.write(row.as_bytes())
        .map_err(|_| "History write failed")?
        != row.len()
    {
        return Err("Incomplete history record".into());
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_only_absence_then_closed_bounded_reverse_order() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("project");
        let state = t.path().join("state");
        std::fs::create_dir(&root).unwrap();
        assert!(read(&root, &state).unwrap().is_empty());
        assert!(!state.exists());
        let id = "a".repeat(64);
        append(&root, &state, &id, "checked").unwrap();
        assert!(append(&root, &state, &id, "details").is_err());
        let mut f = event_file(&root, &state, true).unwrap();
        for i in 0..203 {
            writeln!(f,"{}",json!({"time":"2026-01-01T00:00:00+00:00","stage":"checked","plan_id":format!("{i:064x}")})).unwrap()
        }
        writeln!(f,r#"{{"time":"2026-01-01T00:00:00+00:00","stage":"checked","plan_id":"{}","extra":"untrusted"}}"#,id).unwrap();
        drop(f);
        let rows = read(&root, &state).unwrap();
        assert_eq!(rows.len(), 200);
        assert_eq!(rows[0]["plan_id"], format!("{:064x}", 202));
        assert_eq!(rows[199]["plan_id"], format!("{:064x}", 3));
        assert!(append(&root, &root.join("bad"), &id, "built").is_err());
        assert!(!root.join("bad").exists());
    }
}
