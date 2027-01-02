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
#[test]
fn arbitrary_parallel_source_edits_invalidate_fingerprint() {
    let d = tempdir().unwrap();
    let u = unsafe { libc::geteuid() };
    let p = d.path().join("flake.nix");
    std::fs::write(&p, "{ }").unwrap();
    let h = mosaic_updater_service::fixture::source_digest(d.path(), u).unwrap();
    std::fs::write(&p, "{ changed = true; }").unwrap();
    assert_ne!(
        h,
        mosaic_updater_service::fixture::source_digest(d.path(), u).unwrap()
    );
    std::os::unix::fs::symlink(&p, d.path().join("alias")).unwrap();
    assert!(mosaic_updater_service::fixture::source_digest(d.path(), u).is_err());
}
#[test]
fn prepared_exchange_keeps_displaced_foreign_inode() {
    let d = tempdir().unwrap();
    let p = d.path().join("manifest");
    std::fs::write(&p, b"origin").unwrap();
    let u = unsafe { libc::geteuid() };
    let stage =
        mosaic_updater_service::fixture::StagedFile::prepare(&p, b"origin", b"candidate", u)
            .unwrap();
    std::fs::write(&p, b"foreign").unwrap();
    assert!(stage.commit().is_err());
    let contents = std::fs::read_dir(d.path())
        .unwrap()
        .filter_map(|x| {
            let x = x.ok()?;
            let n = x.file_name();
            n.to_str()?
                .starts_with(".mosaic-displaced-")
                .then(|| std::fs::read(x.path()).unwrap())
        })
        .collect::<Vec<_>>();
    assert_eq!(contents, vec![b"foreign".to_vec()]);
}
#[test]
fn preview_lock_delta_names_input_and_revisions_not_private_data() {
    let a = serde_json::json!({"version":7,"root":"root","nodes":{"root":{"inputs":{"apps":"apps"}},"apps":{"locked":{"rev":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","url":"https://not-returned.invalid/private"}}}});
    let mut z = a.clone();
    z["nodes"]["apps"]["locked"]["rev"] =
        serde_json::json!("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    let v = mosaic_updater_service::fixture::review_lock(&a, &z).unwrap();
    assert_eq!(v[0]["input"], "apps");
    assert_eq!(
        v[0]["before"]["revision"],
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
    assert_ne!(v[0]["before"], v[0]["after"]);
    assert!(!v.to_string().contains("not-returned"));
    assert_eq!(
        mosaic_updater_service::fixture::review_lock(&a, &a).unwrap(),
        serde_json::json!([])
    );
}
#[test]
fn unresolved_follows_stays_unknown_and_oversize_diff_is_not_truncated() {
    let a = serde_json::json!({"version":7,"root":"root","nodes":{"root":{"inputs":{"apps":["unresolved","private/path"]}}}});
    let mut b = a.clone();
    b["nodes"]["root"]["inputs"]["apps"] = serde_json::json!(["other", "?secret"]);
    let v = mosaic_updater_service::fixture::review_lock(&a, &b).unwrap();
    assert_eq!(v[0]["before"]["resolution"], "unknown");
    assert!(!v.to_string().contains("private/path"));
    let mut z = a.clone();
    for n in 0..65 {
        z["nodes"][format!("n{n}")] = serde_json::json!({"locked":{}});
    }
    assert_eq!(
        mosaic_updater_service::fixture::review_lock(&a, &z).unwrap_err(),
        "lock-diff-too-large"
    );
}
