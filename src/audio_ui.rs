mod editing;
mod rows;
mod transport;

use editing::{VolumeEdit, VolumeTarget};
use rows::{HardwareRow, StreamRow};

use crate::audio::{AudioChoice, AudioState, BUS, Device, PATH, Playback};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

pub struct AudioPane {
    widget: gtk::Box,
    quick: bool,
    controls: gtk::Box,
    status: gtk::Label,
    sink: gtk::DropDown,
    source: gtk::DropDown,
    volume: gtk::Scale,
    input_volume: gtk::Scale,
    balance_row: gtk::Box,
    balance: gtk::Scale,
    sink_mute: gtk::CheckButton,
    source_mute: gtk::CheckButton,
    playback: gtk::Box,
    playback_empty: gtk::Label,
    streams: RefCell<Vec<StreamRow>>,
    hardware: gtk::Box,
    hardware_page: gtk::StackPage,
    hardware_rows: RefCell<Vec<HardwareRow>>,
    state: RefCell<AudioState>,
    connection: RefCell<Option<gio::DBusConnection>>,
    subscriptions: RefCell<Vec<gio::SignalSubscription>>,
    refreshing: Cell<bool>,
    dirty: Cell<bool>,
    pending: Cell<bool>,
    syncing: Cell<bool>,
    volume_timer: RefCell<Option<VolumeEdit>>,
    error: Cell<bool>,
}

impl AudioPane {
    pub fn new(quick: bool) -> Rc<Self> {
        Self::build(quick, false)
    }

    pub fn menu() -> Rc<Self> {
        Self::build(true, true)
    }

    fn build(quick: bool, menu: bool) -> Rc<Self> {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let status = gtk::Label::new(Some("Проверяем аудиосервер…"));
        status.set_xalign(0.);
        status.set_wrap(true);
        if !quick {
            widget.append(&status);
        }
        let controls = gtk::Box::new(gtk::Orientation::Vertical, 8);
        controls.set_visible(quick);
        controls.set_sensitive(false);
        let devices = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let sink = Self::devices(if menu { &controls } else { &devices }, "Выход");
        let volume = Self::volume_scale("Громкость выхода");
        if quick {
            volume.set_draw_value(false);
            volume.set_value_pos(gtk::PositionType::Right);
            let level = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            level.add_css_class("quick-volume");
            level.append(&gtk::Image::from_icon_name("audio-volume-high-symbolic"));
            level.append(&volume);
            controls.prepend(&level);
            status.add_css_class("shell-style-muted");
        } else {
            devices.append(&volume);
        }
        let sink_mute = gtk::CheckButton::with_label("Отключить звук");
        if menu {
            controls.append(&sink_mute);
        } else {
            devices.append(&sink_mute);
        }
        let balance_row = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let balance_label = gtk::Label::new(Some("Баланс выхода"));
        balance_label.set_xalign(0.);
        balance_row.append(&balance_label);
        let balance = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0., 200., 1.);
        balance.set_draw_value(true);
        balance.set_value_pos(gtk::PositionType::Right);
        balance.add_mark(100., gtk::PositionType::Bottom, None);
        balance.set_format_value_func(|_, value| {
            let value = value.round() as u32;
            match value.cmp(&100) {
                std::cmp::Ordering::Less => format!("Влево {}%", 100 - value),
                std::cmp::Ordering::Equal => "Центр".into(),
                std::cmp::Ordering::Greater => format!("Вправо {}%", value - 100),
            }
        });
        balance.update_property(&[gtk::accessible::Property::Label("Баланс выхода")]);
        balance_row.append(&balance);
        devices.append(&balance_row);
        let source = Self::devices(&devices, "Вход");
        let input_level = gtk::Label::new(Some("Уровень входа"));
        input_level.set_xalign(0.);
        devices.append(&input_level);
        let input_volume = Self::volume_scale("Уровень входа");
        devices.append(&input_volume);
        let source_mute = gtk::CheckButton::with_label("Отключить вход");
        devices.append(&source_mute);
        let playback = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let applications = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let playback_empty = gtk::Label::new(Some("Начните воспроизведение в приложении."));
        playback_empty.set_xalign(0.);
        playback_empty.set_wrap(true);
        applications.append(&playback_empty);
        applications.append(&playback);
        let stack = gtk::Stack::new();
        stack.set_hhomogeneous(false);
        stack.set_vhomogeneous(false);
        stack.add_titled(&devices, Some("devices"), "Устройства");
        stack.add_titled(&applications, Some("applications"), "Приложения");
        let hardware = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let hardware_page = stack.add_titled(&hardware, Some("hardware"), "Профили и порты");
        hardware_page.set_visible(false);
        let tabs = gtk::StackSwitcher::new();
        tabs.add_css_class("audio-tabs");
        tabs.set_stack(Some(&stack));
        tabs.set_halign(gtk::Align::Start);
        if !quick {
            controls.append(&tabs);
            controls.append(&stack);
        }
        widget.append(&controls);
        if quick {
            widget.append(&status);
        }

        let pane = Rc::new(Self {
            widget,
            quick,
            controls,
            status,
            sink,
            source,
            volume,
            input_volume,
            balance_row,
            balance,
            sink_mute,
            source_mute,
            playback,
            playback_empty,
            streams: RefCell::new(Vec::new()),
            hardware,
            hardware_page,
            hardware_rows: RefCell::new(Vec::new()),
            state: RefCell::new(AudioState::default()),
            connection: RefCell::new(None),
            subscriptions: RefCell::new(Vec::new()),
            refreshing: Cell::new(false),
            dirty: Cell::new(false),
            pending: Cell::new(false),
            syncing: Cell::new(false),
            volume_timer: RefCell::new(None),
            error: Cell::new(false),
        });
        pane.connect_controls();
        pane.connect_bus();
        pane
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.widget
    }

    fn volume_scale(name: &str) -> gtk::Scale {
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0., 100., 1.);
        scale.set_draw_value(true);
        scale.set_format_value_func(|_, value| format!("{value:.0}%"));
        scale.set_hexpand(true);
        scale.update_property(&[gtk::accessible::Property::Label(name)]);
        scale
    }

    fn devices(controls: &gtk::Box, caption: &str) -> gtk::DropDown {
        let label = gtk::Label::new(Some(caption));
        label.set_xalign(0.);
        controls.append(&label);
        let dropdown = gtk::DropDown::from_strings(&[]);
        dropdown.set_hexpand(true);
        dropdown.set_enable_search(true);
        dropdown.update_property(&[gtk::accessible::Property::Label(caption)]);
        controls.append(&dropdown);
        dropdown
    }

    fn sync_dropdown(dropdown: &gtk::DropDown, devices: &[Device], selected: &str) {
        let model = dropdown.model().and_downcast::<gtk::StringList>().unwrap();
        if model.n_items() as usize != devices.len()
            || devices
                .iter()
                .enumerate()
                .any(|(i, d)| model.string(i as u32).as_deref() != Some(d.description.as_str()))
        {
            let names = devices
                .iter()
                .map(|d| d.description.as_str())
                .collect::<Vec<_>>();
            model.splice(0, model.n_items(), &names);
        }
        dropdown.set_selected(
            devices
                .iter()
                .position(|d| d.name == selected)
                .map_or(gtk::INVALID_LIST_POSITION, |i| i as u32),
        );
    }

    fn render(self: &Rc<Self>) {
        let state = self.state.borrow();
        self.controls.set_visible(self.quick || state.available);
        self.controls
            .set_sensitive(state.available && !self.pending.get());
        let message = if !state.available {
            "Аудиосервер недоступен"
        } else if self.pending.get() {
            "Применяем…"
        } else if self.error.get() {
            "Не удалось изменить настройку звука"
        } else if state.sinks.is_empty() && (self.quick || state.sources.is_empty()) {
            "Аудиоустройства не найдены"
        } else {
            ""
        };
        self.status.set_visible(!message.is_empty());
        self.status.set_text(message);
        if self.pending.get() {
            return;
        }
        self.syncing.set(true);
        Self::sync_dropdown(&self.sink, &state.sinks, &state.default_sink);
        Self::sync_dropdown(&self.source, &state.sources, &state.default_source);
        self.sink.set_sensitive(!state.sinks.is_empty());
        self.source.set_sensitive(!state.sources.is_empty());
        let sink = state
            .sinks
            .iter()
            .find(|device| device.name == state.default_sink);
        let source = state
            .sources
            .iter()
            .find(|device| device.name == state.default_source);
        self.sink_mute.set_sensitive(sink.is_some());
        self.source_mute.set_sensitive(source.is_some());
        self.sink_mute
            .set_active(sink.is_some_and(|device| device.muted));
        self.source_mute
            .set_active(source.is_some_and(|device| device.muted));
        let volume = sink.and_then(|device| device.volume);
        self.volume.set_sensitive(volume.is_some());
        if self.quick {
            self.volume.set_draw_value(volume.is_some());
        }
        let input_volume = source.and_then(|device| device.volume);
        self.input_volume.set_sensitive(input_volume.is_some());
        let balance = sink.and_then(|device| device.balance);
        self.balance_row.set_visible(balance.is_some());
        {
            let edit = self.volume_timer.borrow();
            let pending = edit.as_ref().map(|edit| &edit.target);
            if !matches!(pending, Some(VolumeTarget::Output(_))) {
                self.volume
                    .set_value(f64::from(volume.unwrap_or(0).min(100)));
            }
            if !matches!(pending, Some(VolumeTarget::Input(_))) {
                self.input_volume
                    .set_value(f64::from(input_volume.unwrap_or(0).min(100)));
            }
            if !matches!(pending, Some(VolumeTarget::Balance(_))) {
                self.balance.set_value(f64::from(balance.unwrap_or(100)));
            }
        }
        if !self.quick {
            self.sync_playback(&state);
            self.sync_hardware(&state);
        }
        self.syncing.set(false);
    }
}

impl Drop for AudioPane {
    fn drop(&mut self) {
        self.cancel_volume();
    }
}
