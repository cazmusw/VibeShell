mod icon_choice;

use super::*;

impl View {
    pub(in crate::ui) fn menu(
        self: &Rc<Self>,
        dock: &Rc<DockView>,
        button: &gtk::Button,
        id: &str,
    ) {
        dock.close_cards();
        dock.close_popup();
        let popover = gtk::Popover::new();
        popover.set_position(dock.dock.popup_position());
        popover.add_css_class("mosaic-popup");
        popover.set_has_arrow(false);
        popover.set_parent(button);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let windows = self.windows.borrow();
        let force_available = self.tracker.borrow().force_close_available();
        let mut menu_windows = Vec::new();
        let mut menu_rows = Vec::new();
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
            let key = (w.epoch, w.id);
            let app_id = id.to_owned();
            let owner = Rc::downgrade(dock);
            let p = popover.downgrade();
            b.connect_clicked(move |_| {
                if let (Some(v), Some(d)) = (weak.upgrade(), owner.upgrade()) {
                    v.live_group_action(&d, &app_id, key, "activate");
                }
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
            });
            row.append(&b);
            let close = gtk::Button::with_label("×");
            let label = format!("Закрыть окно: {}", b.label().unwrap_or_default());
            close.update_property(&[gtk::accessible::Property::Label(&label)]);
            close.set_tooltip_text(Some(&label));
            let weak = Rc::downgrade(self);
            let app_id = id.to_owned();
            let owner = Rc::downgrade(dock);
            let p = popover.downgrade();
            close.connect_clicked(move |_| {
                if let (Some(v), Some(d)) = (weak.upgrade(), owner.upgrade()) {
                    v.live_group_action(&d, &app_id, key, "close");
                }
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
            });
            row.append(&close);
            content.append(&row);
            menu_rows.push((key, row));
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
                    let current = v.windows.borrow();
                    let targets = crate::dock_preview::surviving_targets(
                        &targets,
                        v.dock_windows(&dock, &current)
                            .filter(|window| v.key(window) == app)
                            .map(|w| (w.epoch, w.id)),
                    );
                    drop(current);
                    if !targets.is_empty() {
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
            if force_available
                && menu_windows.len() == 1
                && windows.iter().filter(|w| self.key(w) == id).count() == 1
            {
                let target = menu_windows[0];
                let force = gtk::Button::with_label("Принудительно завершить приложение");
                let weak = Rc::downgrade(self);
                let owner = Rc::downgrade(dock);
                let app = id.to_owned();
                let popup = popover.downgrade();
                force.connect_clicked(move |_| {
                    if let Some(p) = popup.upgrade() {
                        p.popdown();
                    }
                    if let (Some(v), Some(d)) = (weak.upgrade(), owner.upgrade()) {
                        let all = v.windows.borrow();
                        let mut group = v.dock_windows(&d, &all).filter(|w| v.key(w) == app);
                        if let Some(window) = group.next().filter(|w| (w.epoch, w.id) == target)
                            && group.next().is_none()
                            && all.iter().filter(|w| v.key(w) == app).count() == 1
                        {
                            v.action(window, "force-close");
                        }
                    }
                });
                content.append(&force);
            }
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
            rows: menu_rows,
            popup: popover.clone(),
        });
        dock.dock.menu(true);
        popover.popup();
    }
}
