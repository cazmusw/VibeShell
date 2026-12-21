#![cfg(feature = "control")]

#[test]
fn remote_command_reaches_transport_without_a_graphical_session() {
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_shellctl"))
        .args(["dialog", "state"])
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/mosaic-control-test",
        )
        .output()
        .unwrap();
    assert_eq!(
        result.status.code(),
        Some(1),
        "expected bus failure, not unknown command"
    );
    assert!(String::from_utf8_lossy(&result.stderr).starts_with("shellctl:"));
}
