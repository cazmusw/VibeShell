//! Scheduling at launch never selects a live target PID. A short-lived launcher thread sets
//! its *own* Linux task policy, and exec inherits that exact policy. GTK and the pool stay unchanged.
use rustix::{
    process,
    thread::{CpuSet, sched_getaffinity, sched_setaffinity},
};
use std::{
    ffi::OsString,
    io,
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
};
fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}
fn list(set: &CpuSet) -> String {
    let mut groups = Vec::new();
    let mut i = 0;
    while i < CpuSet::MAX_CPU {
        if !set.is_set(i) {
            i += 1;
            continue;
        }
        let start = i;
        while i + 1 < CpuSet::MAX_CPU && set.is_set(i + 1) {
            i += 1
        }
        groups.push(if i == start {
            start.to_string()
        } else {
            format!("{start}-{i}")
        });
        i += 1;
    }
    groups.join(",")
}
pub fn allowed_cpus() -> io::Result<String> {
    Ok(list(&sched_getaffinity(None)?))
}
fn parse_set(text: &str, allowed: &CpuSet) -> io::Result<CpuSet> {
    if text.is_empty() || text.len() > 8192 {
        return Err(invalid("Invalid CPU list"));
    }
    let mut out = CpuSet::new();
    let index = |s: &str| {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid("Invalid CPU index"));
        }
        s.parse::<usize>()
            .ok()
            .filter(|n| *n < CpuSet::MAX_CPU)
            .ok_or_else(|| invalid("CPU index out of range"))
    };
    for group in text.split(',') {
        let group = group.trim();
        let (first, last) = group.split_once('-').unwrap_or((group, group));
        let a = index(first)?;
        let b = index(last)?;
        if a > b {
            return Err(invalid("Invalid CPU range"));
        }
        for n in a..=b {
            if !allowed.is_set(n) {
                return Err(invalid("CPU is outside the permitted mask"));
            }
            out.set(n);
        }
    }
    Ok(out)
}
pub fn launch_task(
    argv: &[OsString],
    cwd: Option<&Path>,
    nice: Option<i32>,
    cpus: Option<&str>,
) -> io::Result<u32> {
    if argv.first().is_none_or(|a| a.is_empty())
        || cwd.is_some_and(|p| !p.is_absolute())
        || nice.is_some_and(|v| !(-20..=19).contains(&v))
    {
        return Err(invalid(
            "Invalid executable, working directory or nice value",
        ));
    }
    if process::getuid().as_raw() == 0
        || process::getuid() != process::geteuid()
        || process::getgid() != process::getegid()
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Normal user session required",
        ));
    }
    let argv = argv.to_vec();
    let cwd = cwd.map(Path::to_owned);
    let cpus = cpus.map(str::to_owned);
    let (reply, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("mosaic-task-launch".into())
        .spawn(move || {
            let result = (|| -> io::Result<Child> {
                if let Some(list) = cpus {
                    let requested = parse_set(&list, &sched_getaffinity(None)?)?;
                    sched_setaffinity(None, &requested)?;
                    if sched_getaffinity(None)? != requested {
                        return Err(invalid("Allowed CPUs changed during launch"));
                    }
                }
                if let Some(value) = nice {
                    process::setpriority_process(None, value)?;
                    if process::getpriority_process(None)? != value {
                        return Err(io::Error::other(
                            "Kernel did not accept the requested nice value",
                        ));
                    }
                }
                let mut cmd = Command::new(&argv[0]);
                cmd.args(&argv[1..])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                if let Some(dir) = cwd {
                    cmd.current_dir(dir);
                }
                cmd.spawn()
            })();
            match result {
                Ok(mut child) => {
                    let _ = reply.send(Ok(child.id()));
                    let _ = child.wait();
                }
                Err(e) => {
                    let _ = reply.send(Err(e));
                }
            }
        })?;
    rx.recv()
        .map_err(|_| io::Error::other("Task launcher stopped"))?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn masks_only_allow_current_cpus_and_never_implicitly_widen() {
        let mut s = CpuSet::new();
        for i in [0, 2, 3, 4] {
            s.set(i);
        }
        assert_eq!(list(&parse_set("2-4,0", &s).unwrap()), "0,2-4");
        for bad in ["", "1", "4-2", "2--3", "0,", "-1", "99999999", "+2"] {
            assert!(parse_set(bad, &s).is_err(), "{bad}");
        }
    }
    #[test]
    fn configured_launch_uses_only_disposable_thread_and_fixture() {
        if process::getuid().as_raw() == 0 {
            return;
        }
        let before = sched_getaffinity(None).unwrap();
        let nice = process::getpriority_process(None).unwrap();
        let cpu = (0..CpuSet::MAX_CPU).find(|i| before.is_set(*i)).unwrap();
        let dir =
            std::env::temp_dir().join(format!("mosaic-scheduling-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        // Invoking this test binary in a dedicated fixture mode avoids touching any pre-existing process.
        let binary = std::env::current_exe().unwrap();
        let fixture_name = "processes::launch::tests::fixture_show_own_policy";
        let args = [
            binary.into_os_string(),
            "--exact".into(),
            fixture_name.into(),
        ];
        let level = nice.saturating_add(1).min(19);
        launch_task(&args, Some(&dir), Some(level), Some(&cpu.to_string())).unwrap();
        let result = dir.join("policy.out");
        let mut found = false;
        for _ in 0..100 {
            if result.is_file() {
                found = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let output = if found {
            std::fs::read_to_string(&result).unwrap()
        } else {
            String::new()
        };
        if found {
            std::fs::remove_file(result).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
        assert_eq!(output, format!("{level}:{cpu}"));
        assert_eq!(sched_getaffinity(None).unwrap(), before);
        assert_eq!(process::getpriority_process(None).unwrap(), nice);
    }
    #[test]
    fn fixture_show_own_policy() {
        // Only the child created above has a dedicated fixture cwd and invocation filter.
        if !std::env::args().any(|a| a == "processes::launch::tests::fixture_show_own_policy") {
            return;
        }
        let path = std::env::current_dir().unwrap();
        if !path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .starts_with("mosaic-scheduling-test-")
        {
            return;
        }
        let result = format!(
            "{}:{}",
            process::getpriority_process(None).unwrap(),
            allowed_cpus().unwrap()
        );
        std::fs::write(path.join("policy.tmp"), result).unwrap();
        std::fs::rename(path.join("policy.tmp"), path.join("policy.out")).unwrap();
    }
}
