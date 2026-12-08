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
        for panel in self.panels.borrow().iter() {
            panel.close_calendar();
        }

        let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let error = label("");
        error.set_wrap(true);
        error.set_xalign(0.0);
        error.set_visible(false);
        content.append(&self.quick_header(&monitor, &error));

        let audio = crate::audio_ui::AudioPane::new(true);
        content.append(audio.widget());

        let (tiles, quiet) = self.quick_tiles(&monitor);
        content.append(&tiles);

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
        shell_style::tile(&settings, "emblem-system-symbolic", "Все настройки");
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
        }));
        self.sync_preferences();
        popup.popup();
        focus.grab_focus();
    }

    fn quick_header(self: &Rc<Self>, monitor: &gdk::Monitor, error: &gtk::Label) -> gtk::Box {
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let copy = gtk::Box::new(gtk::Orientation::Vertical, 2);
        copy.set_hexpand(true);
        let title = label("Центр управления");
        title.add_css_class("quick-title");
        title.set_xalign(0.0);
        copy.append(&title);
        let battery = label("");
        battery.add_css_class("shell-style-muted");
        battery.set_xalign(0.0);
        copy.append(&battery);
        header.append(&copy);
        let weak = battery.downgrade();
        glib::spawn_future_local(async move {
            let snapshot = crate::power_ui::read_snapshot().await;
            let Some(battery) = weak.upgrade() else {
                return;
            };
            let summary = if let Some(state) = snapshot.battery {
                format!("Батарея {}%", state.percent)
            } else if snapshot.on_battery == Some(false) {
                "Внешнее питание".into()
            } else {
                "Батарея недоступна".into()
            };
            battery.set_text(&summary);
        });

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
        header
    }

    fn quick_tiles(self: &Rc<Self>, monitor: &gdk::Monitor) -> (gtk::Grid, gtk::ToggleButton) {
        let grid = gtk::Grid::builder()
            .column_homogeneous(true)
            .column_spacing(8)
            .row_spacing(8)
            .build();
        type Destination = fn(&Rc<View>, &gdk::Monitor);
        let shortcuts: [(_, _, Destination); 5] = [
            ("network-wireless-symbolic", "Сеть", |view, monitor| {
                view.show_wifi(Some(monitor), "");
            }),
            ("bluetooth-symbolic", "Bluetooth", |view, monitor| {
                view.show_bluetooth(Some(monitor), "");
            }),
            (
                "display-brightness-symbolic",
                "Яркость",
                |view, monitor| {
                    view.show_brightness(Some(monitor), "");
                },
            ),
            ("audio-volume-high-symbolic", "Звук", |view, monitor| {
                view.show_audio(monitor);
            }),
            (
                "media-playback-start-symbolic",
                "Медиа",
                |view, monitor| {
                    view.show_media(monitor);
                },
            ),
        ];
        for (index, (icon, title, action)) in [0, 1, 2, 3, 5].into_iter().zip(shortcuts) {
            let button = gtk::Button::new();
            shell_style::tile(&button, icon, title);
            self.connect_quick_action(&button, monitor, action);
            grid.attach(&button, index % 2, index / 2, 1, 1);
        }
        let quiet = gtk::ToggleButton::new();
        shell_style::tile(&quiet, "notifications-disabled-symbolic", "Не беспокоить");
        let weak = Rc::downgrade(self);
        quiet.connect_toggled(move |button| {
            if let Some(view) = weak.upgrade() {
                view.change(&format!("general.do_not_disturb={}", button.is_active()));
            }
        });
        grid.attach(&quiet, 0, 2, 1, 1);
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

fn set_quick_trigger(popup: &gtk::Popover, open: bool) {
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
