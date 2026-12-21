use super::Failure;
use gtk::{gio, glib, prelude::*};
use std::{cell::Cell, ffi::OsStr, time::Duration};

const LOCKER: &str = match option_env!("MOSAIC_SWAYLOCK") {
    Some(path) => path,
    None => "swaylock",
};

thread_local! {
    static LOCK_PENDING: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn ready_byte(bytes: &[u8]) -> bool {
    bytes == b"\n"
}

pub(super) async fn lock() -> Result<(), Failure> {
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
