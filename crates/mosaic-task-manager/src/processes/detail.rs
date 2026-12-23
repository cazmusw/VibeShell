use super::{Identity, ProcessFiles};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

pub struct ProcessDetail {
    pub executable: Option<PathBuf>,
    pub argv: Vec<String>,
    pub fds: Option<usize>,
    pub cgroup: Option<String>,
    pub elapsed_seconds: Option<u64>,
    pub cpu_allowed: Option<String>,
}

/// Linux CLK_TCK, cached after the first query. Never assume a fixed tick rate.
pub fn ticks_per_second() -> Option<u64> {
    static RATE: OnceLock<Option<u64>> = OnceLock::new();
    *RATE.get_or_init(|| {
        let p = [
            "/run/current-system/sw/bin/getconf",
            "/usr/bin/getconf",
            "/bin/getconf",
        ]
        .into_iter()
        .find(|p| Path::new(p).is_file())?;
        let out = Command::new(p).arg("CLK_TCK").output().ok()?;
        if !out.status.success() {
            return None;
        }
        std::str::from_utf8(&out.stdout)
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|v| *v > 0)
    })
}
pub(super) fn age(uptime: f64, start: u64, hz: u64) -> Option<u64> {
    if !uptime.is_finite() || hz == 0 {
        return None;
    }
    let age = uptime - start as f64 / hz as f64;
    // procfs prints uptime with centisecond precision. A just-started task may
    // be younger than that precision, but arbitrary future ticks are invalid.
    (age >= -0.011).then(|| age.max(0.).floor() as u64)
}
/// Read lazily for a selected/examined process, not in global telemetry or persisted history.
pub fn properties(identity: Identity) -> io::Result<ProcessDetail> {
    let files = ProcessFiles::open(identity.pid)?;
    let require_same = || -> io::Result<()> {
        if Identity::from(&files.stat()?) != identity {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        Ok(())
    };
    require_same()?;
    let executable = super::executable(identity).ok();
    let argv = files
        .read("cmdline")
        .ok()
        .into_iter()
        .flat_map(|b| {
            b.split(|c| *c == 0)
                .filter(|s| !s.is_empty())
                .map(|s| String::from_utf8_lossy(s).into_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    let cgroup = files
        .read("cgroup")
        .ok()
        .map(|b| String::from_utf8_lossy(&b).trim().to_owned());
    let cpu_allowed = files.read("status").ok().and_then(|b| {
        super::status_field(&String::from_utf8_lossy(&b), "Cpus_allowed_list:")
            .map(|v| v.trim().to_owned())
    });
    let fds = files.fd_count().or_else(|| {
        fs::read_dir(format!("/proc/{}/fd", identity.pid))
            .ok()
            .and_then(|mut es| es.try_fold(0usize, |sum, e| e.map(|_| sum + 1)).ok())
    });
    let elapsed_seconds = fs::read_to_string("/proc/uptime").ok().and_then(|s| {
        age(
            s.split_ascii_whitespace().next()?.parse().ok()?,
            identity.start_time,
            ticks_per_second()?,
        )
    });
    require_same()?;
    Ok(ProcessDetail {
        executable,
        argv,
        fds,
        cgroup,
        elapsed_seconds,
        cpu_allowed,
    })
}
