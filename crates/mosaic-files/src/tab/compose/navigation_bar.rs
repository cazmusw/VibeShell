use crate::{address::AddressBar, locale::tr, tab::icon_button};
use gtk::prelude::*;

use crate::tab::widgets::compact_toolbar;

pub(super) struct NavigationBar {
    toolbar: gtk::Box,
    toolbar_viewport: gtk::ScrolledWindow,
    pub(super) back: gtk::Button,
    pub(super) forward: gtk::Button,
    pub(super) up: gtk::Button,
    pub(super) refresh: gtk::Button,
    pub(super) empty_trash: gtk::Button,
    pub(super) address: AddressBar,
}

impl NavigationBar {
    pub(super) fn append_to(page: &gtk::Box) -> Self {
        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        toolbar.add_css_class("files-toolbar");
        let back = icon_button("go-previous-symbolic", tr("Назад (Alt+←)"));
        let forward = icon_button("go-next-symbolic", tr("Вперёд (Alt+→)"));
        let up = icon_button("go-up-symbolic", tr("На уровень выше (Alt+↑)"));
        let refresh = icon_button("view-refresh-symbolic", tr("Обновить (F5)"));
        let empty_trash = gtk::Button::with_label(tr("Очистить корзину"));
        empty_trash.set_visible(false);
        let address = AddressBar::new();
        toolbar.append(&back);
        toolbar.append(&forward);
        toolbar.append(&up);
        toolbar.append(&refresh);
        toolbar.append(&address.widget);
        let toolbar_viewport = compact_toolbar(&toolbar, &[&forward, &refresh], 340);
        page.append(&toolbar_viewport);
        Self {
            toolbar,
            toolbar_viewport,
            back,
            forward,
            up,
            refresh,
            empty_trash,
            address,
        }
    }

    pub(super) fn bind_search(&self, search: &gtk::SearchEntry) {
        search.set_width_chars(21);
        self.toolbar.append(search);
        self.toolbar.append(&self.empty_trash);
        let narrow_search = search.downgrade();
        self.toolbar_viewport
            .hadjustment()
            .connect_page_size_notify(move |width| {
                if let Some(search) = narrow_search.upgrade() {
                    search.set_width_chars(if width.page_size() >= 900.0 { 26 } else { 6 });
                }
            });
    }
}
