use super::{Action, Failure, lock_client::lock};
use gtk::{gio, glib, prelude::*};
use std::future::Future;

const LOGIN: &str = "org.freedesktop.login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const PATH: &str = "/org/freedesktop/login1";

impl Action {
    pub(super) fn power_methods(self) -> (&'static str, &'static str) {
        match self {
            Self::Sleep => ("CanSuspend", "Suspend"),
            Self::Reboot => ("CanReboot", "Reboot"),
            Self::PowerOff => ("CanPowerOff", "PowerOff"),
            Self::Lock | Self::Logout => unreachable!("not a logind power action"),
        }
    }
}

pub(super) fn check_power_permission(response: &str) -> Result<(), Failure> {
    match response {
        "yes" => Ok(()),
        "inhibited" | "inhibitor-blocked" | "challenge-inhibitor-blocked" => {
            Err(Failure::PowerInhibited)
        }
        "challenge" => Err(Failure::PowerNeedsAuthorization),
        _ => Err(Failure::PowerUnavailable),
    }
}

pub(super) async fn after_lock<F: Future<Output = Result<(), Failure>>>(
    lock: impl Future<Output = Result<(), Failure>>,
    suspend: impl FnOnce() -> F,
) -> Result<(), Failure> {
    lock.await?;
    suspend().await
}

async fn logind_call(
    bus: &gio::DBusConnection,
    method: &str,
    params: Option<&glib::Variant>,
) -> Result<glib::Variant, glib::Error> {
    bus.call_future(
        Some(LOGIN),
        PATH,
        MANAGER,
        method,
        params,
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        3000,
    )
    .await
}

pub(super) async fn power(action: Action) -> Result<(), Failure> {
    let (capability, method) = action.power_methods();
    let bus = gio::bus_get_future(gio::BusType::System)
        .await
        .map_err(|_| Failure::PowerUnavailable)?;
    let (status,) = logind_call(&bus, capability, None)
        .await
        .ok()
        .and_then(|result| result.get::<(String,)>())
        .ok_or(Failure::PowerUnavailable)?;
    check_power_permission(&status)?;
    let request = || async {
        logind_call(&bus, method, Some(&(false,).to_variant()))
            .await
            .map(|_| ())
            .map_err(|_| Failure::PowerRejected)
    };
    if matches!(action, Action::Sleep) {
        after_lock(lock(), request).await
    } else {
        request().await
    }
}
