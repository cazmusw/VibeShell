use super::*;

pub fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tooltip)
        .build();
    button.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    button
}

pub(super) fn file_scroller(
    child: &impl IsA<gtk::Widget>,
    horizontal: gtk::PolicyType,
) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(horizontal)
        .vexpand(true)
        .child(child)
        .build()
}

pub(super) fn compact_toolbar(
    toolbar: &gtk::Box,
    secondary: &[&gtk::Button],
    breakpoint: i32,
) -> gtk::ScrolledWindow {
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(toolbar)
        .build();
    let secondary: Vec<_> = secondary.iter().map(|button| button.downgrade()).collect();
    scroll.hadjustment().connect_page_size_notify(move |width| {
        let expanded = width.page_size() >= f64::from(breakpoint);
        for button in secondary.iter().filter_map(glib::WeakRef::upgrade) {
            button.set_visible(expanded);
        }
    });
    scroll
}

pub(super) fn on_viewport_width(viewport: &gtk::ScrolledWindow, apply: impl Fn(i32) + 'static) {
    let pending = Rc::new(Cell::new(false));
    let apply = Rc::new(apply);
    viewport.hadjustment().connect_page_size_notify(move |adj| {
        if pending.replace(true) {
            return;
        }
        let (pending, apply, adj) = (pending.clone(), apply.clone(), adj.downgrade());
        glib::idle_add_local_once(move || {
            pending.set(false);
            if let Some(adj) = adj.upgrade() {
                let width = adj.page_size() as i32;
                if width > 0 {
                    apply(width);
                }
            }
        });
    });
}

pub(crate) fn unparent_popup(popup: &gtk::Popover) {
    let popup = popup.clone();
    glib::idle_add_local_once(move || {
        if popup.parent().is_some() {
            popup.unparent();
        }
    });
}
