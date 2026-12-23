use gtk::{glib, prelude::*};
use std::{cell::Cell, rc::Rc};

const SIDEBAR_BREAKPOINT: i32 = 816;
const SLIDE_DURATION_MS: u32 = 140;

struct SidebarState {
    compact: Cell<bool>,
    wide_open: Cell<bool>,
    compact_open: Cell<bool>,
    wide_position: Cell<i32>,
}

pub(super) fn install(
    split: &gtk::Paned,
    places: &gtk::ScrolledWindow,
    toggle: &gtk::ToggleButton,
    title: &gtk::Label,
) -> (gtk::Overlay, impl Fn(i32) + Clone + 'static) {
    let workspace = gtk::Overlay::new();
    workspace.set_vexpand(true);
    workspace.set_child(Some(split));
    let drawer = gtk::Revealer::builder()
        .halign(gtk::Align::Start)
        .valign(gtk::Align::Fill)
        .transition_type(gtk::RevealerTransitionType::SlideRight)
        .transition_duration(SLIDE_DURATION_MS)
        .build();
    drawer.add_css_class("files-sidebar-drawer");
    workspace.add_overlay(&drawer);
    toggle.set_visible(false);
    toggle.set_active(true);
    let state = Rc::new(SidebarState {
        compact: Cell::new(false),
        wide_open: Cell::new(true),
        compact_open: Cell::new(false),
        wide_position: Cell::new(crate::PLACES_WIDTH),
    });
    let panels = (places.downgrade(), drawer.downgrade());
    let toggle_state = state.clone();
    toggle.connect_toggled(move |toggle| {
        if let (Some(places), Some(drawer)) = (panels.0.upgrade(), panels.1.upgrade()) {
            if toggle_state.compact.get() {
                toggle_state.compact_open.set(toggle.is_active());
                drawer.set_reveal_child(toggle.is_active());
            } else {
                toggle_state.wide_open.set(toggle.is_active());
                places.set_visible(toggle.is_active());
            }
        }
    });
    let switch = toggle.downgrade();
    let nav_state = state.clone();
    title.connect_label_notify(move |_| {
        if nav_state.compact.get()
            && let Some(toggle) = switch.upgrade()
        {
            toggle.set_active(false);
        }
    });
    let split = split.downgrade();
    let places = places.downgrade();
    let drawer = drawer.downgrade();
    let toggle = toggle.downgrade();
    (workspace, move |width| {
        if width <= 0 {
            return;
        }
        let compact = width < SIDEBAR_BREAKPOINT;
        let (Some(split), Some(places), Some(drawer), Some(toggle)) = (
            split.upgrade(),
            places.upgrade(),
            drawer.upgrade(),
            toggle.upgrade(),
        ) else {
            return;
        };
        toggle.set_visible(compact);
        if state.compact.replace(compact) == compact {
            return;
        }
        let focused = places
            .root()
            .and_downcast::<gtk::Window>()
            .and_then(|window| GtkWindowExt::focus(&window))
            .filter(|widget| widget.is_ancestor(&places));
        if compact {
            if places.is_visible() && split.position() >= 120 {
                state.wide_position.set(split.position());
            }
            split.set_start_child(None::<&gtk::Widget>);
            places.set_width_request(crate::PLACES_WIDTH);
            places.set_visible(true);
            drawer.set_child(Some(&places));
            let open = state.compact_open.get();
            drawer.set_reveal_child(open);
            toggle.set_active(open);
        } else {
            drawer.set_reveal_child(false);
            drawer.set_child(None::<&gtk::Widget>);
            places.set_width_request(-1);
            split.set_start_child(Some(&places));
            split.set_position(state.wide_position.get());
            let open = state.wide_open.get();
            places.set_visible(open);
            toggle.set_active(open);
        }
        if let Some(focus) = focused {
            if toggle.is_active() {
                // Allocation on the new parent is deferred until the next frame.
                let focus = focus.downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(focus) = focus.upgrade() {
                        focus.grab_focus();
                    }
                });
            } else {
                toggle.grab_focus();
            }
        }
    })
}
