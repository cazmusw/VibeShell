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
    let search = gtk::SearchEntry::builder()
        .placeholder_text(t("Поиск по текущему разделу", "Search this page"))
        .search_delay(35)
        .width_chars(18)
        .build();
    search.set_tooltip_text(Some(t("Имя приложения или процесса, PID. Например: pid:42, uid:1000, unit:user:example.service. Escape очищает строку.","Application or process name, PID. Examples: pid:42, uid:1000, unit:user:example.service. Escape clears search.")));
    let weak = name.downgrade();
    let entry = search.downgrade();
    window.connect_realize(move |w| {
        if let Some(surface) = w.surface() {
            let name = weak.clone();
            let entry = entry.clone();
            surface.connect_layout(move |_, width, _| {
                if let Some(search) = entry.upgrade() {
                    let n = if width >= 760 {
                        25
                    } else if width >= 500 {
                        18
                    } else {
                        12
                    };
                    if search.width_chars() != n {
                        search.set_width_chars(n);
                    }
                }
                if let Some(name) = name.upgrade() {
                    name.set_visible(width >= 780);
                }
            });
        }
    });
    search.update_property(&[gtk::accessible::Property::Label(t(
        "Поиск по текущему разделу",
        "Search this page",
    ))]);
    header.set_title_widget(Some(&search));
    window.set_titlebar(Some(&header));
    search
}
