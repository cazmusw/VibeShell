use super::*;
use desktop::attention;

impl View {
    pub(super) fn notification_delivered(self: &Rc<Self>, hint: Option<&str>, label: &str) {
        let changed = {
            let catalog = self.apps.borrow();
            let windows = self.windows.borrow();
            let names: Vec<_> = catalog
                .entries
                .iter()
                .map(|app| (app.model.id.as_str(), app.name.as_str()))
                .collect();
            let Some(key) = attention::source(hint, label, &catalog.models, &names, &windows)
            else {
                return;
            };
            let active = self.tracker.borrow().active_app_ids().any(|id| {
                desktop::match_app(id, &catalog.models).unwrap_or_else(|| format!("window:{id}"))
                    == key
            });
            self.attention.borrow_mut().notified(&key, active)
        };
        if changed {
            // Do not open the launcher, raise a surface, or focus anything. Its next
            // normal reveal will show attention even when the Dock is currently hidden.
            for dock in self.docks() {
                self.redraw_dock(&dock, &self.windows.borrow());
            }
        }
    }

    // Called at the foreign-toplevel 'done' boundary. Do not enter GTK or the tracker
    // from its dispatch callback: the normal coalesced window event redraws the Dock.
    pub(super) fn confirmed_entry(&self, app_id: &str) {
        let mut attention = self.attention.borrow_mut();
        if attention.ids().next().is_none() {
            return;
        }
        let key = desktop::match_app(app_id, &self.apps.borrow().models)
            .unwrap_or_else(|| format!("window:{app_id}"));
        attention.entered(&key);
    }

    pub(super) fn observe_attention(&self, windows: &[Window]) {
        let mut attention = self.attention.borrow_mut();
        if attention.ids().next().is_none() {
            return;
        }
        // Uncatalogued sources have no launch target. Never recreate their closed
        // windows as clickable entries; a known installed app can remain until entry.
        attention.retain(|key| {
            key.strip_prefix("window:")
                .is_none_or(|raw| windows.iter().any(|w| w.app_id == raw))
        });
    }
}
