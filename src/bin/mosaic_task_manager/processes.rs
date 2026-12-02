use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use rustix::fd::OwnedFd;
use rustix::fs::{self as unix_fs, Mode, OFlags};
use rustix::process::{self, Pid, PidfdFlags, Signal};

use super::proc_stat::{Stat, parse_pid, parse_stat};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Identity {
    pub pid: i32,
    start_time: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Process {
    pub identity: Identity,
    pub name: String,
    pub rss_kib: Option<u64>,
    pub can_terminate: bool,
}

impl From<&Stat> for Identity {
    fn from(stat: &Stat) -> Self {
        Self {
            pid: stat.pid,
            start_time: stat.start_time,
        }
    }
}

struct ProcessScope {
    uid: u32,
    privileged: bool,
    protected_pids: HashSet<i32>,
}

impl ProcessScope {
    fn current() -> Self {
        let uid = process::getuid().as_raw();
        let own_pid = process::getpid().as_raw_nonzero().get();
        let mut protected_pids = HashSet::from([1]);
        let mut pid = own_pid;
        let mut session_pid = None;
        while pid > 1 && protected_pids.insert(pid) {
            let Ok(stat) = ProcessFiles::open(pid).and_then(|files| files.stat()) else {
                break;
            };
            session_pid.get_or_insert(stat.session_pid);
            pid = stat.parent_pid;
        }
        protected_pids.extend(session_pid);

        Self {
            uid,
            privileged: uid == 0 || process::geteuid().as_raw() != uid,
            protected_pids,
        }
    }

    fn can_terminate(&self, files: &ProcessFiles, stat: &Stat, status: &str) -> bool {
        if self.privileged
            || self.protected_pids.contains(&stat.pid)
            || matches!(stat.state, b'Z' | b'X' | b'x')
            || is_session_program(&stat.name)
            || !status_field(status, "Uid:").is_some_and(|uids| {
                let mut values = uids.split_ascii_whitespace();
                let all_current_user = (0..4)
                    .all(|_| values.next().and_then(|value| value.parse().ok()) == Some(self.uid));
                all_current_user && values.next().is_none()
            })
        {
            return false;
        }

        files
            .executable_name()
            .is_ok_and(|name| !is_session_program(&name))
    }
}

fn is_session_program(name: &str) -> bool {
    let name = name.strip_prefix('.').unwrap_or(name);
    let name = name.strip_suffix("-wrapped").unwrap_or(name);
    matches!(
        name,
        "mosaic-shell"
            | "mosaic-services"
            | "mosaic-session"
            | "mosaic-task-manager"
            | "mosaic-task-man"
            | "labwc"
            | "sway"
            | "swaylock"
            | "weston"
            | "gnome-shell"
            | "kwin_wayland"
            | "Hyprland"
            | "Xwayland"
            | "systemd"
            | "(sd-pam)"
            | "dbus-daemon"
            | "dbus-broker"
            | "dbus-broker-launch"
            | "dbus-broker-lau"
    )
}

struct ProcessFiles {
    directory: OwnedFd,
}

impl ProcessFiles {
    fn open(pid: i32) -> io::Result<Self> {
        let path = PathBuf::from("/proc").join(pid.to_string());
        let directory = unix_fs::open(
            path,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        Ok(Self { directory })
    }

    fn read(&self, name: &str) -> io::Result<Vec<u8>> {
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

    fn stat(&self) -> io::Result<Stat> {
        parse_stat(&self.read("stat")?).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Invalid process information")
        })
    }

    fn executable_name(&self) -> io::Result<String> {
        let path = unix_fs::readlinkat(&self.directory, "exe", Vec::new())?;
        let path = Path::new(std::ffi::OsStr::from_bytes(path.to_bytes()));
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid executable path"))?
            .to_string_lossy();
        Ok(name.strip_suffix(" (deleted)").unwrap_or(&name).to_owned())
    }
}

fn status_field<'a>(status: &'a str, field: &str) -> Option<&'a str> {
    status.lines().find_map(|line| line.strip_prefix(field))
}

pub fn snapshot() -> io::Result<Vec<Process>> {
    let scope = ProcessScope::current();
    let mut processes = Vec::new();

    for entry in fs::read_dir("/proc")?.flatten() {
        let Some(pid) = parse_pid(entry.file_name().as_bytes()) else {
            continue;
        };
        let Ok(files) = ProcessFiles::open(pid) else {
            continue;
        };
        let Ok(status) = files.read("status") else {
            continue;
        };
        let status = String::from_utf8_lossy(&status);
        let real_uid = status_field(&status, "Uid:")
            .and_then(|value| value.split_ascii_whitespace().next())
            .and_then(|value| value.parse().ok());
        if real_uid != Some(scope.uid) {
            continue;
        }
        let Ok(stat) = files.stat() else {
            continue;
        };
        let rss_kib = status_field(&status, "VmRSS:")
            .and_then(|value| value.split_ascii_whitespace().next())
            .and_then(|value| value.parse().ok());
        let name = stat
            .name
            .chars()
            .map(|character| {
                if character.is_control() {
                    '�'
                } else {
                    character
                }
            })
            .collect::<String>();
        processes.push(Process {
            identity: Identity::from(&stat),
            name,
            rss_kib,
            can_terminate: scope.can_terminate(&files, &stat, &status),
        });
    }

    processes.sort_unstable_by_key(|process| process.identity.pid);
    Ok(processes)
}

pub fn force_terminate(identity: Identity) -> io::Result<()> {
    let scope = ProcessScope::current();
    let pid = Pid::from_raw(identity.pid)
        .filter(|pid| pid.as_raw_nonzero().get() > 1)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid process ID"))?;
    let pidfd = process::pidfd_open(pid, PidfdFlags::empty())?;
    let files = ProcessFiles::open(identity.pid)?;
    // The pidfd stays tied to the original process even if its numeric PID is reused.
    let stat = files.stat()?;
    if Identity::from(&stat) != identity {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "The selected process has exited",
        ));
    }
    let status = files.read("status")?;
    if !scope.can_terminate(&files, &stat, &String::from_utf8_lossy(&status)) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "This process is unavailable or protected",
        ));
    }
    process::pidfd_send_signal(&pidfd, Signal::KILL)?;
    Ok(())
}
