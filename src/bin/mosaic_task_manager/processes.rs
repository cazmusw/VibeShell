use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use rustix::fd::OwnedFd;
use rustix::fs::{self as unix_fs, Mode, OFlags};
use rustix::process::{self, Pid, PidfdFlags, Signal};

use super::proc_stat::{Stat, parse_pid, parse_stat};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Identity {
    pub pid: i32,
    start_time: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Process {
    pub identity: Identity,
    pub name: String,
    pub rss_kib: Option<u64>,
    pub user: String,
    pub own: bool,
    pub state: &'static str,
    pub threads: u32,
    pub nice: i32,
    pub parent: i32,
    pub ticks: u64,
    pub cpu: Option<u32>,
    pub io: Option<(u64, u64)>,
    pub disk: Option<u64>,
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

pub fn executable(identity: Identity) -> io::Result<PathBuf> {
    let files = ProcessFiles::open(identity.pid)?;
    if Identity::from(&files.stat()?) != identity {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }
    let link = unix_fs::readlinkat(&files.directory, "exe", Vec::new())?;
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(link.to_bytes())))
}

fn disk_bytes(files: &ProcessFiles) -> Option<(u64, u64)> {
    let content = files.read("io").ok()?;
    let io = str::from_utf8(&content).ok()?;
    Some((
        status_field(io, "read_bytes:")?.trim().parse().ok()?,
        status_field(io, "write_bytes:")?.trim().parse().ok()?,
    ))
}

fn state(code: u8) -> &'static str {
    match code {
        b'R' => "Работает",
        b'S' => "Ожидание",
        b'D' => "Ввод-вывод",
        b'T' | b't' => "Остановлен",
        b'Z' => "Зомби",
        b'I' => "Простой",
        b'X' | b'x' => "Завершён",
        _ => "Прочее",
    }
}

pub fn snapshot() -> io::Result<Vec<Process>> {
    let scope = ProcessScope::current();
    let mut processes = Vec::new();
    let users: HashMap<u32, String> = fs::read_to_string("/etc/passwd")
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?;
            Some((fields.nth(1)?.parse().ok()?, name.to_owned()))
        })
        .collect();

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
        let Some(uid): Option<u32> = real_uid else {
            continue;
        };
        let own = uid == scope.uid;
        let Ok(stat) = files.stat() else {
            continue;
        };
        let rss_kib = status_field(&status, "VmRSS:")
            .and_then(|value| value.split_ascii_whitespace().next())
            .and_then(|value| value.parse().ok());
        let full_name = if own && stat.name.len() == 15 {
            files
                .executable_name()
                .ok()
                .filter(|n| n.starts_with(&stat.name))
        } else {
            None
        };
        let name = full_name
            .as_ref()
            .unwrap_or(&stat.name)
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
            own,
            user: users.get(&uid).cloned().unwrap_or_else(|| uid.to_string()),
            state: state(stat.state),
            threads: stat.threads,
            nice: stat.nice,
            parent: stat.parent_pid,
            ticks: stat.ticks,
            cpu: None,
            io: if own { disk_bytes(&files) } else { None },
            disk: None,
            can_terminate: own && scope.can_terminate(&files, &stat, &status),
        });
    }

    processes.sort_unstable_by_key(|process| process.identity.pid);
    Ok(processes)
}

pub fn terminate(identity: Identity, force: bool) -> io::Result<()> {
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
            "Выбранный процесс уже завершён",
        ));
    }
    let status = files.read("status")?;
    if !scope.can_terminate(&files, &stat, &String::from_utf8_lossy(&status)) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Процесс недоступен или защищён",
        ));
    }
    process::pidfd_send_signal(&pidfd, if force { Signal::KILL } else { Signal::TERM })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_and_process_identity_are_protected() {
        let own = std::process::id() as i32;
        let scope = ProcessScope::current();
        assert!(scope.protected_pids.contains(&1));
        assert!(scope.protected_pids.contains(&own));
        assert!(is_session_program(".mosaic-shell-wrapped"));
        assert!(is_session_program("labwc"));
        assert!(!is_session_program("editor"));
        assert_ne!(
            Identity {
                pid: 42,
                start_time: 1
            },
            Identity {
                pid: 42,
                start_time: 2
            }
        );
    }

    #[test]
    fn termination_checks_start_time_and_signals_only_the_test_child() {
        use std::{os::unix::process::ExitStatusExt, process::Command};
        if ProcessScope::current().privileged {
            return;
        }
        for (force, signal) in [(false, 15), (true, 9)] {
            let mut child = Command::new("sleep").arg("3").spawn().unwrap();
            let pid = child.id() as i32;
            let stat = ProcessFiles::open(pid).unwrap().stat().unwrap();
            let identity = Identity::from(&stat);
            let stale = Identity {
                start_time: identity.start_time + 1,
                ..identity
            };
            assert_eq!(
                terminate(stale, force).unwrap_err().kind(),
                io::ErrorKind::NotFound
            );
            assert!(child.try_wait().unwrap().is_none());
            terminate(identity, force).unwrap();
            assert_eq!(child.wait().unwrap().signal(), Some(signal));
        }
    }

    #[test]
    fn states_distinguish_waiting_and_stopped_threads() {
        assert_eq!(state(b'R'), "Работает");
        assert_ne!(state(b'S'), state(b'T'));
        assert_ne!(state(b'Z'), state(b'R'));
    }
}
