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
        let drop_tab = Rc::downgrade(self);
        let location = self.directory();
        let displayed = location.clone();
        self.address.update(
            &location,
            move |target| {
                if let Some(tab) = tab.upgrade()
                    && !target.equal(&tab.directory())
                {
                    tab.open_directory(target.clone());
                }
            },
            move |button, folder| {
                let tab = drop_tab.clone();
                let folder = folder.clone();
                let displayed = displayed.clone();
                Tab::connect_folder_drop(
                    button,
                    file_drag::HintAnchor::Breadcrumb(button),
                    move || {
                        let tab = tab.upgrade()?;
                        tab.directory()
                            .equal(&displayed)
                            .then(|| (tab, folder.clone()))
                    },
                );
            },
        );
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
                        if let Some(browser) = tab.browser.upgrade() {
                            tab.display_hidden(browser.show_hidden_files());
                        }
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
        });
        *self.request.borrow_mut() = Some(task);
        self.update_controls();
        self.update_status();
    }
}
