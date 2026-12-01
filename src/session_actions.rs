use gtk::{gio, glib, prelude::*};
use std::{cell::Cell, ffi::OsStr, future::Future, rc::Rc, time::Duration};

const LOGIN: &str = "org.freedesktop.login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const PATH: &str = "/org/freedesktop/login1";
const LOCKER: &str = match option_env!("MOSAIC_SWAYLOCK") {
    Some(path) => path,
    None => "swaylock",
};

thread_local! {
    static LOCK_PENDING: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Failure {
    LockerUnavailable,
    LockInProgress,
    LockUnconfirmed,
    SleepUnavailable,
    SleepNeedsAuthorization,
    SleepInhibited,
    SleepRejected,
}

impl Failure {
    fn message(self) -> &'static str {
        match self {
            Self::LockerUnavailable => "Не удалось запустить swaylock",
            Self::LockInProgress => "Предыдущий запрос блокировки ещё выполняется",
            Self::LockUnconfirmed => "swaylock не подтвердил блокировку",
            Self::SleepUnavailable => "Сон недоступен в текущей сессии",
            Self::SleepNeedsAuthorization => {
                "Для сна нужна дополнительная авторизация. Запрос сна отменён."
            }
            Self::SleepInhibited => "Сон заблокирован другим приложением или системной службой",
            Self::SleepRejected => "Система отклонила запрос сна или не подтвердила его",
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

fn allowed_to_sleep(response: &str) -> bool {
    response == "yes"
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

async fn sleep() -> Result<(), Failure> {
    let bus = gio::bus_get_future(gio::BusType::System)
        .await
        .map_err(|_| Failure::SleepUnavailable)?;
    let (status,) = logind_call(&bus, "CanSuspend", None)
        .await
        .ok()
        .and_then(|result| result.get::<(String,)>())
        .ok_or(Failure::SleepUnavailable)?;
    if !allowed_to_sleep(&status) {
        return Err(match status.as_str() {
            "inhibited" | "inhibitor-blocked" | "challenge-inhibitor-blocked" => {
                Failure::SleepInhibited
            }
            "challenge" => Failure::SleepNeedsAuthorization,
            _ => Failure::SleepUnavailable,
        });
    }
    after_lock(lock(), || async {
        // An authorization prompt cannot be answered through a locked screen.
        logind_call(&bus, "Suspend", Some(&(false,).to_variant()))
            .await
            .map(|_| ())
            .map_err(|_| Failure::SleepRejected)
    })
    .await
}

pub(crate) fn attach(header: &gtk::HeaderBar, body: &gtk::Box) {
    // Keep the confirmation on the layer surface that already owns keyboard focus.
    let prompt = gtk::Box::new(gtk::Orientation::Vertical, 8);
    prompt.set_margin_top(12);
    prompt.set_margin_start(20);
    prompt.set_margin_end(20);
    prompt.set_visible(false);
    let question = gtk::Label::new(None);
    question.set_wrap(true);
    question.set_xalign(0.);
    prompt.append(&question);
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    controls.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label("Отмена");
    let confirm = gtk::Button::new();
    controls.append(&cancel);
    controls.append(&confirm);
    prompt.append(&controls);
    body.append(&prompt);

    let notice = gtk::Label::new(None);
    notice.set_wrap(true);
    notice.set_margin_start(20);
    notice.set_margin_end(20);
    notice.set_visible(false);
    body.append(&notice);

    let selected = Rc::new(Cell::new(None::<bool>));
    let busy = Rc::new(Cell::new(false));
    for (suspend, label, title) in [
        (
            true,
            "Сон",
            "Заблокировать экран и перевести компьютер в сон?",
        ),
        (false, "Блокировка", "Заблокировать экран?"),
    ] {
        let button = gtk::Button::with_label(label);
        header.pack_end(&button);
        let selected = selected.clone();
        let busy = busy.clone();
        let prompt = prompt.downgrade();
        let question = question.downgrade();
        let confirm = confirm.downgrade();
        let cancel = cancel.downgrade();
        button.connect_clicked(move |_| {
            let (Some(prompt), Some(question), Some(confirm), Some(cancel)) = (
                prompt.upgrade(),
                question.upgrade(),
                confirm.upgrade(),
                cancel.upgrade(),
            ) else {
                return;
            };
            if !busy.get() {
                selected.set(Some(suspend));
                question.set_text(title);
                confirm.set_label(label);
                prompt.set_visible(true);
                cancel.grab_focus();
            }
        });
    }

    let selection = selected.clone();
    let weak_prompt = prompt.downgrade();
    cancel.connect_clicked(move |_| {
        selection.set(None);
        if let Some(prompt) = weak_prompt.upgrade() {
            prompt.set_visible(false);
        }
    });
    let prompt = prompt.downgrade();
    let notice = notice.downgrade();
    confirm.connect_clicked(move |_| {
        let Some(suspend) = selected.take() else {
            return;
        };
        let (Some(prompt), Some(notice)) = (prompt.upgrade(), notice.upgrade()) else {
            return;
        };
        prompt.set_visible(false);
        notice.set_visible(false);
        busy.set(true);
        let busy = busy.clone();
        let notice = notice.downgrade();
        glib::spawn_future_local(async move {
            let result = if suspend { sleep().await } else { lock().await };
            busy.set(false);
            if let Err(failure) = result {
                crate::diagnostics::event("shell", "session_action_failed", 1);
                if let Some(notice) = notice.upgrade() {
                    notice.set_text(failure.message());
                    notice.set_visible(true);
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, future::ready};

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
                ready(Err(Failure::SleepRejected))
            },
        ));
        assert_eq!(outcome, Err(Failure::SleepRejected));
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn sleep_requires_permission_without_a_prompt() {
        assert!(allowed_to_sleep("yes"));
        for response in [
            "no",
            "na",
            "challenge",
            "inhibited",
            "inhibitor-blocked",
            "",
        ] {
            assert!(!allowed_to_sleep(response));
        }
    }
}
