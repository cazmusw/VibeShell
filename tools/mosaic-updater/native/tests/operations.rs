use mosaic_updater_core::operations::{cards, prepare, TrustedEvidence};
use serde_json::{json, Value};
fn path(s: &str) -> String {
    format!("/nix/store/00000000000000000000000000000000-{s}")
}
fn manifest() -> Value {
    json!({"formatVersion":2,"applications":{"a":{"type":"package","source":"stable","group":"desktop","title":"A"}},"modules":[],"desktopModules":[],"other":{"n":123}})
}
fn trusted(m: &Value) -> Value {
    let mut e = json!({"manifestBytes":serde_json::to_string(m).unwrap(),"lockBytes":"{\"version\":7,\"root\":\"root\",\"nodes\":{\"root\":{\"inputs\":{}}}}","generation":path("system"),"observedGeneration":path("system"),"profileGeneration":path("system"),"catalogGeneration":path("system"),"architecture":"x86_64-linux","directPaths":[path("a")],"modulePaths":{},"entries":{},"sourceUpdates":{}});
    for id in ["a", "b"] {
        let row = json!({"source":"stable","attribute":id,"kind":"package","architecture":"x86_64-linux","version":"1","storePath":path(id),"schemaSupported":true,"buildable":true,"ownersComplete":true,"absentChecked":id=="b","group":"desktop","requiredBy":[],"externalProviders":[],"updateState":"none"});
        e["entries"][id] = row;
    }
    e["entries"]["a"]["active"] = json!({"id":"a","source":"stable","attribute":"a","storePath":path("a"),"version":"1","direct":true,"moduleBindings":[]});
    e
}
fn ev(v: &Value) -> TrustedEvidence {
    serde_json::from_value(v.clone()).unwrap()
}
fn actions(a: &[(&str, &str)]) -> Vec<(String, String)> {
    a.iter()
        .map(|(x, y)| (x.to_string(), y.to_string()))
        .collect()
}
#[test]
fn basic_changes_preserve_unknowns_and_order() {
    let m = manifest();
    let e = ev(&trusted(&m));
    let p = prepare(&m, &e, &actions(&[("install", "b"), ("remove", "a")])).unwrap();
    assert_eq!(p.changes.len(), 2);
    let n = p.result_manifest;
    assert_eq!(n["other"], m["other"]);
    assert!(n["applications"].get("a").is_none());
    assert_eq!(
        n["applications"]["b"],
        json!({"type":"package","source":"stable","group":"desktop"})
    );
}
#[test]
fn active_needs_identity_and_actual_profile() {
    let m = manifest();
    let e = trusted(&m);
    for (key, value) in [
        ("observedGeneration", json!(path("stale"))),
        ("profileGeneration", json!(path("stale"))),
        ("catalogGeneration", json!(path("stale"))),
        ("directPaths", json!([])),
    ] {
        let mut v = e.clone();
        v[key] = value;
        let r = cards(&m, &ev(&v)).unwrap();
        assert_eq!(r[0].actual, "unknown");
        assert!(r[0].actions.is_empty());
    }
    let mut v = e.clone();
    v["entries"]["a"]["active"]["source"] = json!("other");
    assert_eq!(cards(&m, &ev(&v)).unwrap()[0].actual, "unknown");
}
#[test]
fn queue_reduces_to_semantic_difference() {
    let m = manifest();
    let e = ev(&trusted(&m));
    for items in [
        [("remove", "a"), ("install", "a")],
        [("install", "b"), ("remove", "b")],
    ] {
        assert!(prepare(&m, &e, &actions(&items))
            .unwrap()
            .changes
            .is_empty());
    }
}

#[test]
fn all_kinds_classified_without_touching_unrelated_records() {
    for (kind, mutable) in [
        ("package", true),
        ("appimage", true),
        ("github", true),
        ("tarball", true),
        ("archive", true),
        ("fetchzip", true),
        ("binaryRecipe", true),
        ("local", true),
        ("sourceOverride", false),
        ("appimageOverride", false),
        ("selection", false),
        ("source-only", false),
        ("editor", false),
        ("shell", false),
        ("updater", false),
        ("runtime", false),
        ("future", false),
    ] {
        let mut m = manifest();
        m["applications"]["a"]["type"] = kind.into();
        let mut v = trusted(&m);
        v["entries"]["a"]["kind"] = kind.into();
        v["entries"]["a"]["localSourceVerified"] = true.into();
        let e = ev(&v);
        let c = cards(&m, &e).unwrap();
        assert_eq!(c[0].kind, kind);
        assert_eq!(c[0].actions.contains(&"remove".into()), mutable, "{kind}");
        assert_eq!(
            prepare(&m, &e, &actions(&[("remove", "a")])).is_ok(),
            mutable,
            "{kind}"
        );
    }
}
#[test]
fn preserve_unknown_type_exact_decimal_and_order() {
    let m:Value=serde_json::from_str(r#"{"formatVersion":2,"applications":{"a":{"type":"package","source":"stable","group":"desktop"},"future":{"type":"new","settings":{"mass":123456789012345678901234.567891234567891}}},"opaque":[3,2,1]}"#).unwrap();
    let e = ev(&trusted(&m));
    let p = prepare(&m, &e, &actions(&[("install", "b")])).unwrap();
    let n = p.result_manifest;
    assert_eq!(n["applications"]["future"], m["applications"]["future"]);
    assert_eq!(n["opaque"], m["opaque"]);
    assert_eq!(
        n["applications"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>(),
        ["a", "future", "b"]
    );
    assert_eq!(
        n["applications"]["future"]["settings"]["mass"].to_string(),
        "123456789012345678901234.567891234567891"
    );
}
#[test]
fn ownership_channel_external_and_module_states() {
    let mut m = manifest();
    m["modules"] = json!([{"path":"module/display","requires":["a"]}]);
    let v = trusted(&m);
    let c = cards(&m, &ev(&v)).unwrap();
    assert!(c[0].required_by.contains(&"module/display".into()));
    assert!(!c[0].actions.contains(&"remove".into()));
    let mut m = manifest();
    m["applications"]["second"] = json!({"type":"package","source":"stable","attribute":"a"});
    let c = cards(&m, &ev(&trusted(&m))).unwrap();
    assert_eq!(c[0].duplicate_ids, ["second"]);
    assert!(c[0].actions.is_empty());
    let mut m = manifest();
    m["applications"]["a"]["channelOverride"] = "unstable".into();
    let c = cards(&m, &ev(&trusted(&m))).unwrap();
    assert_eq!(c[0].actual, "unknown");
    let m = manifest();
    let mut v = trusted(&m);
    v["entries"]["a"]["externalProviders"] = json!(["user-profile"]);
    let p = prepare(&m, &ev(&v), &actions(&[("remove", "a")])).unwrap();
    assert_eq!(p.changes[0].external_providers, ["user-profile"]);
    v["entries"]["a"]["active"]["direct"] = false.into();
    v["entries"]["a"]["active"]["moduleBindings"] = json!(["fonts.packages"]);
    v["modulePaths"] = json!({"fonts.packages":[path("a")]});
    let c = cards(&m, &ev(&v)).unwrap();
    assert_eq!(c[0].actual, "module");
    assert!(!c[0].actions.contains(&"remove".into()));
}
#[test]
fn install_recipes_from_verified_template_and_local_rebuild_only() {
    let m = manifest();
    let mut v = trusted(&m);
    let t = json!({"type":"github","source":"stable","attribute":"b","release":{"version":"1","hash":"pinned"},"settings":{"mode":2}});
    v["entries"]["b"]["kind"] = "github".into();
    v["entries"]["b"]["template"] = t.clone();
    let p = prepare(&m, &ev(&v), &actions(&[("install", "b")])).unwrap();
    assert_eq!(p.result_manifest["applications"]["b"], t);
    v["entries"]["b"]["schemaSupported"] = false.into();
    assert!(prepare(&m, &ev(&v), &actions(&[("install", "b")])).is_err());
    let mut m = m;
    m["applications"]["a"]["type"] = "local".into();
    let mut v = trusted(&m);
    let a = &mut v["entries"]["a"];
    a["kind"] = "local".into();
    a["updateState"] = "rebuild".into();
    a["storePath"] = path("a-v2").into();
    assert!(prepare(&m, &ev(&v), &actions(&[("update", "a")])).is_err());
    v["entries"]["a"]["localSourceVerified"] = true.into();
    let p = prepare(&m, &ev(&v), &actions(&[("update", "a")])).unwrap();
    assert_eq!(p.result_manifest, m);
    assert_eq!(p.changes[0].to_path.as_deref(), Some(path("a-v2").as_str()));
}
#[test]
fn update_changes_exact_release_fields_and_nothing_else() {
    let mut m = manifest();
    let r = &mut m["applications"]["a"];
    r["type"] = "appimage".into();
    r["version"] = "1".into();
    r["sha256"] = "0".repeat(64).into();
    r["settings"] = json!({"args":["kept"]});
    let mut v = trusted(&m);
    let c = &mut v["entries"]["a"];
    c["kind"] = "appimage".into();
    c["version"] = "2".into();
    c["updateState"] = "available".into();
    c["storePath"] = path("a-v2").into();
    c["releasePatch"] = json!({"version":"2","sha256":"a".repeat(64)});
    let e = ev(&v);
    let p = prepare(&m, &e, &actions(&[("update", "a")])).unwrap();
    assert_eq!(
        p.result_manifest["applications"]["a"]["settings"],
        m["applications"]["a"]["settings"]
    );
    assert_eq!(p.changes[0].from_version.as_deref(), Some("1"));
    assert_eq!(p.changes[0].to_version.as_deref(), Some("2"));
    v["entries"]["a"]["releasePatch"]["settings"] = json!({});
    assert!(prepare(&m, &ev(&v), &actions(&[("update", "a")])).is_err());
}
#[test]
fn source_impacts_are_not_silent_and_bound_to_inputs() {
    use mosaic_updater_core::project::digest_bytes;
    let m = manifest();
    let mut v = trusted(&m);
    let old = json!({"version":7,"root":"root","nodes":{"root":{"inputs":{"nixpkgs":"n"}},"n":{"original":{"type":"github","owner":"NixOS","repo":"nixpkgs","ref":"main"},"locked":{"type":"github","owner":"NixOS","repo":"nixpkgs","rev":"a".repeat(40),"narHash":format!("sha256-{}=","A".repeat(43)),"lastModified":1}}}});
    let mut next = old.clone();
    let pin = &mut next["nodes"]["n"]["locked"];
    pin["rev"] = "b".repeat(40).into();
    pin["narHash"] = format!("sha256-{}=", "B".repeat(43)).into();
    pin["lastModified"] = 2.into();
    let raw = old.to_string();
    v["lockBytes"] = raw.clone().into();
    v["sourceUpdates"]["nixpkgs"] = json!({"complete":true,"protectedIds":[],"proposal":{"file":"flake.lock","path":[],"before":old,"after":next,"baseline_sha256":digest_bytes(raw.as_bytes())},"affected":{"a":{"fromVersion":"1","toVersion":"2","fromPath":path("a"),"toPath":path("a-new")},"kernel":{"fromVersion":"1","toVersion":"2","fromPath":path("kernel"),"toPath":path("kernel-new")}}});
    let a = &mut v["entries"]["a"];
    a["sourceInput"] = "nixpkgs".into();
    a["updateState"] = "available".into();
    a["version"] = "2".into();
    a["storePath"] = path("a-new").into();
    let e = ev(&v);
    assert!(prepare(&m, &e, &actions(&[("update", "a")])).is_err());
    let p = prepare(&m, &e, &actions(&[("update-source", "a")])).unwrap();
    assert_eq!(p.changes[0].affected_ids, ["a", "kernel"]);
    assert!(p.still_current(&path("system"), e.manifest_bytes.as_bytes(), raw.as_bytes()));
    assert!(!p.still_current(
        &path("system"),
        e.manifest_bytes.as_bytes(),
        format!("{raw}\n").as_bytes()
    ));
    assert!(!p.still_current(&path("other"), e.manifest_bytes.as_bytes(), raw.as_bytes()));
    assert_ne!(p.lock_hash, p.result_lock_hash);
    assert_eq!(p.input_manifest_hash, p.result_manifest_hash);
    assert!(
        prepare(
            &m,
            &e,
            &actions(&[("update-source", "a"), ("install", "b")])
        )
        .is_err(),
        "shared source must be reviewed separately"
    );
    let mut protected = m.clone();
    protected["applications"]["kernel"] = json!({"type":"runtime","source":"stable"});
    let mut pv = v.clone();
    pv["manifestBytes"] = protected.to_string().into();
    assert!(
        prepare(&protected, &ev(&pv), &actions(&[("update-source", "a")])).is_err(),
        "protected affected row must not inherit ordinary source consent"
    );
    pv["entries"]["a"]["separatePlanReviewed"] = true.into();
    let isolated = prepare(&protected, &ev(&pv), &actions(&[("update-source", "a")])).unwrap();
    assert_eq!(isolated.changes[0].protected_ids, ["kernel"]);
    let mut mismatch = v.clone();
    mismatch["sourceUpdates"]["nixpkgs"]["affected"]["a"]["toPath"] = json!(path("unrelated"));
    assert!(prepare(&m, &ev(&mismatch), &actions(&[("update-source", "a")])).is_err());
    v["sourceUpdates"]["nixpkgs"]["complete"] = false.into();
    assert!(prepare(&m, &ev(&v), &actions(&[("update-source", "a")])).is_err());
}
#[test]
fn raw_guard_and_bounded_client_surface() {
    let m = manifest();
    let mut v = trusted(&m);
    for (action, id) in [
        ("shell", "a"),
        ("install", "/tmp/file"),
        ("remove", "unknown"),
        ("install", "a;other"),
    ] {
        assert!(prepare(&m, &ev(&v), &actions(&[(action, id)])).is_err());
    }
    v["manifestBytes"] = "{\"formatVersion\":2,\"applications\":{},\"applications\":{}}".into();
    assert!(prepare(&m, &ev(&v), &actions(&[("install", "b")])).is_err());
    let mut v = trusted(&m);
    v["entries"]["a"]["unknownField"] = true.into();
    assert!(serde_json::from_value::<TrustedEvidence>(v).is_err());
}
#[test]
fn shared_output_alias_is_not_safe_to_remove_and_group_less_is_not_an_app() {
    let mut m = manifest();
    m["applications"]["alias"] = json!({"type":"package","source":"stable","group":"desktop"});
    let mut e = trusted(&m);
    e["entries"]["alias"] = e["entries"]["a"].clone();
    e["entries"]["alias"]["attribute"] = json!("alias");
    e["entries"]["alias"]["active"]["id"] = json!("alias");
    e["entries"]["alias"]["active"]["attribute"] = json!("alias");
    let rows = cards(&m, &ev(&e)).unwrap();
    assert_eq!(rows[0].duplicate_ids, ["alias"]);
    assert!(prepare(&m, &ev(&e), &actions(&[("remove", "a")])).is_err());
    let mut m = manifest();
    m["applications"]["a"]
        .as_object_mut()
        .unwrap()
        .remove("group");
    let e = ev(&trusted(&m));
    assert!(prepare(&m, &e, &actions(&[("remove", "a")])).is_err());
}
#[test]
fn preview_does_not_convert_expected_to_installed() {
    use mosaic_updater_core::operations::preview_cards;
    let m = manifest();
    let e = ev(&trusted(&m));
    let p = prepare(&m, &e, &actions(&[("install", "b"), ("remove", "a")])).unwrap();
    let rows = preview_cards(&m, &e, &p).unwrap();
    assert_eq!(rows[0].actual, "direct");
    assert_eq!(rows[0].expected.as_deref(), Some("remove"));
    assert_eq!(rows[1].actual, "absent");
    assert_eq!(rows[1].expected.as_deref(), Some("install"));
    assert!(!rows[1].declared);
}
