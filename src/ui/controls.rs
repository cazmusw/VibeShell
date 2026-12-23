mod thermal;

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
                    view.open_settings_page("control-center");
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
        let settings = gtk::Button::with_label(crate::device_settings::t(
            "Параметры уведомлений",
            "Notification settings",
        ));
        let weak = Rc::downgrade(self);
        settings.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.open_settings_page("notifications")
            }
        });
        content.append(&settings);
        content.append(&self.notifications.history_widget());
        body.append(&content);
        window.present();
    }
}
