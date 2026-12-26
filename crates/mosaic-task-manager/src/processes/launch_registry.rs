//! The only owner and reaper of normal tasks started by this Task Manager. An unreaped
//! child reserves its PID. Hold the registry lock across both identity and scheduler syscalls:
//! no other Mosaic code gets a Child handle or calls wait(-1). Never adopt arbitrary PIDs.
use super::{invalid, list, parse_set};
use crate::processes::{Identity, ProcessFiles, control::ProcessScope};
use rustix::{
    fd::{AsFd, OwnedFd},
    process::{self, Pid, PidfdFlags, WaitId, WaitIdOptions},
    thread::{sched_getaffinity, sched_setaffinity},
};
use std::{
    collections::{HashMap, HashSet},
    io,
    process::{Child, Command, Stdio},
    sync::{Condvar, Mutex, MutexGuard, OnceLock, RwLock},
    time::Duration,
};
struct Held {
    child: Child,
    identity: Option<Identity>,
    pidfd: Option<OwnedFd>,
}
struct State {
    children: HashMap<i32, Held>,
    pending: usize,
}
struct Registry {
    state: Mutex<State>,
    visible: RwLock<HashSet<Identity>>,
    wake: Condvar,
}
static REG: OnceLock<Registry> = OnceLock::new();
const LIMIT: usize = 256;
fn locked(r: &Registry) -> io::Result<MutexGuard<'_, State>> {
    r.state
        .lock()
        .map_err(|_| io::Error::other("Task supervisor unavailable"))
}
fn registry() -> &'static Registry {
    REG.get_or_init(|| Registry {
        state: Mutex::new(State {
            children: HashMap::new(),
            pending: 0,
        }),
        wake: Condvar::new(),
        visible: RwLock::new(HashSet::new()),
    })
}
// exec resets caught signal handlers. SIGCHLD explicitly ignored by a launcher can survive
// exec, however. An actual, waitable, exited probe also detects SA_NOCLDWAIT. Fail closed
// for scheduling if Mosaic did not inherit exclusive child wait ownership. The application
// never changes SIGCHLD or registers GLib child watches for manually spawned children.
#[cfg(test)]
fn wait_probe() -> Option<Command> {
    let mut cmd = Command::new("/proc/self/exe");
    cmd.args(["--list", "--exact", "__mosaic_waitability_probe__"]);
    Some(cmd)
}
#[cfg(not(test))]
fn wait_probe() -> Option<Command> {
    [
        "/run/current-system/sw/bin/true",
        "/usr/bin/true",
        "/bin/true",
    ]
    .iter()
    .map(std::path::Path::new)
    .find(|p| p.is_file())
    .map(Command::new)
}
fn exclusive_reaping() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| {
        wait_probe().is_some_and(|mut cmd| {
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
    })
}
fn protected(exclusive: bool) -> io::Result<()> {
    if !exclusive {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Exclusive child wait ownership unavailable",
        ))
    } else {
        Ok(())
    }
}
fn start_reaper() -> io::Result<()> {
    static START: Mutex<bool> = Mutex::new(false);
    let mut started = START
        .lock()
        .map_err(|_| io::Error::other("Task supervisor unavailable"))?;
    if !*started {
        std::thread::Builder::new()
            .name("mosaic-child-reap".into())
            .spawn(|| {
                let r = registry();
                let Ok(mut s) = r.state.lock() else { return };
                loop {
                    let mut retired = Vec::new();
                    s.children.retain(|_, held| {
                        let keep = match held.child.try_wait() {
                            Ok(None) => true,
                            Ok(Some(_)) => false,
                            Err(e) => {
                                e.raw_os_error() != Some(rustix::io::Errno::CHILD.raw_os_error())
                            }
                        };
                        if !keep && let Some(id) = held.identity {
                            retired.push(id);
                        }
                        keep
                    });
                    if !retired.is_empty()
                        && let Ok(mut visible) = r.visible.write()
                    {
                        for id in retired {
                            visible.remove(&id);
                        }
                    }
                    if s.children.is_empty() {
                        let Ok(next) = r.wake.wait(s) else { return };
                        s = next;
                    } else {
                        let Ok((next, _)) = r.wake.wait_timeout(s, Duration::from_secs(1)) else {
                            return;
                        };
                        s = next;
                    }
                }
            })?;
        *started = true;
    }
    Ok(())
}
pub(super) fn spawn(spawn: impl FnOnce() -> io::Result<Child> + Send + 'static) -> io::Result<u32> {
    start_reaper()?;
    let r = registry();
    {
        let mut s = locked(r)?;
        if s.children.len() + s.pending >= LIMIT {
            return Err(io::Error::other("Task supervisor at capacity"));
        }
        s.pending += 1;
    }
    let result = std::thread::Builder::new()
        .name("mosaic-launch".into())
        .spawn(spawn)
        .and_then(|worker| {
            worker
                .join()
                .map_err(|_| io::Error::other("Task launcher stopped"))?
        });
    let mut s = locked(r)?;
    s.pending -= 1;
    let child = result?;
    let pid = child.id();
    let id = pid as i32;
    let pidfd = Pid::from_raw(id).and_then(|p| process::pidfd_open(p, PidfdFlags::empty()).ok());
    let identity = ProcessFiles::open(id)
        .and_then(|f| f.stat())
        .ok()
        .map(|s| Identity::from(&s));
    if pidfd.is_some()
        && exclusive_reaping()
        && let Some(id) = identity
        && let Ok(mut visible) = r.visible.write()
    {
        visible.insert(id);
    }
    s.children.insert(
        id,
        Held {
            child,
            identity,
            pidfd,
        },
    );
    r.wake.notify_one();
    Ok(pid)
}
pub fn is_managed(id: Identity) -> bool {
    REG.get()
        .and_then(|r| r.visible.read().ok())
        .is_some_and(|visible| visible.contains(&id))
}
fn with_child<T>(id: Identity, f: impl FnOnce(Pid) -> io::Result<T>) -> io::Result<T> {
    let r = registry();
    let mut state = locked(r)?;
    let Some(c) = state.children.get_mut(&id.pid) else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Only a task started by this Task Manager can be safely rescheduled",
        ));
    };
    if c.identity != Some(id) {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }
    protected(exclusive_reaping())?;
    let handle = c
        .pidfd
        .as_ref()
        .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "Child pidfd unavailable"))?;
    if process::waitid(
        WaitId::PidFd(handle.as_fd()),
        WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
    )?
    .is_some()
    {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }
    let files = ProcessFiles::open(id.pid)?;
    let st = files.stat()?;
    if Identity::from(&st) != id || matches!(st.state, b'Z' | b'X' | b'x') {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    }
    if st.parent_pid != std::process::id() as i32
        || !ProcessScope::current().can_terminate(
            &files,
            &st,
            &String::from_utf8_lossy(&files.read("status")?),
        )
    {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    let pid = Pid::from_raw(id.pid).ok_or_else(|| invalid("Invalid PID"))?;
    f(pid)
}
pub fn managed_policy(id: Identity) -> io::Result<(i32, String)> {
    with_child(id, |pid| {
        Ok((
            process::getpriority_process(Some(pid))?,
            list(&sched_getaffinity(Some(pid))?),
        ))
    })
}
pub fn set_managed_policy(id: Identity, nice: Option<i32>, cpus: Option<&str>) -> io::Result<()> {
    if nice.is_some() == cpus.is_some() || nice.is_some_and(|v| !(-20..=19).contains(&v)) {
        return Err(invalid("Select one valid scheduling change"));
    }
    with_child(id, |pid| {
        if let Some(value) = nice {
            process::setpriority_process(Some(pid), value)?;
            if process::getpriority_process(Some(pid))? != value {
                return Err(io::Error::other("Requested priority was not applied"));
            }
        }
        if let Some(text) = cpus {
            let cpus = parse_set(text, &sched_getaffinity(None)?)?;
            sched_setaffinity(Some(pid), &cpus)?;
            if sched_getaffinity(Some(pid))? != cpus {
                return Err(io::Error::other("Kernel restricted the requested CPU mask"));
            }
        }
        Ok(())
    })
}
