use super::*;

impl View {
    pub(in crate::ui) fn show_temperatures(
        self: &Rc<Self>,
        source: Option<&gdk::Monitor>,
        hint: &str,
    ) {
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
}

impl View {
    pub(in crate::ui) fn sync_temperature_poll(self: &Rc<Self>) {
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

    pub(in crate::ui) fn render_temperatures(&self) {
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
}
