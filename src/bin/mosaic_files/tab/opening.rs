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

    fn choose_file_application(self: &Rc<Self>, file: gio::File, no_handler: &glib::Error) {
        let Some(parent) = self.parent_window() else {
            return;
        };
        let local = file.is_native();
        let mut apps: Vec<_> = gio::AppInfo::all()
            .into_iter()
            .filter(|app| {
                app.should_show()
                    && app.id().as_deref() != Some("org.mosaic.Files.desktop")
                    && (local || app.supports_uris())
            })
            .collect();
        apps.sort_by_cached_key(|app| app.display_name().to_lowercase());
        if apps.is_empty() {
            self.file_error(
                "open_file_failed",
                tr("Не удалось открыть файл"),
                no_handler,
            );
            return;
        }

        let dialog = gtk::Window::builder()
            .title(tr("Выбрать приложение"))
            .default_width(420)
            .transient_for(&parent)
            .modal(true)
            .destroy_with_parent(true)
            .build();
        dialog.set_application(parent.application().as_ref());
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.set_margin_top(16);
        body.set_margin_bottom(16);
        body.set_margin_start(16);
        body.set_margin_end(16);
        let name = gtk::Label::new(Some(&file.parse_name()));
        name.set_xalign(0.0);
        name.set_ellipsize(pango::EllipsizeMode::Middle);
        body.append(&name);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some(tr("Найти приложение")));
        body.append(&search);
        let list = gtk::ListBox::builder()
            .activate_on_single_click(false)
            .build();
        let mut rows = Vec::new();
        for app in &apps {
            let name = app.display_name();
            let label = gtk::Label::builder()
                .label(name.as_str())
                .xalign(0.0)
                .margin_top(6)
                .margin_bottom(6)
                .margin_start(8)
                .margin_end(8)
                .build();
            let row = gtk::ListBoxRow::builder().child(&label).build();
            list.append(&row);
            rows.push((name.to_lowercase(), row));
        }
        let scroll = gtk::ScrolledWindow::builder()
            .min_content_height(220)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        body.append(&scroll);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        buttons.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label(tr("Отмена"));
        let open = gtk::Button::with_label(tr("Открыть"));
        open.add_css_class("suggested-action");
        open.set_sensitive(false);
        let weak_open = open.downgrade();
        list.connect_row_selected(move |_, row| {
            if let Some(open) = weak_open.upgrade() {
                open.set_sensitive(row.is_some());
            }
        });
        buttons.append(&cancel);
        buttons.append(&open);
        body.append(&buttons);
        dialog.set_child(Some(&body));
        dialog.set_default_widget(Some(&open));
        let weak_dialog = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(dialog) = weak_dialog.upgrade() {
                dialog.close();
            }
        });
        let keys = gtk::EventControllerKey::new();
        let weak_dialog = dialog.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape
                && let Some(dialog) = weak_dialog.upgrade()
            {
                dialog.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        dialog.add_controller(keys);
        let weak_dialog = dialog.downgrade();
        let tab = Rc::downgrade(self);
        let weak_list = list.downgrade();
        open.connect_clicked(move |_| {
            let (Some(dialog), Some(list)) = (weak_dialog.upgrade(), weak_list.upgrade()) else {
                return;
            };
            if let Some(row) = list.selected_row()
                && let Some(app) = apps.get(row.index() as usize)
            {
                let context = gtk::prelude::WidgetExt::display(&dialog).app_launch_context();
                let result = app.launch(std::slice::from_ref(&file), Some(&context));
                dialog.close();
                if let Err(error) = result
                    && let Some(tab) = tab.upgrade()
                {
                    tab.file_error("open_file_failed", tr("Не удалось открыть файл"), &error);
                }
            }
        });
        let weak_open = open.downgrade();
        list.connect_row_activated(move |list, row| {
            list.select_row(Some(row));
            if let Some(open) = weak_open.upgrade() {
                open.emit_clicked();
            }
        });
        let weak_list = list.downgrade();
        search.connect_changed(move |entry| {
            if let Some(list) = weak_list.upgrade() {
                let query = entry.text();
                let query = query.trim().to_lowercase();
                let mut visible = 0;
                let mut last_match = None;
                for (name, row) in &rows {
                    let matches = name.contains(&query);
                    row.set_visible(matches);
                    if matches {
                        visible += 1;
                        last_match = Some(row);
                    }
                }
                list.select_row(last_match.filter(|_| visible == 1));
            }
        });
        let weak_open = open.downgrade();
        search.connect_activate(move |_| {
            if let Some(open) = weak_open.upgrade().filter(WidgetExt::is_sensitive) {
                open.emit_clicked();
            }
        });
        dialog.present();
        search.grab_focus();
    }
}
