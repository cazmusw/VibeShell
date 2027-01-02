use mosaic_updater_storage::project_files::*;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
fn tree() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("settings")).unwrap();
    fs::write(t.path().join("settings/package-sources.json"), b"before").unwrap();
    fs::write(t.path().join("flake.lock"), b"lock").unwrap();
    t
}
#[test]
fn exact_source_and_lock() {
    let t = tree();
    assert_eq!(read_lock(t.path()).unwrap(), b"lock");
    let r = read_manifest_revision(t.path()).unwrap();
    assert_eq!(r.bytes(), b"before");
    save_manifest(t.path(), &r, b"after").unwrap();
    assert_eq!(read_manifest(t.path()).unwrap(), b"after");
    assert!(save_manifest(t.path(), &r, b"again").is_err());
    assert_eq!(fs::read_dir(t.path().join("settings")).unwrap().count(), 1)
}
#[test]
fn same_bytes_replacement_is_stale() {
    let t = tree();
    let p = t.path().join("settings/package-sources.json");
    let r = read_manifest_revision(t.path()).unwrap();
    fs::rename(&p, p.with_extension("bak")).unwrap();
    fs::write(&p, b"before").unwrap();
    assert!(save_manifest(t.path(), &r, b"again").is_err());
    assert_eq!(fs::read(&p).unwrap(), b"before");
}
#[test]
fn readonly_mode_and_metadata() {
    let t = tree();
    let p = t.path().join("settings/package-sources.json");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o640)).unwrap();
    let r = read_manifest_revision(t.path()).unwrap();
    save_manifest(t.path(), &r, b"after").unwrap();
    assert_eq!(
        fs::metadata(&p).unwrap().permissions().mode() & 0o777,
        0o640
    );
}
#[test]
fn rejects_symlinks_hardlinks_and_held_project_lock() {
    use std::os::fd::AsRawFd;
    let t = tree();
    let p = t.path().join("settings/package-sources.json");
    let r = read_manifest_revision(t.path()).unwrap();
    let f = fs::File::open(t.path()).unwrap();
    assert_eq!(
        unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    assert!(save_manifest(t.path(), &r, b"after").is_err());
    drop(f);
    fs::hard_link(&p, p.with_extension("link")).unwrap();
    assert!(save_manifest(
        t.path(),
        &read_manifest_revision(t.path()).unwrap(),
        b"after"
    )
    .is_err());
    fs::remove_file(&p).unwrap();
    symlink(p.with_extension("link"), &p).unwrap();
    assert!(read_manifest(t.path()).is_err());
    assert!(save_manifest(t.path(), &r, b"after").is_err());
}
