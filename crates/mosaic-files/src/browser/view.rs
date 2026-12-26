use super::*;
use crate::view_preferences::{ViewPreferences, path};

impl Browser {
    pub(crate) fn show_hidden_files(&self) -> bool {
        self.view.get().hidden
    }

    pub(crate) fn change_view(self: &Rc<Self>, edit: impl FnOnce(&mut ViewPreferences)) {
        let before = self.view.get();
        let mut next = before;
        edit(&mut next);
        if next == before {
            return;
        }
        self.view.set(next);
        for tab in self.tabs.borrow().iter() {
            tab.apply_view(Some(before), next);
        }
        // Coalesce resize signals; close-request flushes even on an immediate exit.
        if let Some(error) = &self.view_load_error {
            self.warn_view(error);
        } else {
            if let Some(id) = self.view_save.take() {
                id.remove();
            }
            let weak = Rc::downgrade(self);
            let id =
                glib::timeout_add_local_once(std::time::Duration::from_millis(180), move || {
                    if let Some(browser) = weak.upgrade() {
                        browser.view_save.take();
                        browser.write_view();
                    }
                });
            self.view_save.replace(Some(id));
        }
    }

    fn warn_view(&self, error: &str) {
        if let Some(tab) = self.current_tab() {
            tab.view_error(error);
        }
    }

    fn write_view(&self) {
        if let Err(error) = self.view.get().save(&path()) {
            self.warn_view(&error.to_string());
            diagnostics::event("files", "view_preferences_save_failed", 1);
        }
    }

    pub(super) fn flush_view(&self) {
        if let Some(id) = self.view_save.take() {
            id.remove();
            self.write_view();
        }
    }
}
