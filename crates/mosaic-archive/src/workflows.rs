//! Auditable archive operations. Member labels are never executed or passed as filenames
//! to external applications; every materialization is bounded and explicitly requested.
mod analysis;
mod editing;
mod service;
mod transfer;
use crate::backend::{self, Entry, Event};
pub use analysis::*;
pub use editing::*;
pub use service::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tempfile::{NamedTempFile, TempDir};
pub use transfer::*;

pub const TEXT_LIMIT: usize = 256 * 1024;
pub const MEDIA_LIMIT: usize = 8 * 1024 * 1024;
pub const NESTED_LIMIT: usize = 64 * 1024 * 1024;
pub const NESTED_DEPTH: usize = 3;
const WORK_LIMIT: u64 = 4 * 1024 * 1024 * 1024;
const ENTRY_LIMIT: usize = 250_000;
pub(super) fn err(s: &str) -> io::Error {
    io::Error::other(s)
}
pub(super) fn check(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"))
    } else {
        Ok(())
    }
}
pub fn selected(
    path: &Path,
    member: &Path,
    pw: Option<&str>,
    cancel: &AtomicBool,
) -> io::Result<Entry> {
    let cat = backend::inspect(path, pw, cancel)?;
    let mut list = cat
        .entries
        .into_iter()
        .filter(|e| Path::new(&e.path) == member);
    let ent = list
        .next()
        .ok_or_else(|| err("Member is no longer present"))?;
    if list.next().is_some() || ent.kind != "file" {
        return Err(err("Select one unambiguous regular file"));
    }
    Ok(ent)
}
/// Actual output is capped even if declared sizes are misleading. Paths and IDs are
/// checked again during decoding so stale selections never silently read another file.
fn stream_one(
    path: &Path,
    e: &Entry,
    pw: Option<&str>,
    cancel: &AtomicBool,
    w: &mut dyn Write,
    limit: u64,
    prefix: bool,
) -> io::Result<bool> {
    let mut opened = false;
    let mut ended = false;
    let mut seen = 0_u64;
    let mut truncated = false;
    let limits = crate::security::Limits {
        max_bytes: limit.saturating_add(131072),
        max_file_bytes: limit.saturating_add(131072),
        timeout_seconds: if limit <= NESTED_LIMIT as u64 {
            30
        } else {
            1800
        },
        ..Default::default()
    };
    let result =
        backend::visit_with_limits(path, Some(&[e.id]), pw, cancel, &limits, &mut |event| {
            check(cancel)?;
            match event {
                Event::Entry(x) => {
                    if opened || x.id != e.id || x.path != e.path || x.kind != "file" {
                        return Err(err("Archive member changed"));
                    }
                    opened = true;
                }
                Event::Data(b) => {
                    if !opened || ended {
                        return Err(err("Unexpected member data"));
                    }
                    let left = limit.saturating_sub(seen);
                    if b.len() as u64 > left {
                        if !prefix {
                            return Err(err("Member exceeds operation limit"));
                        }
                        w.write_all(&b[..left as usize])?;
                        truncated = true;
                        return Err(err("Preview prefix complete"));
                    }
                    w.write_all(b)?;
                    seen += b.len() as u64;
                }
                Event::End => {
                    ended = true;
                }
            }
            Ok(())
        });
    check(cancel)?;
    if truncated {
        return Ok(true);
    }
    result?;
    if !opened || !ended || e.size.is_some_and(|s| s != seen) {
        return Err(err("Member incomplete or changed"));
    }
    Ok(false)
}
pub fn member_bytes(
    path: &Path,
    e: &Entry,
    pw: Option<&str>,
    cancel: &AtomicBool,
    limit: usize,
    prefix: bool,
) -> io::Result<(Vec<u8>, bool)> {
    if !prefix && e.size.is_some_and(|s| s > limit as u64) {
        return Err(err("Member exceeds operation limit"));
    }
    let mut data = Vec::new();
    let trunc = stream_one(path, e, pw, cancel, &mut data, limit as u64, prefix)?;
    Ok((data, trunc))
}
pub fn open_nested(
    path: &Path,
    e: &Entry,
    depth: usize,
    pw: Option<&str>,
    cancel: &AtomicBool,
) -> io::Result<(TempDir, PathBuf, String)> {
    if depth >= NESTED_DEPTH {
        return Err(err("Maximum nested archive depth: 3"));
    }
    if e.size.is_some_and(|s| s > NESTED_LIMIT as u64) {
        return Err(err("Nested archive exceeds 64 MiB limit"));
    }
    let dir = tempfile::Builder::new()
        .prefix("mosaic-nested-")
        .tempdir()?;
    let output = dir.path().join("archive");
    let mut out = File::create_new(&output)?;
    stream_one(path, e, pw, cancel, &mut out, NESTED_LIMIT as u64, false)?;
    drop(out);
    backend::inspect(&output, None, cancel)?;
    Ok((dir, output, e.path.clone()))
}
fn regular(p: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(
            rustix::fs::OFlags::NOFOLLOW.bits() as i32 | rustix::fs::OFlags::NONBLOCK.bits() as i32,
        )
        .open(p)?;
    if !f.metadata()?.is_file() {
        return Err(err("Expected a regular file"));
    }
    Ok(f)
}
fn copy_cancel(mut r: impl Read, mut w: impl Write, c: &AtomicBool) -> io::Result<u64> {
    let mut buf = [0; 65536];
    let mut len = 0;
    loop {
        check(c)?;
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        w.write_all(&buf[..n])?;
        len += n as u64
    }
    Ok(len)
}
fn digest_file(p: &Path, c: &AtomicBool) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut f = regular(p)?;
    let mut buf = [0; 65536];
    loop {
        check(c)?;
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hex_bytes(&hash.finalize()))
}
fn new_dest(path: &Path) -> io::Result<&Path> {
    if path.file_name().is_none() || path.symlink_metadata().is_ok() {
        return Err(err(
            "Choose a new output path; existing items are never replaced",
        ));
    }
    path.parent()
        .filter(|d| d.is_dir())
        .ok_or_else(|| err("Destination folder is missing"))
}

fn hex_bytes(v: &[u8]) -> String {
    v.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests;
