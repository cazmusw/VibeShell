use super::*;
use serde_json::json;
#[test]
fn strict_nix_expression() {
    assert!(attr("python3Packages.requests") && source("nixpkgs-chatgpt"));
    for s in ["a.${abort}", "../x", "a;abort", "a.b\n", "a..b", "", "a\""] {
        assert!(!attr(s), "{s}");
    }
    assert!(!source("a.b") && !source("2stable"));
}
#[test]
fn profile_and_ordered_inventory() {
    let conf = json!({"vv":{"title":"V","version":"1","source":"stable"}});
    let active = json!({"elements":{"on":{"storePaths":["/nix/store/b-vv-1.10-bin"]},"off":{"active":false,"storePaths":["/nix/store/c-vv-2"]}}});
    let items = assemble(
        &conf,
        &["/nix/store/a-vv-1.2".into()],
        &active,
        None,
        None,
        vec![[
            "vv".into(),
            "Имя".into(),
            "vv".into(),
            "vv".into(),
            "".into(),
        ]],
    )
    .unwrap();
    assert_eq!(
        items,
        json!([{"name":"vv","title":"Имя","installed":"1.10","configured":"1","latest":"","source":"stable","update":false,"details":"","check_error":""}])
    );
}
#[test]
fn no_invented_active_and_ordered_aliases() {
    let conf = json!({"z":{"title":"Z","version":"3","source":"local"},"a":{"title":"A","version":"1","source":"stable"}});
    let ds = vec![
        ["alpha".into(), "α".into(), "z".into(), "".into(), "".into()],
        ["beta".into(), "β".into(), "z".into(), "".into(), "".into()],
    ];
    let rows = assemble(&conf, &[], &json!({}), None, None, ds).unwrap();
    assert_eq!(
        rows.as_array()
            .unwrap()
            .iter()
            .map(|r| r["title"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Z", "A", "α", "β"]
    );
    assert_eq!(rows[0]["installed"], "");
}
#[test]
fn only_explicit_proton_wrapper_pin() {
    assert_eq!(
        proton_version("exec /nix/store/ab12-proton-ge-bin-GE-Proton10-24-steamcompattool/bin/run"),
        Some("GE-Proton10-24")
    );
    assert_eq!(
        proton_version("/tmp/proton-ge-bin-GE-Proton10-24-steamcompattool"),
        None
    );
    assert_eq!(
        proton_version("/nix/store/hash-proton-ge-bin-GE-Proton/a-steamcompattool"),
        None
    );
}
#[test]
fn no_stderr_or_environment_disclosure_on_failure() {
    let bad = command::run(
        "sh",
        &["-c", "echo SECRET >&2; exit 42"],
        None,
        Duration::from_secs(2),
    )
    .unwrap_err();
    assert!(bad.contains("42") && !bad.contains("SECRET"));
}
#[test]
fn deadline_including_surviving_pipe_holder() {
    let start = std::time::Instant::now();
    let fail = command::run(
        "sh",
        &["-c", "(sleep 8) & exit 0"],
        None,
        Duration::from_millis(120),
    )
    .unwrap_err();
    assert!(fail.contains("timed out") && start.elapsed() < Duration::from_secs(3));
}
