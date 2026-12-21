use super::{mutations::NamePrompt, *};

#[derive(Clone, Copy)]
pub(super) enum ItemAction {
    Open,
    OpenTab,
    OpenWindow,
    Terminal,
    Pack,
    Unpack,
    OpenAsAdministrator,
    ToggleBookmark,
    CopyPath,
    Properties,
    Create(CreateKind),
    Command(Command),
}

impl ItemAction {
    fn hidden_when_disabled(self) -> bool {
        matches!(
            self,
            Self::OpenTab
                | Self::OpenWindow
                | Self::Terminal
                | Self::OpenAsAdministrator
                | Self::ToggleBookmark
                | Self::Pack
                | Self::Unpack
        )
    }

    fn menu_icon(self) -> &'static str {
        match self {
            Self::Open => "document-open-symbolic",
            Self::OpenTab => "tab-new-symbolic",
            Self::OpenWindow => "window-new-symbolic",
            Self::Terminal => "utilities-terminal-symbolic",
            Self::Pack => "package-x-generic-symbolic",
            Self::Unpack => "folder-download-symbolic",
            Self::OpenAsAdministrator => "changes-prevent-symbolic",
            Self::ToggleBookmark => "bookmark-new-symbolic",
            Self::CopyPath | Self::Command(Command::Clip(Kind::Copy)) => "edit-copy-symbolic",
            Self::Command(Command::Clip(Kind::Move)) => "edit-cut-symbolic",
            Self::Properties => "document-properties-symbolic",
            Self::Create(CreateKind::File) => "document-new-symbolic",
            Self::Create(CreateKind::Folder) => "folder-new-symbolic",
            Self::Command(Command::Rename) => "document-edit-symbolic",
            Self::Command(Command::Trash) => "user-trash-symbolic",
            Self::Command(_) => "view-refresh-symbolic",
        }
    }

    fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::Command(Command::Clip(Kind::Copy)) => Some("Ctrl+C"),
            Self::Command(Command::Clip(Kind::Move)) => Some("Ctrl+X"),
            Self::Command(Command::Rename) => Some("F2"),
            Self::Command(Command::Refresh) => Some("F5"),
            Self::Open => Some("Enter"),
            Self::CopyPath => Some("Ctrl+Shift+C"),
            Self::Properties => Some("Alt+Enter"),
            _ => None,
        }
    }
}

impl Tab {
    pub(super) fn show_context_menu(
        self: &Rc<Self>,
        position: Option<u32>,
        anchor: &gtk::Widget,
        x: f64,
        y: f64,
    ) {
        if self.loading()
            || self.mutating.get()
            || position.is_some_and(|position| position >= self.selection.n_items())
        {
            return;
        }
        let point = gtk::graphene::Point::new(x as f32, y as f32);
        let Some(point) = anchor.compute_point(&self.page, &point) else {
            return;
        };
        self.close_context_menu();
        if let Some(position) = position
            && !self.selection.is_selected(position)
            && self.selection.selection().size() <= 1
        {
            self.selection.select_item(position, true);
        }
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 1);
        menu.add_css_class("files-context-actions");
        let directory = self.directory();
        let item = position.and_then(|position| self.entry_target(position));
        let local_folder = item
            .as_ref()
            .filter(|(_, directory)| *directory)
            .and_then(|(file, _)| file.path());
        let local_directory = directory.path();
        let archive = item
            .as_ref()
            .filter(|(_, folder)| !folder)
            .and_then(|(file, _)| file.path())
            .is_some_and(|path| archives::is_zip(&path));
        let single_archive = archive && self.selection.selection().size() == 1;
        let pinned = local_folder
            .as_deref()
            .or(local_directory.as_deref())
            .is_some_and(|path| {
                self.browser
                    .upgrade()
                    .is_some_and(|browser| browser.is_bookmarked(path))
            });
        let bookmark = if pinned {
            "Открепить папку"
        } else {
            "Закрепить папку слева"
        };
        let create = [
            (
                "Новый файл…",
                ItemAction::Create(CreateKind::File),
                self.create.is_sensitive(),
            ),
            (
                "Новая папка…",
                ItemAction::Create(CreateKind::Folder),
                self.create.is_sensitive(),
            ),
        ];
        let refresh = (
            "Обновить",
            ItemAction::Command(Command::Refresh),
            self.refresh.is_sensitive(),
        );
        let terminal = (
            "Открыть терминал в папке",
            ItemAction::Terminal,
            if position.is_some() {
                local_folder.is_some()
            } else {
                self.loaded.get() && local_directory.is_some()
            },
        );
        let single = self.selection.selection().size() == 1;
        let folder = single && item.as_ref().is_some_and(|(_, directory)| *directory);
        let item_sections: &[&[(&str, ItemAction, bool)]] = &[
            &[
                (
                    "Вырезать",
                    ItemAction::Command(Command::Clip(Kind::Move)),
                    self.cut.is_sensitive(),
                ),
                (
                    "Копировать",
                    ItemAction::Command(Command::Clip(Kind::Copy)),
                    self.copy.is_sensitive(),
                ),
                (
                    "Переименовать",
                    ItemAction::Command(Command::Rename),
                    self.rename.is_sensitive(),
                ),
                (
                    "В корзину",
                    ItemAction::Command(Command::Trash),
                    self.trash.is_sensitive(),
                ),
            ],
            &[
                (
                    if archive {
                        "Открыть архив"
                    } else {
                        "Открыть"
                    },
                    ItemAction::Open,
                    single,
                ),
                ("Открыть в новой вкладке", ItemAction::OpenTab, folder),
                ("Открыть в новом окне", ItemAction::OpenWindow, folder),
            ],
            &[("Копировать путь", ItemAction::CopyPath, true)],
            &[("Свойства", ItemAction::Properties, single)],
            &[
                (
                    bookmark,
                    ItemAction::ToggleBookmark,
                    local_folder.is_some() && self.selection.selection().size() == 1,
                ),
                ("Запаковать…", ItemAction::Pack, local_directory.is_some()),
                ("Распаковать…", ItemAction::Unpack, single_archive),
                (
                    "Открыть с правами администратора…",
                    ItemAction::OpenAsAdministrator,
                    single && item.as_ref().is_some_and(|(file, _)| file.path().is_some()),
                ),
                refresh,
            ],
            &[(terminal.0, terminal.1, terminal.2 && single)],
        ];
        let background_sections: &[&[(&str, ItemAction, bool)]] = &[
            &create,
            &[
                (
                    bookmark,
                    ItemAction::ToggleBookmark,
                    local_directory.is_some() && self.loaded.get(),
                ),
                refresh,
                terminal,
                (
                    "Открыть эту папку с правами администратора…",
                    ItemAction::OpenAsAdministrator,
                    local_directory.is_some(),
                ),
            ],
        ];
        let sections = if position.is_some() {
            item_sections
        } else {
            background_sections
        };
        for (index, entries) in sections.iter().enumerate() {
            if !entries
                .iter()
                .any(|(_, item, enabled)| *enabled || !item.hidden_when_disabled())
            {
                continue;
            }
            if index != 0 {
                menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            }
            let quick = position.is_some() && index == 0;
            let strip = quick.then(|| {
                let strip = gtk::Box::new(gtk::Orientation::Horizontal, 2);
                strip.add_css_class("files-quick");
                strip.set_homogeneous(true);
                menu.append(&strip);
                strip
            });
            for &(label, item, enabled) in *entries {
                if !enabled && item.hidden_when_disabled() {
                    continue;
                }
                let label = tr(label);
                let action = gtk::Button::new();
                action.update_property(&[gtk::accessible::Property::Label(label)]);
                let row = if quick {
                    gtk::Box::new(gtk::Orientation::Vertical, 5)
                } else {
                    gtk::Box::new(gtk::Orientation::Horizontal, 9)
                };
                let icon = gtk::Image::from_icon_name(item.menu_icon());
                icon.set_pixel_size(16);
                row.append(&icon);
                let caption = gtk::Label::new(Some(label));
                caption.set_xalign(if quick { 0.5 } else { 0.0 });
                if quick {
                    caption.set_ellipsize(pango::EllipsizeMode::End);
                    caption.set_max_width_chars(14);
                    if let Some(keys) = item.shortcut() {
                        action.set_tooltip_text(Some(&format!("{label} ({keys})")));
                    } else {
                        action.set_tooltip_text(Some(label));
                    }
                }
                caption.set_hexpand(true);
                row.append(&caption);
                if !quick && let Some(keys) = item.shortcut() {
                    let hint = gtk::Label::new(Some(keys));
                    hint.add_css_class("files-context-shortcut");
                    row.append(&hint);
                }
                action.set_child(Some(&row));
                action.add_css_class("flat");
                action.set_sensitive(enabled);
                let tab = Rc::downgrade(self);
                action.connect_clicked(move |_| {
                    if let Some(tab) = tab.upgrade() {
                        tab.close_context_menu();
                        tab.run_item_action(position, item);
                    }
                });
                strip.as_ref().unwrap_or(&menu).append(&action);
            }
        }
        let popup = gtk::Popover::new();
        popup.add_css_class("files-context-menu");
        popup.set_has_arrow(false);
        popup.set_autohide(true);
        popup.set_position(gtk::PositionType::Bottom);
        let mut y = point.y() as i32;
        if position.is_some() {
            let window_height = self
                .parent_window()
                .map_or(self.page.height(), |window| window.height());
            let usable_height = (window_height - 24).max(96);
            let scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vscrollbar_policy(gtk::PolicyType::Automatic)
                .max_content_height(usable_height)
                .propagate_natural_height(true)
                .propagate_natural_width(true)
                .child(&menu)
                .build();
            popup.set_child(Some(&scroll));
            popup.set_parent(&self.page);
            // Shift tall menus up before mapping so the bottom actions fit the window.
            let natural = menu
                .measure(gtk::Orientation::Vertical, -1)
                .1
                .min(usable_height);
            y = y.min(self.page.height() - natural - 16);
        } else {
            popup.set_child(Some(&menu));
            popup.set_parent(&self.page);
        }
        popup.set_pointing_to(Some(&gdk::Rectangle::new(point.x() as i32, y, 1, 1)));
        let tab = Rc::downgrade(self);
        popup.connect_closed(move |popup| {
            if let Some(tab) = tab.upgrade() {
                let mut current = tab.context_menu.borrow_mut();
                if current.as_ref() == Some(popup) {
                    current.take();
                }
            }
            unparent_popup(popup);
        });
        *self.context_menu.borrow_mut() = Some(popup.clone());
        popup.popup();
    }

    pub(super) fn close_context_menu(&self) {
        let popup = self.context_menu.borrow_mut().take();
        if let Some(popup) = popup {
            popup.popdown();
            unparent_popup(&popup);
        }
    }

    pub(super) fn run_item_action(self: &Rc<Self>, position: Option<u32>, item: ItemAction) {
        match item {
            ItemAction::Command(command) => self.command(command),
            ItemAction::Create(kind) => {
                self.prompt_name(NamePrompt::Create(kind), self.directory());
            }
            ItemAction::Open => {
                if let Some(position) = position {
                    self.open_at(position);
                }
            }
            ItemAction::OpenWindow => {
                if let Some((file, true)) =
                    position.and_then(|position| self.entry_target(position))
                    && let Some(app) = self.parent_window().and_then(|window| window.application())
                {
                    let (browser, window) = Browser::new(&app);
                    browser.add_tab(file).command(Command::Refresh);
                    window.present();
                }
            }
            ItemAction::OpenTab => {
                if let Some((file, true)) =
                    position.and_then(|position| self.entry_target(position))
                    && let Some(browser) = self.browser.upgrade()
                {
                    browser.add_tab(self.directory()).open_directory(file);
                }
            }
            ItemAction::Terminal => {
                let directory = match position {
                    Some(position) => self
                        .entry_target(position)
                        .filter(|(_, folder)| *folder)
                        .and_then(|(file, _)| file.path()),
                    None => self.directory().path(),
                };
                if let Some(directory) = directory
                    && let Err(error) = open_terminal(&directory)
                {
                    self.file_error(
                        "terminal_launch_failed",
                        tr("Не удалось открыть терминал"),
                        &error,
                    );
                }
            }
            ItemAction::Pack => {
                if let Some(parent) = self.parent_window()
                    && let Some(directory) = self.directory().path()
                    && let Some(sources) = self
                        .selected_files()
                        .iter()
                        .map(gio::File::path)
                        .collect::<Option<Vec<_>>>()
                    && !sources.is_empty()
                {
                    archives::create(&parent, &directory, sources, self.archive_refresh());
                }
            }
            ItemAction::Unpack => {
                if let Some((file, false)) =
                    position.and_then(|position| self.entry_target(position))
                {
                    self.open_file_with_unpack(file, true);
                }
            }
            ItemAction::OpenAsAdministrator => {
                let file = match position {
                    Some(position) => self.entry_target(position).map(|(file, _)| file),
                    None => Some(self.directory()),
                };
                if let Some(file) = file {
                    self.open_as_administrator(file);
                }
            }
            ItemAction::ToggleBookmark => {
                let file = match position {
                    Some(position) => self
                        .entry_target(position)
                        .filter(|(_, folder)| *folder)
                        .map(|(file, _)| file),
                    None => Some(self.directory()),
                };
                if let Some(file) = file {
                    self.toggle_bookmark(file);
                }
            }
            ItemAction::CopyPath | ItemAction::Properties => {
                let Some(position) = position else {
                    return;
                };
                let Some(row) = self
                    .selection
                    .item(position)
                    .and_downcast::<glib::BoxedAnyObject>()
                else {
                    return;
                };
                let entry = row.borrow::<FileEntry>();
                let path = entry.file.parse_name();
                if matches!(item, ItemAction::CopyPath) {
                    let paths = self
                        .selected_files()
                        .iter()
                        .map(|file| file.parse_name().to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    self.page.clipboard().set_text(&paths);
                } else if let Some(parent) = self.parent_window() {
                    let mut details = format!(
                        "{}: {path}\n{}: {}",
                        tr("Путь"),
                        tr("Тип"),
                        entry.type_label
                    );
                    if let Some(size) = entry.size {
                        details.push_str(&format!(
                            "\n{}: {}",
                            tr("Размер"),
                            glib::format_size(size)
                        ));
                    }
                    if let Some(date) = entry
                        .modified
                        .as_ref()
                        .and_then(|date| date.format("%d.%m.%Y %H:%M").ok())
                    {
                        details.push_str(&format!("\n{}: {date}", tr("Изменён")));
                    }
                    properties::show(&parent, &entry.file, &entry.name, &details);
                }
            }
        }
    }

    pub(super) fn entry_target(&self, position: u32) -> Option<(gio::File, bool)> {
        let item = self
            .selection
            .item(position)?
            .downcast::<glib::BoxedAnyObject>()
            .ok()?;
        let entry = item.borrow::<FileEntry>();
        Some((entry.file.clone(), entry.is_directory))
    }

    pub fn toggle_bookmark(&self, file: gio::File) {
        if let (Some(path), Some(browser)) = (file.path(), self.browser.upgrade())
            && let Err(error) = browser.change_bookmark(&path, false)
        {
            self.bookmark_error(&error);
        }
    }

    pub fn bookmark_error(&self, error: &str) {
        mosaic_shell_tools::diagnostics::event("files", "bookmark_save_failed", -1);
        self.show_error(tr("Не удалось изменить закрепления"), &error);
    }
}
