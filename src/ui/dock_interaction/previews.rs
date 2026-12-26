use super::*;

const MAX_FRAMES: usize = 128;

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

    // Keep a last good frame per live window. Only capture missing frames in
    // the background. Avoid concurrent grim requests for the same source.
    pub(in crate::ui) fn warm_previews(self: &Rc<Self>, events: async_channel::Receiver<()>) {
        let owner = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let mut failed = std::collections::HashMap::new();
            loop {
                // Coalesce bursts of window events. Sleep indefinitely when the cache is complete.
                if failed.is_empty() {
                    if events.recv().await.is_err() {
                        break;
                    }
                } else {
                    futures_lite::future::or(
                        async {
                            let _ = events.recv().await;
                        },
                        glib::timeout_future(Duration::from_secs(5)),
                    )
                    .await;
                }
                glib::timeout_future(Duration::from_millis(40)).await;
                let Some(view) = owner.upgrade() else { break };
                if !view.settings.borrow().dock.hover.cards_enabled {
                    view.preview_cache.borrow_mut().clear();
                    failed.clear();
                    continue;
                }
                let targets = {
                    let tracker = view.tracker.borrow();
                    let mut cache = view.preview_cache.borrow_mut();
                    cache.retain(|frame| {
                        tracker.preview_identifier(frame.key) == Some(&frame.identifier)
                    });
                    failed.retain(|_, time: &mut Instant| time.elapsed() < Duration::from_secs(5));
                    view.windows
                        .borrow()
                        .iter()
                        .filter_map(|window| {
                            let key = (window.epoch, window.id);
                            if failed.contains_key(&key)
                                || cache.iter().any(|frame| frame.key == key)
                            {
                                return None;
                            }
                            Some((key, tracker.preview_identifier(key)?.to_owned()))
                        })
                        .take(MAX_FRAMES - cache.len())
                        .collect::<Vec<_>>()
                };
                drop(view);
                for (key, identifier) in targets {
                    let Some(view) = owner.upgrade() else { return };
                    if !view.settings.borrow().dock.hover.cards_enabled {
                        break;
                    }
                    if view.tracker.borrow().preview_identifier(key) != Some(&identifier)
                        || view
                            .preview_cache
                            .borrow()
                            .iter()
                            .any(|frame| frame.key == key)
                    {
                        continue;
                    }
                    if view.preview_busy.get() {
                        let _ = view.preview_wakeup.try_send(());
                        break;
                    }
                    view.preview_busy.set(true);
                    let requested = identifier.clone();
                    let result =
                        gio::spawn_blocking(move || crate::dock_preview::capture(&requested)).await;
                    view.preview_busy.set(false);
                    if view.tracker.borrow().preview_identifier(key) != Some(&identifier)
                        || !view.settings.borrow().dock.hover.cards_enabled
                    {
                        continue;
                    }
                    if let Ok(Some(bytes)) = result
                        && let Some(texture) = crate::dock_preview::texture(bytes)
                    {
                        let mut cache = view.preview_cache.borrow_mut();
                        if cache.len() < MAX_FRAMES && !cache.iter().any(|frame| frame.key == key) {
                            cache.push_back(CachedFrame {
                                key,
                                identifier,
                                texture,
                                captured: Instant::now(),
                            });
                        }
                    } else {
                        failed.insert(key, Instant::now());
                    }
                }
            }
        });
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
                let candidate = {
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
                        let identifier = tracker.preview_identifier(row.key);
                        if row.preview.invalidate(identifier) {
                            row.describe();
                        }
                        if visible
                            && row.preview.identifier.borrow().is_none()
                            && let Some(frame) = view.preview_cache.borrow().iter().find(|frame| {
                                frame.key == row.key
                                    && Some(frame.identifier.as_str()) == identifier
                            })
                        {
                            row.preview
                                .display(frame.identifier.clone(), &frame.texture);
                            row.preview.last_attempt.set(Some(frame.captured));
                            row.describe();
                        }
                        if visible
                            && candidate.is_none()
                            && !view.preview_busy.get()
                            && let Some(identifier) = identifier
                            && row
                                .preview
                                .last_attempt
                                .get()
                                .is_none_or(|time| time.elapsed() >= Duration::from_millis(1500))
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
                let Some(open) = cards.as_ref().filter(|open| open.popup == popup) else {
                    break;
                };
                let Some(row) = open.rows.iter().find(|row| row.key == key) else {
                    continue;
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
                    cache.retain(|frame| frame.key != key);
                    cache.truncate(MAX_FRAMES - 1);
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

    pub(in crate::ui) fn focus_cards(
        self: &Rc<Self>,
        dock: &Rc<DockView>,
        id: &str,
        button: &gtk::Button,
    ) {
        let same = dock
            .cards
            .borrow()
            .as_ref()
            .is_some_and(|open| open.app == id);
        if !same {
            dock.close_cards();
            self.show_cards(dock, id, button);
        }
        if let Some(open) = dock.cards.borrow().as_ref()
            && let Some(row) = open.rows.first()
        {
            open.keyboard.set(true);
            row.button.grab_focus();
        }
    }

    pub(super) fn show_cards(self: &Rc<Self>, dock: &Rc<DockView>, id: &str, button: &gtk::Button) {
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
        // One horizontal filmstrip. Bound it to this output; an overflowing
        // group scrolls instead of stacking previews or leaving the monitor.
        let output_width = dock.geometry.get().map_or(800, |r| r.width());
        let reserved = if dock.dock.edge().vertical() {
            dock.dock.window().width()
        } else {
            0
        };
        let available = (output_width - reserved - 32).max(64);
        let tile_width = if windows.len() == 1 { 248 } else { 200 }.min(available);
        let list = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let app = self.app_entry(id);
        let capture_available = self.tracker.borrow().preview_available();
        let preview_height = if windows.len() == 1 { 144 } else { 106 };
        let mut rows = Vec::with_capacity(windows.len());
        for window in &windows {
            let card = gtk::Button::new();
            card.add_css_class("dock-window-card");
            card.set_width_request(tile_width);
            let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let title = label("");
            title.add_css_class("dock-window-caption");
            title.set_xalign(0.5);
            title.set_width_chars(1);
            title.set_max_width_chars(22);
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
            contents.append(&label("Миниатюра недоступна"));
            let preview = CardPreview::new(&contents, capture_available, preview_height);
            frame.append(&preview.stack);
            frame.append(&title);
            card.set_child(Some(&frame));
            let weak = Rc::downgrade(self);
            let owner = Rc::downgrade(dock);
            let key = (window.epoch, window.id);
            let item = gtk::Overlay::new();
            item.set_child(Some(&card));
            // Sibling of Activate, not a nested button: closing must never
            // activate the window or transfer input to its application.
            let close = gtk::Button::with_label("×");
            close.add_css_class("dock-card-close");
            close.set_halign(gtk::Align::End);
            close.set_valign(gtk::Align::Start);
            item.add_overlay(&close);
            let view = Rc::downgrade(self);
            let owner_close = Rc::downgrade(dock);
            let app_id = id.to_owned();
            close.connect_clicked(move |_| {
                if let (Some(v), Some(d)) = (view.upgrade(), owner_close.upgrade()) {
                    let current = v.windows.borrow();
                    if let Some(w) = v
                        .dock_windows(&d, &current)
                        .find(|w| (w.epoch, w.id) == key && v.key(w) == app_id)
                        && let Err(e) = v.tracker.borrow().request(w.epoch, w.id, "close")
                    {
                        v.fail(&e);
                    }
                }
            });
            let row = WindowCard {
                key,
                item: item.clone(),
                close,
                button: card.clone(),
                title,
                status: Cell::new(""),
                preview,
            };
            if let Some(identifier) = self.tracker.borrow().preview_identifier(key)
                && let Some(frame) = self
                    .preview_cache
                    .borrow()
                    .iter()
                    .find(|frame| frame.key == key && frame.identifier == identifier)
            {
                row.preview.display(identifier.to_owned(), &frame.texture);
                row.preview.last_attempt.set(Some(frame.captured));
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
            list.append(&item);
        }
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .min_content_width(tile_width)
            .max_content_width(available)
            .propagate_natural_width(true)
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
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(dock);
        let anchor_button = button.downgrade();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(d) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if key == gdk::Key::Escape {
                let was_keyboard = d
                    .cards
                    .borrow()
                    .as_ref()
                    .is_some_and(|open| open.keyboard.get());
                d.close_cards();
                if was_keyboard && let Some(b) = anchor_button.upgrade() {
                    b.grab_focus();
                }
                return glib::Propagation::Stop;
            }
            // A GtkOverlay's default traversal can send Tab from the last
            // visible card back to the first Activate button. Give every
            // card an explicit Activate → its own Close → next-card order.
            if key == gdk::Key::Tab || key == gdk::Key::ISO_Left_Tab {
                let backward = key == gdk::Key::ISO_Left_Tab
                    || modifiers.contains(gdk::ModifierType::SHIFT_MASK);
                let step = {
                    let cards = d.cards.borrow();
                    cards.as_ref().and_then(|open| {
                        open.rows.iter().enumerate().find_map(|(i, row)| {
                            (row.button.has_focus() || row.close.has_focus()).then(|| {
                                let index = 2 * i + usize::from(row.close.has_focus());
                                let next = if backward {
                                    index.checked_sub(1)
                                } else {
                                    index.checked_add(1)
                                };
                                next.and_then(|n| {
                                    open.rows.get(n / 2).map(|r| {
                                        if n % 2 == 0 {
                                            r.button.clone()
                                        } else {
                                            r.close.clone()
                                        }
                                    })
                                })
                            })
                        })
                    })
                };
                match step {
                    Some(Some(button)) => {
                        button.grab_focus();
                    }
                    Some(None) => {
                        d.close_cards();
                        if let Some(b) = anchor_button.upgrade() {
                            b.grab_focus();
                        }
                    }
                    None => return glib::Propagation::Proceed,
                }
                return glib::Propagation::Stop;
            }
            if matches!(
                key,
                gdk::Key::Right | gdk::Key::Left | gdk::Key::Home | gdk::Key::End
            ) && let Some(open) = d.cards.borrow().as_ref()
                && !open.rows.is_empty()
            {
                let current = open
                    .rows
                    .iter()
                    .position(|row| row.button.has_focus() || row.close.has_focus())
                    .unwrap_or_default();
                let last = open.rows.len() - 1;
                let next = match key {
                    gdk::Key::Home => 0,
                    gdk::Key::End => last,
                    gdk::Key::Left => current.saturating_sub(1),
                    _ => current.saturating_add(1).min(last),
                };
                open.rows[next].button.grab_focus();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        popover.add_controller(keys);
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
            list,
            keyboard: Cell::new(false),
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
