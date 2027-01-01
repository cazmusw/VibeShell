use super::*;

#[path = "selection_size.rs"]
mod selection_size;
use selection_size::SelectionSize;

use super::{menu::ItemAction, mutations::NamePrompt};

impl Tab {
    pub fn handle_file_key(self: &Rc<Self>, key: gdk::Key) -> glib::Propagation {
        let command = match key.to_lower() {
            gdk::Key::a => {
                self.selection.select_all();
                return glib::Propagation::Stop;
            }
            gdk::Key::x => Command::Clip(Kind::Move),
            gdk::Key::c => Command::Clip(Kind::Copy),
            gdk::Key::v => Command::Paste,
            _ => return glib::Propagation::Proceed,
        };
        self.command(command);
        glib::Propagation::Stop
    }

    pub fn command(self: &Rc<Self>, command: Command) {
        match command {
            Command::Back => self.navigate(Navigation::Back),
            Command::Forward => self.navigate(Navigation::Forward),
            Command::Refresh => self.navigate(Navigation::Reload),
            Command::Up if self.virtual_page().is_none() => {
                if let Some(parent) = self.directory().parent() {
                    self.open_directory(parent);
                }
            }
            Command::Location => self.address.begin(&self.directory()),
            Command::Search => {
                self.search.grab_focus();
            }
            Command::Hidden => {
                if let Some(browser) = self.browser.upgrade() {
                    let hidden = !self.hidden.get();
                    self.display_hidden(hidden);
                    browser.change_view(|p| p.hidden = hidden);
                }
            }
            Command::Properties | Command::CopyPath => {
                let selection = self.selection.selection();
                if selection.size() == 1
                    || (matches!(command, Command::CopyPath) && selection.size() > 0)
                {
                    let action = if matches!(command, Command::CopyPath) {
                        ItemAction::CopyPath
                    } else {
                        ItemAction::Properties
                    };
                    self.run_item_action(Some(selection.nth(0)), action);
                }
            }
            Command::NewFile if self.create.is_sensitive() => {
                self.prompt_name(NamePrompt::Create(CreateKind::File), self.directory())
            }
            Command::NewFolder if self.create.is_sensitive() => {
                self.prompt_name(NamePrompt::Create(CreateKind::Folder), self.directory())
            }
            Command::Rename if self.rename.is_sensitive() => {
                self.prompt_name(NamePrompt::Rename, self.directory())
            }
            Command::Trash if self.trash.is_sensitive() => self.confirm_trash(),
            Command::EmptyTrash if self.empty_trash.is_sensitive() => {
                if let Some(browser) = self.browser.upgrade() {
                    browser.confirm_empty_trash();
                }
            }
            Command::Clip(kind) if self.can_transfer(&self.directory()) => {
                let files = self.selected_files();
                if let Some(sources) = files
                    .iter()
                    .map(gio::File::path)
                    .collect::<Option<Vec<_>>>()
                    && !sources.is_empty()
                    && let Err(error) = file_clipboard::write(
                        &self.page.clipboard(),
                        Some(&Batch { sources, kind }),
                    )
                {
                    self.show_error(tr("Не удалось скопировать файлы в системный буфер"), &error);
                }
            }
            Command::Paste
                if self.can_transfer(&self.directory())
                    && file_clipboard::has_files(&self.page.clipboard()) =>
            {
                self.transfer_batch(None);
            }
            Command::Details => self.set_view_mode(ViewMode::Details),
            Command::Icons => self.set_view_mode(ViewMode::Medium),
            _ => {}
        }
    }

    fn can_transfer(&self, directory: &gio::File) -> bool {
        self.loaded.get()
            && !self.loading()
            && !self.mutating.get()
            && !self.clipboard.busy.get()
            && directory.path().is_some()
    }

    pub(crate) fn update_controls(&self) {
        let history = self.history.borrow();
        let can_navigate = !self.mutating.get();
        self.search.set_sensitive(can_navigate);
        self.back
            .set_sensitive(can_navigate && history.destination(&Navigation::Back).is_some());
        self.forward
            .set_sensitive(can_navigate && history.destination(&Navigation::Forward).is_some());
        let directory = gio::File::for_uri(history.current());
        self.up.set_sensitive(
            can_navigate && self.virtual_page().is_none() && directory.parent().is_some(),
        );
        self.refresh.set_sensitive(can_navigate);
        self.address.widget.set_sensitive(can_navigate);
        let trash_root = mosaic_files::trash::is_root(&directory);
        self.empty_trash.set_visible(trash_root);
        self.empty_trash.set_sensitive(
            trash_root
                && self.loaded.get()
                && !self.loading()
                && can_navigate
                && self.browser.upgrade().is_some_and(|browser| {
                    !browser.confirming_trash.get() && browser.trash.state() == TrashState::Full
                }),
        );
        let editable = self.virtual_page().is_none()
            && self.loaded.get()
            && !self.loading()
            && can_navigate
            && !directory.has_uri_scheme("trash");
        let selected = self.selection.selection().size();
        self.create.set_sensitive(editable);
        self.rename.set_sensitive(editable && selected == 1);
        let trash_ready = trash_root
            && self.loaded.get()
            && !self.loading()
            && can_navigate
            && self.browser.upgrade().is_some_and(|b| {
                !b.confirming_trash.get() && b.trash.state() != TrashState::Clearing
            });
        if trash_root {
            self.trash.add_css_class("files-trash-location");
        } else {
            self.trash.remove_css_class("files-trash-location");
        }
        crate::live_labels::update_trash_label(self.trash.upcast_ref());
        self.trash.set_sensitive(
            selected != 0 && (trash_ready || (editable && !directory.has_uri_scheme("admin"))),
        );
        let clipboard_ready = self.can_transfer(&directory);
        let local_selection = clipboard_ready && selected != 0;
        self.copy.set_sensitive(local_selection);
        self.cut.set_sensitive(local_selection);
        self.paste
            .set_sensitive(clipboard_ready && file_clipboard::has_files(&self.page.clipboard()));
    }

    pub(super) fn update_filter(&self) {
        let show_hidden = self.hidden.get();
        self.address.set_show_hidden(show_hidden);
        let query = glib::casefold(self.search.text().trim());
        self.filter.set_filter_func(move |row| {
            let item = row
                .downcast_ref::<glib::BoxedAnyObject>()
                .expect("file list rows use BoxedAnyObject")
                .borrow::<FileEntry>();
            (show_hidden || !item.is_hidden)
                && (query.is_empty() || item.filter_text().contains(query.as_str()))
        });
        self.update_status();
    }

    pub(super) fn update_status(&self) {
        let virtual_page = self.virtual_page();
        self.view_switches.set_visible(virtual_page.is_none());
        if let Some(page) = virtual_page {
            self.inspector.show_section(page, None);
            if self.content.child_by_name("dashboard").is_some() {
                self.content.set_visible_child_name("dashboard");
            }
            self.dashboard_status(page);
            return;
        }
        let loading = self.loading();
        let count = self.filtered.n_items();
        if count > 0 {
            self.content
                .set_visible_child_name(if self.view_mode.get() != ViewMode::Details {
                    "icons"
                } else {
                    "details"
                });
        } else {
            let text = if loading {
                tr("Чтение папки…")
            } else if !self.loaded.get() {
                tr("Выберите место или укажите путь")
            } else if !self.search.text().trim().is_empty() {
                tr("В этой папке совпадений нет")
            } else if self.rows.n_items() > 0 {
                tr("В папке только скрытые файлы")
            } else {
                tr("Папка пуста")
            };
            self.empty.set_text(text);
            self.content.set_visible_child_name("empty");
        }
        let positions = self.selection.selection();
        let selected = positions.size();
        let row = self.selected_row();
        let size = SelectionSize::from_selection(&self.selection, &positions).label();
        self.inspector.update(
            &self.directory(),
            count,
            selected,
            row.as_ref(),
            size.as_deref(),
        );
        let status = if loading {
            tr("Чтение папки…").to_owned()
        } else if self.mutating.get() {
            tr("Выполняется операция…").to_owned()
        } else {
            let mut summary = format!(
                "{}: {count}  ·  {}: {selected}",
                tr("Объектов"),
                tr("Выбрано объектов")
            );
            if let Some(size) = size {
                summary.push_str("  ·  ");
                summary.push_str(&size);
            }
            summary
        };
        let admin = self.directory().has_uri_scheme("admin");
        let status = if admin {
            self.status.add_css_class("files-admin-status");
            format!("{} · {status}", tr("Административный режим"))
        } else {
            self.status.remove_css_class("files-admin-status");
            status
        };
        self.status.set_text(&status);
        self.status.set_tooltip_text(Some(&status));
    }

    pub(super) fn dashboard_status(&self, page: crate::virtual_pages::Page) {
        let status = if self.loading() {
            tr("Чтение папки…").to_owned()
        } else if let Some(n) = self.inspector.section_count(page) {
            format!("{}: {n}", tr("Элементов"))
        } else {
            page.title().to_owned()
        };
        self.status.remove_css_class("files-admin-status");
        self.status.set_text(&status);
        self.status.set_tooltip_text(Some(&status));
    }

    pub(super) fn show_error(&self, message: &str, error: &impl std::fmt::Display) {
        self.notice.set_text(&format!("{message}\n{error}"));
        self.notice.set_visible(true);
    }

    pub(super) fn file_error(&self, event: &str, message: &str, error: &glib::Error) {
        let code = error
            .kind::<gio::IOErrorEnum>()
            .map_or(-1, IntoGlib::into_glib);
        mosaic_platform::diagnostics::event("files", event, code);
        self.show_error(message, error);
    }

    pub(super) fn selected_row(&self) -> Option<glib::BoxedAnyObject> {
        let positions = self.selection.selection();
        if positions.size() != 1 {
            return None;
        }
        self.selection.item(positions.nth(0)).and_downcast()
    }

    pub(super) fn selected(&self) -> Option<(gio::File, glib::GString)> {
        let selected = self.selected_row()?;
        let entry = selected.borrow::<FileEntry>();
        Some((entry.file.clone(), entry.name.clone()))
    }

    pub(super) fn selected_files(&self) -> Vec<gio::File> {
        let positions = self.selection.selection();
        let Some((rest, first)) = gtk::BitsetIter::init_first(&positions) else {
            return Vec::new();
        };
        std::iter::once(first)
            .chain(rest)
            .filter_map(|position| {
                self.selection
                    .item(position)
                    .and_downcast::<glib::BoxedAnyObject>()
            })
            .map(|entry| entry.borrow::<FileEntry>().file.clone())
            .collect()
    }

    pub(super) fn parent_window(&self) -> Option<gtk::Window> {
        self.page.root().and_downcast()
    }

    pub(super) fn select_and_reveal(self: &Rc<Self>, files: &[gio::File]) {
        if files.is_empty() {
            return;
        }
        let targets: HashSet<_> = files.iter().map(gio::File::uri).collect();
        if !self.hidden.get()
            && (0..self.rows.n_items()).any(|position| {
                self.rows
                    .item(position)
                    .and_downcast::<glib::BoxedAnyObject>()
                    .is_some_and(|row| {
                        let entry = row.borrow::<FileEntry>();
                        entry.is_hidden && targets.contains(&entry.file.uri())
                    })
            })
        {
            // Revealing a specific hidden file is not a user preference.
            self.display_hidden(true);
        }
        let desired = gtk::Bitset::new_empty();
        for position in 0..self.selection.n_items() {
            if self
                .entry_target(position)
                .is_some_and(|(file, _)| targets.contains(&file.uri()))
            {
                desired.add(position);
            }
        }
        if let Some(first) = replace_reveal_selection(&self.selection, &desired) {
            self.update_status();
            if let Some((file, _)) = self.entry_target(first) {
                let tab = Rc::downgrade(self);
                // Let the view lay out its new model before moving its scroll anchor.
                self.page.add_tick_callback(move |_, _| {
                    let tab = tab.clone();
                    let file = file.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(tab) = tab.upgrade()
                            && !tab.loading()
                            && tab.selection.is_selected(first)
                            && tab
                                .entry_target(first)
                                .is_some_and(|(entry, _)| entry.equal(&file))
                        {
                            if tab.view_mode.get() != ViewMode::Details {
                                tab.grid.grab_focus();
                                tab.grid.scroll_to(first, gtk::ListScrollFlags::FOCUS, None);
                            } else {
                                tab.list.grab_focus();
                                tab.list
                                    .scroll_to(first, None, gtk::ListScrollFlags::FOCUS, None);
                            }
                        }
                    });
                    glib::ControlFlow::Break
                });
            }
        }
    }
}

fn replace_reveal_selection(selection: &gtk::MultiSelection, desired: &gtk::Bitset) -> Option<u32> {
    if desired.is_empty() {
        return None;
    }
    // Clear previously selected rows and select all matching rows in one change.
    // The returned selection is a model snapshot; only mutate our private copy.
    let affected = selection.selection().copy();
    affected.union(desired);
    selection.set_selection(desired, &affected);
    Some(desired.minimum())
}

#[cfg(test)]
#[path = "controls_reveal_tests.rs"]
mod reveal_tests;
