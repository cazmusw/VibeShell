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

pub(crate) fn unparent_popup(popup: &gtk::Popover) {
    let popup = popup.clone();
    glib::idle_add_local_once(move || {
        if popup.parent().is_some() {
            popup.unparent();
        }
    });
}
