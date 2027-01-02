//! Fail-closed user-manager check for *other* application scopes before an
//! exclusive operation. An advisory flock can disappear while a scope survives.
use crate::{fail, valid_key, Result};
use std::{
    collections::BTreeSet,
    io::{self, Read},
    os::fd::AsRawFd,
    path::Path,
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

fn explicit_inactive(output: &[u8]) -> bool {
    let Ok(s) = std::str::from_utf8(output) else {
        return false;
    };
    // Reject duplicates, unexpected fields, alternate states and incompleteness.
    let mut load = None;
    let mut active = None;
    for line in s.lines() {
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        match key {
            "LoadState" if load.is_none() => load = Some(value),
            "ActiveState" if active.is_none() => active = Some(value),
            _ => return false,
        }
    }
    matches!(load, Some("loaded" | "not-found")) && active == Some("inactive")
}

/// Check at most 128 validated unit keys with one bounded total deadline.
/// Runtime path is a literal from the native wrapper (maintenance callers use
/// their own compile-time-pinned provider); no untrusted shell command.
pub fn require_inactive(systemctl: &Path, keys: &BTreeSet<String>) -> Result<()> {
    if !systemctl.is_absolute() || keys.len() > 128 || keys.iter().any(|k| !valid_key(k)) {
        return fail("Cannot verify all sibling scopes within the safety bound");
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    let uid = unsafe { libc::getuid() };
    let runtime = format!("/run/user/{uid}");
    for key in keys {
        let now = Instant::now();
        if now >= deadline {
            return fail("Sibling scope verification timed out");
        }
        let until = deadline.min(now + Duration::from_secs(5));
        let unit = format!("mosaic-windows-{key}.scope");
        let mut child = Command::new(systemctl)
            .env_clear()
            .env("LANG", "C")
            .env("XDG_RUNTIME_DIR", &runtime)
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={runtime}/bus"),
            )
            .args([
                "--user",
                "show",
                "--no-pager",
                "--property=LoadState",
                "--property=ActiveState",
                &unit,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        // Never block on a fake/stuck manager or descendants retaining stdout.
        let mut stdout = child.stdout.take().ok_or("Missing user-manager reply")?;
        let fd = stdout.as_raw_fd();
        // SAFETY: fd is borrowed from a live ChildStdout.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::last_os_error().into());
        }
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < until => sleep(Duration::from_millis(10)),
                other => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return match other {
                        Err(e) => Err(e.into()),
                        _ => fail("Sibling scope verification timed out"),
                    };
                }
            }
        };
        let mut bytes = Vec::new();
        if !status.success()
            || stdout.by_ref().take(4097).read_to_end(&mut bytes).is_err()
            || bytes.len() > 4096
            || !explicit_inactive(&bytes)
        {
            return fail("A sibling scope is active or unverified; exclusive operation refused");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_scope_state_only() {
        for value in [
            b"LoadState=loaded\nActiveState=inactive\n".as_slice(),
            b"ActiveState=inactive\nLoadState=not-found\n",
        ] {
            assert!(explicit_inactive(value))
        }
        for value in [
            b"ActiveState=inactive\n".as_slice(),
            b"LoadState=loaded\nActiveState=active\n",
            b"LoadState=unknown\nActiveState=inactive\n",
            b"LoadState=loaded\nActiveState=inactive\nActiveState=inactive\n",
            b"LoadState=not-found\nActiveState=failed\n",
            b"LoadState=loaded\nActiveState=deactivating\n",
        ] {
            assert!(!explicit_inactive(value))
        }
    }
}
