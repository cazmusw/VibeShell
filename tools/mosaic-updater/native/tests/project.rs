use mosaic_updater_core::project::{Choice, Edit, Project};
use serde_json::json;
use std::collections::BTreeMap;
const BASE: &str = r#"{"formatVersion":2,"applications":{"a":{"type":"package","group":"dev","future":123456789012345678901234567890.0000000000001,"settings":{"visible":true}},"held":{"type":"package","expectedVersion":"2","group":"pin"}},"x":{"$serde_json::private::Number":"extension"}}"#;
fn model() -> Project {
    Project::parse(BASE.as_bytes()).unwrap()
}
fn add(k: &str) -> Edit {
    Edit::AddPackage {
        key: k.into(),
        source: "unstable".into(),
        group: "apps".into(),
    }
}
#[test]
fn exact_unknown_data_noops_and_undo() {
    let mut p = model();
    assert_eq!(p.content().unwrap(), BASE.as_bytes());
    p.apply(add("новый")).unwrap_err();
    p.apply(add("new")).unwrap();
    let s = String::from_utf8(p.content().unwrap()).unwrap();
    assert!(s.contains("123456789012345678901234567890.0000000000001"));
    assert!(s.contains("$serde_json::private::Number"));
    assert_eq!(p.changes().len(), 1);
    assert!(p.undo());
    assert_eq!(p.content().unwrap(), BASE.as_bytes());
}
#[test]
fn duplicate_escaped_key_and_legacy_refused() {
    for b in [
        r#"{"formatVersion":2,"applications":{"a":{"type":"package","x":1,"\u0078":2}}}"#,
        r#"{"formatVersion":1,"packages":{}}"#,
        r#"{"formatVersion":2,"applications":{},"packages":{}}"#,
        r#"{"formatVersion":2,"applications":{},"x":1}garbage"#,
    ] {
        assert!(Project::parse(b.as_bytes()).is_err(), "{b}");
    }
}
#[test]
fn typed_choice_and_settings_guards() {
    let mut p = model();
    p.apply(Edit::SetChoice {
        key: "held".into(),
        source: "unstable".into(),
    })
    .unwrap_err();
    p.apply(Edit::SetSettings {
        key: "a".into(),
        settings: json!({"visible":1}),
    })
    .unwrap_err();
    p.apply(Edit::SetSettings {
        key: "a".into(),
        settings: json!({"visible":false}),
    })
    .unwrap();
    assert_eq!(
        p.changes()[0].path,
        ["applications", "a", "settings", "visible"]
    );
    p.apply(Edit::SetChoice {
        key: "bare".into(),
        source: "stable".into(),
    })
    .unwrap();
    assert_eq!(p.document()["applications"]["bare"]["type"], "selection");
    p.apply(Edit::PromoteChoice {
        key: "bare".into(),
        group: "chosen".into(),
    })
    .unwrap();
    assert_eq!(p.document()["applications"]["bare"]["type"], "package");
}
#[test]
fn merge_does_not_overwrite_disk_on_conflict() {
    let mut p = model();
    p.apply(Edit::RenameGroup {
        old: "dev".into(),
        new: "mine".into(),
    })
    .unwrap();
    let disk = BASE.replace(r#""group":"dev""#, r#""group":"theirs","external":4"#);
    let before = p.document().clone();
    let conflicts = p.rebase(disk.as_bytes(), &BTreeMap::new()).unwrap_err();
    assert_eq!(conflicts.paths, vec![vec!["applications", "a", "group"]]);
    assert_eq!(p.document(), &before);
    let mut resolutions = BTreeMap::new();
    resolutions.insert(conflicts.paths[0].clone(), Choice::Mine);
    p.rebase(disk.as_bytes(), &resolutions).unwrap();
    assert_eq!(p.document()["applications"]["a"]["external"], 4);
    assert_eq!(p.document()["applications"]["a"]["group"], "mine");
    assert!(p.undo());
    assert_eq!(p.document()["applications"]["a"]["group"], "theirs");
}
#[test]
fn distinct_removal_and_null() {
    let mut p = model();
    p.apply(Edit::RemovePackage { key: "a".into() }).unwrap();
    let c = &p.changes()[0];
    assert!(c.before.is_some());
    assert_eq!(c.after, None);
    let d = p.draft("/mock").unwrap();
    let mut b = model();
    b.restore_draft("/mock", &d).unwrap();
    assert_eq!(p.document(), b.document());
    assert!(model().restore_draft("/other", &d).is_err());
}

#[test]
fn lock_fingerprint_policy_is_fail_closed() {
    use mosaic_updater_core::project::verify_lock;
    let locked = json!({"type":"github","owner":"NixOS","repo":"nixpkgs","rev":"0".repeat(40),"narHash":format!("sha256-{}=","x".repeat(43))});
    let good = json!({"version":7,"root":"root","nodes":{"root":{"inputs":{"stable":"nix"}},"nix":{"locked":locked,"original":{"type":"github","owner":"NixOS","repo":"nixpkgs"}}}});
    verify_lock(good.to_string().as_bytes()).unwrap();
    for (section, field, value) in [
        ("locked", "rev", "tip"),
        ("locked", "narHash", "x"),
        ("original", "path", "/private"),
        ("locked", "type", "path"),
        ("original", "repo", ".."),
    ] {
        let mut bad = good.clone();
        bad["nodes"]["nix"][section][field] = value.into();
        assert!(verify_lock(bad.to_string().as_bytes()).is_err());
    }
}
