mod menu;
mod preview_motion;
mod previews;
mod render;

use super::*;

impl View {
    fn action(&self, w: &Window, action: &str) {
        if action == "activate" {
            self.close_dialog();
        }
        self.release_dock_focus();
        if let Err(e) = self.tracker.borrow().request(w.epoch, w.id, action) {
            self.fail(&e);
        }
    }
    fn live_group_action(&self, dock: &DockView, app: &str, key: (u64, u32), action: &str) {
        let current = self.windows.borrow();
        if let Some(window) = self
            .dock_windows(dock, &current)
            .find(|w| (w.epoch, w.id) == key && self.key(w) == app)
        {
            self.action(window, action);
        }
    }
    fn dock_windows<'a>(
        &self,
        dock: &DockView,
        windows: &'a [Window],
    ) -> impl Iterator<Item = &'a Window> + use<'a> {
        let output = self.settings.borrow().dock.current_output_only.then(|| {
            dock.monitor
                .borrow()
                .as_ref()
                .and_then(gdk::Monitor::connector)
                .map(|name| name.to_string())
                .unwrap_or_default()
        });
        windows
            .iter()
            .filter(move |window| desktop::dock_window_visible(window, output.as_deref()))
    }
    pub(super) fn activate(self: &Rc<Self>, dock: &DockView, id: &str) {
        self.close_dialog();
        dock.close_cards();
        let group: Vec<_> = self
            .dock_windows(dock, &self.windows.borrow())
            .filter(|w| self.key(w) == id)
            .cloned()
            .collect();
        use desktop::DockClick;
        let decision = desktop::dock_click(&group, self.settings.borrow().dock.minimize_on_click);
        let (epoch, id, action) = match decision {
            DockClick::Launch => return self.launch(id),
            DockClick::Activate(epoch, id) => (epoch, id, "activate"),
            DockClick::Minimize(epoch, id) => (epoch, id, "minimize"),
        };
        if let Some(w) = group.iter().find(|w| (w.epoch, w.id) == (epoch, id)) {
            self.action(w, action);
        }
    }
}
