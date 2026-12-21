use super::*;

impl View {
    pub(in crate::ui) fn hover_cards(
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

    pub(in crate::ui) fn cards_hide_delay(&self) -> u64 {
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
}
