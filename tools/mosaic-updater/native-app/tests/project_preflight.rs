use mosaic_updater_application::project_preflight::prepare;
use mosaic_updater_core::project::{digest_bytes, Edit, Project};
use serde_json::{json, Value};
use std::fs;
const ORIGINAL:&[u8]=br#"{"formatVersion":2,"applications":{"existing":{"type":"package","source":"stable","group":"apps"}},"metadata":1.12345678901234567890123456789012345}"#;
fn fixture() -> (tempfile::TempDir, Vec<u8>, Value) {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("settings")).unwrap();
    fs::write(t.path().join("settings/package-sources.json"), ORIGINAL).unwrap();
    fs::write(t.path().join("flake.nix"), "{}").unwrap();
    let old = json!({"version":7,"root":"root","nodes":{"root":{"inputs":{"nixpkgs":"nixpkgs"}},"nixpkgs":{"locked":{"type":"github","owner":"NixOS","repo":"nixpkgs","lastModified":1,"rev":"a".repeat(40),"narHash":format!("sha256-{}=","A".repeat(43))},"original":{"type":"github","owner":"NixOS","repo":"nixpkgs","ref":"main"}}}});
    let mut new = old.clone();
    new["nodes"]["nixpkgs"]["locked"]["rev"] = json!("b".repeat(40));
    new["nodes"]["nixpkgs"]["locked"]["lastModified"] = 2.into();
    new["nodes"]["nixpkgs"]["locked"]["narHash"] = json!(format!("sha256-{}=", "C".repeat(43)));
    let raw = serde_json::to_vec_pretty(&old).unwrap();
    fs::write(t.path().join("flake.lock"), &raw).unwrap();
    let change = json!({"file":"flake.lock","path":[],"before":old,"after":new,"baseline_sha256":digest_bytes(&raw)});
    (t, raw, change)
}
fn dirty(lock: &[u8]) -> Project {
    let mut p = Project::parse(ORIGINAL).unwrap().with_lock(lock).unwrap();
    p.apply(Edit::AddPackage {
        key: "new-program".into(),
        source: "stable".into(),
        group: "apps".into(),
    })
    .unwrap();
    p
}
#[test]
fn dirty_manifest_and_reviewed_lock_are_materialized_privately_and_receipted() {
    let (t, lock, change) = fixture();
    let p = dirty(&lock);
    let s = prepare(t.path(), &p, &lock, Some(&change)).unwrap();
    let proof = s.receipt();
    assert_eq!(proof.manifest_before, digest_bytes(ORIGINAL));
    assert_eq!(proof.manifest_after, digest_bytes(&p.content().unwrap()));
    assert_eq!(proof.lock_before, digest_bytes(&lock));
    assert_ne!(proof.lock_after, proof.lock_before);
    assert_eq!(proof.pin.as_ref().unwrap().input, "nixpkgs");
    assert_ne!(proof.source_before, proof.source_candidate);
    assert_eq!(proof.plan_id.len(), 64);
    assert_eq!(
        fs::read(t.path().join("settings/package-sources.json")).unwrap(),
        ORIGINAL
    );
    assert_eq!(fs::read(t.path().join("flake.lock")).unwrap(), lock);
    s.verify().unwrap();
    let none = prepare(t.path(), &p, &lock, None).unwrap();
    assert_ne!(none.receipt().plan_id, proof.plan_id);
    assert_eq!(none.receipt().lock_before, none.receipt().lock_after);
    assert!(none.receipt().pin.is_none());
    fs::write(
        t.path().join("flake.lock"),
        [lock.as_slice(), b" "].concat(),
    )
    .unwrap();
    assert!(s.verify().is_err());
    assert!(none.verify().is_err());
    assert!(prepare(t.path(), &p, &lock, Some(&change)).is_err());
}
#[test]
fn malformed_schema_and_unsupported_source_or_opaque_delta_are_refused() {
    let (t, lock, change) = fixture();
    let mut malformed = dirty(&lock);
    malformed.apply(Edit::AddTyped{key:"bad".into(),kind:"archive".into(),fields:json!({"source":"stable","group":"apps","release":{"version":"2","hash":"not-a-real-hash"}})}).unwrap();
    assert!(prepare(t.path(), &malformed, &lock, None).is_err());
    let p=Project::parse(br#"{"formatVersion":2,"applications":{"shadow":{"type":"package","source":"stable","group":"apps"}}}"#).unwrap().with_lock(&lock).unwrap();
    assert!(prepare(t.path(), &p, &lock, None).is_err());
    let mut bad = change;
    bad["after"]["nodes"]["nixpkgs"]["locked"]["owner"] = "other".into();
    assert!(prepare(t.path(), &dirty(&lock), &lock, Some(&bad)).is_err());
}
