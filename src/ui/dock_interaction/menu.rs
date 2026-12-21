use super::*;

impl View {
    pub(super) fn dock_icon_key(&self, id: &str) -> Option<String> {
        let app = self.app_entry(id);
        let key = app.as_ref().map_or(id, |entry| &entry.model.id);
        crate::dock_icons::valid_key(key).then(|| key.to_owned())
    }

    fn choose_dock_icon(self: &Rc<Self>, parent: gtk::ApplicationWindow, key: String) {
        if self.path.is_symlink() {
            self.show_error(&ApiError::PermissionDenied("managed configuration".into()));
            return;
        }
        self.release_dock_focus();
        if gio::SettingsSchemaSource::default()
            .and_then(|source| source.lookup("org.gtk.gtk4.Settings.FileChooser", true))
            .is_none()
        {
            self.dock_icon_error(&parent, "Для выбора файла нужны схемы настроек GTK 4.");
            return;
        }
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Изображения PNG"));
        filter.add_mime_type("image/png");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let chooser = gtk::FileDialog::builder()
            .title("Выбрать значок Dock")
            .accept_label("Выбрать")
            .filters(&filters)
            .default_filter(&filter)
            .modal(true)
            .build();
        let config = self.path.clone();
        let view = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = chooser.open_future(Some(&parent)).await;
            let imported = match result {
                Ok(file) => {
                    let Some(source) = file.path() else {
                        if let Some(view) = view.upgrade() {
                            view.dock_icon_error(&parent, "Выберите локальный файл PNG.");
                        }
                        return;
                    };
                    gio::spawn_blocking(move || crate::dock_icons::import_png(&config, &source))
                        .await
                }
                Err(error)
                    if error.matches(gtk::DialogError::Dismissed)
                        || error.matches(gtk::DialogError::Cancelled) =>
                {
                    return;
                }
                Err(_) => {
                    if let Some(view) = view.upgrade() {
                        view.dock_icon_error(&parent, "Не удалось открыть окно выбора значка.");
                    }
                    return;
                }
            };
            let Some(view) = view.upgrade() else { return };
            let Ok(Ok(asset)) = imported else {
                view.dock_icon_error(&parent, "Выберите PNG до 8 МиБ с размером до 4096 пикселей по каждой стороне и до 4 194 304 пикселей всего.");
                return;
            };
            let mut next = view.settings.borrow().clone();
            next.dock_icons.insert(key, asset);
            if let Err(error) = view.commit(next) {
                view.show_error(&error);
            }
        });
    }

    fn dock_icon_error(&self, parent: &gtk::ApplicationWindow, message: &str) {
        crate::diagnostics::event("shell", "dock_icon_import_failed", 1);
        self.fail(message);
        gtk::AlertDialog::builder()
            .message("Не удалось назначить значок")
            .detail(message)
            .buttons(["Закрыть"])
            .cancel_button(0)
            .default_button(0)
            .modal(true)
            .build()
            .show(parent.is_visible().then_some(parent));
    }

    pub(in crate::ui) fn menu(self: &Rc<Self>, dock: &Rc<DockView>, button: &gtk::Button, id: &str) {
        dock.close_cards();
        dock.close_popup();
        let popover = gtk::Popover::new();
        popover.set_position(dock.dock.popup_position());
        popover.add_css_class("mosaic-popup");
        popover.set_has_arrow(false);
        popover.set_parent(button);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let windows = self.windows.borrow();
        let (close_action, close_label) = if self.tracker.borrow().force_close_available() {
            ("force-close", "Принудительно закрыть окно")
        } else {
            ("close", "Закрыть окно")
        };
        let mut menu_windows = Vec::new();
        for w in self
            .dock_windows(dock, &windows)
            .filter(|w| self.key(w) == id)
        {
            menu_windows.push((w.epoch, w.id));
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            let b = gtk::Button::with_label(if w.title.is_empty() {
                "Окно"
            } else {
                &w.title
            });
            b.set_hexpand(true);
            if let Some(l) = b.child().and_downcast::<gtk::Label>() {
                l.set_max_width_chars(42);
                l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            }
            let weak = Rc::downgrade(self);
            let window = w.clone();
            let p = popover.downgrade();
            b.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    v.action(&window, "activate");
                }
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
            });
            row.append(&b);
            let close = gtk::Button::with_label("×");
            close.update_property(&[gtk::accessible::Property::Label(close_label)]);
            close.set_tooltip_text(Some(close_label));
            let weak = Rc::downgrade(self);
            let w = w.clone();
            let p = popover.downgrade();
            close.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    v.action(&w, close_action);
                }
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
            });
            row.append(&close);
            content.append(&row);
        }
        if !menu_windows.is_empty() {
            let close = gtk::Button::with_label("Закрыть все");
            let weak = Rc::downgrade(self);
            let owner = Rc::downgrade(dock);
            let app = id.to_owned();
            let targets = menu_windows.clone();
            let p = popover.downgrade();
            close.connect_clicked(move |_| {
                if let (Some(v), Some(dock)) = (weak.upgrade(), owner.upgrade()) {
                    let is_current = v
                        .dock_windows(&dock, &v.windows.borrow())
                        .filter(|window| v.key(window) == app)
                        .map(|w| (w.epoch, w.id))
                        .eq(targets.iter().copied());
                    if is_current {
                        v.release_dock_focus();
                        let tracker = v.tracker.borrow();
                        for &(epoch, id) in &targets {
                            if let Err(error) = tracker.request(epoch, id, "close") {
                                v.fail(&error);
                            }
                        }
                    }
                }
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
            });
            content.append(&close);
        }
        let known = self.app_entry(id).is_some();
        let pins = self.settings.borrow().pins.clone();
        let position = pins.iter().position(|pin| pin == id);
        let pinned = position.is_some();
        let managed = self.path.is_symlink();
        if known {
            let b = gtk::Button::with_label("Открыть новое окно");
            let weak = Rc::downgrade(self);
            let id = id.to_owned();
            let p = popover.downgrade();
            b.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    v.launch(&id);
                }
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
            });
            content.append(&b);
        }
        if known || pinned {
            let b = gtk::Button::with_label(if pinned {
                "Открепить"
            } else {
                "Закрепить"
            });
            b.set_sensitive(!managed);
            let weak = Rc::downgrade(self);
            let id = id.to_owned();
            let p = popover.downgrade();
            b.connect_clicked(move |_| {
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
                if let Some(v) = weak.upgrade() {
                    v.pin(&id, !pinned);
                }
            });
            content.append(&b);
        }
        if managed && (known || pinned) {
            let status = label("Закрепления заданы в конфигурации");
            status.add_css_class("dim-label");
            content.append(&status);
        } else if let Some(position) = position {
            let (previous, next) = if dock.dock.edge().vertical() {
                ("Переместить вверх", "Переместить вниз")
            } else {
                ("Переместить влево", "Переместить вправо")
            };
            let moves = [
                (
                    previous,
                    position.checked_sub(1).map(|index| pins[index].as_str()),
                ),
                (
                    next,
                    (position + 1 < pins.len())
                        .then(|| pins.get(position + 2).map_or("", String::as_str)),
                ),
            ];
            for (text, before) in moves {
                let Some(before) = before else { continue };
                let button = gtk::Button::with_label(text);
                let weak = Rc::downgrade(self);
                let source = id.to_owned();
                let before = before.to_owned();
                let p = popover.downgrade();
                button.connect_clicked(move |_| {
                    if let Some(p) = p.upgrade() {
                        p.popdown();
                    }
                    if let Some(view) = weak.upgrade() {
                        view.reorder_pin(&source, &before);
                    }
                });
                content.append(&button);
            }
        }
        if let Some(key) = self.dock_icon_key(id) {
            let custom = self.settings.borrow().dock_icons.contains_key(&key);
            content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            let item = gtk::Button::with_label("Выбрать значок…");
            item.set_sensitive(!managed);
            let weak = Rc::downgrade(self);
            let parent = dock.dock.window().downgrade();
            let p = popover.downgrade();
            let choose_key = key.clone();
            item.connect_clicked(move |_| {
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
                if let (Some(view), Some(parent)) = (weak.upgrade(), parent.upgrade()) {
                    view.choose_dock_icon(parent, choose_key.clone());
                }
            });
            content.append(&item);
            if custom {
                let item = gtk::Button::with_label("Восстановить значок");
                item.set_sensitive(!managed);
                let weak = Rc::downgrade(self);
                let p = popover.downgrade();
                item.connect_clicked(move |_| {
                    if let Some(p) = p.upgrade() {
                        p.popdown();
                    }
                    if let Some(view) = weak.upgrade() {
                        let mut next = view.settings.borrow().clone();
                        next.dock_icons.remove(&key);
                        if let Err(error) = view.commit(next) {
                            view.show_error(&error);
                        }
                    }
                });
                content.append(&item);
            }
        }
        popover.set_child(Some(&content));
        let weak = Rc::downgrade(dock);
        popover.connect_closed(move |p| {
            if let Some(v) = weak.upgrade() {
                let same = v
                    .popup
                    .borrow()
                    .as_ref()
                    .is_some_and(|open| open.popup == *p);
                if same {
                    v.close_popup();
                }
            }
        });
        *dock.popup.borrow_mut() = Some(DockMenu {
            app: id.into(),
            windows: menu_windows,
            popup: popover.clone(),
        });
        dock.dock.menu(true);
        popover.popup();
    }
}
