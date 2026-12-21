mod presentation;
mod transport;

use transport::{action_error, call_on, read_snapshot};

use crate::{
    audio::{BUS, PATH},
    bluetooth::Snapshot,
};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

mod pairing;
use pairing::Pairing;

#[derive(Clone, PartialEq, Eq)]
struct DeviceTarget {
    owner: String,
    adapter: String,
    path: String,
    address: String,
    identity: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DeviceAction {
    Pair,
    Connect,
    Disconnect,
    Remove,
}

impl DeviceAction {
    fn for_device(device: &crate::bluetooth::Device) -> Self {
        if device.connected {
            Self::Disconnect
        } else if device.paired {
            Self::Connect
        } else {
            Self::Pair
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Pair => "Сопрячь",
            Self::Connect => "Подключить",
            Self::Disconnect => "Отключить",
            Self::Remove => "Удалить",
        }
    }
}

pub struct BluetoothPane {
    radio: Option<gtk::Switch>,
    device_scroll: gtk::ScrolledWindow,
    pub widget: gtk::Box,
    adapters: gtk::DropDown,
    power: gtk::Button,
    search: gtk::Button,
    pub(crate) classic_search: gtk::Button,
    status: gtk::Label,
    inline: gtk::Box,
    devices: gtk::Box,
    snapshot: RefCell<Option<Snapshot>>,
    syncing: Cell<bool>,
    reading: Cell<bool>,
    pending: Cell<bool>,
    generation: Cell<u64>,
    message: Cell<Option<&'static str>>,
    timer: RefCell<Option<glib::SourceId>>,
    removal: RefCell<Option<DeviceTarget>>,
    pairing: RefCell<Option<Pairing>>,
}

impl BluetoothPane {
    pub fn new() -> Rc<Self> {
        Self::build(false)
    }

    pub fn menu() -> Rc<Self> {
        Self::build(true)
    }

    fn build(compact: bool) -> Rc<Self> {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 10);
        widget.set_margin_top(16);
        widget.set_margin_bottom(16);
        widget.set_margin_start(20);
        widget.set_margin_end(20);
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let adapters = gtk::DropDown::from_strings(&[]);
        adapters.update_property(&[gtk::accessible::Property::Label("Адаптер Bluetooth")]);
        adapters.set_hexpand(true);
        let power = gtk::Button::with_label("Включить");
        let search = gtk::Button::with_label("Найти устройства");
        let classic_search = gtk::Button::with_label("Поиск колонок");
        classic_search.set_tooltip_text(Some(
            "Классический поиск Bluetooth. Включите режим сопряжения колонки.",
        ));
        controls.append(&adapters);
        let radio = compact.then(gtk::Switch::new);
        if let Some(toggle) = &radio {
            widget.append(&crate::shell_style::radio_header("Bluetooth", toggle));
        } else {
            controls.append(&power);
        }
        controls.append(&search);
        if compact {
            classic_search.set_icon_name("audio-headphones-symbolic");
            classic_search
                .update_property(&[gtk::accessible::Property::Label("Поиск аудиоустройств")]);
            controls.append(&classic_search);
        }
        widget.append(&controls);
        let status = gtk::Label::new(Some("Проверка BlueZ…"));
        status.set_xalign(0.);
        status.set_wrap(true);
        widget.append(&status);
        let inline = gtk::Box::new(gtk::Orientation::Vertical, 6);
        inline.set_visible(false);
        widget.append(&inline);
        let devices = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let device_scroll = gtk::ScrolledWindow::builder()
            .child(&devices)
            .propagate_natural_height(compact)
            .max_content_height(if compact { 255 } else { -1 })
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        widget.append(&device_scroll);
        let pane = Rc::new(Self {
            radio,
            device_scroll,
            widget,
            adapters,
            power,
            search,
            classic_search,
            status,
            inline,
            devices,
            snapshot: RefCell::new(None),
            syncing: Cell::new(false),
            reading: Cell::new(false),
            pending: Cell::new(false),
            generation: Cell::new(0),
            message: Cell::new(None),
            timer: RefCell::new(None),
            removal: RefCell::new(None),
            pairing: RefCell::new(None),
        });
        if let Some(toggle) = &pane.radio {
            let weak = Rc::downgrade(&pane);
            toggle.connect_active_notify(move |_| {
                if let Some(pane) = weak.upgrade().filter(|p| !p.syncing.get()) {
                    pane.action("SetBluetoothPower");
                }
            });
        }
        pane.adapters.set_sensitive(false);
        pane.power.set_sensitive(false);
        pane.search.set_sensitive(false);
        pane.classic_search.set_sensitive(false);
        let weak = Rc::downgrade(&pane);
        pane.adapters.connect_selected_notify(move |_| {
            if let Some(pane) = weak.upgrade().filter(|pane| !pane.syncing.get()) {
                pane.message.set(None);
                pane.removal.replace(None);
                pane.render();
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.power.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.action("SetBluetoothPower");
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.search.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.action("ScanBluetooth");
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.classic_search.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.action("ScanBluetoothClassic");
            }
        });
        pane.refresh();
        let weak = Rc::downgrade(&pane);
        *pane.timer.borrow_mut() =
            Some(glib::timeout_add_local(Duration::from_secs(2), move || {
                if let Some(pane) = weak.upgrade() {
                    pane.refresh();
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                }
            }));
        pane
    }

    fn can_change(&self, target: &DeviceTarget, action: DeviceAction) -> bool {
        let state = self.snapshot.borrow();
        let Some(snapshot) = state
            .as_ref()
            .filter(|snapshot| snapshot.owner == target.owner)
        else {
            return false;
        };
        let Some(adapter) = snapshot.adapters.get(self.adapters.selected() as usize) else {
            return false;
        };
        adapter.path == target.adapter
            && !target.path.is_empty()
            && !target.address.is_empty()
            && (action != DeviceAction::Pair || snapshot.pairing_enabled)
            && adapter.devices.iter().any(|device| {
                device.path == target.path
                    && device.address == target.address
                    && if action == DeviceAction::Remove {
                        device.paired || device.connected
                    } else {
                        adapter.powered && DeviceAction::for_device(device) == action
                    }
            })
    }

    fn device_action(self: &Rc<Self>, target: &DeviceTarget, action: DeviceAction) {
        if self.pending.get() || self.removal.borrow().is_some() || !self.can_change(target, action)
        {
            return;
        }
        match action {
            DeviceAction::Pair => self.start_pairing(target),
            DeviceAction::Remove => {
                self.removal.replace(Some(target.clone()));
                self.render();
            }
            _ => self.change_device(target, action),
        }
    }

    fn change_device(self: &Rc<Self>, target: &DeviceTarget, action: DeviceAction) {
        let action = match action {
            DeviceAction::Connect => "connect",
            DeviceAction::Disconnect => "disconnect",
            DeviceAction::Remove => "remove",
            DeviceAction::Pair => return,
        };
        self.run_action(
            "ChangeBluetoothDevice",
            (
                target.owner.as_str(),
                target.adapter.as_str(),
                target.path.as_str(),
                target.address.as_str(),
                action,
            )
                .to_variant(),
            40000,
        );
    }
}

impl Drop for BluetoothPane {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.get_mut().take() {
            timer.remove();
        }
        if let Some(pairing) = self.pairing.get_mut().take() {
            pairing.cancel_on_close();
        }
    }
}
