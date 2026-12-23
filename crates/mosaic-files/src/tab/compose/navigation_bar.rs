use crate::{address::AddressBar, locale::tr};
use gtk::prelude::*;

use crate::tab::widgets::{compact_toolbar, on_viewport_width};

pub(super) struct NavigationBar {
    toolbar: gtk::Box,
    toolbar_viewport: gtk::ScrolledWindow,
    search_row: gtk::Box,
    pub(super) places_toggle: gtk::ToggleButton,
    pub(super) back: gtk::Button,
    pub(super) forward: gtk::Button,
    pub(super) up: gtk::Button,
    pub(super) refresh: gtk::Button,
    pub(super) empty_trash: gtk::Button,
    pub(super) address: AddressBar,
}

impl NavigationBar {
    pub(super) fn append_to(page: &gtk::Box) -> Self {
        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        toolbar.add_css_class("files-toolbar");
        let places_toggle = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text(tr("Панель навигации"))
            .visible(false)
            .build();
        places_toggle.update_property(&[gtk::accessible::Property::Label(tr("Панель навигации"))]);
        let back = crate::live_labels::icon_button("go-previous-symbolic", "Назад (Alt+←)");
        let forward = crate::live_labels::icon_button("go-next-symbolic", "Вперёд (Alt+→)");
        let up = crate::live_labels::icon_button("go-up-symbolic", "На уровень выше (Alt+↑)");
        let refresh = crate::live_labels::icon_button("view-refresh-symbolic", "Обновить (F5)");
        let empty_trash = gtk::Button::with_label(tr("Очистить корзину"));
        empty_trash.set_visible(false);
        let address = AddressBar::new();
        toolbar.append(&places_toggle);
        for button in [&back, &forward, &up, &refresh] {
            toolbar.append(button);
        }
        toolbar.append(&address.widget);
        // Keep all four navigation commands reachable at narrow sizes.
        let toolbar_viewport = compact_toolbar(&toolbar, &[], 0);
        page.append(&toolbar_viewport);
        let search_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        search_row.add_css_class("files-search-row");
        search_row.set_visible(false);
        page.append(&search_row);
        Self {
            toolbar,
            toolbar_viewport,
            search_row,
            places_toggle,
            back,
            forward,
            up,
            refresh,
            empty_trash,
            address,
        }
    }

    pub(super) fn bind_search(&self, search: &gtk::SearchEntry) {
        search.set_width_chars(8);
        search.set_max_width_chars(24);
        search.set_hexpand(false);
        search.add_css_class("files-search");
        self.toolbar.append(search);
        let weak = search.downgrade();
        let top = self.toolbar.downgrade();
        let second = self.search_row.downgrade();
        on_viewport_width(&self.toolbar_viewport, move |width| {
            let (Some(search), Some(top), Some(second)) =
                (weak.upgrade(), top.upgrade(), second.upgrade())
            else {
                return;
            };
            let narrow = width < 740;
            if (search.parent().as_ref() == Some(second.upcast_ref::<gtk::Widget>())) != narrow {
                let focused = search
                    .root()
                    .and_downcast::<gtk::Window>()
                    .and_then(|win| GtkWindowExt::focus(&win))
                    .is_some_and(|focus| {
                        focus == search.clone().upcast::<gtk::Widget>()
                            || focus.is_ancestor(&search)
                    });
                if narrow {
                    top.remove(&search);
                    second.set_visible(true);
                    second.append(&search);
                } else {
                    second.remove(&search);
                    second.set_visible(false);
                    top.append(&search);
                }
                search.set_hexpand(narrow);
                if focused {
                    search.grab_focus();
                }
            }
            let chars = if width < 900 { 12 } else { 22 };
            search.set_width_chars(chars);
            search.set_max_width_chars(chars);
        });
    }
}
