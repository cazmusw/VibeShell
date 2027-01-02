use mosaic_updater_service::{bus, Caller, Proposal, Record, Snapshot, Stage};
use serde_json::json;
#[test]
fn checked_protocol_and_sanitized_errors() {
    let v: serde_json::Value = serde_json::from_str(&bus::failure("changed-inputs")).unwrap();
    assert_eq!(
        v,
        json!({"formatVersion":1,"ok":false,"code":"changed-inputs"})
    );
    let owner = Caller {
        uid: 1000,
        unique: ":1.2".into(),
        bus: "secret-bus-identity".into(),
    };
    let snap = Snapshot {
        generation: "gen".into(),
        hashes: [("manifest".into(), "123".into())].into(),
    };
    let p = Record {
        owner,
        created: 1,
        expires: 301,
        id: "id".into(),
        state: Stage::Prepared,
        plan: Proposal {
            before: snap.clone(),
            after: snap,
            changes: vec![json!({"action":"install","id":"hello"})],
            affected: vec!["hello".into()],
        },
    };
    let public = bus::preview(&p);
    assert_eq!(public["initiator"], 1000);
    assert_eq!(public["state"], "prepared");
    assert!(public["changes"].is_array());
    assert!(public["inputHashes"].is_object());
    assert!(!public.to_string().contains("secret-bus"));
    assert_eq!(bus::progress(&p)["canCancel"], true);
}
#[test]
fn system_service_is_not_an_environment_override() {
    let code = include_str!("../src/main.rs");
    assert!(code.contains("unix:path=/run/dbus/system_bus_socket"));
    assert!(!code.contains("session()"));
    assert!(!code.contains("std::env::"));
    let policy = include_str!("../data/org.mosaic.updater.policy");
    assert!(policy.contains("<allow_active>auth_admin</allow_active>"));
    assert!(!policy.contains("_keep"));
    assert!(!policy.contains(">yes<"));
}
#[test]
fn authority_returns_one_struct_not_three_out_args() {
    let extras = std::collections::HashMap::<String, String>::new();
    let reply = zbus::Message::signal("/t", "org.mosaic.Test", "Test")
        .unwrap()
        .build(&((true, false, extras),))
        .unwrap();
    assert!(bus::polkit_granted(&reply).is_ok());
}
#[test]
fn ordinary_unit_and_fixture_unit_are_separate() {
    let prod = include_str!("../data/mosaic-updater.service.in");
    let vm = include_str!("../data/mosaic-updater-acceptance.service.in");
    assert!(prod.contains("ProtectSystem=strict"));
    assert!(prod.contains("CapabilityBoundingSet="));
    assert!(vm.contains("ConditionKernelCommandLine=mosaic.updater.acceptance_vm=1"));
    assert!(vm.contains("ConditionVirtualization=yes"));
    assert!(!vm.contains("ProtectSystem=strict"));
    assert!(include_str!("../package.nix").contains("if acceptanceVM then ./data/mosaic-updater-acceptance.service.in else ./data/mosaic-updater.service.in"));
}
