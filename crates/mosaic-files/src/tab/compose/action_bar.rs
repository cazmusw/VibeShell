use crate::{
    locale::tr,
    tab::{icon_button, widgets::compact_toolbar},
};
use gtk::prelude::*;

use super::navigation_bar::NavigationBar;

pub(super) struct ActionBar {
    pub(super) actions_viewport: gtk::ScrolledWindow,
    pub(super) create: gtk::MenuButton,
    pub(super) create_title: gtk::Label,
    pub(super) rename: gtk::Button,
    pub(super) trash: gtk::Button,
    pub(super) search: gtk::SearchEntry,
    pub(super) cut: gtk::Button,
    pub(super) copy: gtk::Button,
    pub(super) paste: gtk::Button,
    pub(super) sort: gtk::MenuButton,
    pub(super) sort_title: gtk::Label,
    pub(super) view: gtk::MenuButton,
    pub(super) view_title: gtk::Label,
    pub(super) table_mode: gtk::ToggleButton,
    pub(super) icon_mode: gtk::ToggleButton,
    pub(super) info: gtk::ToggleButton,
    pub(super) info_title: gtk::Label,
}

impl ActionBar {
    pub(super) fn append_to(page: &gtk::Box, navigation: &NavigationBar) -> Self {
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        actions.add_css_class("files-actions");
        let (create, create_title) = crate::commands::create_menu();
        let rename = icon_button("document-edit-symbolic", tr("Переименовать (F2)"));
        let trash = icon_button("user-trash-symbolic", tr("Переместить в корзину"));
        let search = gtk::SearchEntry::builder()
            .placeholder_text(tr("Поиск по системе"))
            .tooltip_text(tr("Введите имя файла или папки и нажмите Enter."))
            .build();
        actions.append(&create);
        actions.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        let cut = icon_button("edit-cut-symbolic", tr("Вырезать (Ctrl+X)"));
        let copy = icon_button("edit-copy-symbolic", tr("Копировать (Ctrl+C)"));
        let paste = icon_button("edit-paste-symbolic", tr("Вставить (Ctrl+V)"));
        actions.append(&cut);
        actions.append(&copy);
        actions.append(&paste);
        actions.append(&rename);
        actions.append(&trash);
        actions.append(&gtk::Separator::new(gtk::Orientation::Vertical));

        navigation.bind_search(&search);
        let (sort, sort_title) =
            crate::commands::menu("view-sort-ascending-symbolic", tr("Сортировать"));
        let (view, view_title) = crate::commands::menu("view-list-symbolic", tr("Просмотреть"));
        let table_mode = crate::commands::view_button("view-list-symbolic", tr("Таблица"));
        let icon_mode = crate::commands::view_button("view-grid-symbolic", tr("Значки"));
        icon_mode.set_group(Some(&table_mode));
        table_mode.set_active(true);
        actions.append(&sort);
        actions.append(&view);
        actions.append(&crate::settings_button());
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        actions.append(&spacer);
        let info = gtk::ToggleButton::new();
        let caption = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        caption.append(&gtk::Image::from_icon_name("sidebar-show-right-symbolic"));
        let info_title = gtk::Label::new(Some(tr("Сведения")));
        caption.append(&info_title);
        info.set_child(Some(&caption));
        info.set_tooltip_text(Some(tr("Сведения")));
        actions.append(&info);
        let actions_viewport =
            compact_toolbar(&actions, &[&rename, &trash, &cut, &copy, &paste], 860);
        page.append(&actions_viewport);
        Self {
            actions_viewport,
            create,
            create_title,
            rename,
            trash,
            search,
            cut,
            copy,
            paste,
            sort,
            sort_title,
            view,
            view_title,
            table_mode,
            icon_mode,
            info,
            info_title,
        }
    }
}
