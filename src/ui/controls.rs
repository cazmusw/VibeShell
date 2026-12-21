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
