#[path = "opening/app_chooser.rs"]
mod app_chooser;

use super::*;

impl Tab {
    pub(super) fn open_at(self: &Rc<Self>, position: u32) {
        if !self.loading()
            && let Some(entry) = self
                .selection
                .item(position)
                .and_downcast::<glib::BoxedAnyObject>()
        {
            let entry = entry.borrow::<FileEntry>();
            if entry.is_directory {
                self.open_directory(entry.file.clone());
            } else {
                self.open_file(entry.file.clone());
            }
        }
    }

    fn run_windows_file(self: &Rc<Self>, path: PathBuf) {
        let tab = Rc::downgrade(self);
        let parent = self
            .parent_window()
            .map(|window| window.downgrade())
            .unwrap_or_default();
        glib::spawn_future_local(async move {
            if let Err(error) = windows_launch::launch(&path, parent).await
                && let Some(tab) = tab.upgrade()
            {
                tab.file_error(
                    "windows_launch_failed",
                    tr("Не удалось запустить Windows-приложение"),
                    &error,
                );
            }
        });
    }

    pub(super) fn open_as_administrator(self: &Rc<Self>, file: gio::File) {
        let Some(parent) = self.parent_window() else {
            return;
        };
        let Some(file) = (if file.has_uri_scheme("admin") {
            Some(file)
        } else {
            admin::target(&file)
        }) else {
            self.show_error(
                tr("Административный доступ недоступен"),
                &tr("Выберите локальный файл или папку."),
            );
            return;
        };
        let tab = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = admin::open(file.clone(), &parent).await;
            let Some(tab) = tab.upgrade() else { return };
            match result {
                Ok(true) => tab.open_directory(file),
                Ok(false) => {}
                Err(error) if error.matches(gio::IOErrorEnum::Cancelled) => {}
                Err(error) => tab.file_error(
                    "admin_open_failed",
                    tr("Не удалось открыть с правами администратора"),
                    &error,
                ),
            }
        });
    }

    pub(super) fn offer_admin(self: &Rc<Self>, file: gio::File) {
        let Some(parent) = self.parent_window() else {
            return;
        };
        let dialog = gtk::AlertDialog::builder()
            .message(tr("Нет доступа"))
            .detail(file.parse_name())
            .buttons([tr("Отмена"), tr("Открыть с правами администратора")])
            .cancel_button(0)
            .default_button(0)
            .modal(true)
            .build();
        let tab = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if dialog.choose_future(Some(&parent)).await == Ok(1)
                && let Some(tab) = tab.upgrade()
            {
                tab.open_as_administrator(file);
            }
        });
    }

    pub(super) fn open_file(self: &Rc<Self>, file: gio::File) {
        if let Some(path) = windows_launch::executable(&file) {
            self.run_windows_file(path);
        } else {
            self.open_file_with_unpack(file, false);
        }
    }

    pub(super) fn archive_refresh(self: &Rc<Self>) -> impl Fn(&Path) + Clone + 'static {
        let browser = self.browser.clone();
        move |written| {
            if let Some(browser) = browser.upgrade() {
                browser.folder_sizes.invalidate([written.to_path_buf()]);
                if let Some(directory) = written.parent() {
                    for tab in browser.clipboard.tabs() {
                        if !tab.loading() && tab.directory().path().as_deref() == Some(directory) {
                            tab.command(Command::Refresh);
                        }
                    }
                }
                browser.refresh_folder_sizes();
            }
        }
    }

    pub(super) fn open_file_with_unpack(self: &Rc<Self>, file: gio::File, unpack: bool) {
        if file.has_uri_scheme("admin") {
            self.open_as_administrator(file);
            return;
        }
        let tab = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if file.path().is_some() {
                let info = file
                    .query_info_future(
                        "access::can-read",
                        gio::FileQueryInfoFlags::NONE,
                        glib::Priority::DEFAULT,
                    )
                    .await;
                let denied = match info {
                    Ok(info) => {
                        info.has_attribute("access::can-read") && !info.boolean("access::can-read")
                    }
                    Err(error) => error.matches(gio::IOErrorEnum::PermissionDenied),
                };
                if denied {
                    if let Some(tab) = tab.upgrade() {
                        tab.offer_admin(file);
                    }
                    return;
                }
            }
            if let Some(path) = file.path().filter(|path| archives::is_zip(path))
                && let Some(tab) = tab.upgrade()
                && let Some(parent) = tab.parent_window()
            {
                let refresh = tab.archive_refresh();
                if unpack {
                    archives::unpack_to_folder(&parent, path, refresh);
                } else if let Some(browser) = tab.browser.upgrade() {
                    archives::show(&parent, path, browser.archive_copies.clone(), refresh);
                }
                return;
            }
            if let Some(photo) = photos::Photo::from_file(&file)
                && let Some(tab) = tab.upgrade()
                && let Some(parent) = tab.parent_window()
            {
                let gallery = (0..tab.selection.n_items())
                    .filter_map(|position| tab.entry_target(position))
                    .filter(|(_, directory)| !directory)
                    .filter_map(|(file, _)| photos::Photo::from_file(&file))
                    .collect();
                photos::show(&parent, gallery, photo);
                return;
            }
            let context = gdk::Display::default().map(|display| display.app_launch_context());
            let result =
                gio::AppInfo::launch_default_for_uri_future(&file.uri(), context.as_ref()).await;
            if let Err(error) = result
                && let Some(tab) = tab.upgrade()
            {
                if file.path().is_some() && error.matches(gio::IOErrorEnum::PermissionDenied) {
                    tab.offer_admin(file);
                } else if error.matches(gio::IOErrorEnum::NotSupported) {
                    tab.choose_file_application(file, &error);
                } else {
                    tab.file_error("open_file_failed", tr("Не удалось открыть файл"), &error);
                }
            }
        });
    }
}
