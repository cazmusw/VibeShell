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
        for (button, name) in [
            (&back, "go-previous-symbolic"),
            (&forward, "go-next-symbolic"),
            (&up, "go-up-symbolic"),
            (&refresh, "view-refresh-symbolic"),
        ] {
            button.set_child(Some(&crate::chrome_icons::mark(name)));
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
        search.set_max_width_chars(8);
        search.set_hexpand(true);
        search.add_css_class("files-search");
        let field = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        field.set_hexpand(false);
        field.add_css_class("files-search-field");
        field.append(search);
        // The native trailing clear action replaces the magnifier while typing.
        // Never paint both at the same edge or intercept its click target.
        let magnifier = crate::chrome_icons::mark("system-search-symbolic");
        magnifier.set_visible(search.text().is_empty());
        magnifier.set_can_target(false);
        field.append(&magnifier);
        search.connect_changed(move |entry| magnifier.set_visible(entry.text().is_empty()));
        self.toolbar.append(&field);
        let shell = field.downgrade();
        let weak = search.downgrade();
        let top = self.toolbar.downgrade();
        let second = self.search_row.downgrade();
        on_viewport_width(&self.toolbar_viewport, move |width| {
            let (Some(search), Some(field), Some(top), Some(second)) = (
                weak.upgrade(),
                shell.upgrade(),
                top.upgrade(),
                second.upgrade(),
            ) else {
                return;
            };
            let narrow = width < 740;
            if narrow {
                top.remove_css_class("files-nav-wide");
            } else {
                top.add_css_class("files-nav-wide");
            }
            if (field.parent().as_ref() == Some(second.upcast_ref::<gtk::Widget>())) != narrow {
                let focused = search
                    .root()
                    .and_downcast::<gtk::Window>()
                    .and_then(|win| GtkWindowExt::focus(&win))
                    .is_some_and(|focus| {
                        focus == search.clone().upcast::<gtk::Widget>()
                            || focus.is_ancestor(&search)
                    });
                if narrow {
                    top.remove(&field);
                    second.set_visible(true);
                    second.append(&field);
                } else {
                    second.remove(&field);
                    second.set_visible(false);
                    top.append(&field);
                }
                field.set_hexpand(narrow);
                if focused {
                    search.grab_focus();
                }
            }
            field.set_width_request(if narrow {
                -1
            } else {
                (width * 23 / 100).clamp(170, 340)
            });
        });
    }
}
