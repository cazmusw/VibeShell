use super::Failure;
use gtk::{gio, glib, prelude::*};
use std::path::Path;

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";
const COMPOSITOR_UNIT: &str = "wayland-wm@labwc.desktop.service";

pub(super) fn matches_compositor_pid(main_pid: u32, peer_pid: i32) -> bool {
    main_pid != 0 && u32::try_from(peer_pid) == Ok(main_pid)
}

pub(super) async fn logout(socket: &Path) -> Result<(), Failure> {
    let client = gio::SocketClient::new();
    client.set_enable_proxy(false);
    client.set_timeout(2);
    let connection = client
        .connect_future(&gio::UnixSocketAddress::new(socket))
        .await
        .map_err(|_| Failure::LogoutUnavailable)?;
    let peer = connection
        .socket()
        .credentials()
        .and_then(|credentials| credentials.unix_pid())
        .map_err(|_| Failure::LogoutUnavailable)?;
    let bus = gio::bus_get_future(gio::BusType::Session)
        .await
        .map_err(|_| Failure::LogoutUnavailable)?;
    let (unit,) = bus
        .call_future(
            Some(SYSTEMD),
            SYSTEMD_PATH,
            SYSTEMD_MANAGER,
            "GetUnit",
            Some(&(COMPOSITOR_UNIT,).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            3000,
        )
        .await
        .ok()
        .and_then(|reply| reply.get::<(glib::variant::ObjectPath,)>())
        .ok_or(Failure::LogoutUnavailable)?;
    let main_pid = bus
        .call_future(
            Some(SYSTEMD),
            unit.as_str(),
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&("org.freedesktop.systemd1.Service", "MainPID").to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            3000,
        )
        .await
        .ok()
        .and_then(|reply| reply.get::<(glib::Variant,)>())
        .and_then(|(pid,)| pid.get::<u32>())
        .ok_or(Failure::LogoutUnavailable)?;
    // The local socket must belong to this unit, even if a nested compositor
    // has overwritten the user manager's exported Wayland environment.
    if !matches_compositor_pid(main_pid, peer) {
        return Err(Failure::LogoutUnavailable);
    }
    bus.call_future(
        Some(SYSTEMD),
        SYSTEMD_PATH,
        SYSTEMD_MANAGER,
        "StopUnit",
        Some(&(COMPOSITOR_UNIT, "fail").to_variant()),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        3000,
    )
    .await
    .map(|_| ())
    .map_err(|_| Failure::LogoutRejected)
}
