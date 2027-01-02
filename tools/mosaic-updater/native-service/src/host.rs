//! Reads are rooted by the caller in a trusted, non-writable directory.
use crate::R;
use std::{
    fs::OpenOptions,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
pub fn protected(path: &Path, uid: u32, limit: u64) -> R<Vec<u8>> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "trust-unavailable")?;
    let m = f.metadata().map_err(|_| "read-failed")?;
    if !m.is_file() || m.uid() != uid || m.mode() & 0o022 != 0 || m.nlink() != 1 || m.len() > limit
    {
        return Err("untrusted-input");
    }
    let mut out = Vec::new();
    f.take(limit + 1)
        .read_to_end(&mut out)
        .map_err(|_| "read-failed")?;
    if out.len() as u64 > limit {
        return Err("input-too-large");
    }
    Ok(out)
}
pub fn store_path(s: &str) -> bool {
    let Some(p) = s.strip_prefix("/nix/store/") else {
        return false;
    };
    let Some((hash, name)) = p.split_once('-') else {
        return false;
    };
    hash.len() == 32
        && hash
            .bytes()
            .all(|b| b"0123456789abcdfghijklmnpqrsvwxyz".contains(&b))
        && !name.is_empty()
        && name.len() <= 211
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-._?=".contains(&b))
}
