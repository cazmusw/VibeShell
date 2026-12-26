use super::{Center, catalog::Page, fields, system, widgets};
use gtk::{gio, glib, prelude::*};
use std::rc::Rc;
impl Center {
    pub fn home(self: &Rc<Self>) {
        let profile = widgets::card(self.t("Ваш компьютер", "Your device"), "");
        let id = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let avatar = gtk::Image::from_icon_name("avatar-default-symbolic");
        avatar.set_pixel_size(44);
        id.append(&avatar);
        let ident = widgets::text("", "");
        id.append(&ident);
        profile.append(&id);
        self.items.append(&profile);
        let weak = ident.downgrade();
        let img = avatar.downgrade();
        glib::spawn_future_local(async move {
            let profile = gio::spawn_blocking(system::profile).await;
            if let (Ok((u, d, h)), Some(label)) = (profile, weak.upgrade()) {
                label.set_text(&format!("{u}\n{d}\n{h}"));
            }
            if let Some(img) = img.upgrade() {
                let avatar = glib::home_dir().join(".face");
                if let Ok(m) = std::fs::metadata(&avatar)
                    && m.is_file()
                    && m.len() < 1_048_576
                {
                    img.set_from_file(Some(avatar));
                }
            }
        });
        let nm = gio::NetworkMonitor::default();
        profile.append(&widgets::text(
            if nm.is_network_available() {
                self.t("Сеть доступна", "Network available")
            } else {
                self.t("Нет подключения", "Offline")
            },
            "mosaic-muted",
        ));
        for id in ["theme", "wallpaper", "display", "dock"] {
            let p = super::catalog::page(id).unwrap();
            self.link(id, self.tr(p.name), self.tr(p.desc), None);
        }
        let recent = self.recent.borrow().clone();
        if !recent.is_empty() {
            self.items.append(&widgets::text(
                self.t("Изменено в этом сеансе", "Changed this session"),
                "mosaic-section-title",
            ));
            for key in recent {
                if let Some(f) = fields::FIELDS.iter().find(|f| f.key == key) {
                    self.link(f.page, self.tr(f.name), self.tr(f.desc), Some(key));
                }
            }
        }
        if self.managed {
            self.route_link("nixos");
        }
        if !nm.is_network_available() {
            let p = super::catalog::page("wifi").unwrap();
            self.link(
                p.id,
                self.t("Настроить подключение", "Set up a network connection"),
                self.tr(p.desc),
                None,
            );
        }
    }
    pub fn build_page(self: &Rc<Self>, p: &Page, focus: Option<&'static str>) {
        if p.id == "dock" {
            self.dock_preview();
        }
        for f in fields::FIELDS.iter().filter(|f| f.page == p.id) {
            self.field(f, focus == Some(f.key));
        }
        let t = |a: &'static str, b: &'static str| self.t(a, b);
        self.extended_page(p.id);
        // Keep drafts, progress and current focusable controls alive between visits.
        if p.id == "nixos" || p.id == "installed" {
            let slot = if p.id == "nixos" {
                &self.nixos_panel
            } else {
                &self.apps_panel
            };
            let mut slot = slot.borrow_mut();
            let page = slot.get_or_insert_with(|| {
                if p.id == "nixos" {
                    super::nixos_editor::panel(self)
                } else {
                    super::applications::panel()
                }
            });
            // The first route constructs and roots its editor once. Following
            // visits only map it again, preserving the accessible GTK context.
            if page.parent().is_none() {
                self.items.append(page);
            }
            page.set_visible(true);
            drop(slot);
            if p.id == "installed" {
                self.local("installed");
            }
            return;
        }
        if matches!(
            p.id,
            "account"
                | "language"
                | "workspaces"
                | "datetime"
                | "configuration"
                | "startup"
                | "about"
                | "versions"
                | "security"
                | "storage"
                | "fonts"
                | "input"
        ) {
            self.link("nixos", t("Изменить конфигурацию NixOS", "Edit NixOS configuration"),
                t("Фактические показания ниже доступны для чтения. Постоянные параметры меняются в исходном файле.", "Observations are read-only. Edit persistent settings in their source file."), None);
        }
        match p.id {
            "archive" => {
                if let Some(prefs) = mosaic_files::archive_integration::preferences() {
                    for (key, label, hint) in [
                        (
                            "file-actions",
                            t(
                                "Команды архивации в Mosaic Files",
                                "Archive actions in Mosaic Files",
                            ),
                            t(
                                "Добавляет подменю для выделенных файлов.",
                                "Adds a submenu for the selected files.",
                            ),
                        ),
                        (
                            "prefer-mosaic",
                            t(
                                "Открывать архивы в Mosaic",
                                "Prefer Mosaic when opening archives",
                            ),
                            t(
                                "Только в Проводнике Mosaic. Системные ассоциации не изменяются.",
                                "Only affects Mosaic Files. System-wide MIME defaults are not changed.",
                            ),
                        ),
                    ] {
                        let row = widgets::card(label, hint);
                        let toggle = gtk::Switch::builder().halign(gtk::Align::Start).build();
                        toggle.update_property(&[gtk::accessible::Property::Label(label)]);
                        prefs.bind(key, &toggle, "active").build();
                        row.append(&toggle);
                        self.items.append(&row);
                    }
                }

                self.open_action(
                    t(
                        "Настройки архиватора и профили сжатия",
                        "Archive preferences and compression profiles",
                    ),
                    "mosaic-archive",
                    &["--settings"],
                );
                self.open_action(
                    t("Очередь архивных операций", "Archive operation queue"),
                    "mosaic-archive",
                    &["--operations"],
                );
                self.link(
                    "defaults",
                    t("Ассоциации файлов", "File associations"),
                    t(
                        "Выбор приложения изменяется только по вашей команде.",
                        "Default applications change only when you choose one.",
                    ),
                    None,
                );
                self.link(
                    "theme",
                    t("Тема и системный акцент", "Theme and system accent"),
                    t(
                        "Общие параметры оформления Mosaic",
                        "Appearance shared by Mosaic applications",
                    ),
                    None,
                );
            }
            "display" => {
                self.displays();
                self.route_link("brightness");
            }
            "control-center" => self.quick_page(),
            "wifi" | "bluetooth" | "audio" | "brightness" | "media" | "power" => {
                if let Some(page) = mosaic_shell_tools::device_settings::page(p.id) {
                    self.items.append(&page.widget);
                    self.page_provider.replace(Some(page));
                }
            }
            "temperatures" => self.temperatures(),
            "notifications" => self.open_action(
                t("История уведомлений", "Notification history"),
                "shellctl",
                &["notifications", "show"],
            ),
            "storage" => {
                self.report_action(
                    t("Диски и свободное место", "Drives and capacity"),
                    "df",
                    &["-h", "-x", "tmpfs", "-x", "devtmpfs"],
                );
                self.open_action(t("Открыть проводник", "Open Files"), "mosaic-files", &[]);
            }
            "performance" => self.open_action(
                t(
                    "Открыть графики диспетчера задач",
                    "Open Task Manager performance graphs",
                ),
                "mosaic-task-manager",
                &["--page", "performance"],
            ),
            "about" | "input" | "usb" | "traffic" | "startup" | "account" | "language"
            | "workspaces" | "versions" => self.local(p.id),
            "printers" => {
                self.report_action(
                    t("Принтеры и очереди CUPS", "Printers and CUPS queues"),
                    "lpstat",
                    &["-t"],
                );
                self.open_action(
                    t("Настроить принтер", "Configure printer"),
                    "system-config-printer",
                    &[],
                );
            }
            "connections" => {
                self.report_action(
                    t("Активные подключения", "Active connections"),
                    "nmcli",
                    &["-f", "NAME,TYPE,DEVICE", "connection", "show", "--active"],
                );
                self.open_action(
                    t(
                        "Редактировать профили NetworkManager",
                        "Edit NetworkManager profiles",
                    ),
                    "nm-connection-editor",
                    &[],
                );
                self.report_action(t("Состояние DNS", "DNS status"), "resolvectl", &["status"]);
            }
            "wallpaper" => {
                let mon = gtk::prelude::WidgetExt::display(&self.window).monitors();
                let hint = self.output_hint.borrow();
                let initial = (0..mon.n_items())
                    .filter_map(|i| mon.item(i)?.downcast::<gtk::gdk::Monitor>().ok())
                    .find(|m| m.connector().as_deref() == Some(hint.as_str()));
                self.items
                    .append(&mosaic_shell_tools::wallpaper::settings_page(
                        self.window.upcast_ref(),
                        initial.as_ref(),
                    ));
            }
            "fonts" => {
                self.desktop_pref(
                    "org.gnome.desktop.interface",
                    "font-name",
                    t("Системный шрифт GTK", "GTK system font"),
                );
                self.desktop_pref(
                    "org.gnome.desktop.interface",
                    "icon-theme",
                    t("Тема значков GTK", "GTK icon theme"),
                );
                self.desktop_pref(
                    "org.gnome.desktop.interface",
                    "cursor-theme",
                    t("Тема курсора GTK", "GTK cursor theme"),
                );
                self.open_action(
                    t("Посмотреть установленные шрифты", "Browse installed fonts"),
                    "gnome-font-viewer",
                    &[],
                );
            }
            "panel" => self.panel_layout(),
            "defaults" => self.defaults(),
            "permissions" => {
                self.report_action(
                    t("Разрешения порталов", "Portal permissions"),
                    "flatpak",
                    &["permissions"],
                );
                self.open_action(
                    t("Настроить разрешения Flatpak", "Manage Flatpak permissions"),
                    "flatseal",
                    &[],
                );
            }
            "lock" => {
                self.report_action(
                    t("Возможности текущего сеанса", "Session capabilities"),
                    "loginctl",
                    &[
                        "show-session",
                        "self",
                        "-p",
                        "Type",
                        "-p",
                        "Class",
                        "-p",
                        "CanLock",
                        "-p",
                        "LockedHint",
                    ],
                );
                self.items.append(&widgets::text(
                    t(
                        "Политикой входа и блокировки управляет текущий менеджер сеанса.",
                        "Sign-in and lock policies are managed by the active session manager.",
                    ),
                    "mosaic-muted",
                ));
            }
            "datetime" => {
                self.report_action(
                    t(
                        "Часовой пояс и синхронизация",
                        "Time zone and synchronization",
                    ),
                    "timedatectl",
                    &["status"],
                );
            }
            "diagnostics" => {
                let quit = widgets::button(t("Завершить оболочку Mosaic", "Quit Mosaic Shell"));
                self.items.append(&quit);
                let weak = Rc::downgrade(self);
                quit.connect_clicked(move |_| {
                    let Some(s) = weak.upgrade() else { return };
                    let weak = Rc::downgrade(&s);
                    widgets::confirm(
                        s.window.upcast_ref(),
                        s.t("Завершить оболочку Mosaic?", "Quit Mosaic Shell?"),
                        s.t("Панель и док перестанут работать до следующего запуска оболочки. Открытые приложения останутся в сеансе.",
                            "The panel and dock will stop until the shell starts again. Open applications will remain in the session."),
                        s.t("Отмена", "Cancel"), s.t("Завершить", "Quit"),
                        move || {
                            let Some(s) = weak.upgrade() else { return };
                            let Some(ctl) = system::exe("shellctl") else {
                                s.status(s.t("Команда shellctl не найдена.", "shellctl was not found."));
                                return;
                            };
                            let weak = Rc::downgrade(&s);
                            glib::spawn_future_local(async move {
                                let result = system::report(&ctl, &["quit"]).await;
                                if let Some(s) = weak.upgrade() {
                                    match result {
                                        Ok(_) => s.status(s.t("Запрос завершения отправлен.", "Quit request sent.")),
                                        Err(e) => s.status(&e),
                                    }
                                }
                            });
                        },
                    );
                });
                self.report_action(
                    t("Проверить компоненты Mosaic", "Check Mosaic components"),
                    "shellctl",
                    &["doctor"],
                );
                self.report_action(
                    t("Состояние пользовательских служб", "User services status"),
                    "systemctl",
                    &[
                        "--user",
                        "--no-pager",
                        "show",
                        "mosaic-shell.service",
                        "mosaic-services.service",
                        "-p",
                        "Id",
                        "-p",
                        "ActiveState",
                        "-p",
                        "SubState",
                    ],
                );
            }
            "logs" => self.report_action(
                t("Последние события оболочки", "Recent shell events"),
                "shellctl",
                &["logs"],
            ),
            "configuration" => self.backup(),
            "theme" => {
                let tile = widgets::card(
                    t("Предпросмотр", "Preview"),
                    t(
                        "Цвета этого образца меняются вместе с интерфейсом.",
                        "This sample uses the same live colors as the interface.",
                    ),
                );
                let demo =
                    widgets::text(t("Выделенный элемент", "Selected item"), "settings-preview");
                tile.append(&demo);
                self.items.append(&tile);
            }
            _ => {}
        }
        match p.id {
            "startup" => self.open_action(
                t("Управление автозапуском", "Manage startup apps"),
                "mosaic-task-manager",
                &["--page", "startup"],
            ),
            "workspaces" => {
                self.items.append(&widgets::text(t("Рабочие пространства, сочетания клавиш и жесты задаёт текущий композитор. Mosaic не подменяет его конфигурацию.","Workspaces, shortcuts and gestures belong to the running compositor. Mosaic does not overwrite its configuration."),"mosaic-muted"));
            }
            "input" => self.report_action(
                t(
                    "Устройства libinput (если разрешено)",
                    "libinput devices (if permitted)",
                ),
                "libinput",
                &["list-devices"],
            ),
            "versions" => {
                if std::path::Path::new("/run/current-system").exists() {
                    self.report_action(
                        t("История поколений NixOS", "NixOS generation history"),
                        "nixos-rebuild",
                        &["list-generations"],
                    );
                }
                self.route_link("installed");
            }
            "accounts" | "account" => self.report_action(
                t("Сеансы пользователя", "User sessions"),
                "loginctl",
                &["list-sessions", "--no-legend"],
            ),
            "motion" => {
                self.desktop_boolean(
                    "org.gnome.desktop.a11y.interface",
                    "high-contrast",
                    t("Высокая контрастность GTK", "GTK high contrast"),
                );
                self.open_action(
                    t("Открыть настройки Orca", "Open Orca settings"),
                    "orca",
                    &["--setup"],
                );
            }
            _ => {}
        }
    }
    pub(super) fn local(self: &Rc<Self>, id: &'static str) {
        let row = widgets::card(self.t("Текущее состояние", "Current status"), "");
        let label = widgets::text(self.t("Чтение…", "Reading…"), "");
        label.set_selectable(true);
        row.append(&label);
        self.items.append(&row);
        let en = self.en.get();
        let weak = label.downgrade();
        let no = self.t("Нет доступных записей.", "No entries available.");
        glib::spawn_future_local(async move {
            let out = gio::spawn_blocking(move || system::local_report(id, en))
                .await
                .unwrap_or_default();
            if let Some(l) = weak.upgrade() {
                l.set_text(if out.is_empty() { no } else { &out });
            }
        });
    }
    pub(super) fn open_action(
        self: &Rc<Self>,
        label: &str,
        name: &'static str,
        args: &'static [&'static str],
    ) {
        let row = widgets::card(label, "");
        let Some(path) = system::exe(name) else {
            row.append(&widgets::text(
                &format!(
                    "{}: {name}",
                    self.t("Не установлен компонент", "Component not installed")
                ),
                "mosaic-muted",
            ));
            self.items.append(&row);
            return;
        };
        let b = widgets::button(self.t("Открыть", "Open"));
        row.append(&b);
        self.items.append(&row);
        b.update_property(&[gtk::accessible::Property::Label(label)]);
        let weak = Rc::downgrade(self);
        b.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                if name == "shellctl" {
                    let p = path.clone();
                    glib::spawn_future_local(async move {
                        if let Err(e) = system::report(&p, args).await {
                            s.status(&e);
                        }
                    });
                } else if let Err(e) = system::launch(name, args) {
                    s.status(&e);
                }
            }
        });
    }
    pub(super) fn report_action(
        self: &Rc<Self>,
        label: &str,
        name: &'static str,
        args: &'static [&'static str],
    ) {
        let row = widgets::card(label, "");
        self.items.append(&row);
        let Some(path) = system::exe(name) else {
            row.append(&widgets::text(
                &format!(
                    "{}: {name}",
                    self.t("Не установлен компонент", "Component not installed")
                ),
                "mosaic-muted",
            ));
            return;
        };
        let show = widgets::button(self.t("Показать", "Show"));
        show.update_property(&[gtk::accessible::Property::Label(label)]);
        row.append(&show);
        let out = widgets::text("", "");
        out.set_selectable(true);
        row.append(&out);
        let no = self.t("Нет записей.", "No entries.");
        let busy = self.t("Чтение…", "Reading…");
        show.connect_clicked(move |b| {
            b.set_sensitive(false);
            out.set_text(busy);
            let p = path.clone();
            let out = out.downgrade();
            let b = b.downgrade();
            glib::spawn_future_local(async move {
                let r = system::report(&p, args).await.unwrap_or_else(|e| e);
                if let Some(o) = out.upgrade() {
                    o.set_text(if r.is_empty() { no } else { &r });
                }
                if let Some(b) = b.upgrade() {
                    b.set_sensitive(true);
                }
            });
        });
    }
    pub(super) fn defaults(self: &Rc<Self>) {
        for (mime, name) in [
            (
                "x-scheme-handler/https",
                self.t("Ссылки HTTPS", "HTTPS links"),
            ),
            ("x-scheme-handler/http", self.t("Ссылки HTTP", "HTTP links")),
            (
                "x-scheme-handler/mailto",
                self.t("Ссылки электронной почты", "Email links"),
            ),
            ("text/html", self.t("HTML-документы", "HTML documents")),
            ("application/pdf", self.t("Документы PDF", "PDF documents")),
            ("image/png", self.t("Изображения PNG", "PNG images")),
            ("text/plain", self.t("Текстовые файлы", "Text files")),
        ] {
            let row = widgets::card(name, "");
            self.items.append(&row);
            let weak = Rc::downgrade(self);
            let target = row.downgrade();
            glib::spawn_future_local(async move {
                let q = gio::spawn_blocking(move || {
                    let current = gio::AppInfo::default_for_type(mime, false)
                        .and_then(|a| a.id())
                        .map(|s| s.to_string());
                    let mut apps = gio::AppInfo::all_for_type(mime)
                        .into_iter()
                        .chain(gio::AppInfo::all().into_iter().filter(|a| a.should_show()))
                        .filter_map(|a| Some((a.id()?.to_string(), a.display_name().to_string())))
                        .collect::<Vec<_>>();
                    apps.sort_by(|a, b| a.0.cmp(&b.0));
                    apps.dedup_by(|a, b| a.0 == b.0);
                    apps.sort_by(|a, b| a.1.cmp(&b.1));
                    (current, apps)
                })
                .await;
                let (Some(s), Some(row), Ok((current, apps))) =
                    (weak.upgrade(), target.upgrade(), q)
                else {
                    return;
                };
                if apps.is_empty() {
                    row.append(&widgets::text(
                        s.t(
                            "В сеансе нет зарегистрированных приложений.",
                            "No applications registered for this session.",
                        ),
                        "mosaic-muted",
                    ));
                    return;
                }
                let names = apps.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>();
                let d = gtk::DropDown::from_strings(&names);
                d.set_enable_search(true);
                d.set_selected(
                    current
                        .as_ref()
                        .and_then(|c| apps.iter().position(|(id, _)| id == c))
                        .map_or(gtk::INVALID_LIST_POSITION, |i| i as u32),
                );
                d.update_property(&[gtk::accessible::Property::Label(name)]);
                row.append(&d);
                let b = widgets::button(s.t("Использовать по умолчанию", "Set as default"));
                row.append(&b);
                let w = Rc::downgrade(&s);
                b.connect_clicked(move |_| {
                    if let Some(s) = w.upgrade()
                        && let Some((id, _)) = apps.get(d.selected() as usize)
                    {
                        if let Some(app) = gio_unix::DesktopAppInfo::new(id) {
                            match app.set_as_default_for_type(mime) {
                                Ok(()) => s.status(s.t(
                                    "Приложение по умолчанию сохранено.",
                                    "Default application saved.",
                                )),
                                Err(e) => s.status(e.message()),
                            }
                        } else {
                            s.status(s.t(
                                "Приложение больше не установлено.",
                                "Application is no longer installed.",
                            ));
                        }
                    }
                });
            });
        }
    }
    pub(super) fn gsettings(
        &self,
        sch: &str,
        key: &str,
        label: &str,
    ) -> Option<(gio::Settings, gtk::Box)> {
        let row=widgets::card(label,self.t("Изменяет параметр выбранной схемы рабочего стола для приложений, которые её поддерживают.","Changes the desktop setting for applications that support this schema."));
        self.items.append(&row);
        row.set_widget_name(&format!("system:{sch}:{key}:fallback"));
        row.set_focusable(true);
        let schema = super::catalog::available_schema(sch, key);
        let Some(schema) = schema else {
            row.append(&widgets::text(
                self.t(
                    "Схема недоступна в этой системе.",
                    "Schema unavailable on this system.",
                ),
                "mosaic-muted",
            ));
            return None;
        };
        Some((
            gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None),
            row,
        ))
    }
    pub(super) fn desktop_pref(self: &Rc<Self>, schema: &str, key: &'static str, label: &str) {
        let Some((s, row)) = self.gsettings(schema, key, label) else {
            return;
        };
        let entry = gtk::Entry::new();
        entry.set_widget_name(&format!("system:{schema}:{key}"));
        entry.set_text(&s.string(key));
        entry.set_max_length(256);
        entry.update_property(&[gtk::accessible::Property::Label(label)]);
        row.append(&entry);
        let b = widgets::button(self.t("Применить", "Apply"));
        b.set_sensitive(s.is_writable(key));
        row.append(&b);
        let w = Rc::downgrade(self);
        let empty_ok = schema.starts_with("org.gnome.system.proxy");
        b.connect_clicked(move |_| {
            if let Some(c) = w.upgrade() {
                let v = entry.text();
                if !v.trim().is_empty() || empty_ok {
                    match s.set_string(key, &v) {
                        Ok(()) => c.status(c.t("Сохранено.", "Saved.")),
                        Err(e) => c.status(&e.to_string()),
                    }
                }
            }
        });
    }
    pub(super) fn desktop_boolean(self: &Rc<Self>, schema: &str, key: &'static str, label: &str) {
        let Some((s, row)) = self.gsettings(schema, key, label) else {
            return;
        };
        let w = gtk::Switch::new();
        w.set_widget_name(&format!("system:{schema}:{key}"));
        w.set_halign(gtk::Align::Start);
        w.set_active(s.boolean(key));
        w.set_sensitive(s.is_writable(key));
        w.update_property(&[gtk::accessible::Property::Label(label)]);
        row.append(&w);
        let weak = Rc::downgrade(self);
        w.connect_state_set(move |_, v| {
            if s.set_boolean(key, v).is_ok() {
                glib::Propagation::Proceed
            } else {
                if let Some(c) = weak.upgrade() {
                    c.status(c.t("Запись отклонена.", "Change rejected."));
                }
                glib::Propagation::Stop
            }
        });
    }
}
