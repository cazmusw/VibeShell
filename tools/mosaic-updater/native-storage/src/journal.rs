//! Private receipts survive replacement. Never use a receipt as permission:
//! callers revalidate hashes, project identity and the exact reverse edit.
use super::{
    err, open_directory,
    project_files::{lock, next_name, openat},
    read_regular, DIR, JSON_LIMIT,
};
use sha2::{Digest, Sha256};
use std::ffi::CString;
use std::fs::{File, Permissions};
use std::io::{self, Error, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path};
#[derive(Clone, Copy)]
pub enum Area {
    Drafts,
    Backups,
}
#[derive(Clone, Copy)]
pub enum Slot {
    Current,
    Pending,
}
pub struct Journal {
    dir: File,
    key: String,
}
fn private(f: &File) -> io::Result<()> {
    let m = f.metadata()?;
    if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(err(libc::EPERM));
    }
    Ok(())
}
impl Journal {
    pub fn open(root: &Path, state: &Path, area: Area, create: bool) -> io::Result<Self> {
        let project = File::from(open_directory(root)?);
        let identity = project.metadata()?;
        if !state.is_absolute()
            || state.starts_with(root)
            || state.starts_with("/etc/nixos")
            || unsafe { libc::geteuid() } == 0
        {
            return Err(err(libc::EPERM));
        }
        let suffix = match area {
            Area::Drafts => "drafts",
            Area::Backups => "project-backups",
        };
        let path = state.join("mosaic-applications").join(suffix);
        let mut dir = File::from(open_directory(Path::new("/"))?);
        for c in path.components().skip(1) {
            let Component::Normal(name) = c else {
                return Err(err(libc::EINVAL));
            };
            let name = CString::new(name.as_bytes()).map_err(|_| err(libc::EINVAL))?;
            let meta = dir.metadata()?;
            if (meta.dev(), meta.ino()) == (identity.dev(), identity.ino()) {
                return Err(err(libc::EPERM));
            }
            dir = match openat(&dir, &name, DIR | libc::O_RDONLY) {
                Ok(f) => f,
                Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
                    if unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) } != 0
                        && Error::last_os_error().kind() != io::ErrorKind::AlreadyExists
                    {
                        return Err(Error::last_os_error());
                    }
                    openat(&dir, &name, DIR | libc::O_RDONLY)?
                }
                Err(e) => return Err(e),
            };
        }
        private(&dir)?;
        lock(&dir)?;
        let key = Sha256::digest(root.as_os_str().as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(Self { dir, key })
    }
    pub fn key(&self) -> &str {
        &self.key
    }
    fn name(&self, s: Slot) -> CString {
        CString::new(format!(
            "{}{}",
            self.key,
            match s {
                Slot::Current => ".json",
                Slot::Pending => ".pending.json",
            }
        ))
        .unwrap()
    }
    pub fn read(&self, s: Slot) -> io::Result<Option<Vec<u8>>> {
        let f = match openat(&self.dir, &self.name(s), libc::O_RDONLY | libc::O_NONBLOCK) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        private(&f)?;
        let m = f.metadata()?;
        if !m.is_file() || m.nlink() != 1 || m.len() > JSON_LIMIT {
            return Err(err(libc::EINVAL));
        }
        let mut data = vec![0; m.len() as usize + 1];
        let n = read_regular(f.as_fd(), &mut data, JSON_LIMIT)?;
        data.truncate(n);
        Ok(Some(data))
    }
    pub fn write(&self, s: Slot, data: &[u8]) -> io::Result<()> {
        if data.len() as u64 > JSON_LIMIT {
            return Err(err(libc::EFBIG));
        }
        self.read(s)?;
        let n = next_name()?;
        let mut f = openat(&self.dir, &n, libc::O_CREAT | libc::O_EXCL | libc::O_RDWR)?;
        let prep = (|| {
            f.set_permissions(Permissions::from_mode(0o600))?;
            f.write_all(data)?;
            f.sync_all()?;
            let mut check = vec![0; data.len() + 1];
            let n = read_regular(f.as_fd(), &mut check, JSON_LIMIT)?;
            if n != data.len() || &check[..n] != data {
                return Err(err(libc::EIO));
            }
            Ok(())
        })();
        if let Err(e) = prep {
            unsafe { libc::unlinkat(self.dir.as_raw_fd(), n.as_ptr(), 0) };
            return Err(e);
        }
        if unsafe {
            libc::renameat(
                self.dir.as_raw_fd(),
                n.as_ptr(),
                self.dir.as_raw_fd(),
                self.name(s).as_ptr(),
            )
        } != 0
        {
            let e = Error::last_os_error();
            unsafe { libc::unlinkat(self.dir.as_raw_fd(), n.as_ptr(), 0) };
            return Err(e);
        }
        self.dir.sync_all()
    }
    pub fn promote(&self) -> io::Result<()> {
        self.read(Slot::Current)?;
        self.read(Slot::Pending)?.ok_or_else(|| err(libc::ENOENT))?;
        if unsafe {
            libc::renameat(
                self.dir.as_raw_fd(),
                self.name(Slot::Pending).as_ptr(),
                self.dir.as_raw_fd(),
                self.name(Slot::Current).as_ptr(),
            )
        } != 0
        {
            return Err(Error::last_os_error());
        }
        self.dir.sync_all()
    }
    pub fn clear(&self, s: Slot) -> io::Result<()> {
        if self.read(s)?.is_some() {
            if unsafe { libc::unlinkat(self.dir.as_raw_fd(), self.name(s).as_ptr(), 0) } != 0 {
                return Err(Error::last_os_error());
            }
            self.dir.sync_all()?
        }
        Ok(())
    }
}
