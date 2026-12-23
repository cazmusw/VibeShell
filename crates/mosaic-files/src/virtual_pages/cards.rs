use super::*;
use gtk::gdk;
use std::path::Path;

pub(super) struct Card {
    pub row: gtk::Box,
    pub detail: gtk::Box,
    primary: gtk::Button,
    subtitle: gtk::Label,
}

pub(super) fn path_label(path: &Path) -> String {
    let home = glib::home_dir();
    if let Ok(tail) = path.strip_prefix(home) {
        if tail.as_os_str().is_empty() {
            return "~".into();
        }
        return format!("~/{}", glib::filename_display_name(tail));
    }
    glib::filename_display_name(path).to_string()
}

pub(super) fn user_folders(grid: &gtk::FlowBox, actions: &Surface) {
    use glib::UserDirectory::*;
    for &(kind, title, icon) in &[
        (Desktop, "Рабочий стол", "user-desktop-symbolic"),
        (Downloads, "Загрузки", "folder-download-symbolic"),
        (Documents, "Документы", "folder-documents-symbolic"),
        (Pictures, "Изображения", "folder-pictures-symbolic"),
        (Music, "Музыка", "folder-music-symbolic"),
        (Videos, "Видео", "folder-videos-symbolic"),
    ] {
        // The XDG convention maps disabled directories to HOME. Never route six shortcuts there.
        let path = crate::user_folders::location(kind);
        let target = path.as_ref().map(gio::File::for_path);
        let description = path
            .as_deref()
            .map(path_label)
            .unwrap_or_else(|| tr("Папка не настроена").to_owned());
        let image = crate::explorer_icons::named(icon);
        image.add_css_class(icon);
        let card = Card::new(
            tr(title),
            &description,
            image,
            target.as_ref(),
            actions,
            true,
        );
        if let Some(file) = target {
            card.check_folder(file);
        }
        grid.append(&card.row);
    }
}

pub(super) fn favorites(body: &gtk::Box, actions: &Surface) {
    let Some(browser) = actions.browser.upgrade() else {
        return;
    };
    let paths = match browser.bookmarked_paths() {
        Ok(paths) if !paths.is_empty() => paths,
        Ok(_) => {
            note(
                body,
                tr("Закрепите папку в меню, чтобы добавить её в избранное."),
            );
            return;
        }
        Err(_) => {
            note(body, tr("Не удалось загрузить избранное."));
            return;
        }
    };
    let grid = home::shortcut_grid();
    for path in paths {
        let file = gio::File::for_path(&path);
        let name = crate::filesystem::display_location(&file);
        let card = Card::new(
            &name,
            &path_label(&path),
            crate::explorer_icons::named("folder-symbolic"),
            Some(&file),
            actions,
            true,
        );
        // Missing pinned folders remain removable; following a stale bookmark reports a normal navigation error.
        grid.append(&card.row);
    }
    body.append(&grid);
}

impl Card {
    pub(super) fn new(
        title: &str,
        description: &str,
        image: gtk::Image,
        target: Option<&gio::File>,
        actions: &Surface,
        show_pin: bool,
    ) -> Self {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        let home = actions.page == Page::Home;
        actions.track(&row);
        row.set_height_request(if home { 56 } else { 64 });
        if home {
            row.add_css_class("files-home-shortcut");
        }
        row.add_css_class("files-dashboard-card");
        let primary = gtk::Button::new();
        primary.add_css_class("flat");
        primary.add_css_class("files-dashboard-open");
        primary.set_hexpand(true);
        primary.update_property(&[
            gtk::accessible::Property::Label(title),
            gtk::accessible::Property::Description(description),
        ]);
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        image.set_pixel_size(if home { 42 } else { 28 });
        image.add_css_class("files-dashboard-icon");
        inner.append(&image);
        let detail = gtk::Box::new(gtk::Orientation::Vertical, 3);
        detail.set_hexpand(true);
        detail.set_valign(gtk::Align::Center);
        let name = label(title);
        name.add_css_class("files-dashboard-name");
        name.set_max_width_chars(if home { 13 } else { 23 });
        detail.append(&name);
        let subtitle = label(description);
        subtitle.add_css_class("files-dashboard-secondary");
        subtitle.set_max_width_chars(if home { 13 } else { 22 });
        let location = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        location.append(&subtitle);
        detail.append(&location);
        inner.append(&detail);
        primary.set_child(Some(&inner));
        row.append(&primary);
        if let Some(file) = target {
            let open = file.clone();
            let tab = actions.tab.clone();
            primary.connect_clicked(move |_| {
                if let Some(tab) = tab.upgrade() {
                    tab.open_directory(open.clone());
                }
            });
            primary.set_tooltip_text(Some(&file.parse_name()));
            let pinned = file.path().is_some_and(|p| {
                actions
                    .browser
                    .upgrade()
                    .is_some_and(|b| b.is_bookmarked(&p))
            });
            if home && show_pin && pinned {
                let badge = gtk::Image::from_icon_name("starred-symbolic");
                badge.set_pixel_size(12);
                badge.set_tooltip_text(Some(tr("Избранное")));
                location.append(&badge);
                primary.update_property(&[gtk::accessible::Property::Description(&format!(
                    "{description} · {}",
                    tr("Избранное")
                ))]);
            }
            if show_pin && !home {
                let action_label = format!(
                    "{}: {title}",
                    tr(if pinned {
                        "Открепить папку"
                    } else {
                        "Закрепить папку слева"
                    })
                );
                let pin = gtk::ToggleButton::new();
                pin.set_icon_name(if pinned {
                    "starred-symbolic"
                } else {
                    "non-starred-symbolic"
                });
                pin.set_active(pinned);
                pin.set_valign(gtk::Align::Center);
                pin.set_tooltip_text(Some(&action_label));
                pin.update_property(&[gtk::accessible::Property::Label(&action_label)]);
                pin.add_css_class("flat");
                pin.add_css_class("files-dashboard-pin");
                let tab = actions.tab.clone();
                let file = file.clone();
                pin.connect_clicked(move |pin| {
                    // The bookmark store, not the optimistic button state, is authoritative on errors.
                    pin.set_active(pinned);
                    if let Some(tab) = tab.upgrade() {
                        tab.toggle_bookmark(file.clone());
                    }
                });
                row.append(&pin);
            }
            context(&row, title, file, actions, pinned);
        } else {
            primary.set_sensitive(false);
        }
        Self {
            row,
            detail,
            primary,
            subtitle,
        }
    }

    fn check_folder(&self, file: gio::File) {
        let primary = self.primary.downgrade();
        let subtitle = self.subtitle.downgrade();
        let row = self.row.downgrade();
        glib::spawn_future_local(async move {
            crate::user_folders::when_ready().await;
            let found = file
                .query_info_future(
                    "standard::type",
                    gio::FileQueryInfoFlags::NONE,
                    glib::Priority::DEFAULT_IDLE,
                )
                .await
                .is_ok_and(|info| info.file_type() == gio::FileType::Directory);
            if !found
                && let (Some(button), Some(text), Some(row)) =
                    (primary.upgrade(), subtitle.upgrade(), row.upgrade())
            {
                let message = tr("Папка недоступна");
                text.set_text(message);
                text.set_tooltip_text(Some(message));
                button.update_property(&[gtk::accessible::Property::Description(message)]);
                row.set_sensitive(false);
            }
        });
    }
}

fn context(row: &gtk::Box, title: &str, target: &gio::File, actions: &Surface, pinned: bool) {
    let toggle = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .valign(gtk::Align::Center)
        .build();
    toggle.add_css_class("flat");
    toggle.add_css_class("files-shortcut-menu");
    let caption = format!("{}: {title}", tr("Действия"));
    toggle.set_tooltip_text(Some(&caption));
    toggle.update_property(&[gtk::accessible::Property::Label(&caption)]);
    let popup = gtk::Popover::new();
    popup.add_css_class("files-context-menu");
    let menu = gtk::Box::new(gtk::Orientation::Vertical, 1);
    menu.add_css_class("files-context-actions");
    for (id, name) in [
        (0, "Открыть"),
        (1, "Открыть в новой вкладке"),
        (2, "Копировать путь"),
        (
            3,
            if pinned {
                "Открепить папку"
            } else {
                "Закрепить папку слева"
            },
        ),
        (4, "Свойства"),
    ] {
        if id == 3 && target.path().is_none() {
            continue;
        }
        let button = gtk::Button::with_label(tr(name));
        button.add_css_class("flat");
        if let Some(label) = button.child().and_downcast::<gtk::Label>() {
            label.set_xalign(0.0);
        }
        let file = target.clone();
        let actions = actions.clone();
        let pop = popup.downgrade();
        let title = title.to_owned();
        button.connect_clicked(move |button| {
            let parent = button.root().and_downcast::<gtk::Window>();
            let clipboard = button.clipboard();
            if let Some(pop) = pop.upgrade() {
                pop.popdown();
            }
            match id {
                0 => {
                    if let Some(tab) = actions.tab.upgrade() {
                        tab.open_directory(file.clone());
                    }
                }
                1 => {
                    if let Some(browser) = actions.browser.upgrade() {
                        browser
                            .add_tab(file.clone())
                            .command(crate::tab::Command::Refresh);
                    }
                }
                2 => clipboard.set_text(&file.parse_name()),
                3 => {
                    if let Some(tab) = actions.tab.upgrade() {
                        tab.toggle_bookmark(file.clone());
                    }
                }
                _ => {
                    if let Some(parent) = parent {
                        crate::properties::show(&parent, &file, &title, &file.parse_name());
                    }
                }
            }
        });
        menu.append(&button);
    }
    popup.set_child(Some(&menu));
    toggle.set_popover(Some(&popup));
    let right = gtk::GestureClick::new();
    right.set_button(gdk::BUTTON_SECONDARY);
    let menu_button = toggle.downgrade();
    right.connect_pressed(move |gesture, _, _, _| {
        if let Some(toggle) = menu_button.upgrade() {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            toggle.popup();
        }
    });
    row.add_controller(right);
    let keys = gtk::EventControllerKey::new();
    let anchor = toggle.downgrade();
    keys.connect_key_pressed(move |_, key, _, mods| {
        if (key == gdk::Key::Menu
            || key == gdk::Key::F10 && mods.contains(gdk::ModifierType::SHIFT_MASK))
            && let Some(anchor) = anchor.upgrade()
        {
            anchor.popup();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    row.add_controller(keys);
    row.append(&toggle);
}
