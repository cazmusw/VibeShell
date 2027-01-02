//! Linux storage primitives. Callers own descriptor scope, allowlist, locks,
//! installed-system exclusion and CAS. No path-based write or executable API.
mod stage;
use sha2::{Digest, Sha256};
pub use stage::stage_manifest;
use std::ffi::CString;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Error};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Component, Path};

pub const JSON_LIMIT: u64 = 8 * 1024 * 1024;
pub const SNAPSHOT_LIMIT: u64 = 512 * 1024 * 1024;
const DIR: i32 = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
fn err(n: i32) -> Error {
    Error::from_raw_os_error(n)
}

pub fn open_directory(path: &Path) -> io::Result<OwnedFd> {
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return Err(err(libc::EINVAL));
    }
    let mut opened: OwnedFd = OpenOptions::new()
        .read(true)
        .custom_flags(DIR)
        .open("/")?
        .into();
    for component in parts {
        let Component::Normal(name) = component else {
            return Err(err(libc::EINVAL));
        };
        let name = CString::new(name.as_bytes()).map_err(|_| err(libc::EINVAL))?;
        // Directory handles are relative to the preceding, already-open inode.
        let fd = unsafe { libc::openat(opened.as_raw_fd(), name.as_ptr(), DIR | libc::O_RDONLY) };
        if fd < 0 {
            return Err(Error::last_os_error());
        }
        // Safety: openat returned a new descriptor, now uniquely owned.
        opened = unsafe { OwnedFd::from_raw_fd(fd) };
    }
    Ok(opened)
}

type Stamp = (u64, u64, u32, u64, i64, i64, i64, i64);
fn stamp(m: &Metadata) -> Stamp {
    (
        m.dev(),
        m.ino(),
        m.mode(),
        m.size(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    )
}
fn regular(f: &File, limit: u64) -> io::Result<Metadata> {
    let m = f.metadata()?;
    if !m.is_file() {
        return Err(err(libc::EINVAL));
    }
    if m.size() > limit {
        return Err(err(libc::EFBIG));
    }
    Ok(m)
}
fn read_at_retry(file: &File, out: &mut [u8], offset: u64) -> io::Result<usize> {
    loop {
        match file.read_at(out, offset) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            r => return r,
        }
    }
}
fn unchanged(file: &File, before: &Metadata) -> io::Result<()> {
    if stamp(&file.metadata()?) != stamp(before) {
        Err(err(libc::ESTALE))
    } else {
        Ok(())
    }
}

pub fn read_regular(fd: BorrowedFd<'_>, out: &mut [u8], max: u64) -> io::Result<usize> {
    read_regular_inner(fd, out, max, || {})
}
fn read_regular_inner(
    fd: BorrowedFd<'_>,
    out: &mut [u8],
    max: u64,
    mut after_chunk: impl FnMut(),
) -> io::Result<usize> {
    if max > JSON_LIMIT || out.len() as u64 > max + 1 || out.is_empty() {
        return Err(err(libc::EINVAL));
    }
    let file = File::from(fd.try_clone_to_owned()?);
    let initial = regular(&file, max)?;
    if initial.size() >= out.len() as u64 {
        return Err(err(libc::ESTALE));
    }
    let mut n = 0usize;
    loop {
        let read = read_at_retry(&file, &mut out[n..], n as u64)?;
        if read == 0 {
            break;
        }
        n += read;
        after_chunk();
        if n == out.len() {
            return Err(err(libc::ESTALE));
        }
    }
    unchanged(&file, &initial)?;
    if n as u64 != initial.size() {
        return Err(err(libc::ESTALE));
    }
    Ok(n)
}

pub fn hash_copy(
    source: BorrowedFd<'_>,
    sink: Option<BorrowedFd<'_>>,
    limit: u64,
) -> io::Result<(u64, [u8; 32])> {
    hash_copy_inner(source, sink, limit, || {})
}
fn hash_copy_inner(
    source: BorrowedFd<'_>,
    sink: Option<BorrowedFd<'_>>,
    limit: u64,
    mut after_chunk: impl FnMut(),
) -> io::Result<(u64, [u8; 32])> {
    if limit > SNAPSHOT_LIMIT {
        return Err(err(libc::EINVAL));
    }
    let file = File::from(source.try_clone_to_owned()?);
    let initial = regular(&file, limit)?;
    let dest = sink
        .map(|fd| fd.try_clone_to_owned().map(File::from))
        .transpose()?;
    if let Some(dest) = &dest {
        let s = dest.metadata()?;
        // The only write endpoint is an already-created, private empty file;
        // never reuse a source inode, existing content or a special file.
        if !s.is_file()
            || s.size() != 0
            || s.nlink() != 1
            || s.mode() & 0o077 != 0
            || s.uid() != unsafe { libc::geteuid() }
            || (s.dev(), s.ino()) == (initial.dev(), initial.ino())
        {
            return Err(err(libc::EINVAL));
        }
    }
    let mut out = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut offset = 0u64;
    loop {
        let count = read_at_retry(&file, &mut buf, offset)?;
        if count == 0 {
            break;
        }
        let end = offset
            .checked_add(count as u64)
            .ok_or_else(|| err(libc::EFBIG))?;
        if end > limit {
            return Err(err(libc::EFBIG));
        }
        out.update(&buf[..count]);
        if let Some(dest) = &dest {
            dest.write_all_at(&buf[..count], offset)?;
        }
        offset = end;
        after_chunk();
    }
    unchanged(&file, &initial)?;
    if offset != initial.size() {
        return Err(err(libc::ESTALE));
    }
    if let Some(dest) = &dest {
        let s = dest.metadata()?;
        if s.size() != offset
            || s.nlink() != 1
            || s.mode() & 0o077 != 0
            || s.uid() != unsafe { libc::geteuid() }
        {
            return Err(err(libc::ESTALE));
        }
    }
    Ok((offset, out.finalize().into()))
}

fn neg(e: Error) -> i64 {
    -i64::from(e.raw_os_error().unwrap_or(libc::EIO))
}
fn valid_fd(fd: i32) -> bool {
    fd >= 0 && unsafe { libc::fcntl(fd, libc::F_GETFD) } >= 0
}

/// Open an absolute directory. Success transfers ownership of the returned fd.
/// # Safety
/// Caller must supply a live, readable path byte slice of exactly `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn mosaic_storage_open_directory_v1(path: *const u8, len: usize) -> i64 {
    if path.is_null() || len == 0 || len > 65536 {
        return -i64::from(libc::EINVAL);
    }
    let path = Path::new(std::ffi::OsStr::from_bytes(unsafe {
        std::slice::from_raw_parts(path, len)
    }));
    match open_directory(path) {
        Ok(fd) => i64::from(fd.into_raw_fd()),
        Err(e) => neg(e),
    }
}
/// Read caller's already-open regular file at offset zero, bounded by the JSON
/// budget. Success returns length; fd and allocated output remain caller-owned.
/// # Safety
/// Caller keeps fd open throughout and provides a writable allocation of cap bytes.
#[no_mangle]
pub unsafe extern "C" fn mosaic_storage_read_regular_v1(
    fd: i32,
    out: *mut u8,
    cap: usize,
    max: u64,
) -> i64 {
    if !valid_fd(fd) || out.is_null() || cap == 0 || cap as u64 > JSON_LIMIT + 1 {
        return -i64::from(libc::EINVAL);
    }
    let result = read_regular(
        unsafe { BorrowedFd::borrow_raw(fd) },
        unsafe { std::slice::from_raw_parts_mut(out, cap) },
        max,
    );
    match result {
        Ok(n) => n as i64,
        Err(e) => neg(e),
    }
}
/// Hash a caller-selected regular source and optionally copy to a newly-created
/// private sink descriptor. No ambient path or privilege is accepted.
/// # Safety
/// Source and (if nonnegative) sink must stay open; digest points to 32 writable bytes.
#[no_mangle]
pub unsafe extern "C" fn mosaic_storage_hash_copy_v1(
    source: i32,
    sink: i32,
    limit: u64,
    digest: *mut u8,
) -> i64 {
    if !valid_fd(source) || sink < -1 || (sink >= 0 && !valid_fd(sink)) || digest.is_null() {
        return -i64::from(libc::EINVAL);
    }
    let result = hash_copy(
        unsafe { BorrowedFd::borrow_raw(source) },
        (sink >= 0).then(|| unsafe { BorrowedFd::borrow_raw(sink) }),
        limit,
    );
    match result {
        Ok((n, bytes)) => {
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), digest, 32) };
            n as i64
        }
        Err(e) => neg(e),
    }
}

/// Stage reviewed content in an already-created descriptor. Does not publish.
/// # Safety
/// Caller keeps both file descriptors open and provides len readable bytes.
#[no_mangle]
pub unsafe extern "C" fn mosaic_storage_stage_manifest_v1(
    source: i32,
    sink: i32,
    data: *const u8,
    len: usize,
) -> i64 {
    if !valid_fd(source) || !valid_fd(sink) || data.is_null() || len as u64 > JSON_LIMIT {
        return -i64::from(libc::EINVAL);
    }
    let result = stage_manifest(
        unsafe { BorrowedFd::borrow_raw(source) },
        unsafe { BorrowedFd::borrow_raw(sink) },
        unsafe { std::slice::from_raw_parts(data, len) },
    );
    match result {
        Ok(()) => 0,
        Err(e) => neg(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd;
    #[test]
    fn actual_inode_write_between_read_and_identity_compare_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("json");
        std::fs::write(&path, b"{ \"a\":1 }").unwrap();
        let source = File::open(&path).unwrap();
        let mut out = [0u8; 32];
        let mut changed = false;
        let result = read_regular_inner(source.as_fd(), &mut out, 64, || {
            if !changed {
                std::fs::write(&path, b"{ \"a\":2 }").unwrap();
                changed = true;
            }
        });
        assert!(changed);
        assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::ESTALE));
        assert_eq!(std::fs::read(path).unwrap(), b"{ \"a\":2 }");
    }
    #[test]
    fn actual_inode_write_during_stream_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("source");
        std::fs::write(&path, vec![42u8; 160000]).unwrap();
        let source = File::open(&path).unwrap();
        let mut writer = OpenOptions::new().write(true).open(&path).unwrap();
        let out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(root.path().join("target"))
            .unwrap();
        let mut real_change = false;
        let result = hash_copy_inner(source.as_fd(), Some(out.as_fd()), 200000, || {
            if !real_change {
                use std::io::Write;
                writer.write_all(&[1, 2, 3]).unwrap();
                writer.sync_all().unwrap();
                real_change = true;
            }
        });
        assert!(real_change);
        assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::ESTALE));
        assert_eq!(&std::fs::read(path).unwrap()[..3], &[1, 2, 3]);
    }
}

pub mod project_files;

pub mod snapshot;

pub mod journal;
