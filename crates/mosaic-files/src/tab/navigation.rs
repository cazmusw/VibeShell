use super::*;

impl Tab {
    pub(crate) fn virtual_page(&self) -> Option<crate::virtual_pages::Page> {
        crate::virtual_pages::Page::from_uri(self.history.borrow().current())
    }

    pub(crate) fn open_home(self: &Rc<Self>) {
        self.open_directory(crate::virtual_pages::Page::Home.location());
    }

    pub(crate) fn open_computer(self: &Rc<Self>) {
        self.open_directory(crate::virtual_pages::Page::Computer.location());
    }

    pub(crate) fn open_dashboard_file(self: &Rc<Self>, file: gio::File) {
        self.open_file(file);
    }

    pub(crate) fn refresh_virtual_page(self: &Rc<Self>) {
        if let Some(page) = self.virtual_page() {
            if let Some(previous) = self.content.child_by_name("dashboard") {
                self.content.remove(&previous);
            }
            let actions = crate::virtual_pages::Actions {
                tab: Rc::downgrade(self),
                browser: self.browser.clone(),
            };
            let dashboard = crate::virtual_pages::build(page, actions);
            self.content.add_named(&dashboard, Some("dashboard"));
            self.content.set_visible_child_name("dashboard");
        }
    }

    pub fn finish_address(&self) {
        self.address.finish();
    }

    pub(super) fn sync_address(self: &Rc<Self>) {
        crate::browser::sync_place_selection(&self.pinned, &self.directory());
        let tab = Rc::downgrade(self);
        self.address.update(&self.directory(), move |target| {
            if let Some(tab) = tab.upgrade()
                && !target.equal(&tab.directory())
            {
                tab.open_directory(target.clone());
            }
        });
    }

    pub fn directory(&self) -> gio::File {
        gio::File::for_uri(self.history.borrow().current())
    }

    pub fn open_directory(self: &Rc<Self>, directory: gio::File) {
        self.navigate(Navigation::Open(directory.uri().into()));
    }

    pub fn open_request(self: &Rc<Self>, file: gio::File) {
        self.navigate_to(Navigation::Open(file.uri().into()), true, Vec::new());
    }

    pub fn reveal(self: &Rc<Self>, directory: gio::File, files: Vec<gio::File>) {
        self.navigate_to(Navigation::Open(directory.uri().into()), false, files);
    }

    pub(super) fn loading(&self) -> bool {
        self.request.borrow().is_some()
    }

    pub(super) fn navigate(self: &Rc<Self>, navigation: Navigation) {
        self.navigate_to(navigation, false, Vec::new());
    }

    pub(super) fn navigate_to(
        self: &Rc<Self>,
        navigation: Navigation,
        allow_file: bool,
        focus: Vec<gio::File>,
    ) {
        if self.mutating.get() {
            return;
        }
        let Some(uri) = self
            .history
            .borrow()
            .destination(&navigation)
            .map(str::to_owned)
        else {
            return;
        };
        self.close_context_menu();
        self.address.finish();
        if let Some(previous) = self.request.borrow_mut().take() {
            previous.abort();
        }
        if let Some(browser) = self.active_browser() {
            browser.folder_sizes.cancel();
        }
        if let Some(page) = crate::virtual_pages::Page::from_uri(&uri) {
            self.history.borrow_mut().commit(navigation);
            self.loaded.set(true);
            self.title.set_text(page.title());
            self.title.set_tooltip_text(Some(page.title()));
            self.notice.set_visible(false);
            self.search.set_text("");
            self.refresh_virtual_page();
            self.rows.remove_all();
            self.sync_address();
            self.update_controls();
            self.update_status();
            return;
        }
        let file = gio::File::for_uri(&uri);
        if file.has_uri_scheme("trash")
            && let Some(browser) = self.browser.upgrade()
        {
            browser.trash.start();
        }
        self.notice.set_visible(false);
        let tab = Rc::downgrade(self);
        let task = glib::spawn_future_local(async move {
            let result = filesystem::read_directory(&file).await;
            let Some(tab) = tab.upgrade() else { return };
            tab.request.borrow_mut().take();
            let force = tab.loaded.get() && matches!(navigation, Navigation::Reload);
            match result {
                Ok(entries) => {
                    let changed = tab.history.borrow().current() != uri;
                    tab.history.borrow_mut().commit(navigation);
                    tab.loaded.set(true);
                    if let Some(previous) = tab.content.child_by_name("dashboard") {
                        tab.content.remove(&previous);
                    }
                    tab.title.set_text(&display_location(&file));
                    tab.title.set_tooltip_text(Some(&file.parse_name()));
                    if changed {
                        tab.sync_address();
                    }
                    if changed || !focus.is_empty() {
                        tab.search.set_text("");
                    }
                    let rows: Vec<_> = entries.into_iter().map(glib::BoxedAnyObject::new).collect();
                    tab.rows.splice(0, tab.rows.n_items(), &rows);
                    tab.select_and_reveal(&focus);
                }
                Err(error) if allow_file && error.matches(gio::IOErrorEnum::NotDirectory) => {
                    if let Some(parent) = file.parent() {
                        tab.reveal(parent, vec![file.clone()]);
                    }
                    tab.open_file(file);
                }
                Err(error)
                    if file.path().is_some()
                        && error.matches(gio::IOErrorEnum::PermissionDenied) =>
                {
                    tab.offer_admin(file);
                }
                Err(error) => tab.file_error(
                    "open_directory_failed",
                    tr("Не удалось открыть папку"),
                    &error,
                ),
            }
            tab.update_controls();
            tab.update_status();
            tab.request_folder_sizes(force);
        });
        *self.request.borrow_mut() = Some(task);
        self.update_controls();
        self.update_status();
    }

    pub(super) fn active_browser(self: &Rc<Self>) -> Option<Rc<Browser>> {
        self.browser.upgrade().filter(|browser| {
            browser
                .current_tab()
                .is_some_and(|current| Rc::ptr_eq(&current, self))
        })
    }

    pub fn schedule_folder_sizes(self: &Rc<Self>) {
        self.request_folder_sizes(false);
    }

    fn request_folder_sizes(self: &Rc<Self>, force: bool) {
        let Some(browser) = self.active_browser() else {
            return;
        };
        if self.virtual_page().is_some()
            || !self.loaded.get()
            || self.loading()
            || self.mutating.get()
        {
            browser.folder_sizes.cancel();
            return;
        }
        let mut folders = Vec::new();
        let mut sizes = HashMap::new();
        for index in 0..self.filtered.n_items() {
            if let Some(row) = self
                .filtered
                .item(index)
                .and_downcast::<glib::BoxedAnyObject>()
            {
                let entry = row.borrow::<FileEntry>();
                if let (Some(size), Some(path)) = (&entry.folder_size, entry.file.path()) {
                    folders.push(path.clone());
                    sizes.insert(path, size.clone());
                }
            }
        }
        let tab = Rc::downgrade(self);
        browser
            .folder_sizes
            .submit(folders, force, move |path, value| {
                let Some(tab) = tab.upgrade() else { return };
                let Some(size) = sizes.get(path) else { return };
                use folder_sizes::Value;
                let (bytes, text) = match value {
                    Value::Cached(bytes) => {
                        (Some(bytes), format!("≈ {}", glib::format_size(bytes)))
                    }
                    Value::Measured(bytes) => (Some(bytes), glib::format_size(bytes).into()),
                    Value::Virtual => (None, tr("Системная ФС").into()),
                    Value::Changing => (None, tr("Меняется").into()),
                    Value::Deferred(0) => (None, "…".into()),
                    Value::Deferred(bytes) => (None, format!("≥ {}…", glib::format_size(bytes))),
                    Value::Partial(0) | Value::Unavailable => (None, tr("Недоступно").into()),
                    Value::Partial(bytes) => (None, format!("≥ {}", glib::format_size(bytes))),
                };
                let changed = size.update(bytes, &text);
                if changed && !tab.resort_pending.replace(true) {
                    let tab = Rc::downgrade(&tab);
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(200),
                        move || {
                            if let Some(tab) = tab.upgrade() {
                                tab.resort_pending.set(false);
                                tab.size_sorter.changed(gtk::SorterChange::Different);
                                if tab.selection.selection().size() != 0 {
                                    tab.update_status();
                                }
                            }
                        },
                    );
                }
            });
    }
}
