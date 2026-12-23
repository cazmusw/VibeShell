use super::*;

impl View {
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
        let items = desktop::dock_order(if settings.dock.show_pins { pins } else { &[] }, &running)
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
    pub(in crate::ui) fn redraw(self: &Rc<Self>) {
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
