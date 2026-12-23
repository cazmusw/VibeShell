use crate::{locale::tr, tab::icon_button};
use gtk::{glib, prelude::*};
use std::{cell::Cell, rc::Rc};

const HEADER_HEIGHT: i32 = 44;
const BUTTON_SIZE: i32 = 32;

pub(super) fn notebook() -> gtk::Notebook {
    gtk::Notebook::builder()
        .show_border(false)
        .show_tabs(false)
        .hexpand(true)
        .vexpand(true)
        .build()
}

pub(in crate::browser) struct TabStrip {
    pub(in crate::browser) widget: gtk::Box,
    track: gtk::Box,
    adjustment: gtk::Adjustment,
}

impl TabStrip {
    pub(super) fn new() -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        widget.set_size_request(-1, HEADER_HEIGHT);
        widget.add_css_class("files-titlebar");

        let app_handle = gtk::WindowHandle::new();
        app_handle.add_css_class("files-window-drag");
        let app_icon = gtk::Image::from_icon_name("folder-symbolic");
        app_icon.set_pixel_size(18);
        let app_mark = gtk::Box::builder().width_request(BUTTON_SIZE).build();
        app_icon.set_valign(gtk::Align::Center);
        app_icon.set_hexpand(true);
        app_icon.set_halign(gtk::Align::Center);
        app_mark.append(&app_icon);
        app_handle.set_child(Some(&app_mark));
        widget.append(&app_handle);

        let track = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(2)
            .accessible_role(gtk::AccessibleRole::TabList)
            .build();
        track.add_css_class("files-tab-track");
        track.update_property(&[gtk::accessible::Property::Label(tr("Вкладки"))]);
        let viewport = gtk::Viewport::builder()
            .hscroll_policy(gtk::ScrollablePolicy::Natural)
            .child(&track)
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(true)
            .min_content_width(64)
            .child(&viewport)
            .build();
        scroller.add_css_class("files-tab-strip");
        let adjustment = scroller.hadjustment();
        let scroll_left = scroll_button(
            "go-previous-symbolic",
            tr("Прокрутить вкладки влево"),
            &adjustment,
            -1.0,
        );
        let scroll_right = scroll_button(
            "go-next-symbolic",
            tr("Прокрутить вкладки вправо"),
            &adjustment,
            1.0,
        );
        widget.append(&scroll_left);
        widget.append(&scroller);
        widget.append(&scroll_right);
        bind_scroll_state(&adjustment, &scroll_left, &scroll_right);

        let add = crate::live_labels::icon_button("list-add-symbolic", "Новая вкладка (Ctrl+T)");
        add.add_css_class("files-add-tab");
        add.set_size_request(BUTTON_SIZE, BUTTON_SIZE);
        add.set_valign(gtk::Align::Center);
        add.set_action_name(Some("win.new-tab"));
        widget.append(&add);

        let drag = gtk::WindowHandle::new();
        drag.add_css_class("files-window-drag");
        drag.set_hexpand(true);
        let padding = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        padding.set_size_request(16, -1);
        drag.set_child(Some(&padding));
        widget.append(&drag);

        let controls = gtk::WindowControls::new(gtk::PackType::End);
        controls.add_css_class("files-window-controls");
        controls.set_valign(gtk::Align::Center);
        widget.append(&controls);
        Self {
            widget,
            track,
            adjustment,
        }
    }

    pub(in crate::browser) fn append(&self, chip: &gtk::Box) {
        self.track.append(chip);
    }

    pub(in crate::browser) fn remove(&self, chip: &gtk::Box) {
        self.track.remove(chip);
    }

    pub(in crate::browser) fn order_after(&self, chip: &gtk::Box, previous: Option<&gtk::Box>) {
        if chip.prev_sibling().as_ref() != previous.map(|widget| widget.upcast_ref::<gtk::Widget>())
        {
            self.track.reorder_child_after(chip, previous);
        }
    }

    pub(in crate::browser) fn reveal(&self, chip: &gtk::Box) {
        let adjustment = self.adjustment.downgrade();
        let chip = chip.downgrade();
        let frames = Cell::new(0);
        // An appended page is selected before its GTK widget has natural
        // bounds. Wait for allocation, including the overflow arrows.
        self.track.add_tick_callback(move |track, _| {
            let (Some(chip), Some(adjustment)) = (chip.upgrade(), adjustment.upgrade()) else {
                return glib::ControlFlow::Break;
            };
            if !chip.has_css_class("files-tab-active") {
                return glib::ControlFlow::Break;
            }
            let frame = frames.get() + 1;
            frames.set(frame);
            if frame < 3 {
                return glib::ControlFlow::Continue;
            }
            let Some(bounds) = chip.compute_bounds(track) else {
                return glib::ControlFlow::Break;
            };
            let left = f64::from(bounds.x());
            let right = left + f64::from(bounds.width());
            let value = adjustment.value();
            let page = adjustment.page_size();
            if left < value || right - left > page {
                adjustment.set_value(left);
            } else if right > value + page {
                adjustment.set_value(right - page);
            }
            glib::ControlFlow::Break
        });
    }
}

fn scroll_button(
    icon: &str,
    title: &str,
    adjustment: &gtk::Adjustment,
    direction: f64,
) -> gtk::Button {
    let button = icon_button(icon, title);
    button.add_css_class("files-tab-scroll");
    button.set_size_request(BUTTON_SIZE, BUTTON_SIZE);
    button.set_valign(gtk::Align::Center);
    button.set_visible(false);
    let adjustment = adjustment.downgrade();
    button.connect_clicked(move |_| {
        if let Some(adjustment) = adjustment.upgrade() {
            adjustment.set_value(
                adjustment.value() + direction * (adjustment.page_size() * 0.75).max(64.0),
            );
        }
    });
    button
}

fn bind_scroll_state(adjustment: &gtk::Adjustment, left: &gtk::Button, right: &gtk::Button) {
    let left = left.downgrade();
    let right = right.downgrade();
    let pending = Rc::new(Cell::new(false));
    let update = move |adjustment: &gtk::Adjustment| {
        if pending.replace(true) {
            return;
        }
        let (left, right, adjustment, pending) = (
            left.clone(),
            right.clone(),
            adjustment.downgrade(),
            pending.clone(),
        );
        // Adjustment callbacks can fire during child allocation. Never insert or
        // remove chrome in that pass; measure again on the next main-loop turn.
        glib::idle_add_local_once(move || {
            pending.set(false);
            let (Some(left), Some(right), Some(adjustment)) =
                (left.upgrade(), right.upgrade(), adjustment.upgrade())
            else {
                return;
            };
            let lower = adjustment.lower();
            let max = adjustment.upper() - adjustment.page_size();
            let overflow = max - lower > 1.0;
            left.set_visible(overflow);
            right.set_visible(overflow);
            left.set_sensitive(adjustment.value() > lower + 1.0);
            right.set_sensitive(adjustment.value() < max - 1.0);
        });
    };
    adjustment.connect_changed(update.clone());
    adjustment.connect_value_changed(update);
}
