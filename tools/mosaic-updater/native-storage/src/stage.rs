//! Prepare a manifest replacement inode. The caller owns the locked directory,
//! original byte comparison, namespace exchange, rollback and cleanup.
use super::{err, regular, unchanged, JSON_LIMIT};
use std::collections::BTreeSet;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Error};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt};

const XATTR_LIMIT: usize = 64 * 1024;
fn bounded_length(n: isize) -> io::Result<usize> {
    if n < 0 {
        return Err(Error::last_os_error());
    }
    let n = n as usize;
    if n > XATTR_LIMIT {
        return Err(err(libc::E2BIG));
    }
    Ok(n)
}
fn names(file: &File) -> io::Result<BTreeSet<CString>> {
    let fd = file.as_raw_fd();
    let size = bounded_length(unsafe { libc::flistxattr(fd, std::ptr::null_mut(), 0) })?;
    if size == 0 {
        return Ok(BTreeSet::new());
    }
    let mut buffer = vec![0u8; size];
    let actual = bounded_length(unsafe { libc::flistxattr(fd, buffer.as_mut_ptr().cast(), size) })?;
    if actual != size || buffer.last() != Some(&0) {
        return Err(err(libc::ESTALE));
    }
    let mut out = BTreeSet::new();
    for name in buffer[..actual - 1].split(|&c| c == 0) {
        if name.is_empty() || !out.insert(CString::new(name).map_err(|_| err(libc::EINVAL))?) {
            return Err(err(libc::EINVAL));
        }
    }
    Ok(out)
}
fn get(file: &File, name: &CStr) -> io::Result<Vec<u8>> {
    let fd = file.as_raw_fd();
    let size =
        bounded_length(unsafe { libc::fgetxattr(fd, name.as_ptr(), std::ptr::null_mut(), 0) })?;
    let mut value = vec![0u8; size];
    let actual = bounded_length(unsafe {
        libc::fgetxattr(fd, name.as_ptr(), value.as_mut_ptr().cast(), size)
    })?;
    if actual != size {
        return Err(err(libc::ESTALE));
    }
    Ok(value)
}
fn copy_attributes(src: &File, dest: &File) -> io::Result<()> {
    let source_names = names(src)?;
    // A parent directory may have created an inherited ACL on the brand-new
    // output. Remove only attributes absent on the original, not source attrs.
    // If the filesystem refuses this exact restoration, do not publish.
    for attr in names(dest)?.difference(&source_names) {
        if unsafe { libc::fremovexattr(dest.as_raw_fd(), attr.as_ptr()) } != 0 {
            return Err(Error::last_os_error());
        }
    }

    for attr in &source_names {
        let value = get(src, attr)?;
        if unsafe {
            libc::fsetxattr(
                dest.as_raw_fd(),
                attr.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
            )
        } != 0
        {
            return Err(Error::last_os_error());
        }
        if get(dest, attr)? != value {
            return Err(err(libc::EIO));
        }
    }
    Ok(())
}
pub(super) fn verify_attributes(src: &File, dest: &File) -> io::Result<()> {
    let source_names = names(src)?;
    if names(dest)? != source_names {
        return Err(err(libc::ESTALE));
    }
    // ACL and mode can interact. Re-read all attributes under the final
    // descriptor stamps after fsync, not just at an earlier fsetxattr.
    for attr in &source_names {
        if get(src, attr)? != get(dest, attr)? {
            return Err(err(libc::ESTALE));
        }
    }
    Ok(())
}

pub fn stage_manifest(
    source: BorrowedFd<'_>,
    sink: BorrowedFd<'_>,
    content: &[u8],
) -> io::Result<()> {
    stage_inner(source, sink, content, || {})
}
fn stage_inner(
    source: BorrowedFd<'_>,
    sink: BorrowedFd<'_>,
    content: &[u8],
    after_stage: impl FnOnce(),
) -> io::Result<()> {
    if content.len() as u64 > JSON_LIMIT {
        return Err(err(libc::EFBIG));
    }
    let src = File::from(source.try_clone_to_owned()?);
    let dst = File::from(sink.try_clone_to_owned()?);
    let a = regular(&src, JSON_LIMIT)?;
    let b = dst.metadata()?;
    let uid = unsafe { libc::geteuid() };
    if a.uid() != uid
        || a.nlink() != 1
        || b.uid() != uid
        || b.nlink() != 1
        || b.mode() & 0o077 != 0
        || !b.is_file()
        || b.size() != 0
        || (a.dev(), a.ino()) == (b.dev(), b.ino())
    {
        return Err(err(libc::EINVAL));
    }
    // Output must be a pre-opened, new private inode. No namespace operation
    // occurs here, including on failure. Caller retains both paths.
    dst.write_all_at(content, 0)?;
    if b.gid() != a.gid()
        && unsafe { libc::fchown(dst.as_raw_fd(), !0 as libc::uid_t, a.gid()) } != 0
    {
        return Err(Error::last_os_error());
    }
    // Linux mode bits and access ACL are interdependent. Preserve the same
    // ordering as project_storage.replace_at: group, mode, then exact xattrs.
    dst.set_permissions(std::fs::Permissions::from_mode(a.mode() & 0o7777))?;
    copy_attributes(&src, &dst)?;
    dst.sync_all()?;
    after_stage();
    unchanged(&src, &a)?;
    let now = dst.metadata()?;
    verify_attributes(&src, &dst)?;
    if now.size() != content.len() as u64
        || now.nlink() != 1
        || now.uid() != a.uid()
        || now.gid() != a.gid()
        || now.mode() & 0o7777 != a.mode() & 0o7777
        || (now.dev(), now.ino()) != (b.dev(), b.ino())
    {
        return Err(err(libc::ESTALE));
    }
    // Re-read the destination through the original descriptor. No recovery
    // pathname or externally supplied attestation can stand in for these bytes.
    let mut offset = 0usize;
    let mut buffer = [0u8; 65536];
    while offset < content.len() {
        let end = (offset + buffer.len()).min(content.len());
        dst.read_exact_at(&mut buffer[..end - offset], offset as u64)?;
        if buffer[..end - offset] != content[offset..end] {
            return Err(err(libc::ESTALE));
        }
        offset = end;
    }
    unchanged(&dst, &now)?;
    unchanged(&src, &a)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs::OpenOptions, os::fd::AsFd, os::unix::fs::OpenOptionsExt};
    #[test]
    fn actual_xattr_only_mutation_after_fsync_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("old");
        std::fs::write(&path, b"old").unwrap();
        let src = File::open(&path).unwrap();
        let dst = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(root.path().join("stage"))
            .unwrap();
        let attr = CString::new("user.mosaic_metadata").unwrap();
        if unsafe {
            libc::fsetxattr(
                src.as_raw_fd(),
                attr.as_ptr(),
                b"value".as_ptr().cast(),
                5,
                0,
            )
        } != 0
        {
            assert_eq!(Error::last_os_error().raw_os_error(), Some(libc::ENOTSUP));
            return; // Real xattr-capable fixture is also required outside Nix; no fabricated ACL.
        }
        let result = stage_inner(src.as_fd(), dst.as_fd(), b"draft", || {
            assert_eq!(
                unsafe {
                    libc::fsetxattr(
                        dst.as_raw_fd(),
                        attr.as_ptr(),
                        b"other".as_ptr().cast(),
                        5,
                        0,
                    )
                },
                0
            );
        });
        assert!(result.is_err(), "changed metadata must not be approved");
        assert_eq!(std::fs::read(path).unwrap(), b"old");
    }
    #[test]
    fn actual_source_mutation_after_staging_prevents_publication() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("old");
        std::fs::write(&path, b"old").unwrap();
        let src = File::open(&path).unwrap();
        let dst = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(root.path().join("staged"))
            .unwrap();
        let moved = std::cell::Cell::new(false);
        let result = stage_inner(src.as_fd(), dst.as_fd(), b"draft", || {
            std::fs::write(&path, b"new").unwrap();
            moved.set(true);
        });
        if !moved.get() {
            // On filesystem with xattr queries unavailable, there is no staged
            // result to publish at all. The ordinary-ACL fixture runs separately.
            assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::ENOTSUP));
            assert_eq!(std::fs::read(path).unwrap(), b"old");
            return;
        }
        assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::ESTALE));
        assert_eq!(std::fs::read(path).unwrap(), b"new");
    }
}
