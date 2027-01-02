use mosaic_updater_application::system_model::{accept, matches_tab, requested, review, Tab};
use serde_json::json;
#[test]
fn installed_is_not_a_declaration_or_an_available_version() {
    let mut c = json!({"id":"vlc","declared":true,"availableVersion":"1","actual":"unknown","externalProviders":[]});
    assert!(!matches_tab(&c, Tab::Installed));
    c["actual"] = json!("direct");
    assert!(matches_tab(&c, Tab::Installed));
    c["actual"] = json!("absent");
    c["externalProviders"] = json!(["Flatpak"]);
    assert!(matches_tab(&c, Tab::Installed));
}
#[test]
fn updates_does_not_call_failed_unchecked_or_none_available() {
    for s in ["failed", "unchecked", "none"] {
        assert!(!matches_tab(&json!({"updateState":s}), Tab::Updates));
    }
    for s in ["available", "rebuild", "manual"] {
        assert!(matches_tab(&json!({"updateState":s}), Tab::Updates));
    }
}
#[test]
fn invalid_envelopes_never_mean_success() {
    for s in [
        r#"{}"#,
        r#"{"formatVersion":2,"ok":true}"#,
        r#"{"formatVersion":1,"ok":false,"code":"profile-missing"}"#,
    ] {
        assert!(accept(s).is_err());
    }
}
#[test]
fn mutually_exclusive_operations_collapse_and_unverified_actions_refused() {
    let mut q = std::collections::BTreeMap::new();
    let c = json!({"id":"vlc","actions":["install"],"declared":false,"actual":"absent"});
    assert!(requested(&mut q, &c, "remove").is_err());
    requested(&mut q, &c, "install").unwrap();
    assert_eq!(q.len(), 1);
    requested(&mut q, &c, "remove").unwrap();
    assert!(q.is_empty());
    assert!(requested(&mut q, &c, "shell").is_err());
}
#[test]
fn plan_review_refuses_incomplete_or_invalid_shapes() {
    for p in [
        json!({"planId":"abc"}),
        json!({"state":"prepared","planId":"abc","changes":[],"affectedPackages":[]}),
    ] {
        assert!(review(&p).is_err());
    }
}
