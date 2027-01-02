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
#[test]
fn generation_catalog_never_proves_installed_or_declared() {
    let cache = json!({"vlc":{"title":"VLC","source":"nixpkgs","version":"3.1"},"shell":{"title":"Shell","source":"local","version":""}});
    let c = mosaic_updater_application::system_model::read_only_cards(&cache, "trust-unavailable")
        .unwrap();
    assert_eq!(c["canApply"], false);
    for a in c["cards"].as_array().unwrap() {
        assert!(!matches_tab(a, Tab::Installed));
        assert!(a["declared"].is_null());
        assert_eq!(a["actions"], json!([]));
    }
}
#[test]
fn only_matching_plan_and_verified_terminal_status_are_accepted() {
    use mosaic_updater_application::system_model::stage;
    assert!(stage(
        &json!({"state":"completed","planId":"other","canCancel":false}),
        "mine"
    )
    .is_err());
    assert!(stage(
        &json!({"state":"committing","planId":"mine","canCancel":true}),
        "mine"
    )
    .is_err());
    assert_eq!(
        stage(
            &json!({"state":"rolled-back","planId":"mine","canCancel":false}),
            "mine"
        )
        .unwrap(),
        ("rolled-back".into(), false)
    );
}
#[test]
fn shared_source_cannot_silently_widen_an_existing_batch() {
    let both = json!({"id":"vlc","actions":["install","update-source"]});
    let normal = json!({"id":"n","actions":["install"]});
    let mut q = std::collections::BTreeMap::new();
    requested(&mut q, &normal, "install").unwrap();
    assert!(requested(&mut q, &both, "update-source").is_err());
    q.clear();
    requested(&mut q, &both, "update-source").unwrap();
    assert!(requested(&mut q, &normal, "install").is_err());
}
#[test]
fn recovery_never_forgets_uncertain_running_or_recovery_plans() {
    use mosaic_updater_application::system_model::can_detach;
    for st in ["building", "committing", "verifying", "recovery-required"] {
        assert!(!can_detach(&Ok((st.into(), false)), false))
    }
    for e in ["unknown-plan", "service-unavailable", "not-authorized"] {
        assert!(!can_detach(&Err(e.into()), false))
    }
    assert!(!can_detach(&Ok(("prepared".into(), true)), true));
    assert!(can_detach(&Ok(("cancelled".into(), false)), true));
}
#[test]
fn desktop_target_must_be_a_child_of_the_verified_store_output() {
    use mosaic_updater_application::system_model::output_name;
    assert!(output_name("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-vlc").is_some());
    for p in [
        "/tmp/foo",
        "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-vlc/../foreign",
        "/nix/store/eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee-vlc",
        "/nix/store/not-a-hash-VLC",
    ] {
        assert!(output_name(p).is_none());
    }
}
#[test]
fn progress_without_a_percentage_tracks_real_stages_and_suppresses_repeated_announcements() {
    use mosaic_updater_application::system_model::{changed, progress};
    for st in ["building", "committing", "verifying"] {
        assert!(progress(Some(st)));
        assert!(!changed(Some((st, false)), st, false));
    }
    for st in [
        "prepared",
        "cancelled",
        "rolled-back",
        "completed",
        "recovery-required",
        "unknown",
    ] {
        assert!(!progress(Some(st)))
    }
    assert!(!progress(None));
    assert!(changed(Some(("building", true)), "committing", false));
}
#[test]
fn invalid_filter_metadata_cannot_reach_a_gtk_string_model() {
    let v = json!({"cards":[{"id":"ok","declared":true,"actual":"direct","source":"bad\0source","actions":[]}]});
    assert!(mosaic_updater_application::system_model::cards(&v).is_err());
}
