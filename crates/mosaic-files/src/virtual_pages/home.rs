//! Local Home dashboard. No private history unless enabled by GTK, and no fabricated shares.
use super::*;
use std::collections::BTreeSet;

pub(super) fn shortcut_grid() -> gtk::FlowBox {
    let grid = card_grid();
    grid.add_css_class("files-home-shortcuts");
    grid.set_row_spacing(4);
    grid.set_column_spacing(6);
    grid
}

fn disclosure(
    title: &str,
    visible_label: bool,
    target: &impl IsA<gtk::Widget>,
) -> gtk::ToggleButton {
    let toggle = gtk::ToggleButton::new();
    toggle.set_active(true);
    toggle.set_halign(gtk::Align::Start);
    toggle.add_css_class("flat");
    toggle.add_css_class("files-home-disclosure");
    toggle.update_property(&[gtk::accessible::Property::Label(title)]);
    toggle.update_state(&[gtk::accessible::State::Expanded(Some(true))]);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    let chevron = gtk::Image::from_icon_name("pan-down-symbolic");
    chevron.set_pixel_size(13);
    row.append(&chevron);
    if visible_label {
        row.append(&gtk::Label::new(Some(title)));
    } else {
        toggle.set_tooltip_text(Some(title));
    }
    toggle.set_child(Some(&row));
    let target = target.as_ref().downgrade();
    toggle.connect_toggled(move |b| {
        let open = b.is_active();
        if let Some(target) = target.upgrade() {
            target.set_visible(open);
        }
        chevron.set_icon_name(Some(if open {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        }));
        b.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
    });
    toggle
}

pub(super) fn populate(body: &gtk::Box, actions: &Surface) {
    body.add_css_class("files-home");
    body.set_spacing(6);
    let grid = shortcut_grid();
    body.append(&disclosure(tr("Быстрый доступ"), true, &grid));
    body.append(&grid);
    cards::user_folders(&grid, actions);
    let trash = gio::File::for_uri(mosaic_files::trash::URI);
    let trash_card = cards::Card::new(
        tr("Корзина"),
        &trash.uri(),
        crate::explorer_icons::named("user-trash-symbolic"),
        Some(&trash),
        actions,
        false,
    );
    grid.append(&trash_card.row);

    // Bookmarks that already have an XDG tile are badged there, not listed a second time.
    use glib::UserDirectory::*;
    let xdg: BTreeSet<_> = [Desktop, Downloads, Documents, Pictures, Music, Videos]
        .into_iter()
        .filter_map(crate::user_folders::location)
        .collect();
    if let Some(paths) = actions
        .browser
        .upgrade()
        .and_then(|b| b.bookmarked_paths().ok())
    {
        for path in paths.into_iter().filter(|p| !xdg.contains(p)) {
            let file = gio::File::for_path(&path);
            let card = cards::Card::new(
                &crate::filesystem::display_location(&file),
                &cards::path_label(&path),
                crate::explorer_icons::named("folder-symbolic"),
                Some(&file),
                actions,
                true,
            );
            grid.append(&card.row);
        }
    }

    let stack = gtk::Stack::builder()
        .hhomogeneous(false)
        .vhomogeneous(false)
        .build();
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    header.add_css_class("files-home-filters");
    let section = disclosure(tr("Разделы главной страницы"), false, &stack);
    header.append(&section);
    let filters = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .min_children_per_line(1)
        .max_children_per_line(3)
        .column_spacing(6)
        .row_spacing(4)
        .halign(gtk::Align::Start)
        .hexpand(true)
        .build();
    filters.add_css_class("files-home-choices");
    header.append(&filters);
    body.append(&header);
    body.append(&stack);
    let mut first: Option<gtk::ToggleButton> = None;
    for (id, title, symbol) in [
        ("recent", "Недавние", "document-open-recent-symbolic"),
        ("favorites", "Избранное", "starred-symbolic"),
        ("shared", "Общий доступ", "folder-publicshare-symbolic"),
    ] {
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
        stack.add_named(&panel, Some(id));
        match id {
            "recent" => recent::append(&panel, actions),
            "favorites" => cards::favorites(&panel, actions),
            _ => shared(&panel, actions),
        }
        let choice = gtk::ToggleButton::new();
        choice.add_css_class("files-home-choice");
        choice.set_group(first.as_ref());
        choice.update_property(&[gtk::accessible::Property::Label(tr(title))]);
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        let icon = gtk::Image::from_icon_name(symbol);
        icon.set_pixel_size(14);
        content.append(&icon);
        content.append(&gtk::Label::new(Some(tr(title))));
        choice.set_child(Some(&content));
        let target = stack.downgrade();
        let show = section.downgrade();
        choice.connect_toggled(move |button| {
            if button.is_active()
                && let Some(stack) = target.upgrade()
            {
                stack.set_visible_child_name(id);
                if let Some(show) = show.upgrade() {
                    show.set_active(true);
                }
            }
        });
        if first.is_none() {
            choice.set_active(true);
            first = Some(choice.clone());
        }
        filters.append(&choice);
    }
}

fn shared(panel: &gtk::Box, actions: &Surface) {
    note(
        panel,
        tr("Сетевой доступ и история отправок не отслеживаются."),
    );
    let Some(path) = crate::user_folders::location(glib::UserDirectory::PublicShare) else {
        return;
    };
    let weak = panel.downgrade();
    let actions = actions.clone();
    glib::spawn_future_local(async move {
        let file = gio::File::for_path(&path);
        if file
            .query_info_future(
                "standard::type",
                gio::FileQueryInfoFlags::NONE,
                glib::Priority::DEFAULT_IDLE,
            )
            .await
            .is_ok_and(|i| i.file_type() == gio::FileType::Directory)
            && let Some(panel) = weak.upgrade()
        {
            let card = cards::Card::new(
                tr("Локальная общедоступная папка"),
                &cards::path_label(&path),
                crate::explorer_icons::named("folder-publicshare-symbolic"),
                Some(&file),
                &actions,
                false,
            );
            panel.append(&card.row);
        }
    });
}
