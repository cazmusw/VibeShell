//! XDG mutations never unlink/overwrite a visible path after a stale read. Keep
//! exact old objects (including declarative symlinks) in a private directory.
//! Rename NOREPLACE and EXCHANGE are Linux atomic namespace operations, not CAS;
//! on mismatched capture preserve both objects, never overwrite a later writer.
use super::{invalid, small_file};
use rustix::fs::{CWD, Mode, OFlags, RenameFlags, open, readlinkat, renameat_with};
use std::{
    fs,
    io::{self, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
pub(super) const MASK: &str = "[Desktop Entry]\nHidden=true\nX-Mosaic-OriginalSaved=true\n";
fn fdpath(f: &fs::File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", f.as_raw_fd()))
}
fn conflict() -> io::Error {
    io::Error::other(
        "Autostart changed concurrently; refresh. Any displaced entry is preserved in .mosaic-originals",
    )
}
fn rename(from: &Path, to: &Path, flags: RenameFlags) -> io::Result<()> {
    renameat_with(CWD, from, CWD, to, flags)?;
    Ok(())
}
fn stamp(m: &fs::Metadata) -> (u64, u64, u32, u32, u32, u64, i64, i64) {
    (
        m.dev(),
        m.ino(),
        m.mode(),
        m.uid(),
        m.gid(),
        m.size(),
        m.mtime(),
        m.mtime_nsec(),
    )
}
pub(super) struct Snapshot {
    _held: fs::File,
    identity: fs::Metadata,
    link: Option<PathBuf>,
    pub(super) text: String,
}
impl Snapshot {
    pub(super) fn read(path: &Path, base: &Path) -> io::Result<Self> {
        let held = fs::File::from(open(
            path,
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let identity = held.metadata()?;
        let link = if identity.is_symlink() {
            let target = readlinkat(&held, "", Vec::new())?;
            Some(PathBuf::from(std::ffi::OsStr::from_bytes(
                target.to_bytes(),
            )))
        } else if identity.is_file() {
            None
        } else {
            return Err(invalid("Not a desktop file"));
        };
        let content_path = link
            .as_ref()
            .map(|p| base.join(p))
            .unwrap_or_else(|| fdpath(&held));
        let text = small_file(&content_path)?;
        if stamp(&held.metadata()?) != stamp(&identity) {
            return Err(conflict());
        }
        Ok(Self {
            _held: held,
            identity,
            link,
            text,
        })
    }
    pub(super) fn is_link(&self) -> bool {
        self.link.is_some()
    }
    pub(super) fn mode(&self) -> u32 {
        self.identity.mode() & 0o777
    }
    fn same(&self, path: &Path, base: &Path) -> bool {
        Self::read(path, base).is_ok_and(|other| {
            stamp(&other.identity) == stamp(&self.identity)
                && other.link == self.link
                && other.text == self.text
        })
    }
}
struct Transaction {
    _directory: fs::File,
    _private: fs::File,
    dir: PathBuf,
    private: PathBuf,
}
impl Transaction {
    fn open(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let directory = fs::File::from(open(
            dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        directory.try_lock().map_err(io::Error::from)?;
        let dir = fdpath(&directory);
        let p = dir.join(".mosaic-originals");
        match fs::DirBuilder::new().mode(0o700).create(&p) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        };
        let private = fs::File::from(open(
            &p,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let meta = private.metadata()?;
        if meta.uid() != rustix::process::getuid().as_raw() || meta.mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Autostart recovery directory is not private",
            ));
        }
        let path = fdpath(&private);
        Ok(Self {
            _directory: directory,
            _private: private,
            dir,
            private: path,
        })
    }
    fn unique(&self) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        self.private.join(format!(
            ".entry-{}-{now}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ))
    }
    fn stage(&self, text: &str, mode: u32) -> io::Result<(PathBuf, Snapshot)> {
        let path = self.unique();
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)?;
        let result = (|| {
            f.write_all(text.as_bytes())?;
            f.set_permissions(fs::Permissions::from_mode(mode))?;
            f.sync_all()?;
            Snapshot::read(&path, &self.dir)
        })();
        match result {
            Ok(s) => Ok((path, s)),
            Err(e) => {
                let _ = fs::remove_file(&path);
                Err(e)
            }
        }
    }
    fn discard_exact(&self, path: &Path, expected: &Snapshot) -> io::Result<()> {
        if !expected.same(path, &self.dir) {
            return Err(conflict());
        }
        fs::remove_file(path)
    }
    // Recover a captured object without overwriting a possible newer visible entry.
    fn restore_captured(&self, captured: &Path, target: &Path) -> io::Result<()> {
        rename(captured, target, RenameFlags::NOREPLACE)
    }
    // Recover from a capture made by EXCHANGE if another editor won the race.
    // Move the visible object to a second unique location first. If it is not our
    // exact staged replacement restore it, and keep the first capture for recovery.
    fn rollback_exchange(
        &self,
        target: &Path,
        captured: &Path,
        staged: &Snapshot,
    ) -> io::Result<()> {
        let next = self.unique();
        rename(target, &next, RenameFlags::NOREPLACE)?;
        if !staged.same(&next, &self.dir) {
            let _ = self.restore_captured(&next, target);
            return Err(conflict());
        }
        if self.restore_captured(captured, target).is_err() {
            return Err(conflict());
        }
        // The staged object can itself be the saved user original during restore.
        // Never delete it, even on a failed transaction; move it back into its slot.
        rename(&next, captured, RenameFlags::NOREPLACE)
    }
    fn exchange(
        &self,
        target: &Path,
        staged_path: &Path,
        expected: &Snapshot,
        staged: &Snapshot,
        before: impl FnOnce(),
    ) -> io::Result<()> {
        if !expected.same(target, &self.dir) || !staged.same(staged_path, &self.dir) {
            return Err(conflict());
        }
        before();
        rename(target, staged_path, RenameFlags::EXCHANGE)?;
        if !expected.same(staged_path, &self.dir) {
            let _ = self.rollback_exchange(target, staged_path, staged);
            return Err(conflict());
        }
        if !staged.same(target, &self.dir) {
            return Err(conflict());
        }
        Ok(())
    }
}
pub(super) fn original_text(dir: &Path, id: &str) -> io::Result<String> {
    // Read-only: do not create or alter any directory simply to enumerate entries.
    let private = dir.join(".mosaic-originals");
    let m = fs::symlink_metadata(&private)?;
    if !m.is_dir() || m.uid() != rustix::process::getuid().as_raw() || m.mode() & 0o077 != 0 {
        return Err(invalid("Invalid autostart recovery directory"));
    }
    Ok(Snapshot::read(&private.join(id), dir)?.text)
}
pub(super) fn mask(
    dir: &Path,
    id: &str,
    expected: &Snapshot,
    before: impl FnOnce(),
) -> io::Result<()> {
    let tx = Transaction::open(dir)?;
    let target = tx.dir.join(id);
    let saved = tx.private.join(id);
    let staged = match Snapshot::read(&saved, &tx.dir) {
        Ok(found) if !found.is_link() && found.text == MASK => found,
        Err(e)
            if e.kind() == io::ErrorKind::NotFound
                && fs::symlink_metadata(&saved)
                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound) =>
        {
            let (tmp, staged) = tx.stage(MASK, 0o600)?;
            if let Err(e) = rename(&tmp, &saved, RenameFlags::NOREPLACE) {
                let _ = tx.discard_exact(&tmp, &staged);
                return Err(e);
            }
            staged
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "A prior autostart original exists; it was not overwritten",
            ));
        }
    };
    tx.exchange(&target, &saved, expected, &staged, before)
}
pub(super) fn restore(
    dir: &Path,
    id: &str,
    expected: &Snapshot,
    before: impl FnOnce(),
) -> io::Result<()> {
    let tx = Transaction::open(dir)?;
    let target = tx.dir.join(id);
    let saved = tx.private.join(id);
    if expected.is_link() || expected.text != MASK {
        return Err(conflict());
    }
    let original = Snapshot::read(&saved, &tx.dir)?;
    if !original.is_link() && original.text == MASK {
        return Err(invalid("Saved original is missing"));
    }
    tx.exchange(&target, &saved, expected, &original, before)?;
    tx.discard_exact(&saved, expected)
}
pub(super) fn remove_mask(
    dir: &Path,
    id: &str,
    expected: &Snapshot,
    before: impl FnOnce(),
) -> io::Result<()> {
    let tx = Transaction::open(dir)?;
    let target = tx.dir.join(id);
    let captured = tx.unique();
    if !expected.same(&target, &tx.dir) {
        return Err(conflict());
    }
    before();
    rename(&target, &captured, RenameFlags::NOREPLACE)?;
    if !expected.same(&captured, &tx.dir) {
        let _ = tx.restore_captured(&captured, &target);
        return Err(conflict());
    }
    tx.discard_exact(&captured, expected)
}
pub(super) fn replace(
    dir: &Path,
    id: &str,
    expected: &Snapshot,
    text: &str,
    before: impl FnOnce(),
) -> io::Result<()> {
    let tx = Transaction::open(dir)?;
    let target = tx.dir.join(id);
    let (stage, staged) = tx.stage(text, expected.mode())?;
    tx.exchange(&target, &stage, expected, &staged, before)?;
    tx.discard_exact(&stage, expected)
}
pub(super) fn create(dir: &Path, id: &str, text: &str, before: impl FnOnce()) -> io::Result<()> {
    let tx = Transaction::open(dir)?;
    let target = tx.dir.join(id);
    let (stage, staged) = tx.stage(text, 0o600)?;
    before();
    let result = rename(&stage, &target, RenameFlags::NOREPLACE);
    if result.is_err() {
        let _ = tx.discard_exact(&stage, &staged);
    }
    result
}
