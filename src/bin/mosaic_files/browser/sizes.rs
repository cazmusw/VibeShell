use super::*;

impl Browser {
    pub(super) fn install_folder_sizes(self: &Rc<Self>) {
        let browser = Rc::downgrade(self);
        self.notebook.connect_page_notify(move |_| {
            if let Some(browser) = browser.upgrade() {
                browser.refresh_folder_sizes();
            }
        });
        let browser = Rc::downgrade(self);
        glib::timeout_add_local(folder_sizes::REFRESH_INTERVAL, move || {
            let Some(browser) = browser.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if !browser.folder_sizes.busy() {
                browser.refresh_folder_sizes();
            }
            glib::ControlFlow::Continue
        });
    }

    pub(crate) fn refresh_folder_sizes(&self) {
        if let Some(tab) = self.current_tab() {
            tab.schedule_folder_sizes();
        } else {
            self.folder_sizes.cancel();
        }
    }
}
