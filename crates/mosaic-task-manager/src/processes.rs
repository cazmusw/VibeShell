#[path = "processes/control.rs"]
mod control;
#[path = "processes/procfs.rs"]
mod procfs;

use control::ProcessScope;
pub use control::{ProcessSignal, signal, terminate};
#[path = "processes/detail.rs"]
mod detail;
pub use detail::{properties, selected_memory, ticks_per_second};
#[path = "processes/environment.rs"]
mod environment;
pub use environment::environment_summary;
#[path = "processes/groups.rs"]
mod groups;
pub use groups::groups;
pub(crate) use groups::shared_runner;
#[path = "processes/tree.rs"]
mod tree;
pub use tree::{terminate_tree, tree_targets};
#[path = "processes/handles.rs"]
mod handles;
pub use handles::{connections, open_files};
#[path = "processes/service.rs"]
mod service;
pub use service::{ServiceRef, confirmed_service, service_main};
#[path = "processes/launch.rs"]
mod launch;
pub use launch::{
    allowed_cpus, elevated_argv, is_managed, launch_task, managed_policy, set_managed_policy,
};
#[path = "processes/drm.rs"]
pub(crate) mod drm;
pub use drm::gpu_details;
pub(crate) use procfs::search_text;
use procfs::{ProcessFiles, disk_bytes, status_field};
pub use procfs::{executable, executable_on_disk};

use std::{collections::HashMap, fs, io, os::unix::ffi::OsStrExt};

use super::proc_stat::{Stat, parse_pid, parse_stat};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Identity {
    pub pid: i32,
    pub(crate) start_time: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Process {
    pub identity: Identity,
    pub name: String,
    /// Only a basename directly observed for our own pinned process; never a path or argv.
    pub exe_name: Option<Box<str>>,
    /// Device and inode of the live executable behind this pinned procfs entry.
    pub exe_identity: Option<(u64, u64)>,
    pub fd_count: Option<usize>,
    /// Visible TCP sockets with two comparable, exclusive observations; excludes UDP.
    pub tcp_bps: Option<(u64, u64)>,
    pub tcp_observed_bytes: Option<(u64, u64)>,
    pub elapsed_seconds: Option<u64>,
    pub service: Option<ServiceRef>,
    pub rss_kib: Option<u64>,
    pub vm_kib: Option<u64>,
    pub gpu_vram_bytes: Option<u64>,
    /// Highest sampled SM utilization of this process across visible GPUs.
    pub gpu_busy_pct: Option<u32>,
    pub read_write_bps: Option<(u64, u64)>,
    pub uid: u32,
    /// Real systemd app scope if available; never group arbitrary desktop descendants.
    pub app_scope: Option<String>,
    pub user: String,
    pub own: bool,
    pub state: &'static str,
    pub threads: u32,
    pub nice: i32,
    pub parent: i32,
    pub ticks: u64,
    pub cpu: Option<u32>,
    pub cpu_core: Option<u32>,
    pub io: Option<(u64, u64)>,
    pub disk: Option<u64>,
    pub can_terminate: bool,
}

pub(crate) fn same_identity(id: Identity) -> bool {
    ProcessFiles::open(id.pid)
        .and_then(|f| f.stat())
        .is_ok_and(|s| Identity::from(&s) == id)
}
#[cfg(test)]
impl Identity {
    pub(crate) fn fixture(pid: i32, start_time: u64) -> Self {
        Self { pid, start_time }
    }
}
impl From<&Stat> for Identity {
    fn from(stat: &Stat) -> Self {
        Self {
            pid: stat.pid,
            start_time: stat.start_time,
        }
    }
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

#[derive(Default)]
pub(crate) struct Users {
    at: Option<std::time::Instant>,
    names: HashMap<u32, String>,
}
impl Users {
    pub(crate) fn snapshot(&mut self, now: std::time::Instant) -> io::Result<Vec<Process>> {
        if self
            .at
            .is_none_or(|t| now.saturating_duration_since(t) >= std::time::Duration::from_secs(60))
        {
            self.names = fs::read_to_string("/etc/passwd")
                .unwrap_or_default()
                .lines()
                .filter_map(|line| {
                    let mut fields = line.split(':');
                    let name = fields.next()?;
                    Some((fields.nth(1)?.parse().ok()?, name.to_owned()))
                })
                .collect();

            self.at = Some(now);
        }
        snapshot_with(&self.names)
    }
}
pub fn snapshot() -> io::Result<Vec<Process>> {
    Users::default().snapshot(std::time::Instant::now())
}
fn snapshot_with(users: &HashMap<u32, String>) -> io::Result<Vec<Process>> {
    let scope = ProcessScope::current();
    let mut processes = Vec::new();
    let uptime = fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_ascii_whitespace().next()?.parse::<f64>().ok());
    let hz = ticks_per_second();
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
        let exe_name = own
            .then(|| files.executable_name().ok())
            .flatten()
            .map(|n| {
                n.chars()
                    .map(|c| if c.is_control() { '�' } else { c })
                    .collect::<Box<str>>()
            });
        // Preserve the kernel task name for search/history and only expand an actual truncation.
        let name = exe_name
            .as_deref()
            .filter(|n| stat.name.len() == 15 && n.starts_with(&stat.name))
            .unwrap_or(&stat.name)
            .chars()
            .map(|c| if c.is_control() { '�' } else { c })
            .collect::<String>();
        let cgroup = files
            .read("cgroup")
            .ok()
            .and_then(|s| String::from_utf8(s).ok());
        processes.push(Process {
            identity: Identity::from(&stat),
            name,
            exe_name,
            exe_identity: own.then(|| files.executable_identity()).flatten(),
            fd_count: files.fd_count(),
            tcp_bps: None,
            tcp_observed_bytes: None,
            elapsed_seconds: uptime
                .zip(hz)
                .and_then(|(up, hz)| detail::age(up, stat.start_time, hz)),
            service: cgroup
                .as_deref()
                .and_then(|s| service::from_cgroup(s, scope.uid)),
            rss_kib,
            gpu_vram_bytes: None,
            gpu_busy_pct: None,
            vm_kib: status_field(&status, "VmSize:")
                .and_then(|v| v.split_whitespace().next()?.parse().ok()),
            uid,
            read_write_bps: None,
            app_scope: cgroup.as_deref().and_then(groups::scope_key),
            own,
            user: users.get(&uid).cloned().unwrap_or_else(|| uid.to_string()),
            state: state(stat.state),
            threads: stat.threads,
            nice: stat.nice,
            parent: stat.parent_pid,
            ticks: stat.ticks,
            cpu: None,
            cpu_core: None,
            io: if own { disk_bytes(&files) } else { None },
            disk: None,
            can_terminate: own && scope.can_terminate(&files, &stat, &status),
        });
    }

    processes.sort_unstable_by_key(|process| process.identity.pid);
    Ok(processes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn states_distinguish_waiting_and_stopped_threads() {
        assert_eq!(state(b'R'), "Работает");
        assert_ne!(state(b'S'), state(b'T'));
        assert_ne!(state(b'Z'), state(b'R'));
    }
}
