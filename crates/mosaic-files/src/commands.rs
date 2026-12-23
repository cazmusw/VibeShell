use crate::locale::tr;
use gtk::{gio, prelude::*};

pub fn menu(icon: &str, title: &str) -> (gtk::MenuButton, gtk::Label) {
    let button = gtk::MenuButton::builder()
        .has_frame(false)
        .tooltip_text(title)
        .build();
    button.update_property(&[gtk::accessible::Property::Label(title)]);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    row.append(&crate::chrome_icons::mark(icon));
    let caption = gtk::Label::new(Some(title));
    row.append(&caption);
    let arrow = crate::chrome_icons::mark("pan-down-symbolic");
    row.append(&arrow);
    button.set_child(Some(&row));
    (button, caption)
}

pub fn create_menu() -> (gtk::MenuButton, gtk::Label) {
    let (button, caption) = menu("list-add-symbolic", tr("Создать"));
    let items = gio::Menu::new();
    items.append(Some(tr("Новая папка…")), Some("win.new-folder"));
    items.append(Some(tr("Новый файл…")), Some("win.new-file"));
    button.set_menu_model(Some(&items));
    (button, caption)
}

fn popup(button: &gtk::MenuButton) -> gtk::Popover {
    let popover = gtk::Popover::new();
    popover.set_has_arrow(false);
    popover.add_css_class("files-context-menu");
    button.set_popover(Some(&popover));
    popover
}

fn choice(label: &str, active: bool, shortcut: Option<&str>) -> gtk::Button {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 9);
    let mark = gtk::Image::from_icon_name("object-select-symbolic");
    mark.set_opacity(if active { 1. } else { 0. });
    row.append(&mark);
    let text = gtk::Label::new(Some(label));
    text.set_hexpand(true);
    text.set_xalign(0.);
    row.append(&text);
    if let Some(keys) = shortcut {
        let hint = gtk::Label::new(Some(keys));
        hint.add_css_class("files-context-shortcut");
        row.append(&hint);
    }
    let button = gtk::Button::builder().has_frame(false).child(&row).build();
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button.update_state(&[gtk::accessible::State::Selected(Some(active))]);
    button
}

fn entries() -> gtk::Box {
    let rows = gtk::Box::new(gtk::Orientation::Vertical, 1);
    rows.add_css_class("files-choices");
    rows
}

// Re-read GTK's sorter on opening so header clicks and column moves are reflected.
pub fn install_sort(button: &gtk::MenuButton, list: &gtk::ColumnView) {
    let list = list.downgrade();
    popup(button).connect_show(move |popover| {
        let Some(list) = list.upgrade() else { return };
        let Some(sorter) = list.sorter().and_downcast::<gtk::ColumnViewSorter>() else {
            return;
        };
        let column = sorter.primary_sort_column();
        let order = sorter.primary_sort_order();
        let rows = entries();
        let add = |title: &str, selected: bool, target: gtk::ColumnViewColumn, direction| {
            let item = choice(title, selected, None);
            let weak_list = list.downgrade();
            let popup = popover.downgrade();
            item.connect_clicked(move |_| {
                if let Some(popup) = popup.upgrade() {
                    popup.popdown();
                }
                if let Some(list) = weak_list.upgrade() {
                    list.sort_by_column(Some(&target), direction);
                }
            });
            rows.append(&item);
        };
        for candidate in list.columns().iter::<gtk::ColumnViewColumn>().flatten() {
            if let Some(title) = candidate.title()
                && candidate.sorter().is_some()
            {
                add(
                    &title,
                    column.as_ref() == Some(&candidate),
                    candidate,
                    order,
                );
            }
        }
        if let Some(column) = column {
            rows.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            for (label, direction) in [
                (tr("По возрастанию"), gtk::SortType::Ascending),
                (tr("По убыванию"), gtk::SortType::Descending),
            ] {
                add(label, order == direction, column.clone(), direction);
            }
        }
        popover.set_child(Some(&rows));
    });
}

pub fn install_view(button: &gtk::MenuButton, tab: std::rc::Weak<crate::tab::Tab>) {
    use crate::tab::ViewMode;
    popup(button).connect_show(move |popover| {
        let Some(current) = tab.upgrade() else { return };
        let (mode, hidden) = current.view_menu_state();
        let rows = entries();
        for candidate in ViewMode::ALL {
            let shortcut = match candidate {
                ViewMode::Details => Some("Ctrl+1"),
                ViewMode::Medium => Some("Ctrl+2"),
                _ => None,
            };
            let item = choice(candidate.label(), candidate == mode, shortcut);
            let weak = tab.clone();
            let popup = popover.downgrade();
            item.connect_clicked(move |_| {
                if let Some(popup) = popup.upgrade() {
                    popup.popdown();
                }
                if let Some(tab) = weak.upgrade() {
                    tab.set_view_mode(candidate);
                }
            });
            rows.append(&item);
        }
        rows.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let item = choice(tr("Скрытые файлы"), hidden, Some("Ctrl+H"));
        item.set_action_name(Some("win.hidden"));
        let popup = popover.downgrade();
        item.connect_clicked(move |_| {
            if let Some(popup) = popup.upgrade() {
                popup.popdown();
            }
        });
        rows.append(&item);
        popover.set_child(Some(&rows));
    });
}

/// Both entries are native, existing Files actions; no cloud filter is simulated.
pub fn install_filter(button: &gtk::MenuButton, tab: std::rc::Weak<crate::tab::Tab>) {
    popup(button).connect_show(move |popover| {
        let Some(tab) = tab.upgrade() else { return };
        let rows = entries();
        for (label, active, key, action, enabled) in [
            (tr("Поиск"), false, "Ctrl+F", "win.search", true),
            (
                tr("Скрытые файлы"),
                tab.view_menu_state().1,
                "Ctrl+H",
                "win.hidden",
                tab.virtual_page().is_none(),
            ),
        ] {
            let item = choice(label, active, Some(key));
            item.set_action_name(Some(action));
            item.set_sensitive(enabled);
            let popup = popover.downgrade();
            item.connect_clicked(move |_| {
                if let Some(p) = popup.upgrade() {
                    p.popdown();
                }
            });
            rows.append(&item);
        }
        popover.set_child(Some(&rows));
    });
}

pub fn view_button(icon: &str, label: &str) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::builder()
        .icon_name(icon)
        .has_frame(false)
        .tooltip_text(label)
        .build();
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button
}
