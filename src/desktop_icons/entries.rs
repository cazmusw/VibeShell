use super::*;

impl DesktopEntries {
    pub(super) fn watch(self: &Rc<Self>) {
        let monitor = self
            .directory
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
        match monitor {
            Ok(monitor) => {
                let entries = Rc::downgrade(self);
                monitor.connect_changed(move |_, file, other, event| {
                    if let Some(entries) = entries.upgrade() {
                        if event == gio::FileMonitorEvent::Renamed
                            && let Some(other) = other
                            && entries
                                .layout
                                .borrow_mut()
                                .rename(&file.uri(), &other.uri())
                        {
                            entries.save_layout();
                        }
                        entries.schedule();
                    }
                });
                self.monitor.replace(Some(monitor));
            }
            Err(_) => diagnostics::event("shell", "desktop_monitor_failed", 1),
        }
        self.schedule();
    }

    pub(super) fn schedule(self: &Rc<Self>) {
        if self.loading.get() {
            self.changed_while_loading.set(true);
        } else if !self.scheduled.replace(true) {
            let entries = self.clone();
            glib::timeout_add_local_once(Duration::from_millis(100), move || {
                entries.scheduled.set(false);
                entries.loading.set(true);
                glib::spawn_future_local(async move {
                    entries.reload().await;
                    entries.loading.set(false);
                    if entries.changed_while_loading.replace(false) {
                        entries.schedule();
                    }
                });
            });
        }
    }

    pub(super) async fn reload(&self) {
        let generation = self.refresh_generation.get().wrapping_add(1);
        self.refresh_generation.set(generation);
        let result = self.read().await;
        if self.refresh_generation.get() != generation {
            return;
        }
        match result {
            Ok(files) => self.replace(files),
            Err(error) => {
                if !error.matches(gio::IOErrorEnum::NotFound) {
                    diagnostics::event("shell", "desktop_list_failed", 1);
                }
                self.replace(Vec::new());
            }
        }
    }

    async fn read(&self) -> Result<Vec<gio::FileInfo>, glib::Error> {
        let priority = glib::Priority::DEFAULT_IDLE;
        let listing = self.directory.enumerate_children_future(
            "standard::name,standard::display-name,standard::type,standard::icon,standard::is-hidden,standard::is-backup",
            gio::FileQueryInfoFlags::NONE,
            priority,
        ).await?;
        let mut files = Vec::new();
        loop {
            let batch = listing.next_files_future(128, priority).await?;
            if batch.is_empty() {
                break;
            }
            for info in batch {
                if !info.is_hidden() && !info.is_backup() {
                    info.set_attribute_object("standard::file", &listing.child(&info));
                    files.push(info);
                }
            }
        }
        files.sort_by_cached_key(|info| {
            (
                glib::FilenameCollationKey::from(info.display_name()),
                info.name(),
            )
        });
        Ok(files)
    }

    fn replace(&self, files: Vec<gio::FileInfo>) {
        let old_files = self.listed.borrow();
        let same = old_files.len() == files.len()
            && old_files.iter().zip(&files).all(|(old, new)| {
                old.name() == new.name()
                    && old.display_name() == new.display_name()
                    && old.file_type() == new.file_type()
                    && match (old.icon(), new.icon()) {
                        (None, None) => true,
                        (Some(a), Some(b)) => a.equal(Some(&b)),
                        _ => false,
                    }
            });
        drop(old_files);
        if !same {
            self.listed.replace(files);
            self.arrange();
        }
    }

    pub(super) fn arrange(&self) {
        let listed = self.listed.borrow();
        let files: Vec<_> = listed
            .iter()
            .filter_map(|info| Some((file_for_info(info)?.uri(), info)))
            .collect();
        let keys: Vec<_> = files.iter().map(|(key, _)| key.as_str()).collect();
        let grid = self.grid.get();
        let projected = self.layout.borrow().project(&keys, grid);
        let length = projected
            .values()
            .map(|cell| cell.index(grid.columns) + 1)
            .max()
            .unwrap_or(0);
        let mut slots = vec![None; length as usize];
        for (key, info) in &files {
            slots[projected[key.as_str()].index(grid.columns) as usize] = Some((*info).clone());
        }

        let count = self.files.n_items();
        if count as usize == slots.len()
            && self
                .files
                .iter::<gio::FileInfo>()
                .zip(&slots)
                .all(|(old, new)| {
                    old.is_ok_and(|old| match new {
                        Some(info) => old == *info,
                        None => file_for_info(&old).is_none(),
                    })
                })
        {
            return;
        }
        let selection = self.selection.selection();
        let selected: HashSet<_> = selected_positions(&selection)
            .filter_map(|position| self.files.item(position).and_downcast::<gio::FileInfo>())
            .filter_map(|info| Some(file_for_info(&info)?.uri()))
            .collect();
        // GTK identifies list items by object identity, including empty cells.
        let slots: Vec<_> = slots
            .into_iter()
            .map(|slot| slot.unwrap_or_else(gio::FileInfo::new))
            .collect();
        self.files.splice(0, count, &slots);
        let selected_slots = gtk::Bitset::new_empty();
        for key in selected {
            if let Some(cell) = projected.get(key.as_str()) {
                selected_slots.add(cell.index(grid.columns));
            }
        }
        self.selection
            .set_selection(&selected_slots, &gtk::Bitset::new_range(0, length));
    }
}
