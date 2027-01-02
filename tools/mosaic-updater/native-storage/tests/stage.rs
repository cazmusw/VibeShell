use mosaic_updater_storage::stage_manifest;
use std::ffi::CString;
use std::fs::{File, OpenOptions, Permissions};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use tempfile::tempdir;
fn fixture_sink(path: &std::path::Path) -> File {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap()
}
#[test]
fn stage_preserves_exact_bytes_identity_metadata_and_xattr() {
    let root = tempdir().unwrap();
    let source = root.path().join("source");
    let staged = root.path().join("candidate");
    std::fs::write(&source, b"old").unwrap();
    std::fs::set_permissions(&source, Permissions::from_mode(0o640)).unwrap();
    let src = File::open(&source).unwrap();
    let dest = fixture_sink(&staged);
    let name = CString::new("user.mosaic_test").unwrap();
    let attr = b"\0private\xff";
    let xattr = unsafe {
        libc::fsetxattr(
            src.as_raw_fd(),
            name.as_ptr(),
            attr.as_ptr().cast(),
            attr.len(),
            0,
        )
    };
    if xattr < 0 {
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ENOTSUP)
        );
    }
    let bytes = b"{ \"opaque\": 1.12345678901234567890123456789012345 }\r\n";
    match stage_manifest(src.as_fd(), dest.as_fd(), bytes) {
        Ok(()) => {
            assert_eq!(std::fs::read(&staged).unwrap(), bytes);
            let a = src.metadata().unwrap();
            let b = dest.metadata().unwrap();
            assert_eq!(
                (a.uid(), a.gid(), a.mode() & 0o7777),
                (b.uid(), b.gid(), b.mode() & 0o7777)
            );
            if xattr == 0 {
                let mut out = [0u8; 32];
                let n = unsafe {
                    libc::fgetxattr(
                        dest.as_raw_fd(),
                        name.as_ptr(),
                        out.as_mut_ptr().cast(),
                        out.len(),
                    )
                };
                assert_eq!(n, attr.len() as isize);
                assert_eq!(&out[..n as usize], attr);
            }
        }
        Err(e) => {
            assert_eq!(xattr, -1);
            assert_eq!(e.raw_os_error(), Some(libc::ENOTSUP));
            eprintln!("Filesystem xattrs unsupported; stage fails closed.")
        }
    }
    assert_eq!(std::fs::read(source).unwrap(), b"old");
}
#[test]
fn non_private_or_linked_source_never_writes_stage() {
    let root = tempdir().unwrap();
    let source = root.path().join("source");
    let destpath = root.path().join("dest");
    std::fs::write(&source, b"old").unwrap();
    let src = File::open(&source).unwrap();
    let dest = fixture_sink(&destpath);
    std::fs::hard_link(&source, root.path().join("alias")).unwrap();
    assert!(stage_manifest(src.as_fd(), dest.as_fd(), b"new").is_err());
    assert_eq!(dest.metadata().unwrap().len(), 0);
    std::fs::remove_file(root.path().join("alias")).unwrap();
    std::fs::set_permissions(&destpath, Permissions::from_mode(0o644)).unwrap();
    assert!(stage_manifest(src.as_fd(), dest.as_fd(), b"new").is_err());
    assert_eq!(dest.metadata().unwrap().len(), 0);
    assert_eq!(std::fs::read(source).unwrap(), b"old");
}
