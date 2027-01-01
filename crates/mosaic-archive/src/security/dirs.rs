use super::*;
use rustix::fs::{
    AtFlags, Mode, OFlags, RenameFlags, fstatvfs, mkdirat, open, openat, renameat_with, unlinkat,
};
use std::ffi::OsStr;
const DIR: OFlags = OFlags::DIRECTORY
    .union(OFlags::RDONLY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
pub(super) struct Dir(pub File);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Child {
    pub id: (u64, u64),
    pub directory: bool,
    pub mtime: i64,
    pub mtime_nsec: i64,
    pub size: u64,
}
impl Dir {
    pub fn host(path: &Path) -> io::Result<Self> {
        use std::path::Component;
        let absolute = std::path::absolute(path)?;
        let top = Self(File::from(open("/", DIR, Mode::empty())?));
        let mut current = top;
        for c in absolute.components() {
            match c {
                Component::RootDir => (),
                Component::Normal(n) => current = current.sub(n)?,
                _ => {
                    return Err(invalid(
                        "destination must have canonical directory components",
                    ));
                }
            }
        }
        Ok(current)
    }
    pub fn from_private(path: &Path) -> io::Result<Self> {
        Ok(Self(File::from(open(path, DIR, Mode::empty())?)))
    }
    pub fn proc_path(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.0.as_raw_fd()))
    }
    pub fn dup(&self) -> io::Result<Self> {
        Ok(Self(self.0.try_clone()?))
    }
    pub fn available(&self) -> io::Result<u64> {
        let s = fstatvfs(&self.0)?;
        Ok(s.f_bavail.saturating_mul(s.f_frsize))
    }
    pub fn sub(&self, n: impl AsRef<OsStr>) -> io::Result<Self> {
        Ok(Self(File::from(openat(
            &self.0,
            n.as_ref(),
            DIR,
            Mode::empty(),
        )?)))
    }
    pub fn mkdir(&self, n: impl AsRef<OsStr>) -> io::Result<Self> {
        let n = n.as_ref();
        match mkdirat(&self.0, n, Mode::from_bits_truncate(0o700)) {
            Ok(()) => (),
            Err(rustix::io::Errno::EXIST) => (),
            Err(e) => return Err(e.into()),
        };
        self.sub(n)
    }
    pub fn new_dir(&self, n: &OsStr) -> io::Result<()> {
        mkdirat(&self.0, n, Mode::from_bits_truncate(0o700))?;
        Ok(())
    }
    pub fn drop_dir(&self, n: &OsStr) -> io::Result<()> {
        unlinkat(&self.0, n, AtFlags::REMOVEDIR)?;
        Ok(())
    }
    pub fn descend(&self, p: &Path, mk: bool) -> io::Result<Self> {
        let mut cur = self.dup()?;
        for c in p.iter() {
            cur = if mk { cur.mkdir(c)? } else { cur.sub(c)? };
        }
        Ok(cur)
    }
    pub fn new_file(&self, n: &OsStr) -> io::Result<File> {
        Ok(File::from(openat(
            &self.0,
            n,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_bits_truncate(0o600),
        )?))
    }
    pub fn child(&self, n: impl AsRef<OsStr>) -> io::Result<Option<Child>> {
        let f = match openat(
            &self.0,
            n.as_ref(),
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => File::from(fd),
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let m = f.metadata()?;
        if !m.is_dir() && !m.is_file() {
            return Err(invalid("destination link or special file refused"));
        }
        Ok(Some(Child {
            id: (m.dev(), m.ino()),
            directory: m.is_dir(),
            mtime: m.mtime(),
            mtime_nsec: m.mtime_nsec(),
            size: m.len(),
        }))
    }
    pub fn put(
        &self,
        src: impl AsRef<OsStr>,
        to: &Self,
        dst: impl AsRef<OsStr>,
        swap: bool,
    ) -> io::Result<()> {
        let flag = if swap {
            RenameFlags::EXCHANGE
        } else {
            RenameFlags::NOREPLACE
        };
        renameat_with(&self.0, src.as_ref(), &to.0, dst.as_ref(), flag)?;
        Ok(())
    }
}
