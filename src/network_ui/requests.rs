use super::*;
use crate::device_settings::t;

impl WifiPane {
    pub(super) fn set_wireless(self: &Rc<Self>, enabled: bool) {
        if self.switching.replace(true) {
            return;
        }
        self.message.borrow_mut().clear();
        self.render_status();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = async {
                let bus = gio::bus_get_future(gio::BusType::System).await?;
                let nm = "org.freedesktop.NetworkManager";
                bus.call_future(
                    Some(nm),
                    "/org/freedesktop/NetworkManager",
                    "org.freedesktop.DBus.Properties",
                    "Set",
                    Some(&(nm, "WirelessEnabled", enabled.to_variant()).to_variant()),
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    5000,
                )
                .await
            }
            .await;
            if let Some(pane) = weak.upgrade() {
                pane.switching.set(false);
                if result.is_err() {
                    *pane.message.borrow_mut() =
                        t("Не удалось переключить Wi-Fi", "Could not switch Wi-Fi").into();
                    pane.render_status();
                }
                pane.refresh();
            }
        });
    }

    pub(super) fn refresh(self: &Rc<Self>) {
        if self.refreshing.replace(true) {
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
                    "GetWifi",
                    None,
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    3500,
                )
                .await;
            if let Some(pane) = weak.upgrade() {
                pane.refreshing.set(false);
                let snapshot = result
                    .ok()
                    .and_then(|reply| reply.get::<(String,)>())
                    .and_then(|(text,)| toml::from_str(&text).ok())
                    .unwrap_or_default();
                pane.receive(snapshot);
            }
        });
    }

    pub(super) fn receive(self: &Rc<Self>, snapshot: WifiSnapshot) {
        {
            let pending = self.pending.borrow();
            if let Some(operation) = pending.as_ref() {
                let adapter = snapshot
                    .adapters
                    .iter()
                    .find(|adapter| adapter.path == operation.path);
                let deadline = match operation.operation {
                    Operation::Scan(_) => Duration::from_secs(30),
                    Operation::Connect { .. } => Duration::from_secs(120),
                    Operation::Disconnect => Duration::from_secs(40),
                };
                let outcome =
                    if !snapshot.available || !snapshot.enabled || !snapshot.hardware_enabled {
                        Some(t("Wi-Fi недоступен", "Wi-Fi unavailable"))
                    } else if let Some(adapter) = adapter {
                        if operation.accepted {
                            operation.operation.outcome(adapter).or_else(|| {
                                (operation.started.elapsed() >= deadline).then_some(t(
                                    "NetworkManager не подтвердил завершение операции",
                                    "NetworkManager did not confirm the operation",
                                ))
                            })
                        } else {
                            None
                        }
                    } else {
                        Some(t("Адаптер отключён", "Adapter disconnected"))
                    };
                if let Some(outcome) = outcome {
                    *self.message.borrow_mut() = outcome.into();
                    drop(pending);
                    self.pending.borrow_mut().take();
                }
            }
        }
        let previous = self.snapshot.replace(Some(snapshot));
        let current = self.snapshot.borrow();
        let snapshot = current.as_ref().unwrap();
        if previous.as_ref().is_none_or(|old| {
            old.available != snapshot.available || old.ethernet != snapshot.ethernet
        }) {
            self.ethernet.set_text(&ethernet_summary(snapshot));
        }
        if previous
            .as_ref()
            .is_none_or(|old| old.adapters != snapshot.adapters)
        {
            let old_path = previous
                .as_ref()
                .and_then(|old| self.selected(old))
                .map(|old| &old.path);
            let model = self
                .adapters
                .model()
                .and_downcast::<gtk::StringList>()
                .unwrap();
            let names = snapshot
                .adapters
                .iter()
                .map(|adapter| adapter.name.as_str())
                .collect::<Vec<_>>();
            self.syncing.set(true);
            if model.n_items() as usize != names.len()
                || names
                    .iter()
                    .enumerate()
                    .any(|(i, name)| model.string(i as u32).as_deref() != Some(name))
            {
                model.splice(0, model.n_items(), &names);
            }
            let selection = snapshot
                .adapters
                .iter()
                .position(|adapter| Some(&adapter.path) == old_path)
                .or_else(|| snapshot.adapters.iter().position(|adapter| adapter.managed))
                .or_else(|| (!names.is_empty()).then_some(0));
            self.adapters
                .set_selected(selection.map_or(gtk::INVALID_LIST_POSITION, |i| i as u32));
            self.syncing.set(false);
            drop(current);
            self.render_networks();
        }
        self.render_status();
    }
}

impl WifiPane {
    pub(super) fn request_scan(self: &Rc<Self>) {
        let Some(path) = self
            .snapshot
            .borrow()
            .as_ref()
            .and_then(|snapshot| self.selected(snapshot))
            .map(|adapter| adapter.path.clone())
        else {
            return;
        };
        let parameters = (path.as_str(),).to_variant();
        self.request(
            path,
            Operation::Scan(None),
            "ScanWifiWithBaseline",
            parameters,
        );
    }

    pub(super) fn request_connection(self: &Rc<Self>, network: &WifiNetwork) {
        let Some(adapter) = self
            .snapshot
            .borrow()
            .as_ref()
            .and_then(|snapshot| self.selected(snapshot))
            .cloned()
        else {
            return;
        };
        if network.connected {
            let parameters = (adapter.path.as_str(), adapter.active_connection).to_variant();
            self.request(
                adapter.path,
                Operation::Disconnect,
                "DisconnectWifi",
                parameters,
            );
        } else {
            let parameters = (
                adapter.path.as_str(),
                network.ssid.as_slice(),
                network.protection == Protection::Secured,
            )
                .to_variant();
            let operation = Operation::Connect {
                network: network.clone(),
                active: String::new(),
            };
            self.request(adapter.path, operation, "ConnectWifi", parameters);
        }
    }

    pub(super) fn accept_profile(self: &Rc<Self>) {
        let Some(offer) = self.offer.borrow_mut().take() else {
            return;
        };
        let parameters = (
            offer.path.as_str(),
            offer.network.ssid.as_slice(),
            offer.mode.key_mgmt(),
        )
            .to_variant();
        let operation = Operation::Connect {
            network: offer.network,
            active: String::new(),
        };
        self.request(offer.path, operation, "JoinWifi", parameters);
    }

    fn request(
        self: &Rc<Self>,
        path: String,
        operation: Operation,
        method: &'static str,
        parameters: glib::Variant,
    ) {
        let Some(connection) = self.connection.borrow().clone() else {
            return;
        };
        if self.pending.borrow().is_some() {
            return;
        }
        let sequence = self.sequence.get().wrapping_add(1);
        self.sequence.set(sequence);
        self.offer.borrow_mut().take();
        *self.pending.borrow_mut() = Some(PendingOperation {
            path,
            operation,
            started: Instant::now(),
            accepted: false,
        });
        self.message.borrow_mut().clear();
        self.render_status();
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let result = connection
                .call_future(
                    Some(BUS),
                    PATH,
                    BUS,
                    method,
                    Some(&parameters),
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    50000,
                )
                .await;
            let Some(pane) = weak
                .upgrade()
                .filter(|pane| pane.sequence.get() == sequence)
            else {
                return;
            };
            let mut slot = pane.pending.borrow_mut();
            if let Some(pending) = slot.as_mut() {
                let error = match result {
                    Ok(reply) => {
                        if let Operation::Scan(baseline) = &mut pending.operation {
                            *baseline = reply.get::<(i64,)>().map(|(last_scan,)| last_scan);
                        }
                        if let Operation::Connect { active, .. } = &mut pending.operation {
                            *active = reply
                                .get::<(String,)>()
                                .map(|(path,)| path)
                                .unwrap_or_default();
                        }
                        pending.accepted = true;
                        pending.started = Instant::now();
                        matches!(pending.operation, Operation::Scan(None))
                            .then_some(t("Не удалось подтвердить запрос NetworkManager", "Could not confirm the NetworkManager request"))
                    }
                    Err(error) => {
                        let detail = error.to_string();
                        let message = if detail.contains("NoSavedProfile") {
                            if method == "ConnectWifi"
                                && let Operation::Connect { network, .. } = &pending.operation
                                && let Some(mode) = network.personal
                            {
                                *pane.offer.borrow_mut() = Some(ProfileOffer {
                                    path: pending.path.clone(),
                                    network: network.clone(),
                                    mode,
                                });
                            }
                            t("Для этой сети нет сохранённого профиля", "No saved profile for this network")
                        } else if detail.contains("SecretsUnavailable") {
                            t("NetworkManager не получил пароль. Проверьте агент секретов.", "NetworkManager did not receive a password. Check the secrets agent.")
                        } else if detail.contains("PermissionDenied") {
                            t("NetworkManager запретил операцию", "NetworkManager denied the operation")
                        } else if detail.contains("Conflict") {
                            t("Состояние изменилось или операция уже выполняется", "State changed or another operation is already in progress")
                        } else {
                            t("Не удалось подтвердить запрос NetworkManager", "Could not confirm the NetworkManager request")
                        };
                        Some(message)
                    }
                };
                if let Some(error) = error {
                    slot.take();
                    *pane.message.borrow_mut() = error.into();
                }
            }
            drop(slot);
            pane.render_status();
            pane.refresh();
        });
    }
}
