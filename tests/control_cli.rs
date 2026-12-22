#![cfg(feature = "control")]

#[test]
fn remote_command_reaches_bus_setup_without_a_graphical_session() {
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_shellctl"))
        .args(["dialog", "state"])
        .env_clear()
        // An unsupported transport exercises address parsing without opening a socket.
        .env("DBUS_SESSION_BUS_ADDRESS", "mosaictest:fixture=unused")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.code(), Some(1), "{stderr}");
    assert_eq!(
        stderr.trim_end(),
        "shellctl: address error: unsupported transport 'mosaictest'"
    );
}
