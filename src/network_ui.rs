use crate::device_settings::t;
mod operation;
mod presentation;
mod requests;

use operation::{Operation, PendingOperation, ProfileOffer};
use presentation::ethernet_summary;

mod profiles;

use crate::{
    audio::{BUS, PATH},
    network::{EthernetLink, PersonalMode, Protection, WifiAdapter, WifiNetwork, WifiSnapshot},
};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

pub struct WifiPane {
    power: gtk::Switch,
    switching: Cell<bool>,
    widget: gtk::Box,
    status: gtk::Label,
    adapters: gtk::DropDown,
    scan: gtk::Button,
    results: gtk::ListBox,
    ethernet: gtk::Label,
    offer_box: gtk::Box,
    offer_title: gtk::Label,
    offer: RefCell<Option<ProfileOffer>>,
    snapshot: RefCell<Option<WifiSnapshot>>,
    connection: RefCell<Option<gio::DBusConnection>>,
    pending: RefCell<Option<PendingOperation>>,
    message: RefCell<String>,
    sequence: Cell<u64>,
    ticking: RefCell<Option<glib::SourceId>>,
    refreshing: Cell<bool>,
    syncing: Cell<bool>,
}

impl WifiPane {
    pub fn new() -> Rc<Self> {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let networks = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let stack = gtk::Stack::new();
        // The current page, not the hidden profile editor, determines row height.
        stack.set_vhomogeneous(false);
        stack.set_hhomogeneous(false);
        stack.add_named(&networks, Some("networks"));
        let power = gtk::Switch::new();
        power.set_sensitive(false);
        power.set_valign(gtk::Align::Center);
        power.set_tooltip_text(Some("Wi-Fi"));
        let wireless = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        wireless.add_css_class("mosaic-card");
        let caption = gtk::Label::new(Some(t("Беспроводная сеть", "Wireless network")));
        caption.set_hexpand(true);
        caption.set_xalign(0.);
        caption.set_wrap(true);
        caption.add_css_class("mosaic-section-title");
        power.update_property(&[gtk::accessible::Property::Label(t(
            "Беспроводная сеть",
            "Wireless network",
        ))]);
        wireless.append(&caption);
        wireless.append(&power);
        widget.append(&wireless);
        widget.append(&stack);
        let adapters = gtk::DropDown::from_strings(&[]);
        adapters.set_hexpand(true);
        adapters.update_property(&[gtk::accessible::Property::Label(t(
            "Адаптер Wi-Fi",
            "Wi-Fi adapter",
        ))]);
        let scan = gtk::Button::with_label(t("Обновить", "Refresh"));
        scan.set_sensitive(false);
        let profiles_button = gtk::Button::with_label(t("Профили", "Profiles"));
        networks.append(&adapters);
        row.append(&profiles_button);
        row.append(&scan);
        networks.append(&row);

        let status = gtk::Label::new(Some(t("Загрузка…", "Loading…")));
        status.add_css_class("mosaic-muted");
        status.set_xalign(0.);
        status.set_wrap(true);
        networks.append(&status);
        let offer_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
        offer_box.add_css_class("mosaic-card");
        offer_box.set_visible(false);
        let offer_title = gtk::Label::new(None);
        offer_title.set_wrap(true);
        offer_title.set_xalign(0.);
        offer_box.append(&offer_title);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let confirm = gtk::Button::with_label(t("Создать профиль", "Create profile"));
        let cancel = gtk::Button::with_label(t("Отмена", "Cancel"));
        actions.append(&confirm);
        actions.append(&cancel);
        offer_box.append(&actions);
        networks.append(&offer_box);
        let results = gtk::ListBox::new();
        results.set_selection_mode(gtk::SelectionMode::None);
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(false)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&results)
            .build();
        scroll.set_min_content_height(48);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(420);
        networks.append(&scroll);

        let ethernet = gtk::Label::new(Some(t("Загрузка…", "Loading…")));
        ethernet.set_xalign(0.);
        ethernet.set_wrap(true);
        let ethernet_scroll = gtk::ScrolledWindow::builder()
            .max_content_height(112)
            .propagate_natural_height(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&ethernet)
            .build();
        let ethernet_section = gtk::Expander::new(Some("Ethernet"));
        ethernet_section.set_child(Some(&ethernet_scroll));
        networks.append(&ethernet_section);

        {
            let profiles = profiles::ProfilePane::new();
            stack.add_named(&profiles.widget, Some("profiles"));
            let weak_stack = stack.downgrade();
            profiles.back.connect_clicked(move |_| {
                if let Some(stack) = weak_stack.upgrade() {
                    stack.set_visible_child_name("networks");
                }
            });
            let weak_stack = stack.downgrade();
            profiles_button.connect_clicked(move |_| {
                if let Some(stack) = weak_stack.upgrade() {
                    stack.set_visible_child_name("profiles");
                    profiles.load(None);
                }
            });
        }

        let pane = Rc::new(Self {
            power,
            switching: Cell::new(false),
            widget,
            status,
            adapters,
            scan,
            results,
            ethernet,
            offer_box,
            offer_title,
            offer: RefCell::new(None),
            snapshot: RefCell::new(None),
            connection: RefCell::new(None),
            pending: RefCell::new(None),
            message: RefCell::new(String::new()),
            sequence: Cell::new(0),
            ticking: RefCell::new(None),
            refreshing: Cell::new(false),
            syncing: Cell::new(false),
        });
        {
            let toggle = &pane.power;
            let weak = Rc::downgrade(&pane);
            toggle.connect_active_notify(move |toggle| {
                if let Some(pane) = weak.upgrade().filter(|p| !p.syncing.get()) {
                    pane.set_wireless(toggle.is_active());
                }
            });
        }
        pane.adapters.set_sensitive(false);
        let weak = Rc::downgrade(&pane);
        pane.adapters.connect_selected_notify(move |_| {
            if let Some(pane) = weak.upgrade().filter(|pane| !pane.syncing.get()) {
                pane.message.borrow_mut().clear();
                pane.offer.borrow_mut().take();
                pane.render_networks();
                pane.render_status();
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.scan.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.request_scan();
            }
        });
        let weak = Rc::downgrade(&pane);
        confirm.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.accept_profile();
            }
        });
        let weak = Rc::downgrade(&pane);
        cancel.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.offer.borrow_mut().take();
                pane.render_status();
            }
        });
        let weak = Rc::downgrade(&pane);
        glib::MainContext::default().spawn_local(async move {
            let connection = gio::bus_get_future(gio::BusType::Session).await;
            let Some(pane) = weak.upgrade() else { return };
            if let Ok(connection) = connection {
                *pane.connection.borrow_mut() = Some(connection);
                pane.refresh();
                let weak = Rc::downgrade(&pane);
                *pane.ticking.borrow_mut() =
                    Some(glib::timeout_add_local(Duration::from_secs(2), move || {
                        let Some(pane) = weak.upgrade() else {
                            return glib::ControlFlow::Break;
                        };
                        pane.refresh();
                        glib::ControlFlow::Continue
                    }));
            } else {
                pane.receive(WifiSnapshot::default());
            }
        });
        pane
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.widget
    }

    fn selected<'a>(&self, snapshot: &'a WifiSnapshot) -> Option<&'a WifiAdapter> {
        snapshot.adapters.get(self.adapters.selected() as usize)
    }
}

impl Drop for WifiPane {
    fn drop(&mut self) {
        if let Some(timer) = self.ticking.get_mut().take() {
            timer.remove();
        }
    }
}
