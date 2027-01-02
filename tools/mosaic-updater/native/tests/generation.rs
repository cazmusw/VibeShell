use mosaic_updater_core::operations::{cards, load_current, GenerationInputs};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
fn path(s: &str) -> String {
    format!("/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-{s}")
}
fn fixtures() -> (Value, Value, Value) {
    (
        json!({"formatVersion":2,"applications":{"a":{"type":"package","source":"stable","group":"desktop"},"font":{"type":"package","source":"stable","role":"fonts"},"future":{"type":"unfamiliar"}}}),
        json!({"formatVersion":1,"system":"x86_64-linux","channels":{"stable":{"input":"nixpkgs","revision":"a".repeat(40)}},"packages":{"a":{"type":"nixpkgs","key":"a","section":"packages","source":"stable","attribute":"a","storePath":path("a"),"desiredVersion":"1","group":"desktop","direct":true,"inSystemProfile":true,"moduleBindings":[],"modules":[]},"font":{"type":"nixpkgs","key":"font","section":"packages","source":"stable","attribute":"font","storePath":path("font"),"desiredVersion":"2","direct":false,"inSystemProfile":false,"moduleBindings":["fonts.packages"],"inActiveComposition":true}}}),
        json!({"a":{"source":"nixpkgs","version":"1","title":"Application"},"font":{"source":"nixpkgs","version":"2","title":"Font"}}),
    )
}
fn load(
    m: &Value,
    p: &Value,
    c: &Value,
    matching: bool,
    refs: bool,
) -> Vec<mosaic_updater_core::operations::Card> {
    let direct = BTreeSet::from([path("a")]);
    let mods = BTreeMap::from([("fonts.packages".into(), BTreeSet::from([path("font")]))]);
    let (m, e) = load_current(GenerationInputs {
        manifest: m.to_string().as_bytes(),
        lock: br#"{"version":7,"root":"r","nodes":{"r":{"inputs":{}}}}"#,
        provenance: p.to_string().as_bytes(),
        catalog: c.to_string().as_bytes(),
        generation: &path("system"),
        observed_generation: &path(if matching { "system" } else { "new" }),
        profile_generation: &path("system"),
        catalog_generation: &path("system"),
        direct_paths: refs.then_some(&direct),
        module_paths: refs.then_some(&mods),
    })
    .unwrap();
    cards(&m, &e).unwrap()
}
#[test]
fn generation_metadata_needs_independent_proof() {
    let (m, p, c) = fixtures();
    let rows = load(&m, &p, &c, true, true);
    assert_eq!(rows[0].actual, "direct");
    assert_eq!(rows[0].title, "Application");
    assert_eq!(rows[0].available_version, None);
    assert!(rows[0].actions.is_empty());
    assert_eq!(rows[1].actual, "module");
    assert_eq!(rows[2].actual, "unknown");
    for (a, b) in [(true, false), (false, true)] {
        assert!(load(&m, &p, &c, a, b).iter().all(|r| r.actual == "unknown"));
    }
}
#[test]
fn inconsistent_catalog_or_id_never_upgrades_facts() {
    let (m, p, c) = fixtures();
    for (k, x) in [("version", "99"), ("source", "unknown")] {
        let mut d = c.clone();
        d["a"][k] = x.into();
        assert_eq!(load(&m, &p, &d, true, true)[0].actual, "unknown");
    }
    for (k, x) in [
        ("attribute", "aOther"),
        ("section", "local"),
        ("key", "b"),
        ("type", "local"),
    ] {
        let mut d = p.clone();
        d["packages"]["a"][k] = x.into();
        assert_eq!(load(&m, &d, &c, true, true)[0].actual, "unknown");
    }
}
