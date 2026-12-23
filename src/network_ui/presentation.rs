use super::*;
use crate::device_settings::{device_format, t};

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
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.set_margin_top(5);
            row.set_margin_bottom(5);
            let name = if network.ssid.is_empty() {
                t("Скрытая сеть", "Hidden network")
            } else {
                network.name.as_str()
            };
            let title = gtk::Label::new(Some(name));
            title.set_hexpand(true);
            title.set_xalign(0.);
            title.set_ellipsize(gtk::pango::EllipsizeMode::End);
            title.set_tooltip_text(Some(name));
            let icon = gtk::Image::from_icon_name(if network.protection == Protection::Secured {
                "network-wireless-encrypted-symbolic"
            } else {
                "network-wireless-symbolic"
            });
            row.append(&icon);
            let labels = gtk::Box::new(gtk::Orientation::Vertical, 2);
            labels.set_hexpand(true);
            labels.append(&title);
            let protection = match network.protection {
                Protection::Open => t("Открытая", "Open"),
                Protection::Secured => t("Защищённая", "Secured"),
            };
            let detail = if network.connected {
                format!("{} · {protection}", t("Подключено", "Connected"))
            } else {
                protection.to_owned()
            };
            let detail = gtk::Label::new(Some(&detail));
            detail.set_xalign(0.);
            detail.set_wrap(true);
            detail.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            detail.add_css_class("mosaic-muted");
            labels.append(&detail);
            row.append(&labels);
            let signal = gtk::Label::new(Some(&format!("{}%", network.strength)));
            signal.set_width_chars(4);
            signal.set_xalign(1.);
            row.append(&signal);
            if adapter.managed && (network.connected || !network.ssid.is_empty()) {
                let action = if network.connected {
                    t("Отключить", "Disconnect")
                } else {
                    t("Подключить", "Connect")
                };
                let button = gtk::Button::with_label(action);
                let accessible_name = format!("{action} — {name}");
                button.update_property(&[
                    gtk::accessible::Property::Label(&accessible_name),
                    gtk::accessible::Property::Description(name),
                ]);
                button.set_tooltip_text(Some(&accessible_name));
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
            self.offer_title.set_text(&device_format!(
                "Создать профиль для «{}»? Пароль запросит агент NetworkManager.",
                "Create a profile for “{}”? The NetworkManager agent will request the password.",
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
            t("NetworkManager недоступен", "NetworkManager unavailable")
        } else if snapshot.adapters.is_empty() {
            t(
                "Система не обнаружила адаптер Wi-Fi",
                "No Wi-Fi adapter detected",
            )
        } else if !snapshot.hardware_enabled {
            t("Wi-Fi отключён аппаратно", "Wi-Fi is disabled by hardware")
        } else if self.switching.get() {
            t("Переключение Wi-Fi…", "Switching Wi-Fi…")
        } else if !snapshot.enabled && !message.is_empty() {
            message.as_str()
        } else if !snapshot.enabled {
            t("Wi-Fi выключен", "Wi-Fi is off")
        } else if adapter.is_some_and(|adapter| !adapter.managed) {
            t(
                "NetworkManager не управляет этим адаптером",
                "NetworkManager is not managing this adapter",
            )
        } else if let Some(pending) = pending.as_ref() {
            pending.operation.busy_message()
        } else if !message.is_empty() {
            message.as_str()
        } else if adapter.is_some_and(|adapter| adapter.networks.is_empty()) {
            t("Сети не найдены", "No networks found")
        } else {
            ""
        };
        self.status.set_text(text);
        self.status.set_visible(!text.is_empty());
    }
}

pub(super) fn ethernet_summary(snapshot: &WifiSnapshot) -> String {
    if !snapshot.available {
        return t("NetworkManager недоступен", "NetworkManager unavailable").into();
    }
    if snapshot.ethernet.is_empty() {
        return t("Проводные адаптеры не найдены", "No wired adapters found").into();
    }
    snapshot
        .ethernet
        .iter()
        .map(|adapter| {
            let status = match adapter.link {
                EthernetLink::Connected => t("Подключён", "Connected"),
                EthernetLink::Connecting => t("Подключается…", "Connecting…"),
                EthernetLink::Disconnecting => t("Отключается…", "Disconnecting…"),
                EthernetLink::Disconnected => t("Отключён", "Disconnected"),
                EthernetLink::NoCarrier => t("Нет сигнала кабеля", "No cable carrier"),
                EthernetLink::Unmanaged => t(
                    "Не управляется NetworkManager",
                    "Not managed by NetworkManager",
                ),
                EthernetLink::Unavailable => t("Недоступен", "Unavailable"),
                EthernetLink::Failed => t("Ошибка подключения", "Connection failed"),
            };
            if adapter.speed_mbps == 0 {
                format!("{} — {status}", adapter.name)
            } else {
                device_format!(
                    "{} — {status}, {} Мбит/с",
                    "{} · {status}, {} Mbps",
                    adapter.name,
                    adapter.speed_mbps
                )
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}
