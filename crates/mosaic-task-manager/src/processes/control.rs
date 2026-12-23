use super::{
    Identity, Stat,
    procfs::{ProcessFiles, status_field},
};
use rustix::process::{self, Pid, PidfdFlags, Signal};
use std::{collections::HashSet, io};

pub(super) struct ProcessScope {
    pub(super) uid: u32,
    privileged: bool,
    protected_pids: HashSet<i32>,
}

impl ProcessScope {
    pub(super) fn current() -> Self {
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

    pub(super) fn can_terminate(&self, files: &ProcessFiles, stat: &Stat, status: &str) -> bool {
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

#[derive(Clone, Copy, Debug)]
pub enum ProcessSignal {
    Stop,
    Continue,
    Terminate,
    Kill,
}
pub fn terminate(identity: Identity, force: bool) -> io::Result<()> {
    signal(
        identity,
        if force {
            ProcessSignal::Kill
        } else {
            ProcessSignal::Terminate
        },
    )
}
pub fn signal(identity: Identity, action: ProcessSignal) -> io::Result<()> {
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
    process::pidfd_send_signal(
        &pidfd,
        match action {
            ProcessSignal::Stop => Signal::STOP,
            ProcessSignal::Continue => Signal::CONT,
            ProcessSignal::Terminate => Signal::TERM,
            ProcessSignal::Kill => Signal::KILL,
        },
    )?;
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
}
