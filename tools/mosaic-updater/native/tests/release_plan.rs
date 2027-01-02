use mosaic_updater_core::evaluate;
use serde_json::{json, Value};
fn req(section: &str, kind: &str, current: &[&str], submitted: &[&str], changed: &[&str]) -> Value {
    json!({"op":"release_plan","section":section,"kind":kind,"record_present":true,"record_fields":current,
           "submitted":submitted,"changed":changed,"expected_matches":null,"valid_src":true})
}
fn plan(q: Value) -> Value {
    evaluate(q).expect("well-formed plan request")
}
#[test]
fn companion_fields_and_version_sync() {
    let q = req(
        "packages",
        "archive",
        &["url", "hash", "version", "buildNumber"],
        &["version", "hash"],
        &["version"],
    );
    assert_eq!(
        plan(q),
        json!({"error":"missing-fields","fields":["buildNumber","hash","url","version"]})
    );
    let mut q = req(
        "packages",
        "github",
        &["version", "hash"],
        &["version", "hash"],
        &["version"],
    );
    q["expected_matches"] = true.into();
    assert_eq!(plan(q.clone()), json!({"sync_expected":true}));
    q["expected_matches"] = false.into();
    assert_eq!(plan(q), json!({"error":"expected-version"}));
}
#[test]
fn each_recipe_kind_selects_existing_safety_contract() {
    for k in ["fetchzip", "tarball"] {
        assert_eq!(
            plan(req(
                "packages",
                k,
                &["expectedVersion", "archiveHash"],
                &["expectedVersion"],
                &["expectedVersion"]
            )),
            json!({"error":"missing-fields","fields":["archiveHash","expectedVersion"]})
        );
    }
    for k in [
        "appimage",
        "archive",
        "github",
        "binaryRecipe",
        "sourceOverride",
    ] {
        assert_eq!(
            plan(req(
                "packages",
                k,
                &["version", "hash"],
                &["version", "hash"],
                &["hash"]
            )),
            json!({"sync_expected":false})
        );
    }
    for k in ["nixpkgs", "future"] {
        assert_eq!(
            plan(req("packages", k, &[], &["version"], &["version"])),
            json!({"error":"not-release-type"})
        );
    }
}
#[test]
fn shell_appimage_editor_and_unknown_remain_guarded() {
    assert_eq!(
        plan(req("shell", "", &["rev", "narHash"], &["ref"], &["ref"])),
        json!({"error":"shell-pin"})
    );
    assert_eq!(
        plan(req(
            "appImages",
            "",
            &["version", "sha256"],
            &["sha256"],
            &["sha256"]
        )),
        json!({"error":"missing-fields","fields":["sha256","version"]})
    );
    assert_eq!(
        plan(req(
            "editor",
            "",
            &["buildNumber", "version", "sha256"],
            &["version", "sha256"],
            &["version"]
        )),
        json!({"error":"missing-fields","fields":["buildNumber","sha256","version"]})
    );
    assert_eq!(
        plan(req("local", "", &[], &["title"], &[])),
        json!({"error":"read-only-section"})
    );
    assert_eq!(
        plan(req("shell", "", &[], &["program"], &[])),
        json!({"error":"unknown-field"})
    );
    let mut q = req(
        "packages",
        "sourceOverride",
        &["version", "src"],
        &["version", "src"],
        &["src"],
    );
    q["valid_src"] = false.into();
    assert_eq!(plan(q), json!({"error":"source-shape"}));
}
#[test]
fn cannot_authorize_an_inconsistent_plan_request() {
    let mut q = req("packages", "archive", &[], &["version"], &["hash"]);
    assert!(evaluate(q.clone()).is_err());
    q["changed"] = json!([]);
    q["submitted"] = json!([]);
    assert!(evaluate(q).is_err());
}
