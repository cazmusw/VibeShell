//! Descriptor-based unprivileged project access. Only the single manifest
//! name can be changed. Validation of the proposed manifest belongs to the
//! domain model. No build, external command, activation or service call here.
use super::{
    err, open_directory, read_regular, regular, stage_manifest, stamp, Stamp, DIR, JSON_LIMIT,
};
use std::ffi::{CStr, CString};
use std::fs::{File, Metadata};
use std::io::{self, Error, Read};
use std::os::fd::{AsFd, AsRawFd, FromRawFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
const MANIFEST: &CStr = c"package-sources.json";
type Id = (u64, u64);
fn ident(m: &Metadata) -> Id {
    (m.dev(), m.ino())
}
pub(super) fn openat(dir: &File, name: &CStr, flags: i32) -> io::Result<File> {
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            0o600 as libc::mode_t,
        )
    };
    if fd < 0 {
        Err(Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}
fn dirs(root: &Path) -> io::Result<(File, File)> {
    let p = File::from(open_directory(root)?);
    let s = openat(&p, c"settings", DIR | libc::O_RDONLY)?;
    Ok((p, s))
}
fn read(f: &File) -> io::Result<(Metadata, Vec<u8>)> {
    let m = regular(f, JSON_LIMIT)?;
    let mut data = vec![0; m.len() as usize + 1];
    let n = read_regular(f.as_fd(), &mut data, JSON_LIMIT)?;
    if n as u64 != m.len() || stamp(&f.metadata()?) != stamp(&m) {
        return Err(err(libc::ESTALE));
    }
    data.truncate(n);
    Ok((m, data))
}
fn open_file(dir: &File, name: &CStr) -> io::Result<File> {
    openat(dir, name, libc::O_RDONLY | libc::O_NONBLOCK)
}
pub struct Revision {
    root: Id,
    settings: Id,
    signature: Stamp,
    bytes: Vec<u8>,
}
impl Revision {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}
pub fn read_manifest_revision(root: &Path) -> io::Result<Revision> {
    let (p, s) = dirs(root)?;
    let (m, bytes) = read(&open_file(&s, MANIFEST)?)?;
    Ok(Revision {
        root: ident(&p.metadata()?),
        settings: ident(&s.metadata()?),
        signature: stamp(&m),
        bytes,
    })
}
pub fn read_manifest(root: &Path) -> io::Result<Vec<u8>> {
    Ok(read_manifest_revision(root)?.bytes)
}
pub fn read_lock(root: &Path) -> io::Result<Vec<u8>> {
    let p = File::from(open_directory(root)?);
    Ok(read(&open_file(&p, c"flake.lock")?)?.1)
}
pub(super) fn lock(f: &File) -> io::Result<()> {
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}
fn forbid_installed(root: &Path, p: &File, s: &File, installed: &Path) -> io::Result<()> {
    if root.starts_with(installed) {
        return Err(err(libc::EPERM));
    }
    match installed.canonicalize() {
        Ok(path) if root.starts_with(&path) => return Err(err(libc::EPERM)),
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    for (path, fd) in [(installed.to_owned(), p), (installed.join("settings"), s)] {
        match std::fs::metadata(path) {
            Ok(m) if ident(&m) == ident(&fd.metadata()?) => return Err(err(libc::EPERM)),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}
fn verify_dirs(root: &Path, r: &Revision) -> io::Result<()> {
    let (p, s) = dirs(root)?;
    if ident(&p.metadata()?) != r.root || ident(&s.metadata()?) != r.settings {
        return Err(err(libc::ESTALE));
    }
    forbid_installed(root, &p, &s, Path::new("/etc/nixos"))
}
fn exchange(dir: &File, a: &CStr, b: &CStr) -> io::Result<()> {
    if unsafe {
        libc::renameat2(
            dir.as_raw_fd(),
            a.as_ptr(),
            dir.as_raw_fd(),
            b.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    } != 0
    {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}
fn same_at(dir: &File, name: &CStr, id: Id, expected: &[u8]) -> io::Result<()> {
    let (m, data) = read(&open_file(dir, name)?)?;
    if ident(&m) != id || m.nlink() != 1 || data != expected {
        return Err(err(libc::ESTALE));
    }
    Ok(())
}
fn unlink_at(dir: &File, name: &CStr) -> io::Result<()> {
    if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) } != 0 {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}
pub(super) fn next_name() -> io::Result<CString> {
    use std::fmt::Write;
    let mut r = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut r)?;
    let mut n = ".mosaic-save-".to_owned();
    for b in r {
        write!(n, "{b:02x}").unwrap();
    }
    Ok(CString::new(n).unwrap())
}
/// Optimistic compare-and-exchange against the exact *read* revision. A
/// concurrent editor must re-read, field-merge and obtain a fresh revision.
pub fn save_manifest(root: &Path, expected: &Revision, content: &[u8]) -> io::Result<()> {
    save_inner(root, expected, content, || {})
}
fn save_inner(
    root: &Path,
    expected: &Revision,
    content: &[u8],
    before_exchange: impl FnOnce(),
) -> io::Result<()> {
    if content.len() as u64 > JSON_LIMIT {
        return Err(err(libc::EFBIG));
    }
    if unsafe { libc::geteuid() } == 0 {
        return Err(err(libc::EPERM));
    }
    let (p, s) = dirs(root)?;
    lock(&p)?;
    lock(&s)?;
    verify_dirs(root, expected)?;
    let old = open_file(&s, MANIFEST)?;
    let (m, data) = read(&old)?;
    if ident(&p.metadata()?) != expected.root
        || ident(&s.metadata()?) != expected.settings
        || stamp(&m) != expected.signature
        || data != expected.bytes
    {
        return Err(err(libc::ESTALE));
    }
    if m.nlink() != 1 || m.uid() != unsafe { libc::geteuid() } {
        return Err(err(libc::EPERM));
    }
    if content == data {
        return Ok(());
    }
    let n = next_name()?;
    let staged = openat(&s, &n, libc::O_CREAT | libc::O_EXCL | libc::O_RDWR)?;
    let sid = ident(&staged.metadata()?);
    let stage = (|| {
        stage_manifest(old.as_fd(), staged.as_fd(), content)?;
        let (cur, v) = read(&open_file(&s, MANIFEST)?)?;
        if stamp(&cur) != expected.signature || v != data {
            return Err(err(libc::ESTALE));
        }
        same_at(&s, &n, sid, content)?;
        verify_dirs(root, expected)?;
        before_exchange();
        exchange(&s, &n, MANIFEST)
    })();
    if let Err(e) = stage {
        if open_file(&s, &n)
            .and_then(|f| f.metadata())
            .is_ok_and(|st| ident(&st) == sid)
        {
            unlink_at(&s, &n)?;
        }
        return Err(e);
    }
    // Exchange modifies ctime. Verify all metadata unaffected by rename,
    // including ACLs and binary xattrs, and compare the entire displaced file.
    let check = (|| {
        verify_dirs(root, expected)?;
        same_at(&s, MANIFEST, sid, content)?;
        let displaced = open_file(&s, &n)?;
        let (d, raw) = read(&displaced)?;
        if ident(&d) != ident(&m)
            || d.mode() != m.mode()
            || d.uid() != m.uid()
            || d.gid() != m.gid()
            || d.nlink() != 1
            || d.mtime() != m.mtime()
            || d.mtime_nsec() != m.mtime_nsec()
            || raw != data
        {
            return Err(err(libc::ESTALE));
        }
        super::stage::verify_attributes(&displaced, &staged)
    })();
    if let Err(e) = check {
        if same_at(&s, MANIFEST, sid, content).is_ok()
            && exchange(&s, &n, MANIFEST).is_ok()
            && same_at(&s, &n, sid, content).is_ok()
        {
            unlink_at(&s, &n)?;
            s.sync_all()?;
            return Err(e);
        }
        return Err(Error::other(format!(
            "Cannot verify exchange; inspect both versions in settings ({})",
            n.to_string_lossy()
        )));
    }
    // Persist the exchange before retiring the displaced inode.
    s.sync_all()?;
    same_at(&s, &n, ident(&m), &data)?;
    unlink_at(&s, &n)?;
    s.sync_all()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn writer_race_restores_outside_inode() {
        let t = tempfile::tempdir().unwrap();
        let s = t.path().join("settings");
        std::fs::create_dir(&s).unwrap();
        let file = s.join("package-sources.json");
        std::fs::write(&file, b"old").unwrap();
        let r = read_manifest_revision(t.path()).unwrap();
        let ret = save_inner(t.path(), &r, b"mine", || {
            std::fs::write(s.join("theirs"), b"external").unwrap();
            std::fs::rename(s.join("theirs"), &file).unwrap();
        });
        assert_eq!(ret.unwrap_err().raw_os_error(), Some(libc::ESTALE));
        assert_eq!(std::fs::read(&file).unwrap(), b"external");
        assert_eq!(std::fs::read_dir(s).unwrap().count(), 1);
    }
    #[test]
    fn installed_alias_blocked() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("settings")).unwrap();
        let alias = t.path().join("installed");
        std::os::unix::fs::symlink(t.path(), &alias).unwrap();
        let (p, s) = dirs(t.path()).unwrap();
        assert_eq!(
            forbid_installed(t.path(), &p, &s, &alias)
                .unwrap_err()
                .raw_os_error(),
            Some(libc::EPERM)
        );
    }
}
