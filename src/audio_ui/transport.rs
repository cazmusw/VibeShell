use super::*;
use crate::device_settings::t;

impl AudioPane {
    pub(super) fn connect_bus(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let result = gio::bus_get_future(gio::BusType::Session).await;
            let Some(pane) = weak.upgrade() else { return };
            let Ok(connection) = result else {
                pane.render();
                return;
            };
            let weak = Rc::downgrade(&pane);
            let change = connection.subscribe_to_signal(
                Some(BUS),
                Some(BUS),
                Some("AudioChanged"),
                Some(PATH),
                None,
                gio::DBusSignalFlags::NONE,
                move |_| {
                    if let Some(pane) = weak.upgrade() {
                        pane.refresh();
                    }
                },
            );
            let weak = Rc::downgrade(&pane);
            let owner = connection.subscribe_to_signal(
                Some("org.freedesktop.DBus"),
                Some("org.freedesktop.DBus"),
                Some("NameOwnerChanged"),
                Some("/org/freedesktop/DBus"),
                Some(BUS),
                gio::DBusSignalFlags::NONE,
                move |_| {
                    if let Some(pane) = weak.upgrade() {
                        pane.cancel_volume();
                        *pane.state.borrow_mut() = AudioState::default();
                        pane.render();
                        pane.refresh();
                    }
                },
            );
            *pane.subscriptions.borrow_mut() = vec![change, owner];
            *pane.connection.borrow_mut() = Some(connection);
            pane.refresh();
        });
    }

    pub(super) fn refresh(self: &Rc<Self>) {
        if self.refreshing.replace(true) {
            self.dirty.set(true);
            return;
        }
        let Some(connection) = self.connection.borrow().clone() else {
            self.refreshing.set(false);
            return;
        };
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let result = connection
                .call_future(
                    Some(BUS),
                    PATH,
                    BUS,
                    "GetAudio",
                    None,
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    4500,
                )
                .await;
            let Some(pane) = weak.upgrade() else { return };
            pane.refreshing.set(false);
            if pane.dirty.replace(false) {
                pane.refresh();
                return;
            }
            let next = result
                .ok()
                .and_then(|value| value.get::<(String,)>())
                .and_then(|(payload,)| toml::from_str(&payload).ok())
                .unwrap_or_default();
            pane.state.replace(next);
            let target_lost = {
                let state = pane.state.borrow();
                let edit = pane.volume_timer.borrow();
                edit.as_ref()
                    .is_some_and(|edit| !edit.target.is_current(&state))
            };
            if target_lost {
                pane.cancel_volume();
            }
            pane.render();
        });
    }

    pub(super) fn apply(self: &Rc<Self>, action: &'static str, device: String, value: u32) {
        if self.pending.get() || device.is_empty() {
            return;
        }
        let Some(connection) = self.connection.borrow().clone() else {
            return;
        };
        self.pending.set(true);
        self.cancel_volume();
        self.error.set(false);
        self.controls.set_sensitive(false);
        self.status.set_text(t("Применяем…", "Applying…"));
        self.status.set_visible(true);
        let parameters = (self.state.borrow().revision, action, device, value).to_variant();
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let result = connection
                .call_future(
                    Some(BUS),
                    PATH,
                    BUS,
                    "SetAudio",
                    Some(&parameters),
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    4500,
                )
                .await;
            if let Some(pane) = weak.upgrade() {
                pane.pending.set(false);
                pane.error.set(result.is_err());
                pane.refresh();
            }
        });
    }
}
