use super::*;
use crate::device_settings::t;

impl MediaPane {
    pub(super) fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::bus_get_future(gio::BusType::Session).await;
            let Some(pane) = weak.upgrade() else { return };
            let Ok(connection) = result else {
                pane.set_status(t("Служба D-Bus недоступна", "D-Bus service unavailable"));
                return;
            };
            let weak = Rc::downgrade(&pane);
            let owners = connection.subscribe_to_signal(
                Some(media::BUS),
                Some(media::BUS),
                Some("NameOwnerChanged"),
                Some(media::BUS_PATH),
                Some(media::NAMESPACE),
                gio::DBusSignalFlags::MATCH_ARG0_NAMESPACE,
                move |_| {
                    if let Some(pane) = weak.upgrade() {
                        pane.refresh();
                    }
                },
            );
            let weak = Rc::downgrade(&pane);
            let properties = connection.subscribe_to_signal(
                None,
                Some(media::PROPERTIES),
                Some("PropertiesChanged"),
                Some(media::PATH),
                Some(media::PLAYER),
                gio::DBusSignalFlags::NONE,
                move |signal| {
                    if let Some(pane) = weak.upgrade().filter(|pane| {
                        pane.refreshing.get()
                            || pane
                                .players
                                .borrow()
                                .iter()
                                .any(|player| player.owner == signal.sender_name)
                    }) {
                        pane.refresh();
                    }
                },
            );
            *pane.subscriptions.borrow_mut() = vec![owners, properties];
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
        glib::spawn_future_local(async move {
            let snapshot = media::snapshot(&connection).await;
            let Some(pane) = weak.upgrade() else { return };
            pane.refreshing.set(false);
            let error = snapshot.is_none();
            pane.receive(snapshot.unwrap_or_default());
            if error {
                pane.set_status(t(
                    "Не удалось получить список медиаплееров",
                    "Could not list media players",
                ));
            }
            if pane.dirty.replace(false) {
                pane.refresh();
            }
        });
    }
}

impl MediaPane {
    fn receive(self: &Rc<Self>, players: Vec<Player>) {
        if *self.players.borrow() == players {
            if players.is_empty() {
                self.render();
            }
            return;
        }
        let preference = self.preferred.borrow();
        let index = players
            .iter()
            .position(|p| Some(&p.name) == preference.as_ref())
            .or_else(|| players.iter().position(|p| p.playing))
            .or_else(|| (!players.is_empty()).then_some(0));
        drop(preference);
        self.updating.set(true);
        let names: Vec<_> = players
            .iter()
            .map(|player| player.identity.as_str())
            .collect();
        if self.names.n_items() as usize != names.len()
            || names
                .iter()
                .enumerate()
                .any(|(i, name)| self.names.string(i as u32).as_deref() != Some(name))
        {
            self.names.splice(0, self.names.n_items(), &names);
        }
        drop(names);
        let count = players.len();
        *self.players.borrow_mut() = players;
        self.selector
            .set_selected(index.map_or(gtk::INVALID_LIST_POSITION, |i| i as u32));
        self.selector.set_sensitive(count > 1);
        self.updating.set(false);
        self.render();
    }
}

impl MediaPane {
    pub(super) fn act(self: &Rc<Self>, action: Option<Action>) {
        let Some(player) = self.selected() else {
            return;
        };
        let action = action.unwrap_or_else(|| player.playback_action());
        let Some(connection) = self
            .connection
            .borrow()
            .clone()
            .filter(|_| player.allows(action) && !self.acting.get())
        else {
            return;
        };
        self.acting.set(true);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let succeeded = media::act(&connection, &player, action).await;
            let Some(pane) = weak.upgrade() else { return };
            pane.acting.set(false);
            if !succeeded {
                pane.set_status(t(
                    "Медиаплеер не выполнил команду",
                    "The media player did not complete the command",
                ));
            }
            pane.refresh();
        });
    }
}
