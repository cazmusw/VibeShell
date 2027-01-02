use mosaic_updater_core::operations::{bind_search, cards, merge_search_details, TrustedEvidence};
use serde_json::{json, Value};
fn path(s: &str) -> String {
    format!("/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-{s}")
}
fn e(m: &Value) -> TrustedEvidence {
    let l = json!({"version":7,"root":"root","nodes":{"root":{"inputs":{"nixpkgs":"n"}},"n":{"original":{"type":"github","owner":"NixOS","repo":"nixpkgs","ref":"main"},"locked":{"type":"github","owner":"NixOS","repo":"nixpkgs","rev":"a".repeat(40),"narHash":format!("sha256-{}=","A".repeat(43)),"lastModified":1}}}});
    TrustedEvidence {
        generation: path("system"),
        observed_generation: path("system"),
        profile_generation: path("system"),
        catalog_generation: path("system"),
        manifest_bytes: m.to_string(),
        lock_bytes: l.to_string(),
        architecture: "x86_64-linux".into(),
        ..Default::default()
    }
}
fn hit() -> Value {
    json!({"available":true,"version":"3.0.24","protected":false,"grouped":false,"reason":null,"description":"Media player","license":"GPL-2.0-or-later","homepage":"https://www.videolan.org/","storePath":path("vlc"),"mainProgram":"vlc","pname":"vlc"})
}
#[test]
fn real_search_shape_adds_non_declared_browsable_row_not_permissions() {
    let m = json!({"formatVersion":2,"applications":{}});
    let mut e = e(&m);
    let b = bind_search(&e, "stable", &["vlc".into()]).unwrap();
    let rep =
        merge_search_details(&m, &mut e, &b, json!({"vlc":hit()}).to_string().as_bytes()).unwrap();
    assert_eq!(rep.mapped, ["vlc"]);
    let rows = cards(&m, &e).unwrap();
    let r = &rows[0];
    assert_eq!(r.available_version.as_deref(), Some("3.0.24"));
    assert_eq!(r.actual, "unknown");
    assert!(!r.declared);
    assert!(r.actions.is_empty());
    assert_eq!(e.entries["vlc"].group, None);
}
#[test]
fn enforce_exact_query_baseline_and_no_collision() {
    let m = json!({"formatVersion":2,"applications":{"renamed":{"type":"package","source":"stable","attribute":"vlc","group":"desktop"},"future":{"type":"future","source":"stable"}}});
    let mut e = e(&m);
    let b = bind_search(&e, "stable", &["vlc".into(), "future".into()]).unwrap();
    let result = json!({"vlc":hit(),"future":hit()});
    let rep = merge_search_details(&m, &mut e, &b, result.to_string().as_bytes()).unwrap();
    assert_eq!(rep.mapped, ["renamed"]);
    assert_eq!(rep.skipped["future"], "managed-special-recipe");
    assert!(!e.entries.contains_key("vlc"));
    let mut mismatch = result.clone();
    mismatch["extra"] = hit();
    assert!(merge_search_details(&m, &mut e, &b, mismatch.to_string().as_bytes()).is_err());
    e.lock_bytes.push('\n');
    assert!(merge_search_details(&m, &mut e, &b, result.to_string().as_bytes()).is_err());
}
#[test]
fn unavailable_or_partial_responses_never_authorize() {
    let m = json!({"formatVersion":2,"applications":{}});
    let mut e = e(&m);
    assert!(bind_search(&e, "not-in-lock", &["vlc".into()]).is_err());
    let b = bind_search(&e, "stable", &["vlc".into()]).unwrap();
    let v = json!({"vlc":{"available":false,"reason":"unsupported-platform","version":null,"protected":false,"grouped":false}});
    let r = merge_search_details(&m, &mut e, &b, v.to_string().as_bytes()).unwrap();
    assert_eq!(r.skipped["vlc"], "unsupported-platform");
    assert!(e.entries.is_empty());
    let v = json!({"vlc":{"available":true,"reason":null,"version":"1"}});
    assert!(merge_search_details(&m, &mut e, &b, v.to_string().as_bytes()).is_err());
}
