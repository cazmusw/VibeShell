use super::*;

impl Browser {
    pub(super) fn sync_trash_controls(&self) {
        for tab in self.tabs.borrow().iter() {
            tab.update_controls();
        }
    }

    pub(crate) fn confirm_empty_trash(self: &Rc<Self>) {
        let Some(parent) = self.window.upgrade() else {
            return;
        };
        if self.trash.state() != TrashState::Full || self.confirming_trash.replace(true) {
            return;
        }
        self.sync_trash_controls();
        let confirmation = gtk::AlertDialog::builder()
            .message(tr("Очистить корзину?"))
            .detail(tr("Файлы будут удалены без возможности восстановления."))
            .buttons([tr("Отмена"), tr("Удалить файлы")])
            .cancel_button(0)
            .default_button(0)
            .modal(true)
            .build();
        let browser = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let accepted = confirmation.choose_future(Some(&parent)).await == Ok(1);
            let Some(browser) = browser.upgrade() else {
                return;
            };
            browser.confirming_trash.set(false);
            if accepted {
                let hold = parent.application().map(|app| app.hold());
                let weak = Rc::downgrade(&browser);
                browser.trash.clear_confirmed(move |result| {
                    let _hold = hold;
                    if let Some(browser) = weak.upgrade() {
                        browser.trash_cleared(result);
                    }
                });
            }
            browser.sync_trash_controls();
        });
    }

    fn trash_cleared(&self, result: Result<(), glib::Error>) {
        let root = gio::File::for_uri(trash::URI);
        for tab in self.tabs.borrow().clone() {
            let current = tab.directory();
            if current.equal(&root) {
                tab.command(Command::Refresh);
            } else if current.has_uri_scheme("trash") {
                tab.open_directory(root.clone());
            }
        }
        if let Err(error) = result
            && let Some(window) = self.window.upgrade()
        {
            diagnostics::event("files", "empty_trash_failed", 1);
            gtk::AlertDialog::builder()
                .message(tr("Не удалось полностью очистить корзину"))
                .detail(error.message())
                .modal(true)
                .build()
                .show(Some(&window));
        }
    }
}
