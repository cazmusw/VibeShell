use super::{DialogKind, PanelItem, View, label, quick_settings::set_quick_trigger, shell_style};
use gtk::{gdk, glib, prelude::*};
use gtk4_layer_shell::{KeyboardMode, LayerShell};
use std::rc::Rc;

pub(super) struct StatusPopup {
    pub(super) popup: gtk::Popover,
    pub(super) monitor: gdk::Monitor,
    pub(super) kind: DialogKind,
    pub(super) item: PanelItem,
}

const SAMPLES: usize = 30;

impl View {
    pub(super) fn close_status_popup(&self) {
        let menu = self.status_popup.borrow_mut().take();
        let Some(menu) = menu else { return };
        menu.popup.popdown();
        if menu.popup.parent().is_some() {
            menu.popup.unparent();
        }
        match menu.kind {
            DialogKind::Wifi => {
                self.panes.wifi.borrow_mut().take();
            }
            DialogKind::Bluetooth => {
                self.panes.bluetooth.borrow_mut().take();
            }
            DialogKind::Audio => {
                self.panes.audio.borrow_mut().take();
            }
            DialogKind::Power => {
                self.panes.power.borrow_mut().take();
            }
            DialogKind::Temperatures => {
                self.thermal.pane.borrow_mut().take();
            }
            _ => {}
        }
    }

    pub(super) fn status_menu(
        self: &Rc<Self>,
        monitor: &gdk::Monitor,
        item: PanelItem,
        kind: DialogKind,
    ) {
        let same = self
            .status_popup
            .borrow()
            .as_ref()
            .is_some_and(|m| m.item == item && m.monitor == *monitor && m.popup.is_mapped());
        self.close_dialog();
        if same {
            return;
        }
        let Some((window, anchor)) = self
            .outputs
            .panels
            .borrow()
            .iter()
            .find(|p| p.monitor == *monitor)
            .and_then(|p| Some((p.window.clone(), p.anchor(item)?)))
        else {
            return;
        };
        self.release_dock_focus();
        for dock in self.docks() {
            dock.close_cards();
            dock.close_popup();
        }
        self.tray.close_popovers();
        for panel in self.outputs.panels.borrow().iter() {
            panel.close_calendar();
        }

        let content = gtk::Box::new(gtk::Orientation::Vertical, 7);
        let (title, link, pane) = match kind {
            DialogKind::Wifi => {
                let pane = crate::network_ui::WifiPane::menu();
                self.panes.wifi.replace(Some(pane.clone()));
                (
                    "Беспроводная сеть",
                    "Настройки сети…",
                    pane.widget().clone(),
                )
            }
            DialogKind::Bluetooth => {
                let pane = crate::bluetooth_ui::BluetoothPane::menu();
                self.panes.bluetooth.replace(Some(pane.clone()));
                ("Bluetooth", "Настройки Bluetooth…", pane.widget.clone())
            }
            DialogKind::Audio => {
                let pane = crate::audio_ui::AudioPane::menu();
                self.panes.audio.replace(Some(pane.clone()));
                ("Звук", "Настройки звука…", pane.widget().clone())
            }
            DialogKind::Power => {
                let pane = crate::power_ui::PowerPane::menu();
                self.panes.power.replace(Some(pane.clone()));
                ("Питание", "Питание и сеанс…", pane.widget.clone())
            }
            DialogKind::Temperatures => {
                let rows = gtk::Box::new(gtk::Orientation::Vertical, 8);
                rows.add_css_class("temperature-menu");
                self.thermal.pane.replace(Some(rows.clone()));
                self.render_temperatures();
                ("Температуры", "Все датчики…", rows)
            }
            _ => return,
        };
        if kind == DialogKind::Audio {
            let heading = label(title);
            heading.set_xalign(0.);
            heading.add_css_class("heading");
            content.append(&heading);
        }
        pane.set_margin_top(0);
        pane.set_margin_bottom(0);
        pane.set_margin_start(0);
        pane.set_margin_end(0);
        content.append(&pane);
        content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let settings = gtk::Button::new();
        settings.add_css_class("settings-link");
        let text = label(link);
        text.set_xalign(0.);
        settings.set_child(Some(&text));
        let weak = Rc::downgrade(self);
        let source = monitor.clone();
        settings.connect_clicked(move |_| {
            let Some(view) = weak.upgrade() else { return };
            match kind {
                DialogKind::Wifi => view.show_wifi(Some(&source), ""),
                DialogKind::Bluetooth => view.show_bluetooth(Some(&source), ""),
                DialogKind::Audio => view.show_audio(&source),
                DialogKind::Power => view.show_power(Some(&source), ""),
                DialogKind::Temperatures => view.show_temperatures(Some(&source), ""),
                _ => {}
            }
        });
        content.append(&settings);
        let scroll = gtk::ScrolledWindow::builder()
            .width_request(282)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(
                (monitor.geometry().height() - window.height() - 48).clamp(110, 510),
            )
            .child(&content)
            .build();
        let popup = gtk::Popover::builder()
            .position(gtk::PositionType::Bottom)
            .autohide(true)
            .child(&scroll)
            .build();
        shell_style::panel_popup(&popup);
        popup.add_css_class("status-menu");
        popup.update_property(&[gtk::accessible::Property::Label(title)]);
        popup.set_parent(&anchor);
        let panel = window.downgrade();
        popup.connect_map(move |popup| {
            if let Some(window) = panel.upgrade() {
                window.set_keyboard_mode(KeyboardMode::Exclusive);
            }
            set_quick_trigger(popup, true);
            if let Some(anchor) = popup.parent() {
                anchor.set_has_tooltip(false);
            }
        });
        let weak = Rc::downgrade(self);
        let panel = window.downgrade();
        popup.connect_unmap(move |popup| {
            if let Some(window) = panel.upgrade() {
                window.set_keyboard_mode(KeyboardMode::None);
            }
            set_quick_trigger(popup, false);
            if let Some(anchor) = popup.parent() {
                anchor.set_has_tooltip(true);
            }
            let weak = weak.clone();
            let popup = popup.clone();
            glib::idle_add_local_once(move || {
                if let Some(view) = weak.upgrade()
                    && view
                        .status_popup
                        .borrow()
                        .as_ref()
                        .is_some_and(|m| m.popup == popup)
                {
                    view.close_status_popup();
                }
            });
        });
        self.status_popup.replace(Some(StatusPopup {
            popup: popup.clone(),
            monitor: monitor.clone(),
            kind,
            item,
        }));
        popup.popup();
    }

    pub(super) fn record_cpu(&self, value: Option<i32>) {
        let mut history = self.thermal.history.borrow_mut();
        if history.len() == SAMPLES {
            history.pop_front();
        }
        history.push_back(value);
    }

    pub(super) fn append_cpu_graph(&self, card: &gtk::Box) {
        let history = self.thermal.history.borrow();
        if !history.iter().any(Option::is_some) {
            return;
        }
        let graph = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        graph.set_homogeneous(true);
        graph.set_height_request(60);
        graph.set_tooltip_text(Some(
            "Максимальная температура CPU · шаг 3 с · шкала до 100 °C",
        ));
        for value in
            std::iter::repeat_n(None, SAMPLES - history.len()).chain(history.iter().copied())
        {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
            column.set_valign(gtk::Align::End);
            if let Some(milli) = value {
                column.add_css_class("temperature-bar");
                column.set_height_request((milli.clamp(0, 100_000) * 60 / 100_000).max(1));
            }
            graph.append(&column);
        }
        card.append(&graph);
    }
}
