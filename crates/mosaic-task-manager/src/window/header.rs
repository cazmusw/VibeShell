use crate::locale::t;
use gtk::prelude::*;
pub(super) fn install(window: &gtk::ApplicationWindow) -> gtk::SearchEntry {
    let header = gtk::HeaderBar::new();
    header.add_css_class("tasks-head");
    let mark = crate::workbench::glyph::glyph("performance", 20);
    header.pack_start(&mark);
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
