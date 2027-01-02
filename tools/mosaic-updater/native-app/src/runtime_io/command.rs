//! Bounded, noninteractive subprocesses. No shell, inherited NIX_CONFIG or flake-config.
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    env, fs,
    io::{ErrorKind, Read},
    os::fd::AsRawFd,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};
pub(super) fn program(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    let valid = |p: &Path| {
        fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if p.is_absolute() {
        return valid(p).then(|| p.to_owned());
    }
    if p.components().count() != 1 {
        return None;
    }
    env::split_paths(&env::var_os("PATH")?)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(p))
        .find(|p| valid(p))
}
static BUSY: Mutex<usize> = Mutex::new(0);
static FREE: Condvar = Condvar::new();
struct Slot;
impl Slot {
    fn take(cancel: &AtomicBool) -> Result<Self, String> {
        let start = Instant::now();
        let mut n = BUSY.lock().map_err(|_| "runtime unavailable")?;
        while *n >= 2 {
            if cancel.load(Ordering::Acquire) {
                return Err("cancelled".into());
            }
            if start.elapsed() >= Duration::from_secs(180) {
                return Err("runtime busy".into());
            }
            n = FREE
                .wait_timeout(n, Duration::from_millis(100))
                .map_err(|_| "runtime unavailable")?
                .0;
        }
        if cancel.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        *n += 1;
        Ok(Self)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut n) = BUSY.lock() {
            *n -= 1;
            FREE.notify_one();
        }
    }
}
const MAX: usize = 32 * 1024 * 1024;
fn nonblock(p: &impl AsRawFd) -> Result<(), String> {
    unsafe {
        let fd = p.as_raw_fd();
        let f = libc::fcntl(fd, libc::F_GETFL);
        if f < 0 || libc::fcntl(fd, libc::F_SETFL, f | libc::O_NONBLOCK) < 0 {
            return Err("pipe setup failed".into());
        }
        Ok(())
    }
}
fn drain(rd: &mut impl Read, out: &mut Vec<u8>, limit: usize) -> Result<bool, String> {
    let mut buf = [0; 65536];
    for _ in 0..8 {
        match rd.read(&mut buf) {
            Ok(0) => return Ok(true),
            Ok(n) => {
                if out.len() + n > limit {
                    return Err("output limit exceeded".into());
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(_) => return Err("pipe read failed".into()),
        }
    }
    Ok(false)
}
pub(super) fn run(
    name: &str,
    args: &[&str],
    cwd: Option<&Path>,
    timeout: Duration,
) -> Result<String, String> {
    run_cancel(name, args, cwd, timeout, &AtomicBool::new(false))
}
pub(super) fn run_cancel(
    name: &str,
    args: &[&str],
    cwd: Option<&Path>,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let _slot = Slot::take(cancel)?;
    let executable = program(name).ok_or_else(|| format!("{name}: unavailable"))?;
    let mut c = Command::new(executable);
    c.args(args)
        .env_clear()
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in [
        "PATH",
        "HOME",
        "TMPDIR",
        "LANG",
        "LC_ALL",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
        "SSL_CERT_FILE",
        "NIX_SSL_CERT_FILE",
    ] {
        if let Some(v) = env::var_os(key) {
            c.env(key, v);
        }
    }
    // HTTPS metadata providers honor only the standard HTTPS proxy and bypass list.
    // Never log a proxy URL, expose it in argv or forward the full environment.
    if name == "curl"
        && args.first() == Some(&"--disable")
        && args.windows(2).any(|p| p == ["--proto", "=https"])
        && args.windows(2).any(|p| p == ["--proto-redir", "=https"])
        && args.ends_with(&["--", args.last().copied().unwrap_or("")])
        && args.last().is_some_and(|s| s.starts_with("https://"))
    {
        for key in ["https_proxy", "HTTPS_PROXY", "no_proxy", "NO_PROXY"] {
            if let Some(v) = env::var_os(key) {
                c.env(key, v);
            }
        }
    }
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    let mut child = c.spawn().map_err(|_| format!("{name}: launch failed"))?;
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let start = Instant::now();
    let mut reaped = false;
    let result = (|| {
        nonblock(&stdout)?;
        nonblock(&stderr)?;
        let mut output = Vec::new();
        let mut diag = Vec::new();
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err("cancelled".into());
            }
            if start.elapsed() >= timeout {
                return Err(format!("{name}: timed out"));
            }
            let a = drain(&mut stdout, &mut output, MAX)?;
            let b = drain(&mut stderr, &mut diag, 1024 * 1024)?;
            diag.clear();
            if a && b {
                if let Some(s) = child.try_wait().map_err(|_| "wait failed")? {
                    reaped = true;
                    return if s.success() {
                        String::from_utf8(output).map_err(|_| "invalid UTF-8".into())
                    } else {
                        Err(format!("{name}: exit {}", s.code().unwrap_or(-1)))
                    };
                }
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    })();
    // Never send a group signal with a reaped leader. stdout/stderr may have been
    // inherited by descendants; keep the leader unreaped until both pipes close.
    if !reaped {
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let _ = child.wait();
    }
    result
}
