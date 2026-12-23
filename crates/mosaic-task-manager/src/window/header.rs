use crate::locale::t;
use gtk::prelude::*;
pub(super) fn install(window: &gtk::ApplicationWindow) -> gtk::SearchEntry {
    let header = gtk::HeaderBar::new();
    header.add_css_class("tasks-head");
    let mark = crate::workbench::glyph::glyph("performance", 20);
    let brand = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    brand.append(&mark);
    let name = gtk::Label::new(Some(t("Диспетчер задач", "Task Manager")));
    name.add_css_class("task-product");
    brand.append(&name);
    header.pack_start(&brand);
    let weak = name.downgrade();
    window.connect_realize(move |w| {
        if let Some(surface) = w.surface() {
            let name = weak.clone();
            surface.connect_layout(move |_, width, _| {
                if let Some(name) = name.upgrade() {
                    name.set_visible(width >= 780);
                }
            });
        }
    });
    let search = gtk::SearchEntry::builder()
        .placeholder_text(t("Поиск по текущему разделу", "Search this page"))
        .width_chars(24)
        .build();
    search.update_property(&[gtk::accessible::Property::Label(t(
        "Поиск по текущему разделу",
        "Search this page",
    ))]);
    header.set_title_widget(Some(&search));
    window.set_titlebar(Some(&header));
    search
}
