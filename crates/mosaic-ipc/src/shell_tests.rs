use super::*;
use zbus::object_server::Interface;

fn endpoint() -> (ShellApi, async_channel::Receiver<Command>) {
    let (tx, rx) = async_channel::bounded(1);
    (
        ShellApi {
            tx,
            windows: Shared::default(),
        },
        rx,
    )
}

#[test]
fn launcher_aliases_send_the_same_typed_command() {
    let (api, rx) = endpoint();
    api.show_launcher("DP-1").unwrap();
    assert!(matches!(rx.try_recv(), Ok(Command::Launcher(output)) if output == "DP-1"));
    api.show_applications("").unwrap();
    assert!(matches!(rx.try_recv(), Ok(Command::Launcher(output)) if output.is_empty()));
}

#[test]
fn invalid_connector_is_rejected_before_it_reaches_the_ui() {
    let (api, rx) = endpoint();
    assert!(matches!(
        api.show_launcher("bad\n"),
        Err(zbus::fdo::Error::InvalidArgs(_))
    ));
    assert!(matches!(
        rx.try_recv(),
        Err(async_channel::TryRecvError::Empty)
    ));
}

#[test]
fn a_full_queue_never_replaces_the_pending_action() {
    let (api, rx) = endpoint();
    api.toggle_control_center("DP-1").unwrap();
    assert!(api.quit().is_err());
    assert!(matches!(rx.try_recv(), Ok(Command::ControlCenter(output)) if output == "DP-1"));
}

#[test]
fn published_interface_keeps_shell_methods_and_object_names() {
    let (api, _) = endpoint();
    let mut xml = String::new();
    api.introspect_to_writer(&mut xml, 0);
    assert!(xml.contains(&format!("interface name=\"{}\"", crate::SHELL_BUS)));
    assert_eq!(crate::SHELL_PATH, "/org/mosaic/Shell1");
    assert_eq!(crate::SERVICES_PATH, "/org/mosaic/Services1");
    assert_eq!(crate::TRAY_PATH, "/org/mosaic/Tray1");
    for name in [
        "ShowLauncher",
        "ShowApplications",
        "GetDockStateForOutput",
        "ApplyPatch",
        "GetWindowOutputs",
        "Quit",
    ] {
        assert!(
            xml.contains(&format!("method name=\"{name}\"")),
            "missing {name}"
        );
    }
}
