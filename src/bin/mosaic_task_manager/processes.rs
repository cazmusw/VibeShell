#[path = "processes/control.rs"]
mod control;
#[path = "processes/procfs.rs"]
mod procfs;

use control::ProcessScope;
pub use control::terminate;
use procfs::{ProcessFiles, disk_bytes, status_field};
pub use procfs::executable;

use std::{collections::HashMap, fs, io, os::unix::ffi::OsStrExt};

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
