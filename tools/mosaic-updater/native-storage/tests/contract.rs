use mosaic_updater_storage::{hash_copy, open_directory, read_regular};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::fs::{symlink, OpenOptionsExt, PermissionsExt};
use tempfile::tempdir;
#[test]
fn absolute_directory_walk_rejects_link_and_parent_component() {
    let root = tempdir().unwrap();
    let dir = root.path().join("проект с пробелами");
    std::fs::create_dir(&dir).unwrap();
    symlink(&dir, root.path().join("alias")).unwrap();
    assert!(open_directory(&dir).is_ok());
    assert!(open_directory(&root.path().join("alias")).is_err());
    assert!(open_directory(&dir.join("../проект с пробелами")).is_err());
}
#[test]
fn exact_bounded_read_and_non_regular_refusal() {
    let root = tempdir().unwrap();
    let path = root.path().join("source");
    let bytes = b"{ \"unknown\": 1.1234567890123456789 }\r\n";
    std::fs::write(&path, bytes).unwrap();
    let f = File::open(&path).unwrap();
    let mut out = vec![0; bytes.len() + 1];
    let len = read_regular(f.as_fd(), &mut out, bytes.len() as u64).unwrap();
    assert_eq!(&out[..len], bytes);
    assert_eq!(
        read_regular(f.as_fd(), &mut out[..5], 4)
            .unwrap_err()
            .raw_os_error(),
        Some(libc::EFBIG)
    );
    let dir = File::open(root.path()).unwrap();
    assert_eq!(
        read_regular(dir.as_fd(), &mut out, bytes.len() as u64)
            .unwrap_err()
            .raw_os_error(),
        Some(libc::EINVAL)
    );
}
#[test]
fn stream_hash_copy_has_exact_digest_and_limit() {
    let root = tempdir().unwrap();
    let path = root.path().join("source");
    let bytes = (0..200003).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    std::fs::write(&path, &bytes).unwrap();
    let f = File::open(&path).unwrap();
    let out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(root.path().join("out"))
        .unwrap();
    let (n, digest) = hash_copy(f.as_fd(), Some(out.as_fd()), bytes.len() as u64).unwrap();
    assert_eq!(n, bytes.len() as u64);
    assert_eq!(digest, Sha256::digest(&bytes)[..]);
    assert_eq!(std::fs::read(root.path().join("out")).unwrap(), bytes);
    assert_eq!(
        hash_copy(f.as_fd(), None, 4).unwrap_err().raw_os_error(),
        Some(libc::EFBIG)
    );
    assert_eq!(
        hash_copy(f.as_fd(), Some(out.as_fd()), bytes.len() as u64)
            .unwrap_err()
            .raw_os_error(),
        Some(libc::EINVAL)
    );
    let mut same = OpenOptions::new().write(true).open(&path).unwrap();
    assert!(hash_copy(f.as_fd(), Some(same.as_fd()), bytes.len() as u64).is_err());
    same.flush().unwrap();
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn copy_refuses_non_private_new_sink() {
    let root = tempdir().unwrap();
    let source = root.path().join("source");
    std::fs::write(&source, b"private bytes").unwrap();
    let f = File::open(&source).unwrap();
    let target = root.path().join("target");
    let dest = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        hash_copy(f.as_fd(), Some(dest.as_fd()), 64)
            .unwrap_err()
            .raw_os_error(),
        Some(libc::EINVAL)
    );
    assert_eq!(dest.metadata().unwrap().len(), 0);
}
