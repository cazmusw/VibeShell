use super::*;

impl View {
    pub(super) fn show_notifications(self: &Rc<Self>, source: Option<&gdk::Monitor>, hint: &str) {
        let Some(monitor) = self.dialog_monitor(source, hint) else {
            return;
        };
        let Some((window, body)) =
            self.dialog_window(DialogKind::Notifications, &monitor, "Уведомления", 450, 470)
        else {
            return;
        };
        if let Some(header) = body.first_child().and_downcast::<gtk::HeaderBar>() {
            let back = gtk::Button::with_label("Назад");
            let weak = Rc::downgrade(self);
            back.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.toggle_control_center(Some(&monitor), "");
                }
            });
            header.pack_start(&back);
        }
        let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
        content.set_margin_top(16);
        content.set_margin_bottom(16);
        content.set_margin_start(20);
        content.set_margin_end(20);
        content.set_vexpand(true);
        let quiet = gtk::CheckButton::with_label("Не беспокоить");
        let weak = Rc::downgrade(self);
        quiet.connect_toggled(move |check| {
            if let Some(view) = weak.upgrade() {
                view.change(&format!(
                    "[general]\ndo_not_disturb = {}",
                    check.is_active()
                ));
            }
        });
        content.append(&quiet);
        let managed_note = label("Настройки управляются декларативной конфигурацией.");
        managed_note.set_wrap(true);
        managed_note.set_xalign(0.);
        content.append(&managed_note);
        let error = label("");
        error.set_wrap(true);
        error.set_xalign(0.);
        content.append(&error);
        content.append(&self.notifications.history_widget());
        body.append(&content);
        self.notification_preferences
            .replace(Some(NotificationPreferences {
                quiet,
                managed_note,
                error,
            }));
        self.sync_preferences();
        window.present();
    }

    pub(super) fn show_wifi(self: &Rc<Self>, source: Option<&gdk::Monitor>, hint: &str) {
        let Some(monitor) = self.dialog_monitor(source, hint) else {
            return;
        };
        let Some((window, body)) = self.dialog_window(DialogKind::Wifi, &monitor, "Сеть", 450, 470)
        else {
            return;
        };
        if let Some(header) = body.first_child().and_downcast::<gtk::HeaderBar>() {
            let back = gtk::Button::with_label("Назад");
            let weak = Rc::downgrade(self);
            let source = monitor.clone();
            back.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.toggle_control_center(Some(&source), "");
                }
            });
            header.pack_start(&back);
        }
        let pane = crate::network_ui::WifiPane::new();
        if let Some(header) = body.first_child().and_downcast::<gtk::HeaderBar>() {
            header.pack_end(&pane.power);
        }
        body.append(pane.widget());
        *self.panes.wifi.borrow_mut() = Some(pane);
        window.present();
    }

    pub(super) fn show_bluetooth(self: &Rc<Self>, source: Option<&gdk::Monitor>, hint: &str) {
        let Some(monitor) = self.dialog_monitor(source, hint) else {
            return;
        };
        let Some((window, body)) =
            self.dialog_window(DialogKind::Bluetooth, &monitor, "Bluetooth", 480, 470)
        else {
            return;
        };
        let pane = crate::bluetooth_ui::BluetoothPane::new();
        if let Some(header) = body.first_child().and_downcast::<gtk::HeaderBar>() {
            let back = gtk::Button::with_label("Назад");
            let weak = Rc::downgrade(self);
            back.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.toggle_control_center(Some(&monitor), "");
                }
            });
            header.pack_start(&back);
            header.pack_end(&pane.classic_search);
        }
        body.append(&pane.widget);
        self.panes.bluetooth.replace(Some(pane));
        window.present();
    }

    pub(super) fn show_brightness(self: &Rc<Self>, source: Option<&gdk::Monitor>, hint: &str) {
        let Some(monitor) = self.dialog_monitor(source, hint) else {
            return;
        };
        let Some((window, body)) =
            self.dialog_window(DialogKind::Brightness, &monitor, "Яркость", 450, 390)
        else {
            return;
        };
        if let Some(header) = body.first_child().and_downcast::<gtk::HeaderBar>() {
            let back = gtk::Button::with_label("Назад");
            let weak = Rc::downgrade(self);
            back.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.toggle_control_center(Some(&monitor), "");
                }
            });
            header.pack_start(&back);
        }
        let pane = crate::brightness_ui::BrightnessPane::new();
        body.append(&pane.widget);
        self.panes.brightness.replace(Some(pane));
        window.present();
    }

    pub(super) fn show_temperatures(self: &Rc<Self>, source: Option<&gdk::Monitor>, hint: &str) {
        let Some(monitor) = self.dialog_monitor(source, hint) else {
            return;
        };
        let Some((window, body)) =
            self.dialog_window(DialogKind::Temperatures, &monitor, "Температуры", 470, 424)
        else {
            return;
        };
        if let Some(header) = body.first_child().and_downcast::<gtk::HeaderBar>() {
            let back = gtk::Button::with_label("Назад");
            let weak = Rc::downgrade(self);
            back.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.toggle_control_center(Some(&monitor), "");
                }
            });
            header.pack_start(&back);
        }
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 6);
        rows.set_margin_top(16);
        rows.set_margin_bottom(16);
        rows.set_margin_start(20);
        rows.set_margin_end(20);
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&rows)
            .build();
        body.append(&scroll);
        self.thermal.pane.replace(Some(rows));
        self.render_temperatures();
        self.sync_temperature_poll();
        window.present();
    }

    pub(super) fn show_power(self: &Rc<Self>, source: Option<&gdk::Monitor>, hint: &str) {
        let Some(monitor) = self.dialog_monitor(source, hint) else {
            return;
        };
        let Some((window, body)) =
            self.dialog_window(DialogKind::Power, &monitor, "Питание", 450, 370)
        else {
            return;
        };
        if let Some(header) = body.first_child().and_downcast::<gtk::HeaderBar>() {
            let back = gtk::Button::with_label("Назад");
            let weak = Rc::downgrade(self);
            back.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.toggle_control_center(Some(&monitor), "");
                }
            });
            header.pack_start(&back);
        }
        if let Some(header) = body.first_child().and_downcast::<gtk::HeaderBar>() {
            crate::session_actions::attach(&header, &body, self.session_socket.clone());
        }
        let pane = crate::power_ui::PowerPane::new();
        body.append(&pane.widget);
        self.panes.power.replace(Some(pane));
        window.present();
    }

    pub(super) fn sync_temperature_poll(self: &Rc<Self>) {
        let visible = self.thermal.pane.borrow().is_some()
            || (self
                .settings
                .borrow()
                .panel
                .is_visible(PanelItem::Temperatures)
                && !self.outputs.panels.borrow().is_empty());
        if !visible {
            if let Some(timer) = self.thermal.timer.borrow_mut().take() {
                timer.remove();
            }
            self.thermal.snapshot.borrow_mut().take();
            self.thermal.history.borrow_mut().clear();
            return;
        }
        if self.thermal.timer.borrow().is_some() {
            self.render_temperature_summary();
            return;
        }
        let weak = Rc::downgrade(self);
        *self.thermal.timer.borrow_mut() = Some(glib::timeout_add_seconds_local(3, move || {
            let Some(view) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            view.sample_temperatures();
            glib::ControlFlow::Continue
        }));
        self.sample_temperatures();
    }

    fn sample_temperatures(self: &Rc<Self>) {
        if self.thermal.pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(temperatures::read_system).await;
            let Some(view) = weak.upgrade() else { return };
            view.thermal.pending.set(false);
            if view.thermal.timer.borrow().is_none() {
                return;
            }
            let snapshot = result.unwrap_or_default();
            view.record_cpu(snapshot.hottest(SensorKind::Cpu));
            if view.thermal.snapshot.borrow().as_ref() != Some(&snapshot)
                || view
                    .thermal
                    .pane
                    .borrow()
                    .as_ref()
                    .is_some_and(|rows| rows.has_css_class("temperature-menu"))
            {
                *view.thermal.snapshot.borrow_mut() = Some(snapshot);
                view.render_temperatures();
            }
        });
    }

    fn render_temperature_summary(&self) {
        let snapshot = self.thermal.snapshot.borrow();
        let mut lines = Vec::new();
        let mut descriptions = Vec::new();
        for kind in [SensorKind::Cpu, SensorKind::Gpu] {
            if let Some(value) = snapshot.as_ref().and_then(|sample| sample.hottest(kind)) {
                let digits = format!("{:.0}°", f64::from(value) / 1000.);
                descriptions.push(format!("{} {digits}", kind.title()));
                lines.push(digits);
            }
        }
        if lines.is_empty() {
            lines.push("—".into());
            descriptions.push("Нет данных".into());
        }
        let digits = lines.join("\n");
        let text = descriptions.join(" · ");
        for panel in self.outputs.panels.borrow().iter() {
            panel.set_temperature_summary(&digits, &text);
        }
    }

    pub(super) fn render_temperatures(&self) {
        self.render_temperature_summary();
        let pane = self.thermal.pane.borrow();
        let Some(rows) = pane.as_ref() else { return };
        while let Some(child) = rows.first_child() {
            rows.remove(&child);
        }
        let snapshot = self.thermal.snapshot.borrow();
        let Some(snapshot) = snapshot.as_ref() else {
            rows.append(&label("Чтение датчиков…"));
            return;
        };
        if snapshot.sensors.is_empty() {
            rows.append(&label("Доступных датчиков температуры нет"));
            return;
        }
        for kind in [
            SensorKind::Cpu,
            SensorKind::Gpu,
            SensorKind::Storage,
            SensorKind::Other,
        ] {
            let mut sensors = snapshot
                .sensors
                .iter()
                .filter(|sensor| sensor.kind == kind)
                .peekable();
            if sensors.peek().is_none() {
                continue;
            }
            let group = label(kind.title());
            group.set_xalign(if rows.has_css_class("temperature-menu") {
                0.5
            } else {
                0.
            });
            group.add_css_class("heading");
            let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
            card.add_css_class("temperature-group");
            rows.append(&card);
            card.append(&group);
            if kind == SensorKind::Cpu && rows.has_css_class("temperature-menu") {
                self.append_cpu_graph(&card);
            }
            for sensor in sensors {
                let text = match sensor.reading {
                    Reading::Value { milli_celsius } => {
                        format!("{:.1} °C", f64::from(milli_celsius) / 1000.).replace('.', ",")
                    }
                    Reading::Unavailable => "Нет данных".into(),
                    Reading::Suspended => "Устройство спит".into(),
                };
                let name = format!("{} · {}", sensor.source, sensor.label);
                let name = label(&name);
                name.set_hexpand(true);
                name.set_xalign(0.);
                name.set_ellipsize(gtk::pango::EllipsizeMode::End);
                let value = label(&text);
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
                row.append(&name);
                row.append(&value);
                row.set_tooltip_text(Some(&sensor.id));
                value.add_css_class("reading");
                card.append(&row);
            }
        }
    }

    pub(super) fn show_audio(self: &Rc<Self>, monitor: &gdk::Monitor) {
        let Some((window, body)) = self.dialog_window(DialogKind::Audio, monitor, "Звук", 450, 610)
        else {
            return;
        };
        let pane = crate::audio_ui::AudioPane::new(false);
        let content = pane.widget();
        content.set_margin_top(16);
        content.set_margin_bottom(16);
        content.set_margin_start(20);
        content.set_margin_end(20);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(content)
            .build();
        body.append(&scroll);
        self.panes.audio.replace(Some(pane));
        window.present();
    }

    pub(super) fn show_media(self: &Rc<Self>, monitor: &gdk::Monitor) {
        let Some((window, body)) =
            self.dialog_window(DialogKind::Media, monitor, "Медиа", 450, 320)
        else {
            return;
        };
        if let Some(header) = body.first_child().and_downcast::<gtk::HeaderBar>() {
            let back = gtk::Button::with_label("Назад");
            let weak = Rc::downgrade(self);
            let source = monitor.clone();
            back.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.toggle_control_center(Some(&source), "");
                }
            });
            header.pack_start(&back);
        }
        let pane = crate::media_ui::MediaPane::new();
        body.append(&pane.widget);
        self.panes.media.replace(Some(pane));
        window.present();
    }
}
