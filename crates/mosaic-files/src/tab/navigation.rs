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
        self.clear_pending_sizes();
        self.visible_folders.borrow_mut().clear();
        if let Some(page) = crate::virtual_pages::Page::from_uri(&uri) {
            self.history.borrow_mut().commit(navigation);
            self.loaded.set(true);
            self.title.set_text(page.title());
            self.title.set_tooltip_text(Some(page.title()));
            self.notice.set_visible(false);
            self.search.set_text("");
            self.refresh_virtual_page();
            self.folder_roster.replace(Rc::default());
            self.open_size_paths.borrow_mut().clear();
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
                    // An explicit refresh of the same directory needs fresh file
                    // metadata, but never blanks previously measured folder sizes.
                    let previous_sizes = (!changed).then(|| tab.folder_roster.borrow().clone());
                    let mut roster = HashMap::new();
                    let mut open = Vec::new();
                    let rows: Vec<_> = entries
                        .into_iter()
                        .map(|mut entry| {
                            if let (Some(size), Some(path)) =
                                (&entry.folder_size, entry.file.path())
                            {
                                let size = previous_sizes
                                    .as_ref()
                                    .and_then(|previous| previous.get(&path))
                                    .unwrap_or(size)
                                    .clone();
                                entry.folder_size = Some(size.clone());
                                if open.len() < crate::folder_sizes::WINDOW {
                                    open.push(path.clone());
                                }
                                roster.insert(path, size);
                            }
                            glib::BoxedAnyObject::new(entry)
                        })
                        .collect();
                    tab.folder_roster.replace(Rc::new(roster));
                    tab.open_size_paths.replace(open);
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
        self.clear_pending_sizes();
        if self.virtual_page().is_some()
            || !self.loaded.get()
            || self.loading()
            || self.mutating.get()
        {
            browser.folder_sizes.cancel();
            return;
        }
        // A roster is constructed once with directory metadata. Tab switches
        // only clone an Rc and a bounded path window, not every row in a large
        // list. The background parent root covers the overflow.
        let sizes = self.folder_roster.borrow().clone();
        let folders = self.open_size_paths.borrow().clone();
        let overflow = sizes.len() > crate::folder_sizes::WINDOW;
        if force {
            browser
                .folder_sizes
                .verify_children(self.directory().path());
        }
        let epoch = self.size_epoch.get();
        let tab = Rc::downgrade(self);
        browser.folder_sizes.submit(
            folders,
            self.directory().path(),
            overflow,
            self.folder_priorities(),
            move |rows| {
                let Some(tab) = tab.upgrade().filter(|tab| tab.size_epoch.get() == epoch) else {
                    return;
                };
                let mut keys = tab.pending_size_keys.borrow_mut();
                let mut dirty = false;
                for (path, snapshot) in rows {
                    let Some(size) = sizes.get(&path) else {
                        continue;
                    };
                    let (changed, status_changed) = apply_folder_snapshot(size, snapshot);
                    if changed {
                        keys.insert(path, size.clone());
                    }
                    dirty |= changed || status_changed;
                }
                drop(keys);
                if dirty {
                    tab.size_status_dirty.set(true);
                    tab.schedule_size_reconciliation();
                }
            },
        );
    }

    fn clear_pending_sizes(&self) {
        self.size_epoch
            .set(self.size_epoch.get().checked_add(1).expect("size epoch"));
        // Previously received coherent totals stay in each row. Commit their
        // keys before discarding a callback from a previous subscription.
        let pending = self.pending_size_keys.take();
        let mut changed = false;
        for size in pending.values() {
            changed |= size.commit_sort_key();
        }
        if changed && self.size_sort_active() {
            let start = crate::folder_sizes::profile_hz().map(|_| std::time::Instant::now());
            self.size_sorter.changed(gtk::SorterChange::Different);
            if let Some(start) = start {
                crate::folder_sizes::profile_event("size_sort", 1, start.elapsed());
            }
        }
        self.resort_pending.set(false);
        self.size_status_dirty.set(false);
    }

    fn schedule_size_reconciliation(self: &Rc<Self>) {
        if self.resort_pending.replace(true) {
            return;
        }
        let epoch = self.size_epoch.get();
        let tab = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(100), move || {
            let Some(tab) = tab.upgrade().filter(|tab| tab.size_epoch.get() == epoch) else {
                return;
            };
            tab.resort_pending.set(false);
            let pending = tab.pending_size_keys.take();
            let mut changed = false;
            for size in pending.values() {
                changed |= size.commit_sort_key();
            }
            if changed && tab.size_sort_active() {
                let start = crate::folder_sizes::profile_hz().map(|_| std::time::Instant::now());
                tab.size_sorter.changed(gtk::SorterChange::Different);
                if let Some(start) = start {
                    crate::folder_sizes::profile_event("size_sort", 1, start.elapsed());
                }
            }
            if tab.size_status_dirty.replace(false) && tab.selection.selection().size() != 0 {
                tab.update_status();
            }
        });
    }

    fn folder_priorities(&self) -> Vec<(PathBuf, mosaic_files::folder_index::Priority)> {
        use mosaic_files::folder_index::Priority;
        let visible = self.visible_folders.borrow();
        let mut seen = HashSet::new();
        let mut roots = Vec::new();
        for path in visible.values() {
            if seen.insert(path.clone()) {
                roots.push((path.clone(), Priority::Visible));
            }
        }
        let selected = self.selection.selection();
        if let Some((rest, first)) = gtk::BitsetIter::init_first(&selected) {
            // Bound massive multi-selection promotion; the rest still receives
            // ordinary Open priority and a huge folder uses a background root.
            for index in std::iter::once(first).chain(rest).take(4096) {
                if let Some(row) = self
                    .selection
                    .item(index)
                    .and_downcast::<glib::BoxedAnyObject>()
                {
                    let entry = row.borrow::<FileEntry>();
                    if entry.folder_size.is_some()
                        && let Some(path) = entry.file.path()
                        && seen.insert(path.clone())
                    {
                        roots.push((path, Priority::Selected));
                    }
                }
            }
        }
        roots
    }

    pub(super) fn note_visible_folder(self: &Rc<Self>, item: &gtk::ListItem, visible: bool) {
        let key = item.as_ptr() as usize;
        let mut folders = self.visible_folders.borrow_mut();
        let old = folders.remove(&key);
        let path = if visible {
            item.item()
                .and_downcast::<glib::BoxedAnyObject>()
                .and_then(|row| {
                    let entry = row.borrow::<FileEntry>();
                    entry.folder_size.as_ref()?;
                    entry.file.path()
                })
        } else {
            None
        };
        if let Some(path) = &path {
            folders.insert(key, path.clone());
        }
        drop(folders);
        if old != path {
            self.schedule_folder_priorities();
        }
    }

    pub(super) fn schedule_folder_priorities(self: &Rc<Self>) {
        if self.priority_pending.replace(true) {
            return;
        }
        let tab = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(50), move || {
            let Some(tab) = tab.upgrade() else { return };
            tab.priority_pending.set(false);
            if let Some(browser) = tab.active_browser()
                && !tab.loading()
                && !tab.mutating.get()
            {
                browser.folder_sizes.reprioritize(tab.folder_priorities());
            }
        });
    }
}

fn apply_folder_snapshot(
    size: &filesystem::FolderSize,
    snapshot: mosaic_files::folder_index::Snapshot,
) -> (bool, bool) {
    use filesystem::{SizeCompleteness, SizeReason, SizeState, SizeWork};
    use mosaic_files::folder_index::{Completeness, Freshness, Reason, WorkState};
    let changed = if let Some(last) = snapshot.last {
        size.remember_allocated(last.allocated);
        size.update(Some(last.logical), &glib::format_size(last.logical))
    } else {
        false
    };
    let verified = snapshot.last.is_some()
        && snapshot.freshness == Freshness::Verified
        && snapshot.completeness == Completeness::Complete
        && snapshot.work == WorkState::Idle;
    let indicator = if verified {
        ""
    } else if size.bytes().is_some() {
        "≈"
    } else if snapshot.reason.is_some() && snapshot.work == WorkState::Idle {
        "!"
    } else {
        "…"
    };
    let mut description = String::new();
    if let Some(bytes) = size.bytes() {
        description.push_str(&format!("{}: {}", tr("Размер"), glib::format_size(bytes)));
        if let Some(allocated) = size.allocated() {
            description.push_str(&format!(
                "
{}: {}",
                tr("Выделенные блоки"),
                glib::format_size(allocated)
            ));
        }
        description.push('\n');
    }
    description.push_str(if verified {
        tr("Размер актуален")
    } else if size.bytes().is_some() {
        tr("Предварительный размер")
    } else {
        tr("Нет данных о размере")
    });
    if snapshot.completeness == Completeness::Partial {
        description.push_str(&format!(" · {}", tr("Неполное измерение")));
    }
    if snapshot.work != WorkState::Idle {
        description.push_str(&format!(" · {}", tr("Индексирование")));
    }
    let reason = snapshot.reason.map(|reason| {
        let (typed, label) = match reason {
            Reason::Permission => (SizeReason::Permission, tr("Недостаточно прав")),
            Reason::Virtual => (SizeReason::Virtual, tr("Системная ФС")),
            Reason::Unwatched => (SizeReason::Unwatched, tr("Нет наблюдения за изменениями")),
            Reason::Overflow => (SizeReason::Overflow, tr("Потеря событий файловой системы")),
            Reason::Disconnected => (SizeReason::Disconnected, tr("Индексатор недоступен")),
            Reason::Changed => (SizeReason::Changed, tr("Меняется")),
            Reason::Limit => (SizeReason::Limit, tr("Ограничение ресурсов индексатора")),
            Reason::Other => (SizeReason::Other, tr("Недоступно")),
        };
        description.push_str(&format!(" · {label}"));
        typed
    });
    let state = SizeState {
        verified,
        completeness: match snapshot.completeness {
            Completeness::Unknown => SizeCompleteness::Unknown,
            Completeness::Partial => SizeCompleteness::Partial,
            Completeness::Complete => SizeCompleteness::Complete,
        },
        work: match snapshot.work {
            WorkState::Idle => SizeWork::Idle,
            WorkState::Queued => SizeWork::Queued,
            WorkState::Scanning => SizeWork::Scanning,
        },
        reason,
    };
    (changed, size.describe(state, indicator, &description))
}

#[cfg(test)]
mod size_snapshot_tests {
    use super::*;
    use mosaic_files::folder_index::{
        Completeness, Freshness, Reason, Snapshot, Totals, WorkState,
    };

    #[test]
    fn partial_and_disconnected_snapshots_do_not_replace_coherent_totals_or_sort_key() {
        let size = filesystem::FolderSize::pending();
        let complete = Snapshot {
            last: Some(Totals {
                logical: 8192,
                allocated: 4096,
            }),
            partial: None,
            freshness: Freshness::Verified,
            completeness: Completeness::Complete,
            work: WorkState::Idle,
            reason: None,
            generation: 1,
        };
        assert_eq!(apply_folder_snapshot(&size, complete), (true, true));
        assert_eq!(size.bytes(), Some(8192));
        assert_eq!(size.allocated(), Some(4096));
        assert!(!size.approximate());
        size.commit_sort_key();
        let old_text = size.text();
        let partial = Snapshot {
            last: None,
            partial: Some(Totals {
                logical: 65536,
                allocated: 32768,
            }),
            freshness: Freshness::Stale,
            completeness: Completeness::Partial,
            work: WorkState::Scanning,
            reason: Some(Reason::Changed),
            generation: 2,
        };
        assert_eq!(apply_folder_snapshot(&size, partial), (false, true));
        assert_eq!(size.text(), old_text);
        assert_eq!(size.allocated(), Some(4096));
        assert_eq!(size.sort_bytes(), Some(8192));
        assert!(size.approximate());
        let disconnected = Snapshot {
            partial: None,
            reason: Some(Reason::Disconnected),
            work: WorkState::Idle,
            ..partial
        };
        assert_eq!(apply_folder_snapshot(&size, disconnected), (false, true));
        assert_eq!(size.text(), old_text);
        let new_complete = Snapshot {
            last: Some(Totals {
                logical: 123,
                allocated: 512,
            }),
            generation: 3,
            ..complete
        };
        assert_eq!(apply_folder_snapshot(&size, new_complete), (true, true));
        assert_eq!(size.bytes(), Some(123));
        assert_eq!(size.sort_bytes(), Some(8192));
        assert!(size.commit_sort_key());
        assert_eq!(size.sort_bytes(), Some(123));
        assert!(!size.approximate());
    }
}
