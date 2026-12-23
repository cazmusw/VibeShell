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

    pub(super) fn is_drm_fd(&self, fd: u32) -> bool {
        unix_fs::statat(
            &self.directory,
            format!("fd/{fd}"),
            unix_fs::AtFlags::empty(),
        )
        .is_ok_and(|s| {
            unix_fs::FileType::from_raw_mode(s.st_mode) == unix_fs::FileType::CharacterDevice
                && unix_fs::major(s.st_rdev) == 226
        })
    }
    pub(super) fn fd_count(&self) -> Option<usize> {
        // Recent procfs exposes the exact population in st_size. Older kernels
        // report zero for every directory; a pinned self-fd establishes support.
        static HAS_COUNT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*HAS_COUNT.get_or_init(|| {
            std::fs::File::open("/dev/null")
                .ok()
                .is_some_and(|_probe| std::fs::metadata("/proc/self/fd").is_ok_and(|m| m.len() > 0))
        }) {
            return None;
        }
        usize::try_from(
            unix_fs::statat(&self.directory, "fd", unix_fs::AtFlags::empty())
                .ok()?
                .st_size,
        )
        .ok()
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

#[cfg(test)]
mod tests {
    use super::*;
    const FIXTURE: &str = "processes::procfs::tests::own_descriptor_fixture";
    #[test]
    fn fd_population_matches_an_isolated_process_not_its_fd_table_capacity() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", FIXTURE, "--nocapture"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("fd-count-checked"));
    }
    #[test]
    fn own_descriptor_fixture() {
        if !std::env::args().any(|a| a == FIXTURE) {
            return;
        }
        let files = ProcessFiles::open(std::process::id() as i32).unwrap();
        // Enumerating one's own fd directory temporarily opens exactly one descriptor.
        let count = || {
            std::fs::read_dir("/proc/self/fd")
                .unwrap()
                .collect::<io::Result<Vec<_>>>()
                .unwrap()
                .len()
                - 1
        };
        let before = count();
        let kernel = files.fd_count();
        let held: Vec<_> = (0..3).map(|_| File::open("/dev/null").unwrap()).collect();
        assert_eq!(count(), before + 3);
        if let Some(n) = kernel {
            assert_eq!(n, before);
            assert_eq!(files.fd_count(), Some(before + 3));
        } else {
            assert_eq!(std::fs::metadata("/proc/self/fd").unwrap().len(), 0);
        }
        drop(held);
        assert_eq!(count(), before);
        println!("fd-count-checked");
    }
}
