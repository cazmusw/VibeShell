use super::*;

impl View {
    pub(in crate::ui) fn sync_temperature_poll(self: &Rc<Self>) {
        let visible = self
            .settings
            .borrow()
            .panel
            .is_visible(PanelItem::Temperatures)
            && !self.outputs.panels.borrow().is_empty();
        if !visible {
            if let Some(timer) = self.thermal.timer.borrow_mut().take() {
                timer.remove();
            }
            self.thermal.snapshot.borrow_mut().take();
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
            if view.thermal.snapshot.borrow().as_ref() != Some(&snapshot) {
                *view.thermal.snapshot.borrow_mut() = Some(snapshot);
                view.render_temperature_summary();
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
}
