use super::*;

impl Tab {
    pub(in crate::tab) fn run_item_action(
        self: &Rc<Self>,
        position: Option<u32>,
        item: ItemAction,
    ) {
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
            ItemAction::Wallpaper => {
                let Some(path) = position
                    .and_then(|p| self.entry_target(p))
                    .and_then(|(f, _)| f.path())
                else {
                    return;
                };
                let Some(path) = path.to_str().map(str::to_owned) else {
                    self.show_error(
                        tr("Не удалось открыть обои"),
                        &tr("Путь не представим в UTF-8"),
                    );
                    return;
                };
                let monitor = self
                    .parent_window()
                    .and_then(|w| w.surface())
                    .and_then(|s| s.display().monitor_at_surface(&s))
                    .and_then(|m| m.connector())
                    .unwrap_or_default();
                let weak = Rc::downgrade(self);
                glib::spawn_future_local(async move {
                    let result = async {
                        let bus = gio::bus_get_future(gio::BusType::Session).await?;
                        bus.call_future(
                            Some("org.mosaic.Shell1"),
                            "/org/mosaic/Shell1",
                            "org.mosaic.Shell1",
                            "PreviewWallpaper",
                            Some(&(monitor.as_str(), path.as_str()).to_variant()),
                            None,
                            gio::DBusCallFlags::NO_AUTO_START,
                            3500,
                        )
                        .await
                    }
                    .await;
                    if let Err(e) = result
                        && let Some(tab) = weak.upgrade()
                    {
                        tab.file_error(
                            "wallpaper_preview_failed",
                            tr("Не удалось открыть обои"),
                            &e,
                        );
                    }
                });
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

    pub(in crate::tab) fn entry_target(&self, position: u32) -> Option<(gio::File, bool)> {
        let item = self
            .selection
            .item(position)?
            .downcast::<glib::BoxedAnyObject>()
            .ok()?;
        let entry = item.borrow::<FileEntry>();
        Some((entry.file.clone(), entry.is_directory))
    }
}
