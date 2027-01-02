use std::io::Write;
use std::process::{Command, Stdio};
fn invoke(raw: &[u8]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mosaic-updater-core"))
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(raw).unwrap();
    child.wait_with_output().unwrap()
}
#[test]
fn binary_accepts_single_json_and_reports_no_private_input_on_error() {
    let ok = invoke(br#"{"op":"release_status","current":"1.0","latest":"1.1"}"#);
    assert!(ok.status.success());
    assert_eq!(ok.stdout, b"\"update\"\n");
    for bad in [
        br#"{"op":"private.example/secret"}"#.as_slice(),
        b"{}{}",
        br#"{"op":"release_status","current":"1","latest":"2","unknown":true}"#,
    ] {
        let out = invoke(bad);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("private.example"));
    }
}
#[test]
fn high_precision_unknown_fields_survive_identity_comparison() {
    let q=br#"{"op":"inventory","saved":{"packages":{"p":{"custom":1.1234567890123456789012}}},"draft":{"packages":{"p":{"custom":1.1234567890123456789013}}},"active":{},"desired":{},"refs":null,"module_refs":null,"profiles":[],"desktops":[]}"#;
    let out = invoke(q);
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v[0]["drafted"], true);
}
