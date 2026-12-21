use super::*;

impl View {
    pub(super) fn dialog_monitor(
        &self,
        source: Option<&gdk::Monitor>,
        hint: &str,
    ) -> Option<gdk::Monitor> {
        let panels = self.outputs.panels.borrow();
        if let Some(source) = source
            && panels
                .iter()
                .any(|p| p.monitor == *source && p.monitor.is_valid())
        {
            return Some(source.clone());
        }
        let names: Vec<_> = panels
            .iter()
            .filter(|p| p.monitor.is_valid())
            .map(|p| p.connector())
            .collect();
        let windows = self.windows.borrow();
        let active = windows
            .iter()
            .find(|w| w.active && !w.minimized)
            .map(|w| w.outputs.as_slice())
            .unwrap_or_default();
        crate::outputs::select_dialog_output(
            hint,
            active,
            &self.settings.borrow().dock.preferred_output,
            &names,
        )
        .and_then(|name| {
            panels
                .iter()
                .find(|p| p.connector() == name)
                .map(|p| p.monitor.clone())
        })
        .or_else(|| {
            self.primary_dock()
                .monitor
                .borrow()
                .as_ref()
                .filter(|monitor| monitor.is_valid())
                .cloned()
        })
    }
    pub(super) fn close_dialog(&self) {
        self.close_status_popup();
        self.close_quick_settings();
        let window = self.dialog.borrow().as_ref().map(|d| d.window.clone());
        if let Some(window) = window {
            window.close();
        }
    }
    pub(super) fn dialog_info(&self) -> DialogInfo {
        if let Some(menu) = self
            .status_popup
            .borrow()
            .as_ref()
            .filter(|m| m.popup.is_mapped())
        {
            return DialogInfo {
                kind: menu.kind.name().into(),
                connector: menu.monitor.connector().unwrap_or_default().into(),
                mapped: true,
            };
        }
        if let Some(quick) = self
            .quick_appearance
            .borrow()
            .as_ref()
            .filter(|quick| quick.popup.is_mapped())
        {
            return DialogInfo {
                kind: DialogKind::ControlCenter.name().into(),
                connector: quick.monitor.connector().unwrap_or_default().into(),
                mapped: true,
            };
        }
        let dialog = self.dialog.borrow();
        let Some(dialog) = dialog.as_ref() else {
            return DialogInfo::default();
        };
        let connector = dialog
            .window
            .surface()
            .and_then(|surface| surface.display().monitor_at_surface(&surface))
            .and_then(|monitor| monitor.connector())
            .map(|connector| connector.to_string())
            .unwrap_or_default();
        DialogInfo {
            kind: dialog.kind.name().into(),
            connector,
            mapped: dialog.window.is_mapped(),
        }
    }
    pub(super) fn dialog_window(
        self: &Rc<Self>,
        kind: DialogKind,
        monitor: &gdk::Monitor,
        title: &str,
        width: i32,
        height: i32,
    ) -> Option<(gtk::ApplicationWindow, gtk::Box)> {
        if self
            .dialog
            .borrow()
            .as_ref()
            .is_some_and(|d| d.kind == kind && d.monitor == *monitor && d.window.is_visible())
        {
            return None;
        }
        self.close_dialog();
        self.release_dock_focus();
        for dock in self.docks() {
            dock.close_cards();
            dock.close_popup();
        }
        self.tray.close_popovers();
        for panel in self.outputs.panels.borrow().iter() {
            panel.close_calendar();
        }
        let geometry = monitor.geometry();
        let panel_zone = self
            .outputs
            .panels
            .borrow()
            .iter()
            .find(|panel| panel.monitor == *monitor && panel.window.is_mapped())
            .map_or(0, |panel| panel.window.exclusive_zone().max(0));
        let dock_zone = self
            .dock_on(monitor)
            .filter(|d| d.dock.window().is_mapped())
            .map_or(0, |d| d.dock.window().exclusive_zone().max(0));
        let (reserved_width, reserved_height) = if self.primary_dock().dock.edge().vertical() {
            (dock_zone, panel_zone)
        } else {
            (0, panel_zone + dock_zone)
        };
        let available_width = (geometry.width() - reserved_width - 24).max(1);
        let available_height = (geometry.height() - reserved_height - 24).max(1);
        let window = gtk::ApplicationWindow::builder()
            .application(&self.app)
            .title(title)
            .decorated(false)
            .default_width(width.min(available_width))
            .default_height(height.min(available_height))
            .build();
        window.init_layer_shell();
        window.set_namespace(Some("mosaic-dialog"));
        window.set_layer(Layer::Overlay);
        window.set_exclusive_zone(0);
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_respect_close(true);
        window.set_monitor(Some(monitor));
        window.add_css_class("mosaic-window");
        self.style_window(&window);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let header = gtk::HeaderBar::new();
        header.set_show_title_buttons(false);
        header.set_title_widget(Some(&label(title)));
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.set_tooltip_text(Some("Закрыть"));
        close.update_property(&[gtk::accessible::Property::Label("Закрыть")]);
        let weak = window.downgrade();
        close.connect_clicked(move |_| {
            if let Some(window) = weak.upgrade() {
                window.close();
            }
        });
        header.pack_end(&close);
        body.append(&header);
        window.set_child(Some(&body));
        let escape = gtk::EventControllerKey::new();
        escape.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = window.downgrade();
        escape.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(window) = weak.upgrade() {
                    window.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(escape);
        let weak = Rc::downgrade(self);
        window.connect_close_request(move |window| {
            if let Some(view) = weak.upgrade() {
                if view
                    .dialog
                    .borrow()
                    .as_ref()
                    .is_some_and(|d| d.window == *window)
                {
                    let closed = view.dialog.borrow_mut().take();
                    match closed.map(|dialog| dialog.kind) {
                        Some(DialogKind::Wifi) => {
                            view.panes.wifi.borrow_mut().take();
                        }
                        Some(DialogKind::Bluetooth) => {
                            view.panes.bluetooth.borrow_mut().take();
                        }
                        Some(DialogKind::Brightness) => {
                            view.panes.brightness.borrow_mut().take();
                        }
                        Some(DialogKind::Temperatures) => {
                            view.thermal.pane.borrow_mut().take();
                            view.sync_temperature_poll();
                        }
                        Some(DialogKind::Power) => {
                            view.panes.power.borrow_mut().take();
                        }
                        Some(DialogKind::Audio) => {
                            view.panes.audio.borrow_mut().take();
                        }
                        Some(DialogKind::Media) => {
                            view.panes.media.borrow_mut().take();
                        }
                        Some(DialogKind::Notifications) => {
                            view.notification_preferences.borrow_mut().take();
                        }
                        _ => (),
                    }
                }
                if view
                    .preferences
                    .borrow()
                    .as_ref()
                    .is_some_and(|p| p.window == *window)
                {
                    view.preferences.borrow_mut().take();
                }
            }
            glib::Propagation::Proceed
        });
        *self.dialog.borrow_mut() = Some(ShellDialog {
            kind,
            monitor: monitor.clone(),
            window: window.clone(),
        });
        Some((window, body))
    }
}
