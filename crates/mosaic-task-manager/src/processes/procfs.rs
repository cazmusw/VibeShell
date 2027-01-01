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
        self.read_limited(name, 64 * 1024)
    }
    fn read_limited(&self, name: &str, limit: u64) -> io::Result<Vec<u8>> {
        let file = unix_fs::openat(
            &self.directory,
            name,
            OFlags::RDONLY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let mut text = Vec::new();
        File::from(file).take(limit).read_to_end(&mut text)?;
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

    pub(super) fn executable_identity(&self) -> Option<(u64, u64)> {
        let st = unix_fs::statat(&self.directory, "exe", unix_fs::AtFlags::empty()).ok()?;
        Some((st.st_dev, st.st_ino))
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

/// Only show a path still linked to the executable of the pinned process.
pub fn executable_on_disk(id: Identity) -> io::Result<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let f = ProcessFiles::open(id.pid)?;
    let path = executable(id)?;
    let meta = std::fs::metadata(&path)?;
    if f.executable_identity() != Some((meta.dev(), meta.ino())) || Identity::from(&f.stat()?) != id
    {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }
    Ok(path)
}
/// No persistent logging. Pin the proc directory, check full identity and every UID,
/// and use only argv plus the executable path (never environ, CWD, or FD contents).
pub(crate) fn search_text(id: Identity) -> Option<String> {
    let files = ProcessFiles::open(id.pid).ok()?;
    let uid = rustix::process::getuid().as_raw();
    if uid == 0 || rustix::process::geteuid().as_raw() != uid {
        return None;
    }
    let validate = || {
        let stat = files.stat().ok()?;
        if Identity::from(&stat) != id {
            return None;
        }
        let status = files.read("status").ok()?;
        let status = String::from_utf8_lossy(&status);
        let mut uids = status_field(&status, "Uid:")?.split_ascii_whitespace();
        ((0..4).all(|_| uids.next().and_then(|u| u.parse::<u32>().ok()) == Some(uid))
            && uids.next().is_none())
        .then_some(())
    };
    validate()?;
    let executable = unix_fs::readlinkat(&files.directory, "exe", Vec::new()).ok();
    let argv = files.read_limited("cmdline", 4096).ok();
    let mut result = fold_search(executable.as_ref().map(|s| s.to_bytes()), argv.as_deref())?;
    // Preserve the original opt-in index's cgroup search without collecting any
    // of the other detailed properties or opening directories for every row.
    if let Ok(cgroup) = files.read_limited("cgroup", 1024)
        && let Some(s) = fold_search(None, Some(&cgroup))
    {
        result.push(' ');
        result.push_str(&s[..s.floor_char_boundary(1024.min(s.len()))]);
    }
    validate()?;
    Some(result)
}
fn fold_search(exe: Option<&[u8]>, argv: Option<&[u8]>) -> Option<String> {
    let mut value = String::new();
    for (input, limit) in [(exe, 4096), (argv, 4096)] {
        let Some(input) = input else { continue };
        if !value.is_empty() {
            value.push(' ');
        }
        // Bound *normalized UTF-8 bytes*, not just the input: case folding may expand.
        let start = value.len();
        for ch in String::from_utf8_lossy(&input[..input.len().min(limit)])
            .chars()
            .flat_map(char::to_lowercase)
        {
            let ch = if ch.is_control() { ' ' } else { ch };
            if value.len() - start + ch.len_utf8() > limit {
                break;
            }
            value.push(ch);
        }
    }
    (!value.trim().is_empty()).then_some(value)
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
    #[test]
    fn search_includes_normalized_bounded_path_and_nul_delimited_arguments_only() {
        assert_eq!(
            fold_search(Some(b"/Bin/Example"), Some(b"Example\0--Doc\0One")),
            Some("/bin/example example --doc one".into())
        );
        let longer = "İ".repeat(4096);
        let text = fold_search(Some(longer.as_bytes()), Some(longer.as_bytes())).unwrap();
        assert!(text.len() <= 8193 && text.is_char_boundary(text.len()));
        assert_eq!(fold_search(None, Some(b"\0")), None);
    }
    #[test]
    fn reading_only_this_test_process_checks_pid_start_and_ownership() {
        let pid = std::process::id() as i32;
        let id = Identity::from(&ProcessFiles::open(pid).unwrap().stat().unwrap());
        assert!(
            search_text(Identity {
                start_time: id.start_time + 1,
                ..id
            })
            .is_none()
        );
        if rustix::process::getuid().as_raw() != 0
            && rustix::process::getuid() == rustix::process::geteuid()
        {
            assert!(search_text(id).is_some_and(|v| !v.is_empty()));
        }
    }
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
