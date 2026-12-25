use crate::{locale::tr, tab::widgets::on_viewport_width};
use gtk::{glib, prelude::*};

pub(super) fn separator() -> gtk::Separator {
    let line = gtk::Separator::new(gtk::Orientation::Vertical);
    line.add_css_class("files-action-separator");
    line
}

pub(super) fn tooltip(widget: &impl IsA<gtk::Widget>, title: &str, keys: &str) {
    let widget: &gtk::Widget = widget.upcast_ref();
    let tip = format!("{title} ({keys})");
    widget.set_tooltip_text(Some(&tip));
    widget.update_property(&[gtk::accessible::Property::Label(title)]);
}

/// Move commands into the menu in two stages. Both presentations have exactly
/// one operation behind them and share that operation's live enabled state.
pub(super) fn install(
    menu: &gtk::MenuButton,
    viewport: &gtk::ScrolledWindow,
    commands: &[(&gtk::Button, &str, &str, &str, i32)],
    edit_divider: &gtk::Separator,
    empty_trash: &gtk::Button,
    places_toggle: &gtk::ToggleButton,
) {
    let popup = gtk::Popover::new();
    popup.set_has_arrow(false);
    popup.add_css_class("files-context-menu");
    let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    rows.add_css_class("files-choices");
    let mut responsive = Vec::new();
    for &(source, name, icon, shortcut, min_width) in commands {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let image = gtk::Image::from_icon_name(icon);
        image.set_pixel_size(16);
        row.append(&image);
        let label = gtk::Label::new(Some(name));
        label.set_hexpand(true);
        label.set_xalign(0.0);
        row.append(&label);
        let hint = gtk::Label::new(Some(shortcut));
        hint.add_css_class("files-context-shortcut");
        row.append(&hint);
        let proxy = gtk::Button::builder().has_frame(false).child(&row).build();
        tooltip(&proxy, name, shortcut);
        if icon == "user-trash-symbolic" {
            let weak_proxy = proxy.downgrade();
            let weak_label = label.downgrade();
            source.connect_tooltip_text_notify(move |s| {
                if let (Some(proxy), Some(label), Some(tip)) =
                    (weak_proxy.upgrade(), weak_label.upgrade(), s.tooltip_text())
                {
                    let name = tip.strip_suffix(" (Delete)").unwrap_or(&tip);
                    label.set_text(name);
                    tooltip(&proxy, name, "Delete");
                }
            });
        }
        source
            .bind_property("sensitive", &proxy, "sensitive")
            .sync_create()
            .build();
        source
            .bind_property("visible", &proxy, "visible")
            .invert_boolean()
            .sync_create()
            .build();
        let original = source.downgrade();
        let weak = popup.downgrade();
        proxy.connect_clicked(move |_| {
            if let Some(popup) = weak.upgrade() {
                popup.popdown();
            }
            if let Some(button) = original.upgrade().filter(|b| b.is_sensitive()) {
                button.emit_clicked();
            }
        });
        rows.append(&proxy);
        responsive.push((source.downgrade(), min_width));
    }
    empty_trash.set_has_frame(false);
    rows.append(empty_trash);
    let menu_divider = gtk::Separator::new(gtk::Orientation::Horizontal);
    menu_divider.set_visible(false);
    rows.append(&menu_divider);
    // The full-width title/navigation row has no extra leading sidebar button.
    // Keep the existing desktop action in More; compact windows use the visible drawer button.
    let places = gtk::CheckButton::with_label(tr("Панель навигации"));
    places_toggle
        .bind_property("active", &places, "active")
        .bidirectional()
        .sync_create()
        .build();
    places_toggle
        .bind_property("visible", &places, "visible")
        .invert_boolean()
        .sync_create()
        .build();
    rows.append(&places);
    let options = crate::settings_button();
    options.set_label(tr("Настройки проводника"));
    options.set_has_frame(false);
    rows.append(&options);
    popup.set_child(Some(&rows));
    menu.set_popover(Some(&popup));
    let divider = edit_divider.downgrade();
    let line = menu_divider.downgrade();
    on_viewport_width(viewport, move |width| {
        let mut any_primary = false;
        let mut any_secondary = false;
        for (weak, min) in &responsive {
            if let Some(button) = weak.upgrade() {
                let shown = width >= *min;
                button.set_visible(shown);
                any_primary |= shown;
                any_secondary |= !shown;
            }
        }
        if let Some(divider) = divider.upgrade() {
            divider.set_visible(any_primary);
        }
        if let Some(line) = line.upgrade() {
            line.set_visible(any_secondary);
        }
    });
}

pub(super) fn shortcut(
    controller: &gtk::ShortcutController,
    trigger: &str,
    run: impl Fn() -> bool + 'static,
) {
    let action = gtk::CallbackAction::new(move |_, _| glib::Propagation::from(run()));
    controller.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string(trigger),
        Some(action),
    ));
}
