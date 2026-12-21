use super::*;

impl WifiPane {
    pub(super) fn render_networks(self: &Rc<Self>) {
        while let Some(row) = self.results.first_child() {
            self.results.remove(&row);
        }
        let state = self.snapshot.borrow();
        let Some(adapter) = state.as_ref().and_then(|snapshot| self.selected(snapshot)) else {
            return;
        };
        for network in &adapter.networks {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.set_margin_top(5);
            row.set_margin_bottom(5);
            let title = gtk::Label::new(Some(&network.name));
            title.set_hexpand(true);
            title.set_xalign(0.);
            title.set_ellipsize(gtk::pango::EllipsizeMode::End);
            title.set_tooltip_text(Some(&network.name));
            if self.compact {
                let icon =
                    gtk::Image::from_icon_name(if network.protection == Protection::Secured {
                        "network-wireless-encrypted-symbolic"
                    } else {
                        "network-wireless-symbolic"
                    });
                icon.add_css_class("device-icon");
                if network.connected {
                    icon.add_css_class("connected");
                }
                row.append(&icon);
            }
            row.append(&title);
            let protection = match network.protection {
                Protection::Open => "Открытая",
                Protection::Secured => "Защищённая",
            };
            let detail = if network.connected {
                "Подключено"
            } else {
                protection
            };
            let detail = gtk::Label::new(Some(detail));
            detail.add_css_class("dim-label");
            if !self.compact {
                row.append(&detail);
            }
            let signal = gtk::Label::new(Some(&format!("{}%", network.strength)));
            signal.set_width_chars(4);
            signal.set_xalign(1.);
            row.append(&signal);
            if adapter.managed && (network.connected || !network.ssid.is_empty()) {
                let action = if network.connected {
                    "Отключить"
                } else {
                    "Подключить"
                };
                let button = if self.compact {
                    let icon = if network.connected {
                        "object-select-symbolic"
                    } else {
                        "go-next-symbolic"
                    };
                    crate::shell_style::icon_button(icon, action)
                } else {
                    gtk::Button::with_label(action)
                };
                let accessible_name = format!("{action} — {}", network.name);
                button.update_property(&[gtk::accessible::Property::Label(&accessible_name)]);
                let weak = Rc::downgrade(self);
                let network = network.clone();
                button.connect_clicked(move |_| {
                    if let Some(pane) = weak.upgrade() {
                        pane.request_connection(&network);
                    }
                });
                row.append(&button);
            }
            self.results.append(&row);
            if let Some(parent) = row.parent().and_downcast::<gtk::ListBoxRow>() {
                parent.set_focusable(false);
                parent.set_activatable(false);
            }
        }
    }

    pub(super) fn render_status(&self) {
        let state = self.snapshot.borrow();
        let Some(snapshot) = state.as_ref() else {
            return;
        };
        let adapter = self.selected(snapshot);
        let pending = self.pending.borrow();
        let message = self.message.borrow();
        {
            let toggle = &self.power;
            self.syncing.set(true);
            if !self.switching.get() {
                toggle.set_active(
                    snapshot.enabled && snapshot.hardware_enabled && !snapshot.adapters.is_empty(),
                );
            }
            toggle.set_sensitive(
                snapshot.available
                    && snapshot.hardware_enabled
                    && !snapshot.adapters.is_empty()
                    && pending.is_none()
                    && !self.switching.get(),
            );
            self.syncing.set(false);
        }
        if self.compact {
            self.adapters
                .set_visible(snapshot.enabled && snapshot.adapters.len() > 1);
            self.scan
                .set_visible(snapshot.enabled && !snapshot.adapters.is_empty());
            self.results_scroll
                .set_visible(snapshot.enabled && adapter.is_some_and(|a| !a.networks.is_empty()));
        }
        let usable = !self.switching.get()
            && snapshot.enabled
            && snapshot.hardware_enabled
            && adapter.is_some_and(|adapter| adapter.managed);
        self.adapters
            .set_sensitive(snapshot.adapters.len() > 1 && pending.is_none());
        self.results.set_sensitive(usable && pending.is_none());
        let offer = self.offer.borrow();
        let active_offer = offer.as_ref().filter(|offer| {
            usable && pending.is_none() && adapter.is_some_and(|adapter| adapter.path == offer.path)
        });
        if let Some(offer) = active_offer {
            self.offer_title.set_text(&format!(
                "Создать профиль для «{}»? Пароль запросит агент NetworkManager.",
                offer.network.name,
            ));
        }
        self.offer_box.set_visible(active_offer.is_some());
        self.scan.set_sensitive(
            !self.switching.get()
                && snapshot.enabled
                && snapshot.hardware_enabled
                && adapter.is_some_and(|adapter| adapter.managed)
                && pending.is_none(),
        );
        let text = if !snapshot.available {
            "NetworkManager недоступен"
        } else if snapshot.adapters.is_empty() {
            "Система не обнаружила адаптер Wi-Fi"
        } else if !snapshot.hardware_enabled {
            "Wi-Fi отключён аппаратно"
        } else if self.switching.get() {
            "Переключение Wi-Fi…"
        } else if !snapshot.enabled && !message.is_empty() {
            message.as_str()
        } else if !snapshot.enabled {
            "Wi-Fi выключен"
        } else if adapter.is_some_and(|adapter| !adapter.managed) {
            "NetworkManager не управляет этим адаптером"
        } else if let Some(pending) = pending.as_ref() {
            pending.operation.busy_message()
        } else if !message.is_empty() {
            message.as_str()
        } else if adapter.is_some_and(|adapter| adapter.networks.is_empty()) {
            "Сети не найдены"
        } else {
            ""
        };
        self.status.set_text(text);
        self.status.set_visible(!text.is_empty());
    }
}

pub(super) fn ethernet_summary(snapshot: &WifiSnapshot) -> String {
    if !snapshot.available {
        return "NetworkManager недоступен".into();
    }
    if snapshot.ethernet.is_empty() {
        return "Проводные адаптеры не найдены".into();
    }
    snapshot
        .ethernet
        .iter()
        .map(|adapter| {
            let status = match adapter.link {
                EthernetLink::Connected => "Подключён",
                EthernetLink::Connecting => "Подключается…",
                EthernetLink::Disconnecting => "Отключается…",
                EthernetLink::Disconnected => "Отключён",
                EthernetLink::NoCarrier => "Нет сигнала кабеля",
                EthernetLink::Unmanaged => "Не управляется NetworkManager",
                EthernetLink::Unavailable => "Недоступен",
                EthernetLink::Failed => "Ошибка подключения",
            };
            if adapter.speed_mbps == 0 {
                format!("{} — {status}", adapter.name)
            } else {
                format!("{} — {status}, {} Мбит/с", adapter.name, adapter.speed_mbps)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}
