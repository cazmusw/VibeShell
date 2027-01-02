use mosaic_updater_core::evaluate;
use serde_json::{json, Value};

fn run(v: Value) -> Value {
    evaluate(v).expect("valid contract")
}
#[test]
fn exact_prefix_and_substring_paging() {
    let data = json!({"op":"rank","prefix":"python3Packages","term":"vlc","offset":0,"limit":2,
 "names":[["vlc-extra","not.vlc","Xvlc","vlc","VLC","<vlc>"],["vlc","vlclib",17]]});
    let page = run(data.clone());
    assert_eq!(
        page,
        json!({"attributes":["python3Packages.VLC","python3Packages.vlc"],"next_offset":2})
    );
    let mut next = data;
    next["offset"] = 2.into();
    assert_eq!(
        run(next),
        json!({"attributes":["python3Packages.vlclib","python3Packages.vlc-extra"],"next_offset":4})
    );
}
#[test]
fn invalid_rank_does_not_dispatch() {
    for (k, v) in [
        ("term", json!("a/b")),
        ("prefix", json!("a..b")),
        ("limit", json!(25)),
        ("offset", json!(-1)),
    ] {
        let mut q =
            json!({"op":"rank","prefix":"","term":"a","limit":24,"offset":0,"names":[["a"]]});
        q[k] = v;
        assert!(evaluate(q).is_err());
    }
}
fn fixture() -> Value {
    let p = "/nix/store/00000000000000000000000000000000-vlc-1.0";
    let a = json!({"section":"packages","attribute":"vlc","source":"stable","storePath":p,"desiredVersion":"1","inSystemProfile":true,"inActiveComposition":true});
    json!({"op":"inventory","saved":{"packages":{"play":{"attribute":"vlc","source":"stable"}},"choices":{"legacy":"stable"}},
 "draft":{"packages":{"play":{"attribute":"vlc","source":"unstable"},"new":{"source":"stable"}}},
 "desired":{"packages":{"play":{"section":"packages","attribute":"vlc","source":"unstable","desiredVersion":"2"}}},
 "active":{"packages":{"play":a}},"refs":[p],"module_refs":null,
 "desktops":[{"id":"vlc.desktop","outPath":p},{"id":"unrelated.desktop","title":"vlc","source":"desktop","outPath":null}],
 "profiles":[{"id":"p1","source":"nix profile"}]})
}
#[test]
fn identity_is_not_a_title_or_draft_version() {
    let v = run(fixture());
    let rows = v.as_array().unwrap();
    let row = rows.iter().find(|r| r["key"] == "play").unwrap();
    assert_eq!(row["active"], true);
    assert_eq!(row["version"], "1");
    assert_eq!(row["configured_version"], "2");
    assert_eq!(row["source_changed"], true);
    assert_eq!(row["desktop_ids"], json!(["vlc.desktop"]));
    assert_eq!(row["drafted"], true);
    assert!(rows
        .iter()
        .any(|r| r["key"] == "new" && r["declared"] == false && r["active"].is_null()));
    assert!(rows
        .iter()
        .any(|r| r["key"] == "legacy" && r["present_in_draft"] == false));
    assert!(rows
        .iter()
        .any(|r| r["key"] == "unrelated.desktop" && r["editable"] == false));
    assert!(rows
        .iter()
        .any(|r| r["key"] == "p1" && r["provenance"] == "user-profile"));
}
#[test]
fn missing_receipts_stay_unknown() {
    let mut req = fixture();
    req["refs"] = Value::Null;
    let rows = run(req.clone());
    let r = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["key"] == "play")
        .unwrap();
    assert!(r["active"].is_null());
    assert!(r["version"].is_null());
    assert_eq!(r["desktop_ids"], json!([]));
    req["active"]["packages"]["play"]["inActiveComposition"] = false.into();
    let rows = run(req);
    assert_eq!(
        rows.as_array()
            .unwrap()
            .iter()
            .find(|r| r["key"] == "play")
            .unwrap()["active"],
        false
    );
}
#[test]
fn modules_require_independent_reference() {
    let mut req = fixture();
    let p = req["refs"].clone();
    req["refs"] = json!([]);
    req["module_refs"] = p;
    req["active"]["packages"]["play"]["moduleBindings"] = json!(["fonts.packages"]);
    let rows = run(req);
    let r = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["key"] == "play")
        .unwrap();
    assert_eq!(r["active"], true);
    assert_eq!(r["provenance"], "module");
    assert_eq!(r["module_bindings"], json!(["fonts.packages"]));
}

#[test]
fn release_order_is_numeric_without_guessing_suffixes_or_overflow() {
    for (old, new, expected) in [
        ("1.11", "1.2", "downgrade"),
        ("1.02", "1.2", "changed"),
        ("v2", "v2", "same"),
        ("GE-Proton10-2", "GE-Proton10-20", "update"),
        ("1.0rc1", "1.0", "changed"),
        ("v1", "2", "changed"),
        ("1", "1000000000000000000000000000000000000", "update"),
    ] {
        assert_eq!(
            run(json!({"op":"release_status","current":old,"latest":new})),
            expected
        );
    }
}
#[test]
fn channel_preview_includes_only_affected_system_fields() {
    let a = run(
        json!({"op":"affected","old":{"a":{"desiredVersion":"2","title":"A"},"b":{"storePath":"q"}},
     "new":{"a":{"desiredVersion":"2","title":"Z"},"c":{"desiredVersion":"1"}}}),
    );
    assert_eq!(a.as_array().unwrap().len(), 2);
    assert_eq!(a[0]["key"], "b");
    assert_eq!(a[1]["key"], "c");
    assert!(a[0]["after"]["storePath"].is_null());
    assert_eq!(a[1]["after"]["desiredVersion"], "1");
}
