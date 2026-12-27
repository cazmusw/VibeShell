use super::{Center, catalog, system, widgets};
use gtk::{gio, glib, prelude::*};
use std::rc::Rc;

// These are adapters, not shadow settings. Only advertise a desktop's installed
// panel when the corresponding compositor actually owns its name on this bus.
async fn owned(bus: &gio::DBusConnection, name: &str) -> bool {
    bus.call_future(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&(name,).to_variant()),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        1500,
    )
    .await
    .ok()
    .and_then(|v| v.get::<(bool,)>())
    .map(|v| v.0)
        == Some(true)
}
fn installed(list: &str, id: &str) -> bool {
    list.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .any(|token| token == id)
}
impl Center {
    pub(super) fn route_link(self: &Rc<Self>, id: &'static str) {
        if let Some(p) = catalog::page(id) {
            self.link(id, self.tr(p.name), self.tr(p.desc), None);
        }
    }
    fn labwc_input(self: &Rc<Self>) {
        let Some(pid) = std::env::var("LABWC_PID")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|p| *p > 1)
        else {
            return;
        };
        if std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .as_deref()
            .map(str::trim)
            != Some("labwc")
        {
            return;
        }
        self.open_action(
            self.t(
                "Официальный редактор устройств и параметров Labwc",
                "Official Labwc input and configuration editor",
            ),
            "labwc-tweaks",
            &[],
        );
    }
    fn desktop_panel(self: &Rc<Self>, name: &str, gnome: &'static str, kde: &'static str) {
        let card=widgets::card(name,self.t("Настройки открываются в штатном приложении активной среды. Возможности зависят от композитора и оборудования.","Uses the active desktop’s own settings. Available features depend on the compositor and hardware."));
        self.items.append(&card);
        let weak = Rc::downgrade(self);
        let target = card.downgrade();
        glib::spawn_future_local(async move {
            let bus = gio::bus_get_future(gio::BusType::Session).await.ok();
            let mut found = None;
            if let Some(bus) = bus {
                for (service, exe, panel) in [
                    ("org.kde.KWin", "kcmshell6", kde),
                    (
                        "org.gnome.Mutter.DisplayConfig",
                        "gnome-control-center",
                        gnome,
                    ),
                ] {
                    if panel.is_empty() || !owned(&bus, service).await {
                        continue;
                    }
                    if let Some(path) = system::exe(exe)
                        && let Ok(v) = system::report(&path, &["--list"]).await
                        && installed(&v, panel)
                    {
                        found = Some((exe, panel));
                        break;
                    }
                }
            }
            let (Some(s), Some(c)) = (weak.upgrade(), target.upgrade()) else {
                return;
            };
            if let Some((exe, panel)) = found {
                let b =
                    widgets::button(s.t("Открыть системные настройки", "Open desktop settings"));
                b.connect_clicked(move |_| {
                    if let Err(e) = system::launch(exe, &[panel]) {
                        s.status(&e);
                    }
                });
                c.append(&b);
            } else {
                c.append(&widgets::text(
                    s.t(
                        "Подходящий системный редактор не обнаружен в этом сеансе.",
                        "No compatible desktop editor was detected in this session.",
                    ),
                    "mosaic-muted",
                ));
            }
        });
    }
    fn desktop_number(
        self: &Rc<Self>,
        schema: &str,
        key: &'static str,
        label: &str,
        min: f64,
        max: f64,
        step: f64,
    ) {
        let Some((s, row)) = self.gsettings(schema, key, label) else {
            return;
        };
        let variant = s.value(key);
        let Some(n) = variant
            .get::<f64>()
            .or_else(|| variant.get::<i32>().map(f64::from))
        else {
            return;
        };
        let input = gtk::SpinButton::with_range(min, max, step);
        input.set_widget_name(&format!("system:{schema}:{key}"));
        input.set_digits(if step < 1.0 { 2 } else { 0 });
        input.set_value(n);
        input.set_halign(gtk::Align::Start);
        input.update_property(&[gtk::accessible::Property::Label(label)]);
        row.append(&input);
        super::field_preview::numeric(&row, &input, key, self.en.get());
        let b = widgets::button(self.t("Применить", "Apply"));
        row.append(&b);
        let accepted = Rc::new(std::cell::RefCell::new(input.text().to_string()));
        let shown = accepted.clone();
        let button = b.downgrade();
        super::desktop_watch::observe(self, &s, key, &input, move |s, w| {
            let writable = s.is_writable(key);
            w.set_sensitive(writable);
            if let Some(b) = button.upgrade() {
                b.set_sensitive(writable);
            }
            if !super::desktop_watch::draft(w) || w.text().as_str() == shown.borrow().as_str() {
                let v = s.value(key);
                if let Some(n) = v.get::<f64>().or_else(|| v.get::<i32>().map(f64::from)) {
                    w.set_value(n);
                    shown.replace(w.text().to_string());
                    super::desktop_watch::clean(w);
                }
            }
        });
        let weak = Rc::downgrade(self);
        b.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                input.update();
                let r = if variant.get::<f64>().is_some() {
                    s.set_double(key, input.value())
                } else {
                    s.set_int(key, input.value_as_int())
                };
                match r {
                    Ok(()) => {
                        super::desktop_watch::reflection(&c, || {
                            let v = s.value(key);
                            if let Some(n) =
                                v.get::<f64>().or_else(|| v.get::<i32>().map(f64::from))
                            {
                                input.set_value(n);
                            }
                            accepted.replace(input.text().to_string());
                            super::desktop_watch::clean(&input);
                        });
                        c.status(c.t("Сохранено.", "Saved."));
                    }
                    Err(e) => c.status(&e.to_string()),
                }
            }
        });
    }
    pub(super) fn extended_page(self: &Rc<Self>, id: &str) {
        let t = |r: &'static str, e: &'static str| self.t(r, e);
        if matches!(
            id,
            "keyboard" | "pointer" | "workspaces" | "shortcuts" | "context-menus"
        ) {
            self.labwc_input();
        }
        match id {
            "display" => {
                self.desktop_panel(
                    t(
                        "Основной монитор, дублирование и HDR",
                        "Primary display, mirroring & HDR",
                    ),
                    "display",
                    "kcm_kscreen",
                );
                self.desktop_panel(
                    t("Цветовые профили ICC", "ICC color profiles"),
                    "color",
                    "kcm_kscreen",
                );
                self.items.append(&widgets::text(t("Протокол управления выходами wlroots не задаёт основной экран, ICC, HDR или дублирование. Совпадающие координаты не гарантируют одинаковое изображение.","The wlroots output-management protocol does not select a primary display, ICC, HDR or mirroring. Overlapping coordinates do not guarantee cloned output."),"mosaic-muted"));
            }
            "wallpaper" => self.route_link("wallpaper-performance"),
            "wallpaper-performance" => self.wallpaper_stats(),
            "effects" => {
                self.items.append(&widgets::text(t(
                    "Тема Mosaic настраивает собственные поверхности приложений. Размытие фона и тени окон задаёт композитор; ниже доступен его редактор, если он установлен.",
                    "The Mosaic theme controls application surfaces. Window shadows and backdrop blur belong to the compositor; its editor is available below when installed."
                ), "mosaic-muted"));
                self.route_link("theme");
                self.route_link("motion");
                self.desktop_panel(
                    t(
                        "Эффекты и размытие композитора",
                        "Compositor effects & blur",
                    ),
                    "",
                    "kcm_kwin_effects",
                );
            }
            "multitasking" => {
                self.items.append(&widgets::text(t(
                    "Открытие, закрытие, разворачивание, привязка и фокус окон зависят от оконного менеджера. Mosaic не получает отсюда их эффект и длительность; пробное окно не будет выдавать произвольную анимацию за действующую.",
                    "Opening, closing, maximizing, snapping and focusing windows belong to the window manager. Its effects and durations are not exposed here, so no substitute animation is shown."
                ), "mosaic-muted"));
                self.report_action(
                    t("Открытые окна Mosaic", "Mosaic window list"),
                    "shellctl",
                    &["windows"],
                );
                self.route_link("performance");
                self.desktop_panel(
                    t("Поведение окон", "Window behavior"),
                    "multitasking",
                    "kcm_kwinoptions",
                );
            }
            "workspaces" | "context-menus" => {
                self.desktop_panel(
                    t(
                        "Настройки окон композитора",
                        "Compositor window preferences",
                    ),
                    "multitasking",
                    "kcm_kwinoptions",
                );
                self.route_link("shortcuts");
            }
            "shortcuts" | "keyboard" => self.desktop_panel(
                t("Системные сочетания клавиш", "System keyboard shortcuts"),
                "keyboard",
                "kcm_keys",
            ),
            "pointer" => self.desktop_panel(
                t("Устройства ввода композитора", "Compositor input devices"),
                "mouse",
                "kcm_touchpad",
            ),
            "input" => {
                self.route_link("pointer");
                self.route_link("keyboard");
            }
            "proxy" => {
                self.desktop_panel(
                    t("Системный прокси", "System proxy"),
                    "network",
                    "kcm_proxy",
                );
                self.proxy_mode();
                for (sch, ru, en) in [
                    (
                        "org.gnome.system.proxy.http",
                        "Адрес прокси HTTP",
                        "HTTP proxy host",
                    ),
                    (
                        "org.gnome.system.proxy.https",
                        "Адрес прокси HTTPS",
                        "HTTPS proxy host",
                    ),
                    (
                        "org.gnome.system.proxy.socks",
                        "Адрес прокси SOCKS",
                        "SOCKS proxy host",
                    ),
                ] {
                    self.desktop_pref(sch, "host", t(ru, en));
                    self.desktop_number(sch, "port", t("Порт", "Port"), 0., 65535., 1.);
                }
                self.desktop_pref(
                    "org.gnome.system.proxy",
                    "autoconfig-url",
                    t("Адрес файла PAC", "PAC file URL"),
                );
            }
            "dns" => {
                self.report_action(
                    t(
                        "Настройки DNS по соединениям",
                        "Per-connection DNS settings",
                    ),
                    "resolvectl",
                    &["status"],
                );
                self.report_action(t("Маршруты IP", "IP routes"), "ip", &["route", "show"]);
                self.route_link("connections");
            }
            "launcher" => {
                self.open_action(
                    t("Открыть меню приложений", "Open application launcher"),
                    "shellctl",
                    &["launcher"],
                );
                self.route_link("dock");
            }
            "file-types" => self.defaults(),
            "users" => self.desktop_panel(
                t("Пользователи и аватары", "Users and profile pictures"),
                "system",
                "kcm_users",
            ),
            "region" => {
                self.report_action(t("Региональные форматы", "Locale formats"), "locale", &[]);
                self.desktop_panel(
                    t("Язык и регион среды", "Desktop region & language"),
                    "region",
                    "kcm_regionandlang",
                );
                self.route_link("language");
            }
            "datetime" => self.desktop_panel(
                t("Изменить время и часовой пояс", "Change time and time zone"),
                "system",
                "kcm_clock",
            ),
            "reading" => {
                self.desktop_number(
                    "org.gnome.desktop.interface",
                    "text-scaling-factor",
                    t("Масштаб текста GTK", "GTK text scale"),
                    0.5,
                    3.,
                    0.05,
                );
                self.desktop_number(
                    "org.gnome.desktop.interface",
                    "cursor-size",
                    t("Размер курсора", "Cursor size"),
                    8.,
                    128.,
                    1.,
                );
                self.route_link("motion");
            }
            "motion" => self.route_link("reading"),
            "visual-alerts" => {
                self.desktop_panel(
                    t("Визуальный сигнал композитора", "Compositor visual bell"),
                    "universal-access",
                    "kcm_access",
                );
                self.route_link("notifications");
            }
            "activity" => {
                self.desktop_boolean(
                    "org.gnome.desktop.privacy",
                    "remember-recent-files",
                    t("Запоминать недавние файлы", "Remember recent files"),
                );
                self.desktop_boolean(
                    "org.gnome.desktop.privacy",
                    "remember-app-usage",
                    t(
                        "Запоминать использование приложений",
                        "Remember application usage",
                    ),
                );
            }
            "sensors" => {
                self.desktop_panel(
                    t("Политика приватности сеанса", "Session privacy policy"),
                    "privacy",
                    "kcm_flatpak",
                );
                self.route_link("permissions");
            }
            "security" => {
                self.report_action(
                    t("Состояние системной безопасности", "System security status"),
                    "systemd-analyze",
                    &["--no-pager", "security", "--user", "mosaic-shell.service"],
                );
                self.route_link("lock");
            }
            "components" => {
                self.service_restart("mosaic-shell.service");
                self.service_restart("mosaic-services.service");
                self.route_link("diagnostics");
            }
            "rendering" => {
                self.service_restart("mosaic-shell.service");
                self.route_link("wallpaper-performance");
                self.route_link("diagnostics");
                let r = widgets::card(t("Графическая сессия", "Graphics session"), "");
                if let Some(d) = gtk::gdk::Display::default() {
                    r.append(&widgets::text(d.type_().name(), ""));
                }
                for key in ["XDG_SESSION_TYPE", "GSK_RENDERER", "WLR_RENDERER"] {
                    if let Ok(v) = std::env::var(key) {
                        r.append(&widgets::text(&format!("{key}: {v}"), ""));
                    }
                }
                self.items.append(&r);
            }
            _ => {}
        }
    }
    fn proxy_mode(self: &Rc<Self>) {
        let key = "mode";
        let Some((s, row)) = self.gsettings(
            "org.gnome.system.proxy",
            key,
            self.t(
                "Режим прокси для приложений GLib",
                "Proxy mode for GLib apps",
            ),
        ) else {
            return;
        };
        let vals = ["none", "manual", "auto"];
        let d = gtk::DropDown::from_strings(&[
            self.t("Без прокси", "None"),
            self.t("Вручную", "Manual"),
            self.t("Автоконфигурация", "Automatic"),
        ]);
        d.set_widget_name("system:org.gnome.system.proxy:mode");
        d.set_selected(
            vals.iter()
                .position(|v| *v == s.string(key))
                .map_or(gtk::INVALID_LIST_POSITION, |i| i as u32),
        );
        d.set_sensitive(s.is_writable(key));
        d.update_property(&[gtk::accessible::Property::Label(
            self.t("Режим прокси", "Proxy mode"),
        )]);
        row.append(&d);
        super::desktop_watch::observe(self, &s, key, &d, move |s, d| {
            d.set_sensitive(s.is_writable(key));
            d.set_selected(
                vals.iter()
                    .position(|v| *v == s.string(key))
                    .map_or(gtk::INVALID_LIST_POSITION, |i| i as u32),
            );
        });
        let weak = Rc::downgrade(self);
        d.connect_selected_notify(move |d| {
            let Some(c) = weak.upgrade() else { return };
            if c.syncing.get() {
                return;
            }
            if let Some(&v) = vals.get(d.selected() as usize)
                && let Err(e) = s.set_string(key, v)
            {
                super::desktop_watch::reflection(&c, || {
                    d.set_selected(
                        vals.iter()
                            .position(|v| *v == s.string(key))
                            .map_or(gtk::INVALID_LIST_POSITION, |i| i as u32),
                    )
                });
                c.status(&e.to_string());
            }
        });
    }
    fn service_restart(self: &Rc<Self>, unit: &'static str) {
        let area = widgets::card(
            unit,
            self.t(
                "Перезапуск кратковременно прервёт работу этого компонента.",
                "Restarting briefly interrupts this component.",
            ),
        );
        self.items.append(&area);
        let weak = Rc::downgrade(self);
        let target = area.downgrade();
        glib::spawn_future_local(async move {
            let Some(bin) = system::exe("systemctl") else {
                return;
            };
            let result = system::report(
                &bin,
                &["--user", "show", "--property=ActiveState", "--value", unit],
            )
            .await;
            let (Some(s), Some(area)) = (weak.upgrade(), target.upgrade()) else {
                return;
            };
            if result.as_deref() != Ok("active") {
                area.append(&widgets::text(
                    s.t(
                        "Служба не запущена в этом сеансе.",
                        "Service is not active in this session.",
                    ),
                    "mosaic-muted",
                ));
                return;
            }
            let btn = widgets::button(s.t("Перезапустить…", "Restart…"));
            area.append(&btn);
            let w = Rc::downgrade(&s);
            btn.connect_clicked(move |_| {
                if let Some(s) = w.upgrade() {
                    let weak = Rc::downgrade(&s);
                    let bin = bin.clone();
                    widgets::confirm(
                        s.window.upcast_ref(),
                        s.t("Перезапустить компонент?", "Restart component?"),
                        unit,
                        s.t("Отмена", "Cancel"),
                        s.t("Перезапустить", "Restart"),
                        move || {
                            glib::spawn_future_local(async move {
                                let result =
                                    system::report(&bin, &["--user", "try-restart", unit]).await;
                                if let Some(s) = weak.upgrade() {
                                    match result {
                                        Ok(_) => s.status(
                                            s.t("Компонент перезапущен.", "Component restarted."),
                                        ),
                                        Err(e) => s.status(&e),
                                    }
                                }
                            });
                        },
                    );
                }
            });
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_module_matching() {
        assert!(installed("  kcm_kscreen - Displays", "kcm_kscreen"));
        assert!(!installed("kcm_kscreenlocker", "kcm_kscreen"));
    }
}
