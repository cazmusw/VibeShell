//! An overview of the actual session. Opening Home never queries remote repositories.
use super::{Center, catalog, field_preview, fields, system, widgets};
use gtk::{gio, glib, prelude::*};
use std::rc::Rc;
fn summary(icon: &str, title: &str, value: &gtk::Label) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    line.add_css_class("settings-summary");
    let mark = gtk::Image::from_icon_name(icon);
    mark.set_pixel_size(22);
    line.append(&mark);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    col.append(&widgets::text(title, "heading"));
    col.append(value);
    line.append(&col);
    line
}
impl Center {
    pub fn home(self: &Rc<Self>) {
        let ident = widgets::text(
            self.t("Читаем сведения…", "Reading device information…"),
            "",
        );
        let device = summary(
            "computer-symbolic",
            self.t("Ваш компьютер", "Your device"),
            &ident,
        );
        device.add_css_class("mosaic-card");
        device.add_css_class("settings-hero");
        self.items.append(&device);
        let info = gtk::FlowBox::new();
        info.set_selection_mode(gtk::SelectionMode::None);
        info.set_max_children_per_line(3);
        info.set_min_children_per_line(1);
        info.set_homogeneous(false);
        info.set_column_spacing(6);
        info.set_row_spacing(6);
        let nm = gio::NetworkMonitor::default();
        let net = widgets::text(
            if nm.is_network_available() {
                self.t("Подключено", "Connected")
            } else {
                self.t("Нет подключения", "Offline")
            },
            "mosaic-muted",
        );
        let en = self.en.get();
        let connect = nm
            .bind_property("network-available", &net, "label")
            .transform_to(move |_, available: bool| {
                Some(
                    match (en, available) {
                        (true, true) => "Connected",
                        (true, false) => "Offline",
                        (false, true) => "Подключено",
                        _ => "Нет подключения",
                    }
                    .to_owned(),
                )
            })
            .sync_create()
            .build();
        // The binding automatically releases both ends; it does not keep a stale Home alive.
        drop(connect);
        let screens = gtk::prelude::WidgetExt::display(&self.window).monitors();
        let monitor_value = widgets::text(&screens.n_items().to_string(), "mosaic-muted");
        let weak = monitor_value.downgrade();
        let handler = screens.connect_items_changed(move |model, _, _, _| {
            if let Some(label) = weak.upgrade() {
                label.set_text(&model.n_items().to_string());
            }
        });
        let holder = std::cell::RefCell::new(Some((screens, handler)));
        monitor_value.connect_destroy(move |_| {
            if let Some((model, id)) = holder.take() {
                model.disconnect(id);
            }
        });
        let state = widgets::text("", "mosaic-muted");
        let weak = state.downgrade();
        self.bindings.borrow_mut().push(Box::new(move |cfg, _| {
            if let Some(label) = weak.upgrade() {
                label.set_text(match (en, cfg.is_some()) {
                    (true, true) => "Shell connected",
                    (true, false) => "Shell unavailable",
                    (false, true) => "Оболочка подключена",
                    _ => "Оболочка недоступна",
                });
            }
        }));
        for (icon, title, value) in [
            ("network-wired-symbolic", self.t("Сеть", "Network"), &net),
            (
                "video-display-symbolic",
                self.t("Подключено дисплеев", "Connected displays"),
                &monitor_value,
            ),
            (
                "system-run-symbolic",
                self.t("Состояние Mosaic", "Mosaic status"),
                &state,
            ),
        ] {
            let item = summary(icon, title, value);
            item.add_css_class("mosaic-card");
            info.insert(&item, -1);
        }
        self.items.append(&info);
        let weak = ident.downgrade();
        glib::spawn_future_local(async move {
            match gio::spawn_blocking(system::profile).await {
                Ok((u, d, h)) => {
                    if let Some(l) = weak.upgrade() {
                        l.set_text(
                            &[d, h, u]
                                .into_iter()
                                .filter(|v| !v.is_empty())
                                .collect::<Vec<_>>()
                                .join("\n"),
                        );
                    }
                }
                Err(_) => {
                    if let Some(l) = weak.upgrade() {
                        l.set_text(if en {
                            "Unavailable"
                        } else {
                            "Нет данных"
                        });
                    }
                }
            }
        });
        let preview = field_preview::appearance_card(self);
        let root = self.items.active();
        let recommended = widgets::card(self.t("Быстрые настройки", "Quick settings"), "");
        let mut frequent = self
            .visited
            .borrow()
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect::<Vec<_>>();
        frequent.sort_by(|(a, x), (b, y)| y.cmp(x).then_with(|| a.cmp(b)));
        let mut ids = frequent
            .into_iter()
            .filter_map(|(id, _)| catalog::page(&id).map(|p| p.id))
            .take(3)
            .collect::<Vec<_>>();
        if !ids.is_empty() {
            recommended.append(&widgets::text(
                self.t(
                    "Часто открываемые в этом сеансе",
                    "Frequently opened this session",
                ),
                "mosaic-muted",
            ));
        } else {
            ids.extend(["theme", "display", "audio"]);
        }
        for id in ids {
            self.home_link(&recommended, id);
        }
        root.append(&self.home_pair(&recommended, &preview));
        let connected = widgets::card(
            self.t("Устройства и подключения", "Devices and connections"),
            "",
        );
        self.home_link(&connected, "bluetooth");
        self.home_link(&connected, "usb");

        let recent = widgets::card(self.t("Изменено в этом сеансе", "Changed this session"), "");
        let changes = self.recent.borrow();
        if changes.is_empty() {
            recent.append(&widgets::text(
                self.t(
                    "Изменений наблюдаемых параметров пока не было.",
                    "No setting changes observed yet.",
                ),
                "mosaic-muted",
            ));
        } else {
            for key in changes.iter() {
                if let Some(f) = fields::FIELDS.iter().find(|f| f.key == *key) {
                    recent.append(&self.destination(
                        f.page,
                        self.tr(f.name),
                        self.tr(f.desc),
                        Some(f.key),
                    ));
                } else if let Some(f) = catalog::DESKTOP_FIELDS.iter().find(|f| f.widget == *key) {
                    recent.append(&self.destination(
                        f.page,
                        self.tr(f.name),
                        self.tr(f.desc),
                        Some(f.widget),
                    ));
                }
            }
        }
        root.append(&self.home_pair(&connected, &recent));
        let update_status=super::applications::last_check().map(|(updates,failed)| if en {
            format!("Last manual check this session: {updates} updates; {failed} sources unchecked.")
        } else {format!("Последняя ручная проверка в этом сеансе: обновлений {updates}, непроверенных источников {failed}.")})
            .unwrap_or_else(||self.t("В этом сеансе обновления ещё не проверялись.","Updates have not been checked this session.").to_owned());
        let updates = widgets::card(
            self.t("Версия и обновления", "Version and updates"),
            &update_status,
        );
        self.home_link(&updates, "versions");
        self.home_link(&updates, "installed");
        root.append(&updates);
    }
    fn home_pair(&self, a: &gtk::Box, b: &gtk::Box) -> gtk::Box {
        let wide = self.window.width() >= 1000;
        let row = gtk::Box::new(
            if wide {
                gtk::Orientation::Horizontal
            } else {
                gtk::Orientation::Vertical
            },
            8,
        );
        row.set_homogeneous(wide);
        row.add_css_class("settings-home-pair");
        for card in [a, b] {
            card.set_hexpand(true);
            card.set_valign(gtk::Align::Start);
            row.append(card);
        }
        row
    }
    fn home_link(self: &Rc<Self>, container: &gtk::Box, id: &'static str) {
        if let Some(p) = catalog::page(id) {
            container.append(&self.destination(id, self.tr(p.name), self.tr(p.desc), None));
        }
    }
}
