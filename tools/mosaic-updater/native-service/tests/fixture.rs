#![cfg(feature = "acceptance-vm")]
use mosaic_updater_service::fixture::{replace_exact, validate_transition};
use serde_json::json;
use tempfile::tempdir;
#[test]
fn ordinary_one_add_only() {
    let a = json!({"formatVersion":2,"applications":{},"modules":[]});
    let b = json!({"formatVersion":2,"applications":{"demo":{"type":"package","source":"stable","group":"desktop"}},"modules":[]});
    assert!(validate_transition(&a, &b, &[("install".into(), "demo".into())]).is_ok());
    let mut mixed = b.clone();
    mixed["modules"] = json!(["hardware"]);
    assert!(validate_transition(&a, &mixed, &[("install".into(), "demo".into())]).is_err());
    assert!(validate_transition(&a, &b, &[("remove".into(), "demo".into())]).is_err());
}
#[test]
fn cas_refuses_foreign_edits_and_preserves_backup() {
    let d = tempdir().unwrap();
    let p = d.path().join("lock");
    std::fs::write(&p, b"X").unwrap();
    let u = unsafe { libc::geteuid() };
    assert!(replace_exact(&p, b"A", b"B", u).is_err());
    assert_eq!(std::fs::read(&p).unwrap(), b"X");
    replace_exact(&p, b"X", b"B", u).unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"B");
}
