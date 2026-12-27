use super::*;

impl View {
    pub(super) fn open_trash(self: &Rc<Self>) {
        self.close_dialog();
        self.release_dock_focus();
        self.trash.refresh();
        let context = gdk::Display::default().map(|display| crate::ui::gpu::context(&display));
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
    pub(super) fn confirm_empty_trash(self: &Rc<Self>, monitor: &gdk::Monitor) {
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
}
