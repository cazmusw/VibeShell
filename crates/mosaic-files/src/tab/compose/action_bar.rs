use crate::{locale::tr, tab::widgets::compact_toolbar};
use gtk::prelude::*;

use super::navigation_bar::NavigationBar;
#[path = "overflow.rs"]
mod overflow;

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
    pub(super) filter_menu: gtk::MenuButton,
    pub(super) filter_title: gtk::Label,
    pub(super) table_mode: gtk::ToggleButton,
    pub(super) icon_mode: gtk::ToggleButton,
    pub(super) info: gtk::ToggleButton,
    pub(super) info_title: gtk::Label,
}

impl ActionBar {
    pub(super) fn append_to(page: &gtk::Box, navigation: &NavigationBar) -> Self {
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        actions.add_css_class("files-actions");
        let (create, create_title) = crate::commands::create_menu();
        overflow::tooltip(&create, tr("Создать"), "Alt+N");
        let search = gtk::SearchEntry::builder()
            .placeholder_text(tr("Поиск по системе"))
            .tooltip_text(tr(
                "Ctrl+F · Поиск по системе при вводе. Enter — все результаты.",
            ))
            .build();
        navigation.bind_search(&search);
        actions.append(&create);
        let divider = overflow::separator();
        actions.append(&divider);

        let cut = crate::live_labels::icon_button("edit-cut-symbolic", "Вырезать (Ctrl+X)");
        let copy = crate::live_labels::icon_button("edit-copy-symbolic", "Копировать (Ctrl+C)");
        let paste = crate::live_labels::icon_button("edit-paste-symbolic", "Вставить (Ctrl+V)");
        let rename =
            crate::live_labels::icon_button("document-edit-symbolic", "Переименовать (F2)");
        let share = crate::live_labels::icon_button("send-to-symbolic", "Поделиться");
        overflow::tooltip(&share, tr("Поделиться"), "Ctrl+Shift+S");
        share.set_action_name(Some("files-share.open"));
        let trash = crate::live_labels::icon_button("user-trash-symbolic", "Переместить в корзину");
        overflow::tooltip(&trash, tr("Переместить в корзину"), "Delete");
        for (button, name) in [
            (&cut, "edit-cut-symbolic"),
            (&copy, "edit-copy-symbolic"),
            (&paste, "edit-paste-symbolic"),
            (&rename, "document-edit-symbolic"),
            (&share, "send-to-symbolic"),
            (&trash, "user-trash-symbolic"),
        ] {
            button.set_child(Some(&crate::chrome_icons::mark(name)));
            actions.append(button);
        }
        actions.append(&overflow::separator());
        let (sort, sort_title) =
            crate::commands::menu("view-sort-ascending-symbolic", tr("Сортировка"));
        let (view, view_title) = crate::commands::menu("view-list-symbolic", tr("Вид"));
        overflow::tooltip(&sort, tr("Сортировка"), "Alt+S");
        overflow::tooltip(&view, tr("Вид"), "Alt+V");
        let table_mode = crate::commands::view_button("view-list-symbolic", tr("Таблица"));
        let icon_mode = crate::commands::view_button("view-grid-symbolic", tr("Значки"));
        icon_mode.set_group(Some(&table_mode));
        table_mode.set_active(true);
        actions.append(&sort);
        actions.append(&view);
        let (filter_menu, filter_title) =
            crate::commands::menu("view-filter-symbolic", tr("Фильтр"));
        actions.append(&filter_menu);
        actions.append(&overflow::separator());

        let more = gtk::MenuButton::builder()
            .icon_name("view-more-horizontal-symbolic")
            .has_frame(false)
            .build();
        more.add_css_class("files-overflow");
        overflow::tooltip(&more, tr("Дополнительные действия"), "Alt+M");
        actions.append(&more);
        let info = gtk::ToggleButton::new();
        info.add_css_class("files-details-toggle");
        info.set_valign(gtk::Align::Center);
        let caption = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        caption.append(&crate::chrome_icons::mark("sidebar-show-right-symbolic"));
        let info_title = gtk::Label::new(Some(tr("Сведения")));
        caption.append(&info_title);
        info.set_child(Some(&caption));
        overflow::tooltip(&info, tr("Сведения"), "Alt+I");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        row.add_css_class("files-actions-row");
        let actions_viewport = compact_toolbar(&actions, &[], 0);
        let commands = actions.downgrade();
        crate::tab::widgets::on_viewport_width(&actions_viewport, move |width| {
            if let Some(commands) = commands.upgrade() {
                if width >= 935 {
                    commands.add_css_class("files-actions-wide");
                } else {
                    commands.remove_css_class("files-actions-wide");
                }
            }
        });
        actions_viewport.set_hexpand(true);
        row.append(&actions_viewport);
        row.append(&info);
        overflow::install(
            &more,
            &actions_viewport,
            &[
                (&cut, tr("Вырезать"), "edit-cut-symbolic", "Ctrl+X", 560),
                (&copy, tr("Копировать"), "edit-copy-symbolic", "Ctrl+C", 560),
                (&paste, tr("Вставить"), "edit-paste-symbolic", "Ctrl+V", 560),
                (
                    &rename,
                    tr("Переименовать"),
                    "document-edit-symbolic",
                    "F2",
                    824,
                ),
                (
                    &share,
                    tr("Поделиться"),
                    "send-to-symbolic",
                    "Ctrl+Shift+S",
                    824,
                ),
                (
                    &trash,
                    tr("Переместить в корзину"),
                    "user-trash-symbolic",
                    "Delete",
                    824,
                ),
            ],
            &divider,
            &navigation.empty_trash,
            &navigation.places_toggle,
        );
        let keys = gtk::ShortcutController::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        for (binding, menu) in [
            ("<Alt>n", &create),
            ("<Alt>s", &sort),
            ("<Alt>v", &view),
            ("<Alt>m", &more),
        ] {
            let menu = menu.downgrade();
            overflow::shortcut(&keys, binding, move || {
                let Some(menu) = menu.upgrade().filter(|m| m.is_sensitive()) else {
                    return false;
                };
                menu.popup();
                true
            });
        }
        let toggle = info.downgrade();
        overflow::shortcut(&keys, "<Alt>i", move || {
            let Some(toggle) = toggle.upgrade().filter(|t| t.is_sensitive()) else {
                return false;
            };
            toggle.set_active(!toggle.is_active());
            true
        });
        let owner = page.downgrade();
        overflow::shortcut(&keys, "<Control><Shift>s", move || {
            owner
                .upgrade()
                .is_some_and(|page| page.activate_action("files-share.open", None).is_ok())
        });
        page.add_controller(keys);
        page.append(&row);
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
            filter_menu,
            filter_title,
            table_mode,
            icon_mode,
            info,
            info_title,
        }
    }
}
