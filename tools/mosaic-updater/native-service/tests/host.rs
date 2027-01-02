use mosaic_updater_service::host::*;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use tempfile::tempdir;
#[test]
fn no_untrusted_profile_or_links() {
    let t = tempdir().unwrap();
    let u = unsafe { libc::geteuid() };
    let f = t.path().join("manifest");
    fs::write(&f, "yes").unwrap();
    assert_eq!(protected(&f, u, 8).unwrap(), b"yes");
    fs::set_permissions(&f, fs::Permissions::from_mode(0o666)).unwrap();
    assert!(protected(&f, u, 8).is_err());
    fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).unwrap();
    symlink(&f, t.path().join("link")).unwrap();
    assert!(protected(&t.path().join("link"), u, 8).is_err());
    fs::hard_link(&f, t.path().join("hard")).unwrap();
    assert!(protected(&f, u, 8).is_err());
}
#[test]
fn store_path_must_be_single_canonical_toplevel() {
    for s in [
        "/tmp/system",
        "/nix/store/foo",
        "/nix/store/00000000000000000000000000000000-../../x",
        "/nix/store/oooo0000000000000000000000000000-system",
    ] {
        assert!(!store_path(s));
    }
    assert!(store_path(
        "/nix/store/00000000000000000000000000000000-nixos-system-qemu-26.11"
    ));
}
