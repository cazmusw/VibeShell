use crate::device_settings::{device_format, t};
mod transport;

use crate::{
    audio::{BUS, PATH},
    brightness::{Access, Snapshot},
};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

const EDIT_DELAY: Duration = Duration::from_millis(150);
const POLL_INTERVAL: Duration = Duration::from_secs(1);

thread_local! {
    // The previous pane's write can still be running after the window closes.
    static WRITING: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, PartialEq, Eq)]
struct Target {
    owner: String,
    session: String,
    name: String,
    identity: String,
    max: u32,
}

struct Change {
    target: Target,
    percent: u32,
}

#[derive(Clone, Copy)]
enum WriteError {
    PermissionDenied,
    Conflict,
    Failed,
}

pub struct BrightnessPane {
    pub widget: gtk::Box,
    devices: gtk::DropDown,
    controls: gtk::Box,
    slider: gtk::Scale,
    confirmed: gtk::Label,
    status: gtk::Label,
    snapshot: RefCell<Snapshot>,
    selected_name: RefCell<Option<String>>,
    queued: RefCell<Option<Change>>,
    in_flight: RefCell<Option<Change>>,
    denied: RefCell<Vec<Target>>,
    message: Cell<Option<&'static str>>,
    syncing: Cell<bool>,
    reading: Cell<bool>,
    debounce: RefCell<Option<glib::SourceId>>,
    poll: RefCell<Option<glib::SourceId>>,
}

impl BrightnessPane {
    pub(crate) fn level_preview(&self) -> gtk::Expander {
        use crate::device_settings::level_preview::{Level, build};
        build(Level::Light, &self.slider, &self.controls, None)
    }
    pub fn new() -> Rc<Self> {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let devices = gtk::DropDown::from_strings(&[]);
        devices.update_property(&[gtk::accessible::Property::Label(t(
            "Устройство подсветки",
            "Backlight device",
        ))]);
        devices.set_visible(false);
        widget.append(&devices);

        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        controls.add_css_class("mosaic-card");
        let slider = gtk::Scale::with_range(gtk::Orientation::Horizontal, 1., 100., 1.);
        slider.set_draw_value(false);
        slider.set_increments(1., 10.);
        slider.set_round_digits(0);
        slider.set_hexpand(true);
        slider.update_property(&[gtk::accessible::Property::Label(t(
            "Яркость экрана",
            "Screen brightness",
        ))]);
        let confirmed = gtk::Label::new(None);
        confirmed.set_width_chars(4);
        confirmed.set_xalign(1.);
        controls.append(&slider);
        controls.append(&confirmed);
        controls.set_visible(false);
        widget.append(&controls);

        let status = gtk::Label::new(Some(t("Проверка подсветки…", "Checking backlight…")));
        status.set_xalign(0.);
        status.add_css_class("mosaic-muted");
        status.set_wrap(true);
        widget.append(&status);
        let pane = Rc::new(Self {
            widget,
            devices,
            controls,
            slider,
            confirmed,
            status,
            snapshot: RefCell::new(Snapshot::default()),
            selected_name: RefCell::new(None),
            queued: RefCell::new(None),
            in_flight: RefCell::new(None),
            denied: RefCell::new(Vec::new()),
            message: Cell::new(None),
            syncing: Cell::new(false),
            reading: Cell::new(false),
            debounce: RefCell::new(None),
            poll: RefCell::new(None),
        });
        let weak = Rc::downgrade(&pane);
        pane.devices.connect_selected_notify(move |_| {
            if let Some(pane) = weak.upgrade().filter(|pane| !pane.syncing.get()) {
                if let Some((target, _)) = pane.current() {
                    pane.selected_name.replace(Some(target.name));
                }
                pane.cancel_edit();
                pane.message.set(None);
                pane.render();
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.slider.connect_value_changed(move |slider| {
            if let Some(pane) = weak.upgrade().filter(|pane| !pane.syncing.get()) {
                pane.queue_edit(slider.value().round() as u32);
            }
        });
        let weak = Rc::downgrade(&pane);
        pane.slider.connect_change_value(move |slider, _, value| {
            // At a confirmed zero, the thumb is already at the minimum.
            if value <= 1.
                && slider.value() == 1.
                && let Some(pane) = weak.upgrade()
                && pane.current().is_some_and(|(_, confirmed)| confirmed == 0)
            {
                pane.queue_edit(1);
            }
            glib::Propagation::Proceed
        });
        pane.refresh();
        let weak = Rc::downgrade(&pane);
        pane.poll
            .replace(Some(glib::timeout_add_local(POLL_INTERVAL, move || {
                let Some(pane) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                pane.refresh();
                glib::ControlFlow::Continue
            })));
        pane
    }

    fn current(&self) -> Option<(Target, u32)> {
        let snapshot = self.snapshot.borrow();
        if !matches!(snapshot.access, Access::Ready) {
            return None;
        }
        let device = snapshot.devices.get(self.devices.selected() as usize)?;
        Some((
            Target {
                owner: snapshot.owner.clone(),
                session: snapshot.session.clone(),
                name: device.name.clone(),
                identity: device.identity.clone(),
                max: device.max,
            },
            device.percent,
        ))
    }

    fn denied(&self, target: &Target) -> bool {
        self.denied.borrow().contains(target)
    }

    fn render(&self) {
        let snapshot = self.snapshot.borrow();
        let current = self.current();
        self.devices
            .set_visible(current.is_some() && snapshot.devices.len() > 1);
        let mut status = Some(
            match snapshot.access {
                Access::NoDevice | Access::Ready => t(
                    "Устройства подсветки не найдены",
                    "No backlight devices found",
                ),
                Access::NoSession => t(
                    "Яркость доступна только в активном локальном сеансе",
                    "Brightness is only available in an active local session",
                ),
                Access::NoService => t(
                    "Служба яркости недоступна",
                    "Brightness service unavailable",
                ),
            }
            .to_owned(),
        );
        let show_controls = if let Some((target, percent)) = current {
            if self.denied(&target) {
                status = Some(device_format!(
                    "Нет разрешения на изменение яркости. Текущий уровень {percent}%",
                    "Permission denied when changing brightness. Current level: {percent}%"
                ));
                false
            } else {
                let queued = self.queued.borrow();
                let in_flight = self.in_flight.borrow();
                let preview = queued
                    .as_ref()
                    .filter(|edit| edit.target == target)
                    .or_else(|| in_flight.as_ref().filter(|edit| edit.target == target));
                self.syncing.set(true);
                self.slider.set_value(f64::from(
                    preview.map_or(percent, |edit| edit.percent).max(1),
                ));
                self.syncing.set(false);
                self.confirmed.set_text(&format!("{percent}%"));
                status = self.message.get().map(str::to_owned);
                true
            }
        } else {
            false
        };
        self.controls.set_visible(show_controls);
        self.status.set_text(status.as_deref().unwrap_or_default());
        self.status.set_visible(status.is_some());
    }
}

impl Drop for BrightnessPane {
    fn drop(&mut self) {
        self.cancel_edit();
        if let Some(poll) = self.poll.get_mut().take() {
            poll.remove();
        }
    }
}
