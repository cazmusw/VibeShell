mod clock;
mod layout_editor;

use clock::calendar_button;
pub use layout_editor::{LayoutEdit, LayoutEditor};

use crate::settings::{self, PanelItem};
use gtk::{gdk, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::rc::Rc;

pub struct Panel {
    pub monitor: gdk::Monitor,
    pub window: gtk::ApplicationWindow,
    pub active: gtk::Label,
    pub status: gtk::Label,
    pub tray: gtk::Box,
    temperatures: gtk::Label,
    quick: gtk::Button,
    clock: gtk::MenuButton,
    clock_format: Rc<std::cell::Cell<settings::ClockFormat>>,
    row: gtk::Box,
    items: Vec<(PanelItem, gtk::Widget)>,
}
impl Panel {
    pub fn new(
        app: &gtk::Application,
        monitor: &gdk::Monitor,
        activate: impl Fn(PanelItem) + 'static,
    ) -> Self {
        let activate = Rc::new(activate);
        let window = gtk::ApplicationWindow::builder().application(app).build();
        window.add_css_class("mosaic-panel");
        window.init_layer_shell();
        window.set_namespace(Some("mosaic-panel"));
        window.set_monitor(Some(monitor));
        window.set_layer(Layer::Top);
        window.set_keyboard_mode(KeyboardMode::None);
        for edge in [Edge::Top, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
        window.auto_exclusive_zone_enable();
        window.set_default_height(32);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let menu = gtk::Button::with_label("◇");
        menu.set_tooltip_text(Some("Mosaic"));
        menu.update_property(&[gtk::accessible::Property::Label("Mosaic")]);
        menu.add_css_class("panel-menu");
        menu.add_css_class("panel-button");
        let action = activate.clone();
        menu.connect_clicked(move |_| action(PanelItem::Menu));
        let active = gtk::Label::new(Some("Рабочий стол"));
        active.add_css_class("panel-active");
        active.set_max_width_chars(24);
        active.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let status = gtk::Label::new(None);
        status.set_max_width_chars(48);
        status.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        let tray = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let button = gtk::Button::from_icon_name("emblem-system-symbolic");
        button.add_css_class("panel-button");
        button.set_tooltip_text(Some("Настройки Mosaic"));
        button.update_property(&[gtk::accessible::Property::Label("Настройки Mosaic")]);
        let action = activate.clone();
        button.connect_clicked(move |_| action(PanelItem::Settings));
        let clock_format = Rc::new(std::cell::Cell::new(settings::ClockFormat::default()));
        let clock = calendar_button(&window, clock_format.clone());
        let quick = gtk::Button::new();
        let switches = gtk::Box::new(gtk::Orientation::Vertical, 2);
        switches.set_valign(gtk::Align::Center);
        switches.set_halign(gtk::Align::Center);
        for align in [gtk::Align::End, gtk::Align::Start] {
            let track = gtk::Box::new(gtk::Orientation::Vertical, 0);
            track.add_css_class("panel-toggle-track");
            let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            dot.set_halign(align);
            track.append(&dot);
            switches.append(&track);
        }
        quick.set_child(Some(&switches));
        quick.add_css_class("panel-button");
        quick.set_tooltip_text(Some("Центр управления"));
        quick.update_property(&[gtk::accessible::Property::Label("Центр управления")]);
        quick.update_state(&[gtk::accessible::State::Expanded(Some(false))]);
        let action = activate.clone();
        quick.connect_clicked(move |_| action(PanelItem::Clock));
        let clock_group = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        clock_group.append(&quick);
        clock_group.append(&clock);
        let mut items = vec![
            (PanelItem::Menu, menu.upcast()),
            (PanelItem::Active, active.clone().upcast()),
            (PanelItem::Status, status.clone().upcast()),
            (PanelItem::Spacer, spacer.upcast()),
            (PanelItem::Tray, tray.clone().upcast()),
            (PanelItem::Clock, clock_group.upcast()),
            (PanelItem::Settings, button.upcast()),
        ];
        let icons = gtk::IconTheme::for_display(&monitor.display());
        let temperatures = gtk::Label::new(Some("—"));
        temperatures.add_css_class("temperature-digits");
        items.extend(PanelItem::SHORTCUTS.map(|item| {
            let (title, icon) = shortcut(item).unwrap();
            let button = if item == PanelItem::Temperatures {
                let button = gtk::Button::new();
                let content = gtk::Box::new(gtk::Orientation::Horizontal, 5);
                let gauge = gtk::Box::new(gtk::Orientation::Vertical, 0);
                gauge.set_valign(gtk::Align::Center);
                gauge.add_css_class("thermometer");
                let stem = gtk::Box::new(gtk::Orientation::Vertical, 0);
                stem.set_halign(gtk::Align::Center);
                stem.add_css_class("stem");
                gauge.append(&stem);
                let bulb = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                bulb.add_css_class("bulb");
                gauge.append(&bulb);
                content.append(&gauge);
                content.append(&temperatures);
                button.set_child(Some(&content));
                button
            } else if icons.has_icon(icon) {
                let button = gtk::Button::from_icon_name(icon);
                button.add_css_class("mosaic-symbolic");
                button
            } else {
                gtk::Button::with_label(title)
            };
            button.add_css_class("panel-button");
            button.set_tooltip_text(Some(title));
            button.update_property(&[gtk::accessible::Property::Label(title)]);
            button.set_visible(false);
            let action = activate.clone();
            button.connect_clicked(move |_| action(item));
            (item, button.upcast())
        }));
        for (_, item) in &items {
            row.append(item);
        }
        window.set_child(Some(&row));
        Self {
            monitor: monitor.clone(),
            window,
            active,
            status,
            tray,
            temperatures,
            quick,
            clock,
            clock_format,
            row,
            items,
        }
    }
    pub fn close_calendar(&self) {
        self.clock.popdown();
    }
    pub fn anchor(&self, item: PanelItem) -> Option<gtk::Widget> {
        self.items
            .iter()
            .find(|(key, widget)| *key == item && widget.is_mapped())
            .map(|(_, widget)| widget.clone())
    }
    pub fn quick_anchor(&self) -> gtk::Widget {
        if self.quick.is_mapped() {
            self.quick.clone().upcast()
        } else {
            self.window.clone().upcast()
        }
    }
    pub fn configure(&self, layout: &settings::Panel) {
        let bottom = layout.edge == settings::PanelEdge::Bottom;
        self.window.set_anchor(Edge::Top, !bottom);
        self.window.set_anchor(Edge::Bottom, bottom);
        self.window.set_default_height(layout.height as i32);
        self.row.set_size_request(-1, layout.height as i32);
        if let Some(popup) = self.clock.popover() {
            popup.set_position(if bottom {
                gtk::PositionType::Top
            } else {
                gtk::PositionType::Bottom
            });
        }
        self.clock_format.set(layout.clock_format);
        if let Some(label) = self.clock.child().and_downcast::<gtk::Label>() {
            clock::paint_clock(&label, layout.clock_format);
        }
        for (key, widget) in &self.items {
            widget.set_visible(layout.is_visible(*key));
        }
        let mut previous = None;
        for key in &layout.order {
            let item = self.items.iter().find(|(id, _)| id == key).unwrap();
            self.row.reorder_child_after(&item.1, previous);
            previous = Some(&item.1);
        }
    }
    pub fn connector(&self) -> String {
        self.monitor
            .connector()
            .map(|v| v.to_string())
            .unwrap_or_default()
    }

    pub fn set_temperature_summary(&self, digits: &str, text: &str) {
        if let Some((_, widget)) = self
            .items
            .iter()
            .find(|(item, _)| *item == PanelItem::Temperatures)
            && let Some(button) = widget.downcast_ref::<gtk::Button>()
        {
            self.temperatures.set_text(digits);
            if !button.has_css_class("quick-open") {
                button.set_tooltip_text(Some(text));
            }
            button.update_property(&[gtk::accessible::Property::Label(&format!(
                "Температуры: {text}"
            ))]);
        }
    }
}

fn shortcut(item: PanelItem) -> Option<(&'static str, &'static str)> {
    Some(match item {
        PanelItem::Wifi => ("Wi-Fi", "network-wireless-symbolic"),
        PanelItem::Bluetooth => ("Bluetooth", "bluetooth-symbolic"),
        PanelItem::Brightness => ("Яркость", "display-brightness-symbolic"),
        PanelItem::Audio => ("Звук", "audio-volume-high-symbolic"),
        PanelItem::Appearance => ("Оформление", "preferences-desktop-appearance-symbolic"),
        PanelItem::Dock => ("Настройки Dock", "video-display-symbolic"),
        PanelItem::Temperatures => ("Температуры", "temperature-symbolic"),
        PanelItem::Power => ("Питание", "battery-symbolic"),
        PanelItem::Media => ("Медиа", "media-playback-start-symbolic"),
        PanelItem::Notifications => ("Уведомления", "preferences-system-notifications-symbolic"),
        _ => return None,
    })
}
