use super::*;

/// A burst of slider changes publishes the latest snapshot. At most one bus write is pending.
pub(super) struct Publisher {
    latest: Rc<RefCell<Option<Settings>>>,
    wake: async_channel::Sender<()>,
}
impl Publisher {
    pub(super) fn new(connection: zbus::Connection) -> Self {
        let latest = Rc::new(RefCell::new(None::<Settings>));
        let pending = latest.clone();
        let (wake, rx) = async_channel::bounded(1);
        glib::spawn_future_local(async move {
            while rx.recv().await.is_ok() {
                let snapshot = pending.borrow_mut().take();
                if let Some(value) = snapshot
                    && let Ok(text) = toml::to_string(&value)
                {
                    let _ = connection
                        .emit_signal(
                            None::<&str>,
                            mosaic_ipc::SHELL_PATH,
                            mosaic_ipc::SHELL_BUS,
                            "ConfigChanged",
                            &(value.revision, text),
                        )
                        .await;
                }
            }
        });
        Self { latest, wake }
    }
    pub(super) fn notify(&self, value: &Settings) {
        self.latest.replace(Some(value.clone()));
        let _ = self.wake.try_send(());
    }
}
