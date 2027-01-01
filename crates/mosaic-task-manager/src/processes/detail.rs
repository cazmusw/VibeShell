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
fn command_args(bytes: &[u8]) -> Option<Vec<String>> {
    // ProcessFiles::read is deliberately bounded. Refuse an ambiguous last byte at
    // the cap rather than copying a plausible-looking but partial command.
    if bytes.len() >= 64 * 1024 {
        return None;
    }
    let body = bytes.strip_suffix(&[0])?;
    body.split(|b| *b == 0)
        .map(|part| std::str::from_utf8(part).ok().map(str::to_owned))
        .collect()
}
/// kB in procfs means KiB. Private_Clean + Private_Dirty excludes hugetlb; label precisely.
fn rollup_memory(text: &str) -> (Option<u64>, Option<u64>) {
    let kib = |key: &str| {
        let mut v = super::status_field(text, key)?.split_ascii_whitespace();
        let n = v.next()?.parse::<u64>().ok()?;
        (v.next() == Some("kB") && v.next().is_none()).then_some(n)
    };
    (
        kib("Pss:"),
        kib("Private_Clean:")
            .zip(kib("Private_Dirty:"))
            .and_then(|(a, b)| a.checked_add(b)),
    )
}
pub fn selected_memory(identity: Identity) -> io::Result<(Option<u64>, Option<u64>)> {
    let files = ProcessFiles::open(identity.pid)?;
    let check = || {
        if Identity::from(&files.stat()?) == identity {
            Ok(())
        } else {
            Err(io::Error::from(io::ErrorKind::NotFound))
        }
    };
    check()?;
    let data = files.read("smaps_rollup")?;
    check()?;
    Ok(rollup_memory(&String::from_utf8_lossy(&data)))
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
        .and_then(|b| command_args(&b))
        .unwrap_or_default();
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
#[cfg(test)]
mod command_tests {
    use super::*;
    #[test]
    fn detailed_memory_never_invents_zero_for_missing_pss_or_private_data() {
        assert_eq!(
            rollup_memory("Pss: 44 kB\nPrivate_Clean: 3 kB\nPrivate_Dirty: 17 kB\n"),
            (Some(44), Some(20))
        );
        assert_eq!(
            rollup_memory("Pss: 0 kB\nPrivate_Clean: 3 kB\n"),
            (Some(0), None)
        );
        assert_eq!(
            rollup_memory("Pss: 44 MB\nPrivate_Dirty: xx kB\n"),
            (None, None)
        );
    }
    #[test]
    fn clipboard_args_preserve_empty_values_and_never_report_truncated_or_lossy_commands() {
        assert_eq!(
            command_args(b"fixture\0\0two words\0\0").unwrap(),
            ["fixture", "", "two words", ""]
        );
        assert!(command_args(b"fixture\0bad\xff\0").is_none());
        assert!(command_args(b"fixture\0unterminated").is_none());
        assert!(command_args(&vec![0; 65536]).is_none());
        assert!(command_args(b"").is_none());
    }
}
