use super::*;

const LOGIN: &str = "org.freedesktop.login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const PATH: &str = "/org/freedesktop/login1";
const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";
const COMPOSITOR_UNIT: &str = "wayland-wm@labwc.desktop.service";
const LOCKER: &str = match option_env!("MOSAIC_SWAYLOCK") {
    Some(path) => path,
    None => "swaylock",
};

thread_local! {
    static LOCK_PENDING: Cell<bool> = const { Cell::new(false) };
    static ACTION_PENDING: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Lock,
    Sleep,
    Logout,
    Reboot,
    PowerOff,
}

impl Action {
    fn power_methods(self) -> (&'static str, &'static str) {
        match self {
            Self::Sleep => ("CanSuspend", "Suspend"),
            Self::Reboot => ("CanReboot", "Reboot"),
            Self::PowerOff => ("CanPowerOff", "PowerOff"),
            Self::Lock | Self::Logout => unreachable!("not a logind power action"),
        }
    }

    pub(super) async fn execute(self, socket: Option<&Path>) -> Result<(), Failure> {
        match self {
            Self::Lock => lock().await,
            Self::Logout => logout(socket.ok_or(Failure::LogoutUnavailable)?).await,
            Self::Sleep | Self::Reboot | Self::PowerOff => power(self).await,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Failure {
    LockerUnavailable,
    LockInProgress,
    LockUnconfirmed,
    PowerUnavailable,
    PowerNeedsAuthorization,
    PowerInhibited,
    PowerRejected,
    LogoutUnavailable,
    LogoutRejected,
}

impl Failure {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::LockerUnavailable => "Не удалось запустить swaylock",
            Self::LockInProgress => "Предыдущий запрос блокировки ещё выполняется",
            Self::LockUnconfirmed => "swaylock не подтвердил блокировку",
            Self::PowerUnavailable => "Действие недоступно в текущем сеансе",
            Self::PowerNeedsAuthorization => {
                "Система требует дополнительную авторизацию для этого действия"
            }
            Self::PowerInhibited => "Действие заблокировано приложением или системной службой",
            Self::PowerRejected => "Система отклонила запрос или не подтвердила его",
            Self::LogoutUnavailable => "Выход доступен в сеансе Labwc, запущенном через UWSM",
            Self::LogoutRejected => "Не удалось завершить сеанс Labwc",
        }
    }
}

fn ready_byte(bytes: &[u8]) -> bool {
    bytes == b"\n"
}

async fn lock() -> Result<(), Failure> {
    if LOCK_PENDING.with(|pending| pending.replace(true)) {
        return Err(Failure::LockInProgress);
    }
    let child = gio::Subprocess::newv(
        &[
            OsStr::new(LOCKER),
            OsStr::new("--ready-fd"),
            OsStr::new("1"),
        ],
        gio::SubprocessFlags::STDOUT_PIPE,
    );
    let Some(stream) = child.ok().and_then(|child| child.stdout_pipe()) else {
        LOCK_PENDING.with(|pending| pending.set(false));
        return Err(Failure::LockerUnavailable);
    };
    let (send, receive) = async_channel::bounded(1);
    // Keep draining the readiness pipe after the UI timeout. Closing it while
    // swaylock is about to acknowledge could kill an already locked client.
    glib::spawn_future_local(async move {
        let notified = stream
            .read_bytes_future(1, glib::Priority::DEFAULT)
            .await
            .is_ok_and(|bytes| ready_byte(bytes.as_ref()));
        LOCK_PENDING.with(|pending| pending.set(false));
        let _ = send.try_send(notified);
    });
    let confirmed =
        futures_lite::future::race(async { receive.recv().await.unwrap_or(false) }, async {
            glib::timeout_future(Duration::from_secs(8)).await;
            false
        })
        .await;
    confirmed.then_some(()).ok_or(Failure::LockUnconfirmed)
}

fn check_power_permission(response: &str) -> Result<(), Failure> {
    match response {
        "yes" => Ok(()),
        "inhibited" | "inhibitor-blocked" | "challenge-inhibitor-blocked" => {
            Err(Failure::PowerInhibited)
        }
        "challenge" => Err(Failure::PowerNeedsAuthorization),
        _ => Err(Failure::PowerUnavailable),
    }
}

async fn after_lock<F: Future<Output = Result<(), Failure>>>(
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

async fn power(action: Action) -> Result<(), Failure> {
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

fn matches_compositor_pid(main_pid: u32, peer_pid: i32) -> bool {
    main_pid != 0 && u32::try_from(peer_pid) == Ok(main_pid)
}

async fn logout(socket: &Path) -> Result<(), Failure> {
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

pub(crate) async fn quick_lock() -> Result<(), &'static str> {
    Action::Lock.execute(None).await.map_err(|failure| {
        crate::diagnostics::event("shell", "session_action_failed", 1);
        failure.message()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, future::ready};

    #[test]
    fn each_confirmed_power_action_has_its_own_capability_check() {
        assert_eq!(Action::Sleep.power_methods(), ("CanSuspend", "Suspend"));
        assert_eq!(Action::Reboot.power_methods(), ("CanReboot", "Reboot"));
        assert_eq!(
            Action::PowerOff.power_methods(),
            ("CanPowerOff", "PowerOff")
        );
    }

    #[test]
    fn logout_requires_the_pid_of_the_managed_compositor() {
        assert!(matches_compositor_pid(1423, 1423));
        assert!(!matches_compositor_pid(1423, 1424));
        assert!(!matches_compositor_pid(0, 0));
        assert!(!matches_compositor_pid(u32::MAX, -1));
    }

    #[test]
    fn only_a_newline_acknowledges_lock() {
        assert!(ready_byte(b"\n"));
        assert!(!ready_byte(b""));
        assert!(!ready_byte(b"x"));
    }

    #[test]
    fn sleep_follows_confirmed_lock_and_is_never_requested_on_failure() {
        let context = glib::MainContext::new();
        let calls = Cell::new(0);
        let outcome = context.block_on(after_lock(ready(Err(Failure::LockUnconfirmed)), || {
            calls.set(calls.get() + 1);
            ready(Ok(()))
        }));
        assert_eq!(outcome, Err(Failure::LockUnconfirmed));
        assert_eq!(calls.get(), 0);

        let outcome = context.block_on(after_lock(
            async {
                calls.set(1);
                Ok(())
            },
            || {
                assert_eq!(calls.get(), 1);
                calls.set(2);
                ready(Err(Failure::PowerRejected))
            },
        ));
        assert_eq!(outcome, Err(Failure::PowerRejected));
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn power_actions_require_permission_without_a_prompt() {
        assert_eq!(check_power_permission("yes"), Ok(()));
        assert_eq!(
            check_power_permission("challenge"),
            Err(Failure::PowerNeedsAuthorization)
        );
        assert_eq!(
            check_power_permission("inhibitor-blocked"),
            Err(Failure::PowerInhibited)
        );
        for response in [
            "no",
            "na",
            "challenge",
            "inhibited",
            "inhibitor-blocked",
            "",
        ] {
            assert!(check_power_permission(response).is_err());
        }
    }
}
