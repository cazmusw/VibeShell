use super::*;

impl View {
    pub(in crate::ui) fn redraw_dock(self: &Rc<Self>, dock: &Rc<DockView>, windows: &[Window]) {
        if !self.settings.borrow().dock.hover.cards_enabled {
            dock.close_cards();
        }
        let dock_windows: Vec<_> = self.dock_windows(dock, windows).collect();
        let mut reopen = None;
        let mut removed = Vec::new();
        let mut restore_focus = None;
        let stale_cards = dock.cards.borrow_mut().as_mut().is_some_and(|open| {
            let mut group: Vec<_> = dock_windows
                .iter()
                .copied()
                .filter(|w| self.key(w) == open.app)
                .collect();
            group.sort_by_key(|w| (w.epoch, w.id));
            // Remove only vanished windows; keep controls for surviving
            // previews attached while the compositor acknowledges each close.
            let lost_focus = open.rows.iter().enumerate().find_map(|(index, row)| {
                ((row.button.has_focus() || row.close.has_focus())
                    && group
                        .binary_search_by_key(&row.key, |w| (w.epoch, w.id))
                        .is_err())
                .then_some(index)
            });
            open.rows.retain(|row| {
                if group
                    .binary_search_by_key(&row.key, |w| (w.epoch, w.id))
                    .is_ok()
                {
                    true
                } else {
                    removed.push((open.list.clone(), row.item.clone()));
                    false
                }
            });
            if let Some(idx) = lost_focus
                && let Some(row) = open.rows.get(idx.min(open.rows.len().saturating_sub(1)))
            {
                restore_focus = Some(row.button.clone());
            }
            if group.is_empty() {
                return true;
            }
            if group.len() != open.rows.len() {
                reopen = Some((open.app.clone(), open.keyboard.get()));
                return true;
            }
            false
        });
        if stale_cards {
            dock.close_cards();
        } else {
            // Unparenting a hovered row emits GTK crossing events synchronously.
            // Never run these callbacks while the card model is mutably borrowed.
            for (list, item) in removed {
                list.remove(&item);
            }
            if let Some(button) = restore_focus {
                button.grab_focus();
            }
            if let Some(open) = dock.cards.borrow().as_ref() {
                for row in &open.rows {
                    if let Some(window) = dock_windows
                        .iter()
                        .copied()
                        .find(|w| (w.epoch, w.id) == row.key)
                    {
                        row.preview
                            .invalidate(self.tracker.borrow().preview_identifier(row.key));
                        row.update(window);
                    }
                }
            }
        }
        let stale_menu = dock.popup.borrow().as_ref().is_some_and(|open| {
            for (key, row) in &open.rows {
                row.set_sensitive(
                    dock_windows
                        .iter()
                        .copied()
                        .any(|w| (w.epoch, w.id) == *key && self.key(w) == open.app),
                );
            }
            !open.windows.is_empty()
                && !dock_windows
                    .iter()
                    .copied()
                    .any(|w| self.key(w) == open.app && open.windows.contains(&(w.epoch, w.id)))
        });
        if stale_menu {
            dock.close_popup();
        }
        let mut running: Vec<_> = dock_windows.iter().map(|w| self.key(w)).collect();
        let settings = self.settings.borrow();
        let pins = &settings.pins;
        let shown_pins: &[String] = if settings.dock.show_pins { pins } else { &[] };
        // Represent a known app even without a window, without inventing a running
        // indicator or launching it. Respect output filtering when it does have windows.
        let attention = self.attention.borrow();
        let mut temporary = Vec::new();
        for key in attention.ids() {
            if let Some(app) = self.app_entry(key)
                && !shown_pins
                    .iter()
                    .any(|p| self.app_entry(p).is_some_and(|a| a.model.id == key))
                && !windows.iter().any(|w| {
                    desktop::attention::window_key(w, &self.apps.borrow().models).as_deref()
                        == Some(key)
                })
            {
                temporary.push(app.model.id.clone());
            }
        }
        let view = Rc::downgrade(self);
        let target = Rc::downgrade(dock);
        running.extend(dock.dock.temporary_attention(temporary, move || {
            if let (Some(view), Some(dock)) = (view.upgrade(), target.upgrade()) {
                view.redraw_dock(&dock, &view.windows.borrow());
            }
        }));
        let items = desktop::dock_order(shown_pins, &running)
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
                    attention: attention.contains(
                        entry
                            .as_ref()
                            .map_or(id.as_str(), |app| app.model.id.as_str()),
                    ),
                    pending: self
                        .pending
                        .borrow()
                        .contains(entry.as_ref().map_or(&id, |app| &app.model.id)),
                    id,
                }
            })
            .collect();
        drop(attention);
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
        drop(settings);
        if let Some((id, keyboard)) = reopen
            && let Some(button) = dock.dock.button(&id)
        {
            if keyboard {
                self.focus_cards(dock, &id, &button);
            } else {
                self.show_cards(dock, &id, &button);
            }
        }
    }
    pub(in crate::ui) fn redraw(self: &Rc<Self>) {
        let _ = self.preview_wakeup.try_send(());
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
        for (index, panel) in self.outputs.panels.borrow().iter().enumerate() {
            let connector = panel.connector();
            panel.window.set_visible(
                (settings.panel.all_outputs || index == 0) && !shell_surfaces_hidden(&connector),
            );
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
