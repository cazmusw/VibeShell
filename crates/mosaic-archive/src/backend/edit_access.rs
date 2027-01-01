//! Effective write permission and guarded publication for an existing archive.
use super::jobs::{Stamp, stamp};
use rustix::fs::{Access, AtFlags, CWD, RenameFlags, accessat, renameat_with, unlinkat};
use std::{
    fs, io,
    os::unix::{fs::MetadataExt, io::AsRawFd},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

fn parent_of(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}
fn changed() -> io::Error {
    io::Error::other("Archive or destination changed before publication")
}
fn permissions(path: &Path) -> io::Result<()> {
    let input = fs::symlink_metadata(path)?;
    let parent = parent_of(path);
    let directory = fs::metadata(parent)?;
    let uid = rustix::process::geteuid().as_raw();
    if !input.is_file()
        || input.mode() & 0o222 == 0
        || !directory.is_dir()
        || directory.mode() & 0o222 == 0
        || directory.mode() & 0o111 == 0
        || (directory.mode() & 0o1000 != 0
            && uid != 0
            && uid != input.uid()
            && uid != directory.uid())
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Archive or containing directory is read-only",
        ));
    }
    accessat(CWD, path, Access::WRITE_OK, AtFlags::EACCESS)?;
    accessat(
        CWD,
        parent,
        Access::READ_OK | Access::WRITE_OK | Access::EXEC_OK,
        AtFlags::EACCESS,
    )?;
    Ok(())
}
/// A snapshot for UI availability. Mutation independently checks the live source.
pub fn writable_existing_archive(path: &Path) -> bool {
    permissions(path).is_ok()
}
fn file_key(m: &fs::Metadata) -> (u64, u64, u64, u32, u32, u32, u64, i64, i64) {
    // rename changes ctime; retain identity, full mode/owner, link count, size and mtime.
    (
        m.dev(),
        m.ino(),
        m.len(),
        m.mode(),
        m.uid(),
        m.gid(),
        m.nlink(),
        m.mtime(),
        m.mtime_nsec(),
    )
}

pub(super) struct Existing {
    parent: fs::File,
    pub stamp: Stamp,
    original: fs::Metadata,
}
impl Existing {
    pub fn inspect(path: &Path) -> io::Result<Self> {
        permissions(path)?;
        let parent = fs::File::open(parent_of(path))?;
        let current = Self {
            parent,
            stamp: stamp(path)?,
            original: fs::symlink_metadata(path)?,
        };
        current.check(path)?;
        Ok(current)
    }
    fn check(&self, path: &Path) -> io::Result<()> {
        let held = self.parent.metadata()?;
        let now = fs::metadata(parent_of(path))?;
        if (held.dev(), held.ino()) != (now.dev(), now.ino())
            || stamp(path)? != self.stamp
            || file_key(&fs::symlink_metadata(path)?) != file_key(&self.original)
        {
            return Err(changed());
        }
        permissions(path)
    }
    pub fn publish(&self, path: &Path, stage: NamedTempFile) -> io::Result<()> {
        self.check(path)?;
        self.exchange_staged(path, stage)
    }
    fn exchange_staged(&self, path: &Path, stage: NamedTempFile) -> io::Result<()> {
        let target = path.file_name().ok_or_else(changed)?;
        let stage_name = stage.path().file_name().ok_or_else(changed)?.to_owned();
        let at = PathBuf::from(format!("/proc/self/fd/{}", self.parent.as_raw_fd()));
        let temp_at = at.join(&stage_name);
        let target_at = at.join(target);
        let new_key = file_key(&stage.as_file().metadata()?);
        if file_key(&fs::symlink_metadata(&temp_at)?) != new_key {
            return Err(changed());
        }
        // Unlike blind rename-over, EXCHANGE keeps the actual object replaced. If
        // the filesystem cannot do this, leave the original intact rather than fall back.
        let exchange = || {
            renameat_with(
                &self.parent,
                &stage_name,
                &self.parent,
                target,
                RenameFlags::EXCHANGE,
            )
            .map_err(io::Error::from)
        };
        let (_file, mut temporary) = stage.into_parts();
        exchange()?;
        // The temporary name now holds the displaced entry, possibly not the one inspected.
        temporary.disable_cleanup(true);
        let result = (|| {
            if file_key(&fs::symlink_metadata(&temp_at)?) != file_key(&self.original) {
                return Err(changed());
            }
            permissions(&temp_at)?;
            self.parent.sync_all()?;
            if file_key(&fs::symlink_metadata(&target_at)?) != new_key {
                return Err(changed());
            }
            Ok(())
        })();
        if let Err(failure) = result {
            if fs::symlink_metadata(&target_at).is_ok_and(|m| file_key(&m) == new_key)
                && exchange().is_ok()
            {
                // Only discard the stage we own, never a later writer's payload.
                if fs::symlink_metadata(&temp_at).is_ok_and(|m| file_key(&m) == new_key) {
                    unlinkat(&self.parent, &stage_name, AtFlags::empty())?;
                }
                return Err(failure);
            }
            return Err(io::Error::other(format!(
                "Archive changed during publication; displaced file retained at {}",
                temporary.display()
            )));
        }
        unlinkat(&self.parent, &stage_name, AtFlags::empty())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::unix::fs::PermissionsExt};

    fn stage(parent: &Path) -> NamedTempFile {
        let mut stage = NamedTempFile::new_in(parent).unwrap();
        stage.write_all(b"verified new content").unwrap();
        stage
    }
    #[test]
    fn verified_exchange_or_permission_change_preserves_exact_source() {
        let home = tempfile::tempdir().unwrap();
        let target = home.path().join("document.zip");
        fs::write(&target, b"old content").unwrap();
        let link = home.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(!writable_existing_archive(&link));
        assert!(writable_existing_archive(&target));
        let inspected = Existing::inspect(&target).unwrap();
        let old_ino = fs::metadata(&target).unwrap().ino();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o444)).unwrap();
        assert!(inspected.publish(&target, stage(home.path())).is_err());
        assert_eq!(fs::metadata(&target).unwrap().ino(), old_ino);
        assert_eq!(fs::read(&target).unwrap(), b"old content");
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
        Existing::inspect(&target)
            .unwrap()
            .publish(&target, stage(home.path()))
            .unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"verified new content");
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 2);
    }
    #[test]
    fn a_replacement_between_precheck_and_exchange_is_returned_unchanged() {
        let home = tempfile::tempdir().unwrap();
        let target = home.path().join("document.zip");
        fs::write(&target, b"original").unwrap();
        let original = Existing::inspect(&target).unwrap();
        let new = stage(home.path());
        original.check(&target).unwrap();
        let latest = home.path().join("save");
        fs::write(&latest, b"saved elsewhere").unwrap();
        let latest_key = file_key(&fs::metadata(&latest).unwrap());
        fs::rename(latest, &target).unwrap();
        assert!(original.exchange_staged(&target, new).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"saved elsewhere");
        assert_eq!(file_key(&fs::metadata(&target).unwrap()), latest_key);
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 1);
    }
}
