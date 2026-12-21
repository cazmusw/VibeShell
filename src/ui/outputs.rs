use super::*;

impl View {
    pub(super) fn primary_dock(&self) -> Rc<DockView> {
        self.outputs.primary.borrow().clone()
    }
    pub(super) fn docks(&self) -> Vec<Rc<DockView>> {
        std::iter::once(self.primary_dock())
            .chain(self.outputs.additional.borrow().iter().cloned())
            .collect()
    }
    pub(super) fn dock_on(&self, monitor: &gdk::Monitor) -> Option<Rc<DockView>> {
        self.docks()
            .into_iter()
            .find(|d| d.monitor.borrow().as_ref() == Some(monitor))
    }
    fn dock_named(&self, name: &str) -> Option<Rc<DockView>> {
        self.docks().into_iter().find(|d| {
            !name.is_empty()
                && d.monitor
                    .borrow()
                    .as_ref()
                    .and_then(gdk::Monitor::connector)
                    .as_deref()
                    == Some(name)
        })
    }
    pub(super) fn resolve_dock(&self, hint: &str) -> Result<Rc<DockView>, ApiError> {
        if hint.is_empty() {
            Ok(self.primary_dock())
        } else {
            self.dock_named(hint)
                .ok_or_else(|| ApiError::InvalidArgument("no Dock on this output".into()))
        }
    }
    fn new_dock(self: &Rc<Self>, config: &settings::Dock) -> Rc<DockView> {
        let dock = DockView::new(&self.app);
        self.wire_dock(&dock);
        dock.dock
            .configure(config, self.reduced_motion(), !self.path.is_symlink());
        self.style_window(dock.dock.window());
        dock.dock.set_trash_state(self.trash.state());
        dock
    }
    pub(super) fn wire_dock(self: &Rc<Self>, dock: &Rc<DockView>) {
        let weak = Rc::downgrade(self);
        let owner = Rc::downgrade(dock);
        dock.dock.callback(move |action| {
            if let (Some(v), Some(d)) = (weak.upgrade(), owner.upgrade()) {
                match action {
                    Action::Activate(id) => v.activate(&d, &id),
                    Action::Hover(id, button) => v.hover_cards(&d, id, button),
                    Action::HoverLeave => d.defer_cards_close(v.cards_hide_delay()),
                    Action::CancelHover => d.close_cards(),
                    Action::Menu(id, b) => v.menu(&d, &b, &id),
                    Action::Applications => {
                        let monitor = d.monitor.borrow().clone();
                        v.launcher(monitor.as_ref(), "");
                    }
                    Action::OpenTrash => v.open_trash(),
                    Action::ConfirmEmptyTrash => {
                        if let Some(monitor) = d.monitor.borrow().clone() {
                            v.confirm_empty_trash(&monitor);
                        }
                    }
                    Action::Reorder(source, before) => v.reorder_pin(&source, &before),
                    Action::DesktopDrop(drop, before) => v.drop_desktop_file(drop, before),
                }
            }
        });
        let owner = Rc::downgrade(dock);
        dock.dock.window().connect_unmap(move |_| {
            if let Some(d) = owner.upgrade() {
                d.close_cards();
                d.close_popup();
            }
        });
    }
    pub(super) fn release_dock_focus(&self) {
        for dock in self.docks() {
            dock.dock.release_focus();
        }
    }
    fn open_trash(self: &Rc<Self>) {
        self.close_dialog();
        self.release_dock_focus();
        self.trash.refresh();
        let context = gdk::Display::default().map(|display| display.app_launch_context());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if gio::AppInfo::launch_default_for_uri_future(crate::trash::URI, context.as_ref())
                .await
                .is_err()
                && let Some(view) = weak.upgrade()
            {
                view.fail("Не удалось открыть корзину");
            }
        });
    }
    fn confirm_empty_trash(self: &Rc<Self>, monitor: &gdk::Monitor) {
        if self.trash.state() != crate::trash::TrashState::Full {
            self.trash.refresh();
            return;
        }
        let Some((window, body)) = self.dialog_window(
            DialogKind::EmptyTrash,
            monitor,
            "Очистить корзину?",
            410,
            180,
        ) else {
            return;
        };
        let content = gtk::Box::new(gtk::Orientation::Vertical, 16);
        content.set_margin_top(16);
        content.set_margin_bottom(16);
        content.set_margin_start(16);
        content.set_margin_end(16);
        let message = label("Файлы будут удалены без возможности восстановления.");
        message.set_wrap(true);
        content.append(&message);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label("Отмена");
        let confirm = gtk::Button::with_label("Удалить файлы");
        confirm.add_css_class("destructive-action");
        let weak = window.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(window) = weak.upgrade() {
                window.close();
            }
        });
        let weak = Rc::downgrade(self);
        confirm.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.close_dialog();
                let weak = Rc::downgrade(&view);
                view.trash.clear_confirmed(move |result| {
                    if let Some(view) = weak.upgrade() {
                        view.fail(if result.is_ok() {
                            ""
                        } else {
                            "Не удалось полностью очистить корзину"
                        });
                    }
                });
            }
        });
        row.append(&cancel);
        row.append(&confirm);
        content.append(&row);
        body.append(&content);
        window.present();
        cancel.grab_focus();
    }
    pub(super) fn sync_outputs(self: &Rc<Self>) {
        let Some(display) = gdk::Display::default() else {
            return;
        };
        let model = display.monitors();
        let monitors: Vec<gdk::Monitor> = (0..model.n_items())
            .filter_map(|n| model.item(n).and_downcast::<gdk::Monitor>())
            .filter(|m| m.is_valid())
            .collect();
        self.wallpapers.sync(&monitors);
        if let Some(desktop) = &self.desktop_icons {
            desktop.set_monitor(monitors.first());
        }
        let removed = self
            .outputs
            .panels
            .borrow()
            .iter()
            .any(|p| !monitors.contains(&p.monitor));
        if removed {
            self.tray.menus.close();
            self.close_status_popup();
            if self
                .quick_appearance
                .borrow()
                .as_ref()
                .is_some_and(|quick| !monitors.contains(&quick.monitor))
            {
                self.close_quick_settings();
            }
        }
        if self
            .dialog
            .borrow()
            .as_ref()
            .is_some_and(|dialog| !monitors.contains(&dialog.monitor))
        {
            self.close_dialog();
        }
        {
            let mut panels = self.outputs.panels.borrow_mut();
            panels.retain(|p| {
                if monitors.contains(&p.monitor) {
                    true
                } else {
                    p.window.close();
                    false
                }
            });
        }
        for monitor in &monitors {
            if self
                .outputs
                .panels
                .borrow()
                .iter()
                .any(|p| p.monitor == *monitor)
            {
                continue;
            }
            let weak = Rc::downgrade(self);
            let source = monitor.clone();
            let panel = crate::panel::Panel::new(&self.app, monitor, move |item| {
                let Some(view) = weak.upgrade() else {
                    return;
                };
                match item {
                    PanelItem::Menu => view.launcher(Some(&source), ""),
                    PanelItem::Settings => view.settings(Some(&source)),
                    PanelItem::Clock => view.toggle_control_center(Some(&source), ""),
                    PanelItem::Wifi => view.status_menu(&source, item, DialogKind::Wifi),
                    PanelItem::Bluetooth => view.status_menu(&source, item, DialogKind::Bluetooth),
                    PanelItem::Brightness => view.show_brightness(Some(&source), ""),
                    PanelItem::Temperatures => {
                        view.status_menu(&source, item, DialogKind::Temperatures)
                    }
                    PanelItem::Power => view.status_menu(&source, item, DialogKind::Power),
                    PanelItem::Audio => view.status_menu(&source, item, DialogKind::Audio),
                    PanelItem::Media => view.show_media(&source),
                    PanelItem::Notifications => view.show_notifications(Some(&source), ""),
                    PanelItem::Appearance => {
                        view.settings_section(Some(&source), PreferencesSection::Appearance);
                    }
                    PanelItem::Dock => {
                        view.settings_section(Some(&source), PreferencesSection::Dock);
                    }
                    PanelItem::Active | PanelItem::Status | PanelItem::Spacer | PanelItem::Tray => {
                    }
                }
            });
            self.tray.attach(&panel.tray, monitor);
            self.style_window(&panel.window);
            panel.status.set_text(&self.status_text.borrow());
            self.outputs.panels.borrow_mut().push(panel);
            let weak = Rc::downgrade(self);
            monitor.connect_notify_local(None, move |_, spec| {
                if matches!(spec.name(), "geometry" | "scale" | "connector" | "valid")
                    && let Some(v) = weak.upgrade()
                {
                    v.sync_outputs();
                }
            });
        }
        {
            let settings = self.settings.borrow();
            if self
                .status_popup
                .borrow()
                .as_ref()
                .is_some_and(|m| !settings.panel.is_visible(m.item))
            {
                self.close_status_popup();
            }
            for panel in self.outputs.panels.borrow().iter() {
                panel.configure(&settings.panel);
            }
        }
        self.sync_temperature_poll();
        let names: Vec<_> = monitors
            .iter()
            .map(|m| m.connector().map(|s| s.to_string()).unwrap_or_default())
            .collect();
        let name =
            crate::outputs::select_output(&self.settings.borrow().dock.preferred_output, &names);
        let selected = name
            .and_then(|name| {
                monitors
                    .iter()
                    .find(|m| m.connector().as_deref() == Some(name.as_str()))
                    .cloned()
            })
            .or_else(|| monitors.first().cloned());
        let dock_config = self.settings.borrow().dock.clone();
        let mut extras = std::mem::take(&mut *self.outputs.additional.borrow_mut());
        if let Some(index) = extras
            .iter()
            .position(|d| selected.is_some() && d.monitor.borrow().as_ref() == selected.as_ref())
        {
            // Keep both physical docks when changing only the preferred output.
            let next = extras.swap_remove(index);
            extras.push(self.outputs.primary.replace(next));
        } else if dock_config.all_outputs
            && self
                .primary_dock()
                .monitor
                .borrow()
                .as_ref()
                .is_some_and(|old| monitors.contains(old) && Some(old) != selected.as_ref())
        {
            // The preferred output has returned. Leave the surviving Dock in place.
            extras.push(self.outputs.primary.replace(self.new_dock(&dock_config)));
        }
        extras.retain(|d| {
            let monitor = d.monitor.borrow().clone();
            let keep = dock_config.all_outputs
                && monitor.is_some_and(|m| monitors.contains(&m) && Some(&m) != selected.as_ref());
            if !keep {
                d.place(None);
                d.dock.window().destroy();
                d.dock.trigger().destroy();
            }
            keep
        });
        self.primary_dock().place(selected.as_ref());
        if dock_config.all_outputs {
            for monitor in monitors.iter().filter(|m| Some(*m) != selected.as_ref()) {
                if let Some(d) = extras
                    .iter()
                    .find(|d| d.monitor.borrow().as_ref() == Some(monitor))
                {
                    d.place(Some(monitor));
                } else {
                    let d = self.new_dock(&dock_config);
                    d.place(Some(monitor));
                    extras.push(d);
                }
            }
        }
        *self.outputs.additional.borrow_mut() = extras;
        self.redraw();
    }
    pub(super) fn output_info(&self) -> Vec<crate::ipc::OutputInfo> {
        let mut out: Vec<_> = self
            .outputs
            .panels
            .borrow()
            .iter()
            .map(|p| {
                let r = p.monitor.geometry();
                let chosen = self.primary_dock().monitor.borrow().as_ref() == Some(&p.monitor);
                crate::ipc::OutputInfo {
                    connector: p.connector(),
                    manufacturer: p
                        .monitor
                        .manufacturer()
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    model: p.monitor.model().map(|s| s.to_string()).unwrap_or_default(),
                    description: p
                        .monitor
                        .description()
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    x: r.x(),
                    y: r.y(),
                    width: r.width(),
                    height: r.height(),
                    scale: p.monitor.scale(),
                    panel_mapped: p.window.is_mapped(),
                    panel_width: p.window.width(),
                    panel_height: p.window.height(),
                    dock_selected: chosen,
                    dock_mapped: self
                        .dock_on(&p.monitor)
                        .is_some_and(|d| d.dock.window().is_mapped()),
                }
            })
            .collect();
        out.sort_by(|a, b| a.connector.cmp(&b.connector));
        out
    }
}
