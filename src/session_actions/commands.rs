use crate::device_settings::t;
mod lock_client;
mod logind;
mod logout_client;

use lock_client::lock;
use logind::power;
use logout_client::logout;

use std::path::Path;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Lock,
    Sleep,
    Logout,
    Reboot,
    PowerOff,
}

impl Action {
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
            Self::LockerUnavailable => {
                t("Не удалось запустить swaylock", "Could not start swaylock")
            }
            Self::LockInProgress => t(
                "Предыдущий запрос блокировки ещё выполняется",
                "The previous lock request is still in progress",
            ),
            Self::LockUnconfirmed => t(
                "swaylock не подтвердил блокировку",
                "swaylock did not confirm the lock",
            ),
            Self::PowerUnavailable => t(
                "Действие недоступно в текущем сеансе",
                "This action is unavailable in this session",
            ),
            Self::PowerNeedsAuthorization => t(
                "Система требует дополнительную авторизацию для этого действия",
                "The system requires additional authorization for this action",
            ),
            Self::PowerInhibited => t(
                "Действие заблокировано приложением или системной службой",
                "An application or system service is blocking this action",
            ),
            Self::PowerRejected => t(
                "Система отклонила запрос или не подтвердила его",
                "The system rejected or did not confirm the request",
            ),
            Self::LogoutUnavailable => t(
                "Выход доступен в сеансе Labwc, запущенном через UWSM",
                "Logout requires a Labwc session started by UWSM",
            ),
            Self::LogoutRejected => t(
                "Не удалось завершить сеанс Labwc",
                "Could not end the Labwc session",
            ),
        }
    }
}

pub(crate) async fn quick_lock() -> Result<(), &'static str> {
    Action::Lock.execute(None).await.map_err(|failure| {
        crate::diagnostics::event("shell", "session_action_failed", 1);
        failure.message()
    })
}

#[cfg(test)]
mod tests {
    use super::{
        Action, Failure,
        lock_client::ready_byte,
        logind::{after_lock, check_power_permission},
        logout_client::matches_compositor_pid,
    };
    use gtk::glib;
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
