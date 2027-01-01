use super::*;
use serde_json::Value;
use std::{
    ffi::OsStr,
    fs,
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::{atomic::Ordering, mpsc},
    thread,
    time::Duration,
};
fn launcher() -> Option<&'static Path> {
    option_env!("MOSAIC_ARCHIVE_WORKER")
        .map(Path::new)
        .filter(|p| p.is_absolute() && p.is_file())
}
pub(super) fn available() -> bool {
    launcher().is_some()
}
fn backend_error(v: &[u8]) -> io::Error {
    let msg = match v {
        b"zip-crc-failure" => {
            return io::Error::new(io::ErrorKind::InvalidData, "ZIP CRC mismatch");
        }
        b"no-space" => return io::Error::from(io::ErrorKind::StorageFull),
        b"permission-denied" => return io::Error::from(io::ErrorKind::PermissionDenied),
        b"io-failed" => "Archive input/output failed",
        b"password-required-or-incorrect" => "Password required or not accepted",
        b"unsupported-encryption" => "This encryption method is not supported",
        b"unsupported-edit" => "This archive cannot be edited without loss",
        b"entry-limit" | b"frame-limit" | b"metadata-limit" | b"data-limit" | b"resource-limit" => {
            "Archive resource limit reached"
        }
        b"selection-changed" | b"source-changed" => "Source or selection changed",
        b"unsafe-member" | b"unsupported-input-type" => "Unsafe or unsupported member",
        b"duplicate-member" | b"name-conflict" => "Archive member name conflict",
        b"unsupported-option" | b"unsupported-format" | b"unsupported-level" => {
            "Unsupported archive option"
        }
        b"empty-selection" => "No members match the selected filters",
        b"rar-unavailable" => "Optional official RARLAB writer not configured",
        b"rar-operation-failed" => "Official RAR writer failed; no output published",
        b"missing-volume" => "One or more archive volumes are missing",
        _ => "Archive is incomplete, damaged or unsupported",
    };
    error(msg)
}
struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn frames(mut input: impl Read, mut send: impl FnMut((u8, Vec<u8>)) -> bool) -> io::Result<()> {
    loop {
        let mut header = [0; 5];
        input.read_exact(&mut header)?;
        let size = u32::from_be_bytes(header[1..].try_into().unwrap()) as usize;
        let max = match header[0] {
            b'D' => 131072,
            b'E' | b'A' => 65536,
            b'C' => 65535,
            b'!' => 256,
            b'P' => 24,
            b'M' => 8192,
            b'Z' | b'F' => 0,
            _ => return Err(error("Unknown archive response")),
        };
        if size > max {
            return Err(error("Archive response exceeds frame limit"));
        }
        let mut data = vec![0; size];
        input.read_exact(&mut data)?;
        let done = header[0] == b'Z' || header[0] == b'!';
        if !send((header[0], data)) || done {
            return Ok(());
        }
    }
}
pub(super) fn call(
    inputs: &[PathBuf],
    out: Option<&Path>,
    request: Value,
    cancel: &AtomicBool,
    limits: Option<&crate::security::Limits>,
    mut callback: impl FnMut(u8, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::from(io::ErrorKind::Interrupted));
    }
    if inputs.is_empty() || inputs.len() > 2048 {
        return Err(invalid("Invalid input count"));
    }
    let mut cmd =
        Command::new(launcher().ok_or_else(|| error("Sandboxed archive engine is not installed"))?);
    if let Some(l) = limits {
        for (key, val) in [
            ("--memory-mib", u64::from(l.memory_mib)),
            ("--cpu-seconds", l.timeout_seconds),
            ("--timeout-seconds", l.timeout_seconds),
            ("--output-limit", l.max_bytes),
            ("--threads", u64::from(l.threads)),
            ("--nice", u64::from(l.nice)),
        ] {
            cmd.arg(key).arg(val.to_string());
        }
        cmd.arg("--io-priority")
            .arg(if l.io_idle { "idle" } else { "normal" });
    }
    if limits.is_none()
        && let Some(n) = request
            .get("options")
            .and_then(|o| o.get("threads"))
            .and_then(Value::as_u64)
    {
        if !(1..=128).contains(&n) {
            return Err(invalid("Invalid thread count"));
        }
        cmd.arg("--threads").arg(n.to_string());
    }
    if limits.is_none()
        && let Some(n) = request
            .get("options")
            .and_then(|o| o.get("memory_mib"))
            .and_then(Value::as_u64)
    {
        if !(64..=16384).contains(&n) {
            return Err(invalid("Invalid memory budget"));
        }
        cmd.arg("--memory-mib").arg(n.to_string());
    }
    let strict_sources = request["op"] == "plan_drop"
        || request
            .pointer("/change/action")
            .is_some_and(|a| a == "drop_add");
    if strict_sources {
        cmd.arg("--attest-drop-inputs");
    }
    for (index, p) in inputs.iter().enumerate() {
        if fs::symlink_metadata(p)?.is_symlink() {
            return Err(invalid("Symbolic link inputs are not followed"));
        }
        // Preserve external paths verbatim for the launcher’s descriptor-relative,
        // no-follow walk. Canonicalizing first could hide a symbolic-link ancestor.
        if strict_sources && index > 0 {
            cmd.arg("--input").arg(p);
        } else {
            cmd.arg("--input").arg(fs::canonicalize(p)?);
        }
    }
    if let Some(p) = out {
        cmd.arg("--output").arg(p);
    }
    let raw = serde_json::to_vec(&request)?;
    if raw.len() > 1 << 20 {
        return Err(invalid("Archive request too large"));
    }
    let mut child = Running(
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let mut stdin = child
        .0
        .stdin
        .take()
        .ok_or_else(|| error("Worker pipe unavailable"))?;
    thread::Builder::new()
        .name("archive-request".into())
        .spawn(move || {
            let _ = stdin.write_all(&raw);
        })?;
    let stdout = child
        .0
        .stdout
        .take()
        .ok_or_else(|| error("Worker pipe unavailable"))?;
    let (tx, rx) = mpsc::sync_channel(2);
    thread::Builder::new()
        .name("archive-response".into())
        .spawn(move || {
            let result = frames(stdout, |item| tx.send(Ok(item)).is_ok());
            if let Err(e) = result {
                let _ = tx.send(Err(e));
            }
        })?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok((b'!', d))) => return Err(backend_error(&d)),
            Ok(Ok((b'Z', _))) => break,
            Ok(Ok((t, d))) => callback(t, &d)?,
            Ok(Err(e)) => return Err(e),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(error("Archive worker stopped"));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    loop {
        if let Some(status) = child.0.try_wait()? {
            return if status.success() {
                Ok(())
            } else {
                Err(error("Archive worker did not complete"))
            };
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        thread::sleep(Duration::from_millis(20));
    }
}
pub(super) fn parts(path: &Path) -> io::Result<Vec<PathBuf>> {
    let name = path
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| invalid("Invalid archive name"))?;
    let lower = name.to_ascii_lowercase();
    if let Some(stem) = lower.strip_suffix(".rar")
        && let Some((base, digits)) = stem.rsplit_once(".part")
        && !base.is_empty()
        && !digits.is_empty()
        && digits.len() <= 8
        && digits.bytes().all(|n| n.is_ascii_digit())
    {
        let prefix = format!("{base}.part");
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut vols = std::collections::BTreeMap::new();
        for row in fs::read_dir(dir)? {
            let row = row?;
            let file = row.file_name();
            let Some(name) = file.to_str() else { continue };
            let name = name.to_ascii_lowercase();
            if let Some(d) = name
                .strip_prefix(&prefix)
                .and_then(|s| s.strip_suffix(".rar"))
                && !d.is_empty()
                && d.len() <= 8
                && d.bytes().all(|b| b.is_ascii_digit())
            {
                let idx = d
                    .parse::<usize>()
                    .map_err(|_| invalid("Invalid RAR part"))?;
                if idx == 0 || vols.len() >= 2048 || vols.insert(idx, row.path()).is_some() {
                    return Err(invalid("Ambiguous RAR volumes"));
                }
            }
        }
        if vols.is_empty() || vols.keys().copied().ne(1..=vols.len()) {
            return Err(error("Missing RAR volume"));
        }
        return Ok(vols.into_values().collect());
    }
    let Some((base, suffix)) = name.rsplit_once('.') else {
        return Ok(vec![path.to_owned()]);
    };
    let classic = |s: &str| {
        let b = s.as_bytes();
        if b.len() != 3 || !(b'r'..=b'z').contains(&b[0]) || !b[1..].iter().all(u8::is_ascii_digit)
        {
            None
        } else {
            Some(
                2 + usize::from(b[0] - b'r') * 100
                    + usize::from(b[1] - b'0') * 10
                    + usize::from(b[2] - b'0'),
            )
        }
    };
    if suffix.eq_ignore_ascii_case("rar") || classic(&suffix.to_ascii_lowercase()).is_some() {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut vols = std::collections::BTreeMap::new();
        for row in fs::read_dir(dir)? {
            let row = row?;
            let file = row.file_name();
            let Some((root, ext)) = file.to_str().and_then(|n| n.rsplit_once('.')) else {
                continue;
            };
            if !root.eq_ignore_ascii_case(base) {
                continue;
            }
            let ext = ext.to_ascii_lowercase();
            if let Some(idx) = if ext == "rar" { Some(1) } else { classic(&ext) }
                && vols.insert(idx, row.path()).is_some()
            {
                return Err(invalid("Ambiguous RAR volumes"));
            }
        }
        if vols.is_empty() || vols.keys().copied().ne(1..=vols.len()) {
            return Err(error("Missing RAR volume"));
        }
        return Ok(vols.into_values().collect());
    }
    if suffix.len() != 3
        || !suffix.bytes().all(|c| c.is_ascii_digit())
        || !base.to_ascii_lowercase().ends_with(".7z")
    {
        return Ok(vec![path.to_owned()]);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let prefix = format!("{base}.");
    let mut volumes = std::collections::BTreeMap::new();
    for f in fs::read_dir(parent)? {
        let f = f?;
        let n = f.file_name();
        let Some(s) = n.to_str().and_then(|n| n.strip_prefix(&prefix)) else {
            continue;
        };
        if s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()) {
            let n = s.parse::<usize>().map_err(|_| invalid("Invalid volume"))?;
            volumes.insert(n, f.path());
        }
    }
    if volumes.is_empty() || volumes.keys().copied().ne(1..=volumes.len()) {
        return Err(error("Missing archive volume"));
    }
    Ok(volumes.into_values().collect())
}
