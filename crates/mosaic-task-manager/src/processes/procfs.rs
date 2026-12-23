use super::{Identity, Stat, parse_stat};
use rustix::{
    fd::OwnedFd,
    fs::{self as unix_fs, Mode, OFlags},
};
use std::{
    fs::File,
    io::{self, Read},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

pub(super) struct ProcessFiles {
    directory: OwnedFd,
}

impl ProcessFiles {
    pub(super) fn open(pid: i32) -> io::Result<Self> {
        let path = PathBuf::from("/proc").join(pid.to_string());
        let directory = unix_fs::open(
            path,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        Ok(Self { directory })
    }

    pub(super) fn read(&self, name: &str) -> io::Result<Vec<u8>> {
        let file = unix_fs::openat(
            &self.directory,
            name,
            OFlags::RDONLY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let mut text = Vec::new();
        File::from(file).take(64 * 1024).read_to_end(&mut text)?;
        Ok(text)
    }

    pub(super) fn stat(&self) -> io::Result<Stat> {
        parse_stat(&self.read("stat")?).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Invalid process information")
        })
    }

    pub(super) fn executable_name(&self) -> io::Result<String> {
        let path = unix_fs::readlinkat(&self.directory, "exe", Vec::new())?;
        let path = Path::new(std::ffi::OsStr::from_bytes(path.to_bytes()));
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid executable path"))?
            .to_string_lossy();
        Ok(name.strip_suffix(" (deleted)").unwrap_or(&name).to_owned())
    }
}

pub(super) fn status_field<'a>(status: &'a str, field: &str) -> Option<&'a str> {
    status.lines().find_map(|line| line.strip_prefix(field))
}

pub fn executable(identity: Identity) -> io::Result<PathBuf> {
    let files = ProcessFiles::open(identity.pid)?;
    if Identity::from(&files.stat()?) != identity {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }
    let link = unix_fs::readlinkat(&files.directory, "exe", Vec::new())?;
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(link.to_bytes())))
}

pub(super) fn disk_bytes(files: &ProcessFiles) -> Option<(u64, u64)> {
    let content = files.read("io").ok()?;
    let io = str::from_utf8(&content).ok()?;
    Some((
        status_field(io, "read_bytes:")?.trim().parse().ok()?,
        status_field(io, "write_bytes:")?.trim().parse().ok()?,
    ))
}
