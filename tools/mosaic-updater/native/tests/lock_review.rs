use mosaic_updater_core::project::{
    digest_bytes,
    lock_review::{review, ReviewedLock},
};
use serde_json::{json, Value};
fn fixture() -> (Vec<u8>, Value, Value) {
    let node = |owner: &str, repo: &str| json!({"locked":{"owner":owner,"repo":repo,"type":"github","lastModified":1,"rev":"a".repeat(40),"narHash":format!("sha256-{}=","A".repeat(43))},"original":{"owner":owner,"repo":repo,"type":"github","ref":"main"}});
    let old = json!({"version":7,"root":"root","nodes":{"root":{"inputs":{"nixpkgs":"stable","vibeshell":"shell"}},"stable":node("NixOS","nixpkgs"),"shell":node("example","VibeShell")}});
    let mut after = old.clone();
    after["nodes"]["stable"]["locked"]["rev"] = json!("b".repeat(40));
    after["nodes"]["stable"]["locked"]["narHash"] = json!(format!("sha256-{}=", "B".repeat(43)));
    after["nodes"]["stable"]["locked"]["lastModified"] = 2.into();
    let raw = serde_json::to_vec_pretty(&old).unwrap();
    let p = json!({"file":"flake.lock","path":[],"before":old,"after":after,"baseline_sha256":digest_bytes(&raw)});
    let doc = json!({"formatVersion":2,"applications":{"mosaic-shell-tools":{"type":"shell","repo":"example/VibeShell","ref":"main","package":"desktop-fast"}}});
    (raw, p, doc)
}
#[test]
fn one_exact_pin_change_has_typed_receipt_but_no_file_authority() {
    let (raw, p, doc) = fixture();
    let r: ReviewedLock = review(&raw, &p, &doc).unwrap();
    let peer: Value = serde_json::from_slice(r.candidate()).unwrap();
    assert_eq!(peer, p["after"]);
    assert_eq!(r.change().input, "nixpkgs");
    assert_eq!(r.change().before_rev, "a".repeat(40));
    assert_eq!(r.change().after_rev, "b".repeat(40));
    assert_eq!(r.change().before_sha, digest_bytes(&raw));
    assert_eq!(r.change().after_sha, digest_bytes(r.candidate()));
    let mut stale = raw.clone();
    stale.push(b' ');
    assert!(review(&stale, &p, &doc).is_err());
}
#[test]
fn forged_opaque_origin_alias_or_two_node_change_is_rejected() {
    let (raw, p, doc) = fixture();
    for (path, v) in [
        ("/after/nodes/stable/locked/repo", json!("foreign")),
        ("/after/nodes/stable/original/ref", json!("foreign")),
        ("/after/nodes/shell/locked/rev", json!("c".repeat(40))),
        (
            "/after/nodes/stable/locked/lastModified",
            json!("injection"),
        ),
        (
            "/after/nodes/stable/locked/narHash",
            json!("sha256-invalid"),
        ),
        ("/baseline_sha256", json!("stale")),
        ("/file", json!("../private")),
        ("/path", json!(["nodes", "stable"])),
        ("/before/version", json!(5)),
    ] {
        let mut bad = p.clone();
        *bad.pointer_mut(path).unwrap() = v;
        assert!(review(&raw, &bad, &doc).is_err(), "{path}");
    }
    let mut p = p;
    p["before"]["nodes"]["root"]["inputs"]["other"] = "stable".into();
    p["after"]["nodes"]["root"]["inputs"]["other"] = "stable".into();
    let raw = serde_json::to_vec(&p["before"]).unwrap();
    p["baseline_sha256"] = digest_bytes(&raw).into();
    assert!(review(&raw, &p, &doc).is_err());
}
#[test]
fn shell_pin_change_requires_matching_declared_repo_and_ref() {
    let (raw, mut p, mut doc) = fixture();
    p["after"] = p["before"].clone();
    p["after"]["nodes"]["shell"]["locked"]["rev"] = json!("b".repeat(40));
    p["after"]["nodes"]["shell"]["locked"]["narHash"] =
        json!(format!("sha256-{}=", "C".repeat(43)));
    assert_eq!(review(&raw, &p, &doc).unwrap().change().input, "vibeshell");
    doc["applications"]["mosaic-shell-tools"]["ref"] = "unknown".into();
    assert!(review(&raw, &p, &doc).is_err());
}
#[test]
fn indirect_alias_and_missing_or_decreasing_timestamp_are_not_reviewable() {
    let (raw, p, doc) = fixture();
    for timestamp in [json!(0), json!(null), json!("unknown")] {
        let mut bad = p.clone();
        bad["after"]["nodes"]["stable"]["locked"]["lastModified"] = timestamp;
        assert!(review(&raw, &bad, &doc).is_err());
    }
    let mut bad = p.clone();
    bad["after"]["nodes"]["stable"]["locked"]
        .as_object_mut()
        .unwrap()
        .remove("lastModified");
    assert!(review(&raw, &bad, &doc).is_err());
    let mut bad = p.clone();
    for side in ["before", "after"] {
        // Indirect root alias traverses a separate input before following the
        // selected channel. No general lock-graph resolver is assumed.
        bad[side]["nodes"]["root"]["inputs"]["indirect"] = json!(["vibeshell", "follow"]);
        bad[side]["nodes"]["shell"]["inputs"]["follow"] = json!(["nixpkgs"]);
    }
    let raw = serde_json::to_vec(&bad["before"]).unwrap();
    bad["baseline_sha256"] = digest_bytes(&raw).into();
    assert!(review(&raw, &bad, &doc).is_err());
}
