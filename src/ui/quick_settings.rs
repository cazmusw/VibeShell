use super::{QuickAppearance, View, label};
use crate::shell_style;
use gtk::{gdk, glib, prelude::*};
use gtk4_layer_shell::{KeyboardMode, LayerShell};
use std::rc::Rc;

impl View {
    pub(super) fn close_quick_settings(&self) {
        let quick = self.quick_appearance.borrow_mut().take();
        if let Some(quick) = quick {
            quick.popup.popdown();
            if quick.popup.parent().is_some() {
                quick.popup.unparent();
            }
        }
    }

    pub(super) fn toggle_control_center(
        self: &Rc<Self>,
        source: Option<&gdk::Monitor>,
        hint: &str,
    ) {
        let Some(monitor) = self.dialog_monitor(source, hint) else {
            return;
        };
        if self
            .quick_appearance
            .borrow()
            .as_ref()
            .is_some_and(|quick| quick.monitor == monitor && quick.popup.is_mapped())
        {
            self.close_quick_settings();
            return;
        }
        let Some((panel, anchor)) = self
            .outputs
            .panels
            .borrow()
            .iter()
            .find(|panel| panel.monitor == monitor && panel.window.is_mapped())
            .map(|panel| (panel.window.clone(), panel.quick_anchor()))
        else {
            return;
        };

        self.close_dialog();
        self.release_dock_focus();
        for dock in self.docks() {
            dock.close_cards();
            dock.close_popup();
        }
        self.tray.close_popovers();
        for panel in self.outputs.panels.borrow().iter() {
            panel.close_calendar();
        }

        let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let error = label("");
        error.set_wrap(true);
        error.set_xalign(0.0);
        error.set_visible(false);
        let (tiles, quiet) = self.quick_tiles(&monitor, &error);
        content.append(&tiles);

        let brightness = crate::brightness_ui::BrightnessPane::new();
        brightness.widget.add_css_class("quick-brightness");
        brightness.widget.set_margin_top(0);
        brightness.widget.set_margin_bottom(0);
        brightness.widget.set_margin_start(0);
        brightness.widget.set_margin_end(0);
        let display = self.quick_section(&monitor, "Дисплей", |view, monitor| {
            view.show_brightness(Some(monitor), "");
        });
        display.append(&brightness.widget);
        content.append(&display);

        let audio = crate::audio_ui::AudioPane::new(true);
        let sound = self.quick_section(&monitor, "Звук", |view, monitor| {
            view.show_audio(monitor)
        });
        sound.append(audio.widget());
        content.append(&sound);

        let media = crate::media_ui::MediaPane::compact();
        let player = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        shell_style::card(&player);
        player.add_css_class("quick-player");
        let open = shell_style::icon_button("audio-x-generic-symbolic", "Медиа");
        self.connect_quick_action(&open, &monitor, |view, monitor| view.show_media(monitor));
        player.append(&open);
        media.widget.set_hexpand(true);
        media.widget.set_valign(gtk::Align::Center);
        player.append(&media.widget);
        content.append(&player);

        let managed_note = label("Настройки управляются декларативной конфигурацией.");
        managed_note.add_css_class("shell-style-muted");
        managed_note.set_wrap(true);
        managed_note.set_xalign(0.0);
        content.append(&managed_note);
        let controls = gtk::Box::new(gtk::Orientation::Vertical, 7);
        shell_style::card(&controls);
        let appearance = self.appearance();
        restore_chooser_focus(&appearance.theme);
        restore_chooser_focus(&appearance.symbolic_weight);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let reduced = appearance.reduced.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if matches!(key, gdk::Key::space | gdk::Key::Return)
                && let Some(reduced) = reduced.upgrade()
            {
                reduced.set_active(!reduced.is_active());
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        appearance.reduced.add_controller(keys);
        controls.append(&Self::settings_row("Тема", &appearance.theme));
        controls.append(&Self::settings_row(
            "Толщина значков",
            &appearance.symbolic_weight,
        ));
        controls.append(&Self::settings_row(
            "Уменьшить движение",
            &appearance.reduced,
        ));
        content.append(&controls);
        content.append(&error);

        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        actions.set_homogeneous(true);
        actions.add_css_class("quick-actions");
        let notifications = gtk::Button::new();
        shell_style::tile(
            &notifications,
            "preferences-system-notifications-symbolic",
            "Уведомления",
        );
        self.connect_quick_action(&notifications, &monitor, |view, monitor| {
            view.show_notifications(Some(monitor), "");
        });
        actions.append(&notifications);
        let settings = gtk::Button::new();
        shell_style::tile(&settings, "emblem-system-symbolic", "Настройки");
        self.connect_quick_action(&settings, &monitor, |view, monitor| {
            view.settings(Some(monitor));
        });
        actions.append(&settings);
        content.append(&actions);

        let height = (monitor.geometry().height() - panel.height() - 48).clamp(120, 520);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(height)
            .child(&content)
            .build();
        let popup = gtk::Popover::builder()
            .autohide(true)
            .has_arrow(false)
            .position(gtk::PositionType::Bottom)
            .child(&scroll)
            .build();
        popup.add_css_class("quick-settings");
        popup.update_property(&[gtk::accessible::Property::Label("Центр управления")]);
        popup.set_parent(&anchor);
        if anchor == *panel.upcast_ref::<gtk::Widget>() {
            popup.set_pointing_to(Some(&gdk::Rectangle::new(
                (panel.width() - 32).max(0),
                0,
                32,
                panel.height(),
            )));
        }
        let window = panel.downgrade();
        popup.connect_map(move |popup| {
            if let Some(window) = window.upgrade() {
                window.set_keyboard_mode(KeyboardMode::Exclusive);
            }
            set_quick_trigger(popup, true);
        });
        let weak = Rc::downgrade(self);
        let window = panel.downgrade();
        popup.connect_unmap(move |popup| {
            if let Some(window) = window.upgrade() {
                window.set_keyboard_mode(KeyboardMode::None);
            }
            set_quick_trigger(popup, false);
            let weak = weak.clone();
            let popup = popup.clone();
            glib::idle_add_local_once(move || {
                if let Some(view) = weak.upgrade() {
                    let mut quick = view.quick_appearance.borrow_mut();
                    if quick.as_ref().is_some_and(|quick| quick.popup == popup) {
                        quick.take();
                    }
                }
                if popup.parent().is_some() {
                    popup.unparent();
                }
            });
        });

        let focus = if self.path.is_symlink() {
            settings.upcast::<gtk::Widget>()
        } else {
            appearance.theme.clone().upcast()
        };
        self.quick_appearance.replace(Some(QuickAppearance {
            popup: popup.clone(),
            monitor,
            appearance,
            controls,
            quiet,
            managed_note,
            error,
            _audio: audio,
            _brightness: brightness,
            _media: media,
        }));
        self.sync_preferences();
        popup.popup();
        focus.grab_focus();
    }

    fn quick_section(
        self: &Rc<Self>,
        monitor: &gdk::Monitor,
        title: &str,
        action: fn(&Rc<View>, &gdk::Monitor),
    ) -> gtk::Box {
        let section = gtk::Box::new(gtk::Orientation::Vertical, 3);
        shell_style::card(&section);
        let button = gtk::Button::with_label(title);
        button.add_css_class("quick-title");
        button.set_halign(gtk::Align::Start);
        self.connect_quick_action(&button, monitor, action);
        section.append(&button);
        section
    }

    fn quick_tiles(
        self: &Rc<Self>,
        monitor: &gdk::Monitor,
        error: &gtk::Label,
    ) -> (gtk::Grid, gtk::ToggleButton) {
        let grid = gtk::Grid::builder()
            .column_homogeneous(true)
            .column_spacing(8)
            .row_spacing(8)
            .build();
        let radios = gtk::Box::new(gtk::Orientation::Vertical, 2);
        radios.set_homogeneous(true);
        shell_style::card(&radios);
        radios.add_css_class("quick-radios");
        let wifi = gtk::Button::new();
        shell_style::tile(&wifi, "network-wireless-symbolic", "Wi-Fi");
        self.connect_quick_action(&wifi, monitor, |view, monitor| {
            view.show_wifi(Some(monitor), "")
        });
        radios.append(&wifi);
        let bluetooth = gtk::Button::new();
        shell_style::tile(&bluetooth, "bluetooth-symbolic", "Bluetooth");
        self.connect_quick_action(&bluetooth, monitor, |view, monitor| {
            view.show_bluetooth(Some(monitor), "")
        });
        radios.append(&bluetooth);
        grid.attach(&radios, 0, 0, 1, 2);

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        header.set_homogeneous(true);
        header.add_css_class("quick-session");
        shell_style::card(&header);
        let temperatures =
            shell_style::icon_button("preferences-system-devices-symbolic", "Температуры");
        self.connect_quick_action(&temperatures, monitor, |view, monitor| {
            view.show_temperatures(Some(monitor), "");
        });
        header.append(&temperatures);
        let lock = shell_style::icon_button("system-lock-screen-symbolic", "Заблокировать экран");
        let notice = error.downgrade();
        lock.connect_clicked(move |button| {
            button.set_sensitive(false);
            let button = button.downgrade();
            let notice = notice.clone();
            glib::spawn_future_local(async move {
                if let Err(message) = crate::session_actions::quick_lock().await
                    && let Some(notice) = notice.upgrade()
                {
                    notice.set_text(message);
                    notice.set_visible(true);
                }
                if let Some(button) = button.upgrade() {
                    button.set_sensitive(true);
                }
            });
        });
        header.append(&lock);
        let power = shell_style::icon_button("system-shutdown-symbolic", "Питание и сеанс");
        self.connect_quick_action(&power, monitor, |view, monitor| {
            view.show_power(Some(monitor), "");
        });
        header.append(&power);
        grid.attach(&header, 1, 1, 1, 1);
        let weak = power.downgrade();
        glib::spawn_future_local(async move {
            let snapshot = crate::power_ui::read_snapshot().await;
            let Some(power) = weak.upgrade() else {
                return;
            };
            let summary = if let Some(state) = snapshot.battery {
                format!("Батарея {}%", state.percent)
            } else if snapshot.on_battery == Some(false) {
                "Внешнее питание".into()
            } else {
                "Батарея недоступна".into()
            };
            power.set_tooltip_text(Some(&format!("Питание и сеанс · {summary}")));
        });

        let quiet = gtk::ToggleButton::new();
        shell_style::tile(&quiet, "weather-clear-night-symbolic", "Фокус");
        let weak = Rc::downgrade(self);
        quiet.connect_toggled(move |button| {
            if let Some(view) = weak.upgrade() {
                view.change(&format!("general.do_not_disturb={}", button.is_active()));
            }
        });
        quiet.set_tooltip_text(Some("Не беспокоить"));
        quiet.add_css_class("quick-focus");
        grid.attach(&quiet, 1, 0, 1, 1);
        (grid, quiet)
    }

    fn connect_quick_action(
        self: &Rc<Self>,
        button: &gtk::Button,
        monitor: &gdk::Monitor,
        action: impl Fn(&Rc<Self>, &gdk::Monitor) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        let monitor = monitor.clone();
        button.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                action(&view, &monitor);
            }
        });
    }
}

fn restore_chooser_focus(chooser: &gtk::DropDown) {
    let mut children = std::iter::successors(chooser.first_child(), WidgetExt::next_sibling);
    let Some(popup) = children.find_map(|child| child.downcast::<gtk::Popover>().ok()) else {
        return;
    };
    let chooser = chooser.downgrade();
    popup.connect_closed(move |_| {
        let chooser = chooser.clone();
        // Restore the selector after GTK has released the nested popup's grab.
        glib::idle_add_local_once(move || {
            if let Some(chooser) = chooser.upgrade().filter(|chooser| chooser.is_mapped()) {
                if let Some(button) = chooser.first_child().filter(|child| child.is_focusable()) {
                    button.grab_focus();
                } else {
                    chooser.grab_focus();
                }
            }
        });
    });
}

pub(super) fn set_quick_trigger(popup: &gtk::Popover, open: bool) {
    let Some(button) = popup.parent().and_downcast::<gtk::Button>() else {
        return;
    };
    if open {
        button.add_css_class("quick-open");
    } else {
        button.remove_css_class("quick-open");
    }
    button.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
}
