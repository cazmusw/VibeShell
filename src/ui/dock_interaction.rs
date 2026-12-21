use super::*;

impl View {
    fn action(&self, w: &Window, action: &str) {
        if action == "activate" {
            self.close_dialog();
        }
        self.release_dock_focus();
        if let Err(e) = self.tracker.borrow().request(w.epoch, w.id, action) {
            self.fail(&e);
        }
    }
    fn dock_windows<'a>(
        &self,
        dock: &DockView,
        windows: &'a [Window],
    ) -> impl Iterator<Item = &'a Window> + use<'a> {
        let output = self.settings.borrow().dock.current_output_only.then(|| {
            dock.monitor
                .borrow()
                .as_ref()
                .and_then(gdk::Monitor::connector)
                .map(|name| name.to_string())
                .unwrap_or_default()
        });
        windows
            .iter()
            .filter(move |window| desktop::dock_window_visible(window, output.as_deref()))
    }
    pub(super) fn activate(self: &Rc<Self>, dock: &DockView, id: &str) {
        self.close_dialog();
        dock.close_cards();
        let group: Vec<_> = self
            .dock_windows(dock, &self.windows.borrow())
            .filter(|w| self.key(w) == id)
            .cloned()
            .collect();
        use desktop::DockClick;
        let decision = desktop::dock_click(&group, self.settings.borrow().dock.minimize_on_click);
        let (epoch, id, action) = match decision {
            DockClick::Launch => return self.launch(id),
            DockClick::Activate(epoch, id) => (epoch, id, "activate"),
            DockClick::Minimize(epoch, id) => (epoch, id, "minimize"),
        };
        if let Some(w) = group.iter().find(|w| (w.epoch, w.id) == (epoch, id)) {
            self.action(w, action);
        }
    }
    pub(super) fn hover_cards(
        self: &Rc<Self>,
        dock: &Rc<DockView>,
        id: String,
        button: gtk::Button,
    ) {
        if !self.settings.borrow().dock.hover.cards_enabled {
            dock.close_cards();
            return;
        }
        if dock
            .cards
            .borrow()
            .as_ref()
            .is_some_and(|open| open.app == id)
        {
            if let Some(timer) = dock.cards_timer.borrow_mut().take() {
                timer.remove();
            }
            return;
        }
        dock.close_cards();
        if dock
            .popup
            .borrow()
            .as_ref()
            .is_some_and(|open| open.popup.is_visible())
        {
            return;
        }
        let weak = Rc::downgrade(self);
        let owner = Rc::downgrade(dock);
        let button = button.downgrade();
        let delay = u64::from(self.settings.borrow().dock.hover.cards_show_delay_ms);
        if delay == 0 {
            if let Some(button) = button.upgrade().filter(|b| b.is_mapped()) {
                self.show_cards(dock, &id, &button);
            }
            return;
        }
        let timer =
            glib::timeout_add_local_once(std::time::Duration::from_millis(delay), move || {
                if let (Some(v), Some(dock)) = (weak.upgrade(), owner.upgrade()) {
                    dock.cards_timer.borrow_mut().take();
                    if let Some(button) = button.upgrade().filter(|b| b.is_mapped()) {
                        v.show_cards(&dock, &id, &button);
                    }
                }
            });
        *dock.cards_timer.borrow_mut() = Some(timer);
    }

    pub(super) fn cards_hide_delay(&self) -> u64 {
        u64::from(self.settings.borrow().dock.hover.cards_hide_delay_ms)
    }

    fn refresh_card_previews(
        self: &Rc<Self>,
        dock: &Rc<DockView>,
        popup: &gtk::Popover,
        scroll: &gtk::ScrolledWindow,
    ) {
        let view = Rc::downgrade(self);
        let dock = Rc::downgrade(dock);
        let popup = popup.downgrade();
        let scroll = scroll.downgrade();
        glib::spawn_future_local(async move {
            let mut interval = Duration::ZERO;
            loop {
                if !interval.is_zero() {
                    glib::timeout_future(interval).await;
                }
                let (Some(view), Some(dock), Some(popup), Some(scroll)) = (
                    view.upgrade(),
                    dock.upgrade(),
                    popup.upgrade(),
                    scroll.upgrade(),
                ) else {
                    break;
                };
                interval = Duration::from_millis(if scroll.height() > 0 { 120 } else { 16 });
                let candidate =
                    {
                        let open = dock.cards.borrow();
                        let Some(open) = open.as_ref().filter(|open| open.popup == popup) else {
                            break;
                        };
                        let tracker = view.tracker.borrow();
                        let mut candidate = None;
                        for (index, row) in open.rows.iter().enumerate() {
                            // Start the first capture before GTK's first allocation.
                            let visible =
                                row.visible_in(&scroll) || (index == 0 && scroll.height() == 0);
                            let identifier = visible
                                .then(|| tracker.preview_identifier(row.key))
                                .flatten();
                            if row.preview.invalidate(identifier) {
                                row.describe();
                            }
                            if candidate.is_none()
                                && !view.preview_busy.get()
                                && let Some(identifier) = identifier
                                && row.preview.last_attempt.get().is_none_or(|time| {
                                    time.elapsed() >= Duration::from_millis(1500)
                                })
                            {
                                row.preview.last_attempt.set(Some(Instant::now()));
                                candidate = Some((row.key, identifier.to_owned()));
                            }
                        }
                        candidate
                    };
                let Some((key, identifier)) = candidate else {
                    continue;
                };
                interval = Duration::ZERO;
                view.preview_busy.set(true);
                let requested = identifier.clone();
                let result =
                    gio::spawn_blocking(move || crate::dock_preview::capture(&requested)).await;
                view.preview_busy.set(false);
                let cards = dock.cards.borrow();
                let Some(row) = cards
                    .as_ref()
                    .filter(|open| open.popup == popup)
                    .and_then(|open| open.rows.iter().find(|row| row.key == key))
                else {
                    break;
                };
                if (!row.visible_in(&scroll) && scroll.height() > 0)
                    || view.tracker.borrow().preview_identifier(key) != Some(identifier.as_str())
                {
                    continue;
                }
                if let Ok(Some(bytes)) = result
                    && let Some(texture) = crate::dock_preview::texture(bytes)
                {
                    let mut cache = view.preview_cache.borrow_mut();
                    cache.retain(|frame| {
                        frame.key != key && frame.captured.elapsed() < Duration::from_secs(8)
                    });
                    cache.truncate(7);
                    cache.push_front(CachedFrame {
                        key,
                        identifier: identifier.clone(),
                        texture: texture.clone(),
                        captured: Instant::now(),
                    });
                    row.preview.display(identifier, &texture);
                    row.describe();
                }
            }
        });
    }

    fn show_cards(self: &Rc<Self>, dock: &Rc<DockView>, id: &str, button: &gtk::Button) {
        if !self.settings.borrow().dock.hover.cards_enabled {
            return;
        }
        let Some(anchor) = button.parent() else {
            return;
        };
        let mut windows: Vec<_> = self
            .dock_windows(dock, &self.windows.borrow())
            .filter(|w| self.key(w) == id)
            .cloned()
            .collect();
        if windows.is_empty() {
            return;
        }
        windows.sort_by_key(|w| (w.epoch, w.id));
        let popover = gtk::Popover::builder()
            .autohide(false)
            .has_arrow(false)
            .position(dock.dock.popup_position())
            .build();
        popover.add_css_class("mosaic-popup");
        popover.add_css_class("dock-cards");
        if self.light() {
            popover.add_css_class("light");
        }
        // The slot stays put while its button grows. Keep the preview still
        // as the pointer moves between the enlarged icon and the preview.
        popover.set_parent(&anchor);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let app = self.app_entry(id);
        let capture_available = self.tracker.borrow().preview_available();
        let preview_height = if windows.len() == 1 { 144 } else { 106 };
        let mut rows = Vec::with_capacity(windows.len());
        for window in &windows {
            let card = gtk::Button::new();
            card.add_css_class("dock-window-card");
            let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let title = label("");
            title.add_css_class("dock-window-caption");
            title.set_xalign(0.5);
            title.set_max_width_chars(32);
            title.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let contents = gtk::Box::new(gtk::Orientation::Vertical, 5);
            contents.add_css_class("dock-window-content");
            let fallback_icon = image(
                app.as_ref().map(|app| &app.info),
                id,
                app.as_ref().map_or(&window.title, |app| &app.name),
                28,
                false,
            );
            fallback_icon.set_vexpand(true);
            fallback_icon.set_valign(gtk::Align::Center);
            contents.append(&fallback_icon);
            let preview = CardPreview::new(&contents, capture_available, preview_height);
            frame.append(&preview.stack);
            frame.append(&title);
            card.set_child(Some(&frame));
            let weak = Rc::downgrade(self);
            let owner = Rc::downgrade(dock);
            let key = (window.epoch, window.id);
            let row = WindowCard {
                key,
                button: card.clone(),
                title,
                status: Cell::new(""),
                preview,
            };
            if let Some(identifier) = self.tracker.borrow().preview_identifier(key)
                && let Some(frame) = self.preview_cache.borrow().iter().find(|frame| {
                    frame.key == key
                        && frame.identifier == identifier
                        && frame.captured.elapsed() < Duration::from_secs(8)
                })
            {
                row.preview.display(identifier.to_owned(), &frame.texture);
            }
            row.update(window);
            rows.push(row);
            card.connect_clicked(move |_| {
                if let (Some(v), Some(dock)) = (weak.upgrade(), owner.upgrade()) {
                    dock.close_cards();
                    if let Some(w) = v
                        .dock_windows(&dock, &v.windows.borrow())
                        .find(|w| (w.epoch, w.id) == key)
                    {
                        v.action(w, "activate");
                    }
                }
            });
            list.append(&card);
        }
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_width(268)
            .max_content_height(300)
            .propagate_natural_height(true)
            .child(&list)
            .build();
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
        panel.add_css_class("dock-cards-panel");
        // Keep the gap inside the popover so the pointer can reach a card
        // without leaving both the Dock button and the popover.
        let clearance = dock.dock.preview_clearance();
        match dock.dock.edge() {
            DockEdge::Bottom => panel.set_margin_bottom(clearance),
            DockEdge::Left => panel.set_margin_start(clearance),
            DockEdge::Right => panel.set_margin_end(clearance),
        }
        panel.append(&scroll);
        popover.set_child(Some(&panel));
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(dock);
        motion.connect_enter(move |_, _, _| {
            if let Some(v) = weak.upgrade()
                && let Some(timer) = v.cards_timer.borrow_mut().take()
            {
                timer.remove();
            }
        });
        let weak = Rc::downgrade(dock);
        let view = Rc::downgrade(self);
        motion.connect_leave(move |_| {
            if let (Some(dock), Some(view)) = (weak.upgrade(), view.upgrade()) {
                dock.defer_cards_close(view.cards_hide_delay());
            }
        });
        popover.add_controller(motion);
        let weak = Rc::downgrade(dock);
        popover.connect_closed(move |p| {
            if let Some(v) = weak.upgrade() {
                let same = v
                    .cards
                    .borrow()
                    .as_ref()
                    .is_some_and(|open| open.popup == *p);
                if same {
                    v.close_cards();
                }
            }
        });
        *dock.cards.borrow_mut() = Some(WindowCards {
            app: id.into(),
            rows,
            popup: popover.clone(),
        });
        dock.dock.menu(true);
        popover.popup();
        if capture_available {
            self.refresh_card_previews(dock, &popover, &scroll);
        }
    }

    fn dock_icon_key(&self, id: &str) -> Option<String> {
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

    pub(super) fn menu(self: &Rc<Self>, dock: &Rc<DockView>, button: &gtk::Button, id: &str) {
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
    fn redraw_dock(&self, dock: &DockView, windows: &[Window]) {
        if !self.settings.borrow().dock.hover.cards_enabled {
            dock.close_cards();
        }
        let dock_windows: Vec<_> = self.dock_windows(dock, windows).collect();
        let stale_cards = dock.cards.borrow().as_ref().is_some_and(|open| {
            let mut group: Vec<_> = dock_windows
                .iter()
                .copied()
                .filter(|w| self.key(w) == open.app)
                .collect();
            group.sort_by_key(|w| (w.epoch, w.id));
            if !group
                .iter()
                .map(|w| (w.epoch, w.id))
                .eq(open.rows.iter().map(|row| row.key))
            {
                return true;
            }
            for (row, window) in open.rows.iter().zip(group) {
                row.preview
                    .invalidate(self.tracker.borrow().preview_identifier(row.key));
                row.update(window);
            }
            false
        });
        if stale_cards {
            dock.close_cards();
        }
        let stale_menu = dock.popup.borrow().as_ref().is_some_and(|open| {
            !dock_windows
                .iter()
                .copied()
                .filter(|w| self.key(w) == open.app)
                .map(|w| (w.epoch, w.id))
                .eq(open.windows.iter().copied())
        });
        if stale_menu {
            dock.close_popup();
        }
        let running: Vec<_> = dock_windows.iter().map(|w| self.key(w)).collect();
        let settings = self.settings.borrow();
        let pins = &settings.pins;
        let items = desktop::dock_order(pins, &running)
            .into_iter()
            .map(|id| {
                let entry = self.app_entry(&id);
                let group: Vec<_> = dock_windows
                    .iter()
                    .copied()
                    .filter(|w| self.key(w) == id)
                    .collect();
                let name = entry.as_ref().map(|a| a.name.as_str()).unwrap_or_else(|| {
                    if id == "window:org.mosaic.Shell.Ui" {
                        "Mosaic"
                    } else if let Some(window) =
                        group.first().filter(|window| window.app_id.is_empty())
                    {
                        &window.title
                    } else {
                        id.trim_start_matches("window:")
                    }
                });
                dock::Item {
                    name: name.into(),
                    pinned: pins.contains(&id),
                    custom_icon: self
                        .dock_icon_key(&id)
                        .and_then(|key| settings.dock_icons.get(&key))
                        .cloned(),
                    windows: group.len(),
                    active: group.iter().any(|w| w.active),
                    pending: self
                        .pending
                        .borrow()
                        .contains(entry.as_ref().map_or(&id, |app| &app.model.id)),
                    id,
                }
            })
            .collect();
        dock.dock.update(
            items,
            |item, size| {
                if let Some(pixels) = item
                    .custom_icon
                    .as_deref()
                    .and_then(|asset| crate::dock_icons::load_png(&self.path, asset, 160))
                {
                    return pixbuf_image(pixels);
                }
                image(
                    self.app_entry(&item.id).as_ref().map(|app| &app.info),
                    &item.id,
                    &item.name,
                    size,
                    true,
                )
            },
            || {
                dock.close_cards();
                dock.close_popup();
            },
        );
    }
    pub(super) fn redraw(self: &Rc<Self>) {
        let windows = self.windows.borrow();
        let only = self.outputs.panels.borrow().len() == 1;
        let settings = self.settings.borrow();
        let borderless = &settings.general.borderless_fullscreen_apps;
        let shell_surfaces_hidden =
            |output: &str| desktop::shell_surfaces_hidden(&windows, borderless, output, only);
        let fullscreen = |window: &desktop::Window| window.covers_fullscreen(borderless);
        self.wallpapers.set_visibility(
            settings.general.reduced_motion,
            windows.iter().any(fullscreen),
            |output| {
                windows
                    .iter()
                    .any(|window| fullscreen(window) && window.on_output(output, only))
            },
        );
        for dock in self.docks() {
            self.redraw_dock(&dock, &windows);
            let monitor = dock.monitor.borrow().clone();
            let selected = monitor
                .as_ref()
                .and_then(gdk::Monitor::connector)
                .unwrap_or_default();
            let fullscreen = monitor.is_some() && shell_surfaces_hidden(&selected);
            if fullscreen {
                dock.close_cards();
                dock.close_popup();
            }
            dock.dock.fullscreen(fullscreen);
        }
        for panel in self.outputs.panels.borrow().iter() {
            let connector = panel.connector();
            panel.window.set_visible(!shell_surfaces_hidden(&connector));
            if let Some(w) = windows
                .iter()
                .find(|w| w.active && w.on_output(&connector, only))
            {
                let key = self.key(w);
                panel.active.set_text(
                    self.app_entry(&key)
                        .as_ref()
                        .map(|a| a.name.as_str())
                        .unwrap_or(if w.app_id == "org.mosaic.Shell.Ui" {
                            "Mosaic"
                        } else {
                            &w.app_id
                        }),
                );
            } else {
                panel.active.set_text("Рабочий стол");
            }
        }
    }
}
