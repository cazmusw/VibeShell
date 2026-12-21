use super::*;

impl BluetoothPane {
    pub(super) fn render(self: &Rc<Self>) {
        let removal_stale = self
            .removal
            .borrow()
            .as_ref()
            .is_some_and(|target| !self.can_change(target, DeviceAction::Remove));
        if removal_stale {
            self.removal.replace(None);
            self.message.set(Some("Устройство Bluetooth изменилось"));
        }
        self.render_inline();
        let state = self.snapshot.borrow();
        let Some(snapshot) = state.as_ref() else {
            return;
        };
        let adapter = snapshot.adapters.get(self.adapters.selected() as usize);
        let pending = self.pending.get();
        let controls_enabled = !pending && self.removal.borrow().is_none();
        self.adapters
            .set_sensitive(snapshot.adapters.len() > 1 && controls_enabled);
        if let Some(toggle) = &self.radio {
            self.syncing.set(true);
            toggle.set_sensitive(adapter.is_some() && controls_enabled);
            if !pending {
                toggle.set_active(adapter.is_some_and(|adapter| adapter.powered));
            }
            self.syncing.set(false);
            self.adapters.set_visible(snapshot.adapters.len() > 1);
            self.search
                .set_visible(adapter.is_some_and(|adapter| adapter.powered));
            self.classic_search
                .set_visible(adapter.is_some_and(|adapter| adapter.powered && !adapter.searching));
            self.device_scroll
                .set_visible(adapter.is_some_and(|a| a.powered && !a.devices.is_empty()));
        }
        self.power
            .set_sensitive(adapter.is_some() && controls_enabled);
        self.search
            .set_sensitive(adapter.is_some_and(|adapter| adapter.powered) && controls_enabled);
        self.classic_search.set_sensitive(
            adapter.is_some_and(|adapter| adapter.powered && !adapter.searching)
                && controls_enabled,
        );
        while let Some(row) = self.devices.first_child() {
            self.devices.remove(&row);
        }
        self.status.set_tooltip_text(
            (adapter.is_some() && !snapshot.pairing_enabled)
                .then_some("Для сопряжения запустите Mosaic с MOSAIC_BLUETOOTH_PAIRING=1"),
        );
        let Some(adapter) = adapter else {
            self.status.set_text(if snapshot.available {
                "Адаптеры Bluetooth не найдены"
            } else {
                "BlueZ недоступен"
            });
            return;
        };
        self.power.set_label(if adapter.powered {
            "Выключить"
        } else {
            "Включить"
        });
        let search_label = if adapter.searching {
            "Остановить поиск"
        } else {
            "Найти устройства"
        };
        if self.radio.is_some() {
            self.search.set_icon_name(if adapter.searching {
                "process-stop-symbolic"
            } else {
                "edit-find-symbolic"
            });
            self.search.set_tooltip_text(Some(search_label));
            self.search
                .update_property(&[gtk::accessible::Property::Label(search_label)]);
        } else {
            self.search.set_label(search_label);
        }
        self.status.set_text(if pending {
            "Ожидание ответа BlueZ…"
        } else if let Some(message) = self.message.get() {
            message
        } else if !adapter.powered {
            "Bluetooth выключен на этом адаптере"
        } else if adapter.searching {
            "Идёт поиск. Для колонки включите режим сопряжения."
        } else if adapter.discovering {
            "Поиск запущен другим приложением"
        } else if adapter.devices.is_empty() {
            "Устройства Bluetooth не найдены"
        } else if !snapshot.pairing_enabled
            && adapter
                .devices
                .iter()
                .any(|device| !device.paired && !device.connected)
        {
            "Агент сопряжения выключен"
        } else {
            "Устройства Bluetooth"
        });
        if self.radio.is_some() && !adapter.powered {
            return;
        }
        for device in &adapter.devices {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let labels = gtk::Box::new(gtk::Orientation::Vertical, 3);
            labels.set_hexpand(true);
            let name = gtk::Label::new(Some(&device.name));
            name.set_xalign(0.);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let connection = if device.connected {
                "Подключено"
            } else if device.paired {
                "Сопряжено"
            } else {
                "Обнаружено"
            };
            let mut details = connection.to_owned();
            if let Some(battery) = device.battery {
                details.push_str(&format!(" · Заряд {battery}%"));
            }
            if self.radio.is_none() && !device.address.is_empty() && device.name != device.address {
                details.push_str(&format!(" · {}", device.address));
            }
            let detail = gtk::Label::new(Some(&details));
            detail.set_xalign(0.);
            detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
            detail.set_tooltip_text(Some(&details));
            detail.add_css_class("dim-label");
            labels.append(&name);
            labels.append(&detail);
            if self.radio.is_some() {
                let icon = gtk::Image::from_icon_name("bluetooth-symbolic");
                icon.add_css_class("device-icon");
                if device.connected {
                    icon.add_css_class("connected");
                }
                icon.set_valign(gtk::Align::Center);
                row.append(&icon);
            }
            row.append(&labels);
            let target = DeviceTarget {
                owner: snapshot.owner.clone(),
                adapter: adapter.path.clone(),
                path: device.path.clone(),
                address: device.address.clone(),
                identity: if device.address.is_empty() || device.name == device.address {
                    device.name.clone()
                } else {
                    format!("{} ({})", device.name, device.address)
                },
            };
            let action = DeviceAction::for_device(device);
            let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            actions.set_valign(gtk::Align::Center);
            let enabled = controls_enabled && !target.path.is_empty() && !target.address.is_empty();
            let can_use_action = enabled
                && adapter.powered
                && (action != DeviceAction::Pair || snapshot.pairing_enabled);
            actions.append(&self.device_button(&target, action, can_use_action));
            if self.radio.is_none() && action != DeviceAction::Pair {
                actions.append(&self.device_button(&target, DeviceAction::Remove, enabled));
            }
            row.append(&actions);
            self.devices.append(&row);
        }
    }

    fn device_button(
        self: &Rc<Self>,
        target: &DeviceTarget,
        action: DeviceAction,
        enabled: bool,
    ) -> gtk::Button {
        let connect_after_pair = self.radio.is_some() && action == DeviceAction::Pair;
        let label = if connect_after_pair {
            "Подключить"
        } else {
            action.label()
        };
        let button = gtk::Button::with_label(label);
        if connect_after_pair {
            button.set_tooltip_text(Some("Сопрячь и подключить устройство"));
        }
        let accessible = format!("{label} — {}", target.identity);
        button.update_property(&[gtk::accessible::Property::Label(&accessible)]);
        button.set_sensitive(enabled);
        let weak = Rc::downgrade(self);
        let target = target.clone();
        button.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.device_action(&target, action);
            }
        });
        button
    }
}

impl BluetoothPane {
    pub(super) fn render_inline(self: &Rc<Self>) {
        while let Some(child) = self.inline.first_child() {
            self.inline.remove(&child);
        }
        self.inline.set_visible(false);
        let removal = self.removal.borrow();
        let Some(target) = removal.as_ref() else {
            self.render_pairing();
            return;
        };
        let (description, actions) =
            self.inline_controls(&format!("Удалить устройство «{}»?", target.identity));
        let cancel = gtk::Button::with_label("Отмена");
        let weak = Rc::downgrade(self);
        cancel.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.removal.replace(None);
                pane.render();
            }
        });
        let confirm = gtk::Button::with_label("Удалить");
        confirm.add_css_class("destructive-action");
        let weak = Rc::downgrade(self);
        let target = target.clone();
        confirm.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                if pane.removal.borrow().as_ref() != Some(&target) || pane.pending.get() {
                    return;
                }
                pane.removal.replace(None);
                if pane.can_change(&target, DeviceAction::Remove) {
                    pane.change_device(&target, DeviceAction::Remove);
                } else {
                    pane.message.set(Some("Устройство Bluetooth изменилось"));
                    pane.render();
                }
            }
        });
        actions.append(&cancel);
        actions.append(&confirm);
        self.inline.append(&description);
        self.inline.append(&actions);
        self.inline.set_visible(true);
    }

    pub(super) fn inline_controls(&self, text: &str) -> (gtk::Label, gtk::Box) {
        let description = gtk::Label::new(Some(text));
        description.set_xalign(0.);
        description.set_wrap(true);
        description.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        actions.set_halign(gtk::Align::End);
        (description, actions)
    }
}
