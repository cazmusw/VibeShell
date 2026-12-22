use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Error {
    Link,
    Unsupported,
    Changed,
    System(Errno),
}

impl From<Errno> for Error {
    fn from(error: Errno) -> Self {
        Self::System(error)
    }
}

pub(super) struct Target {
    path: PathBuf,
    fd: OwnedFd,
}

impl Target {
    pub(super) fn open(path: PathBuf) -> Result<(Self, u32), Error> {
        let fd = open(
            &path,
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let stat = fstat(&fd)?;
        match FileType::from_raw_mode(stat.st_mode) {
            FileType::RegularFile | FileType::Directory => {
                Ok((Self { path, fd }, stat.st_mode & 0o7777))
            }
            FileType::Symlink => Err(Error::Link),
            _ => Err(Error::Unsupported),
        }
    }

    pub(super) fn mode(&self) -> Result<u32, Errno> {
        Ok(fstat(&self.fd)?.st_mode & 0o7777)
    }

    pub(super) fn apply(&self, baseline: u32, selected: u32) -> Result<u32, Error> {
        let stat = fstat(&self.fd)?;
        let at_path = match statat(CWD, &self.path, AtFlags::SYMLINK_NOFOLLOW) {
            Err(Errno::NOENT | Errno::NOTDIR) => return Err(Error::Changed),
            result => result?,
        };
        if (at_path.st_dev, at_path.st_ino) != (stat.st_dev, stat.st_ino) {
            return Err(Error::Changed);
        }

        let changed = (baseline ^ selected) & 0o777;
        let mode = Mode::from_raw_mode((stat.st_mode & !changed) | (selected & changed));
        // rustix's chmodat does not accept AT_EMPTY_PATH on Linux. The procfs
        // descriptor refers to the pinned inode even if the pathname changes.
        chmodat(
            CWD,
            format!("/proc/self/fd/{}", self.fd.as_raw_fd()),
            mode,
            AtFlags::empty(),
        )?;
        Ok(self.mode()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    #[test]
    fn applies_changed_bits_and_keeps_external_changes_and_special_permissions() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("folder");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o1750)).unwrap();
        let child = dir.join("child");
        fs::write(&child, b"unchanged").unwrap();
        fs::set_permissions(&child, fs::Permissions::from_mode(0o600)).unwrap();

        let (target, baseline) = Target::open(dir.clone()).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o1751)).unwrap();
        assert_eq!(target.apply(baseline, 0o550), Ok(0o1551));
        assert_eq!(
            fs::metadata(child).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn uses_the_open_inode_without_read_access_and_refuses_replacement_and_links() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("file");
        fs::write(&path, b"private").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        let (target, baseline) = Target::open(path.clone()).unwrap();
        assert_eq!(target.apply(baseline, 0o640), Ok(0o640));

        let renamed = temp.path().join("renamed");
        fs::rename(&path, &renamed).unwrap();
        symlink(&renamed, &path).unwrap();
        assert_eq!(target.apply(0o640, 0o777), Err(Error::Changed));
        assert!(matches!(Target::open(path), Err(Error::Link)));
        assert_eq!(
            fs::metadata(renamed).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}
