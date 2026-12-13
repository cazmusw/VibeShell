use gtk::prelude::*;

/// Apply the shell palette to a window or popup and its styled descendants.
pub fn scope(widget: &impl IsA<gtk::Widget>) {
    widget.add_css_class("shell-style");
}

/// Use a rounded popup surface and optionally let the desktop show through.
pub fn popup(popup: &gtk::Popover, translucent: bool) {
    scope(popup);
    popup.add_css_class("shell-style-popup");
    if translucent {
        popup.add_css_class("translucent");
    } else {
        popup.remove_css_class("translucent");
    }
}

pub fn panel_popup(menu: &gtk::Popover) {
    popup(menu, false);
    menu.set_has_arrow(false);
    menu.add_css_class("panel-popup");
}

pub fn card(widget: &impl IsA<gtk::Widget>) {
    widget.add_css_class("shell-style-card");
}

pub fn icon_button(icon: &str, title: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.add_css_class("shell-style-icon-button");
    button.set_tooltip_text(Some(title));
    button.update_property(&[gtk::accessible::Property::Label(title)]);
    button
}

/// Style a button with a symbolic icon and a visible label.
pub fn tile(button: &impl IsA<gtk::Button>, icon: &str, title: &str) {
    let button = button.as_ref();
    button.add_css_class("shell-style-tile");
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 9);
    content.append(&gtk::Image::from_icon_name(icon));
    let label = gtk::Label::new(Some(title));
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    content.append(&label);
    button.set_child(Some(&content));
    button.update_property(&[gtk::accessible::Property::Label(title)]);
}

pub fn radio_header(title: &str, switch: &gtk::Switch) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let name = gtk::Label::new(Some(title));
    name.set_hexpand(true);
    name.set_xalign(0.);
    name.add_css_class("heading");
    row.append(&name);
    switch.set_sensitive(false);
    switch.update_property(&[gtk::accessible::Property::Label(title)]);
    row.append(switch);
    row
}
