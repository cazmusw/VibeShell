use super::*;

const ICON_SIDE: i32 = 22;

pub(super) struct Entry {
    file: gio::File,
    button: glib::WeakRef<gtk::Button>,
    row: glib::WeakRef<gtk::Box>,
    gallery: bool,
}

impl Sidebar {
    pub(super) fn row(
        self: &Rc<Self>,
        parent: &gtk::Box,
        name: &str,
        icon: &str,
        file: &gio::File,
        kind: Kind,
    ) {
        self.make_row(parent, name, icon, file, kind);
    }
    pub(super) fn static_row(
        self: &Rc<Self>,
        parent: &gtk::Box,
        name: &'static str,
        icon: &str,
        file: &gio::File,
        kind: Kind,
    ) {
        let (label, button) = self.make_row(parent, tr(name), icon, file, kind);
        crate::live_labels::label(&label, name);
        crate::live_labels::accessible(&button, name);
    }
    fn make_row(
        self: &Rc<Self>,
        parent: &gtk::Box,
        name: &str,
        icon: &str,
        file: &gio::File,
        kind: Kind,
    ) -> (gtk::Label, gtk::Button) {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        row.add_css_class("files-place-row");
        let place = gtk::Button::builder()
            .has_frame(false)
            .hexpand(true)
            .build();
        place.add_css_class("flat");
        place.add_css_class("files-place-button");
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let image = crate::explorer_icons::navigation(icon, file);
        image.set_pixel_size(ICON_SIDE);
        image.set_size_request(ICON_SIDE, ICON_SIDE);
        image.set_valign(gtk::Align::Center);
        image.set_halign(gtk::Align::Center);
        let label = gtk::Label::new(Some(name));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_width_chars(1);
        if matches!(kind, Kind::Location | Kind::Gallery) {
            content.set_margin_start(DISCLOSURE_WIDTH);
        }
        content.append(&image);
        content.append(&label);
        if kind == Kind::Pinned {
            let pin = crate::explorer_icons::named("view-pin");
            pin.set_pixel_size(12);
            content.append(&pin);
        }
        place.set_child(Some(&content));
        place.update_property(&[gtk::accessible::Property::Label(name)]);
        // A fitting name (notably This PC at the bottom of the tree) needs no
        // overlay. For a clipped caption use GTK's non-interactive tooltip and
        // its native edge-aware placement, never a popover over the next row.
        place.set_has_tooltip(true);
        let caption = label.downgrade();
        place.connect_query_tooltip(move |button, _, _, _, tip| {
            let Some(label) = caption.upgrade() else {
                return false;
            };
            if !label.layout().is_ellipsized() {
                return false;
            }
            tip.set_text(Some(&label.text()));
            tip.set_tip_area(&gdk::Rectangle::new(0, 0, button.width(), button.height()));
            true
        });
        let file_for_click = file.clone();
        let sidebar = self.clone();
        place.connect_clicked(move |button| {
            if let Some(tab) = sidebar.browser.upgrade().and_then(|b| b.current_tab()) {
                sidebar.preferred.replace(button.downgrade());
                if tab.directory().equal(&file_for_click) {
                    sidebar.select(&file_for_click);
                }
                match Page::from_uri(&file_for_click.uri()) {
                    Some(Page::Home) => tab.open_home(),
                    Some(Page::Computer) => tab.open_computer(),
                    None => tab.open_directory(file_for_click.clone()),
                }
            }
        });
        self.entries.borrow_mut().push(Entry {
            file: file.clone(),
            button: place.downgrade(),
            row: row.downgrade(),
            gallery: kind == Kind::Gallery,
        });
        row.append(&place);
        parent.append(&row);
        let disclosure = match kind {
            Kind::Folder | Kind::Pinned => Some(self.branch(parent, &row, name, file)),
            Kind::Computer => Some(self.volume_branch(parent, &row, name)),
            _ => None,
        };
        self.bind_row(&place, file, kind, disclosure.as_ref());
        (label, place)
    }

    pub(super) fn select(&self, file: &gio::File) {
        self.current.replace(Some(file.clone()));
        let mut rows = self.entries.borrow_mut();
        rows.retain(|entry| entry.button.upgrade().is_some());
        // Multiple shortcuts may point at one directory. Select one location, not all aliases.
        let preferred = self.preferred.borrow().upgrade();
        let active = rows
            .iter()
            .rev()
            .filter(|r| r.file.equal(file))
            .max_by_key(|r| {
                (
                    r.button.upgrade().is_some_and(|b| b.is_mapped()),
                    r.button.upgrade() == preferred,
                    !r.gallery,
                )
            })
            .and_then(|r| r.button.upgrade());
        for entry in rows.iter() {
            if let (Some(row), Some(button)) = (entry.row.upgrade(), entry.button.upgrade()) {
                let current = active.as_ref() == Some(&button);
                if current {
                    row.add_css_class("is-current");
                } else {
                    row.remove_css_class("is-current");
                }
                if current {
                    button.update_property(&[gtk::accessible::Property::Description(tr(
                        "Текущее расположение",
                    ))]);
                } else {
                    button.reset_property(gtk::AccessibleProperty::Description);
                }
            }
        }
    }

    pub(super) fn restore_selection(&self) {
        let current = self.current.borrow().clone();
        if let Some(file) = current {
            self.select(&file);
        }
    }

    pub(super) fn mounts(self: &Rc<Self>, list: &gtk::Box) {
        let monitor = gio::VolumeMonitor::get();
        let weak = list.downgrade();
        let sidebar = self.clone();
        let rebuild = move |m: &gio::VolumeMonitor| {
            let Some(list) = weak.upgrade() else { return };
            clear(&list);
            let root = gio::File::for_path("/");
            sidebar.row(
                &list,
                tr("Файловая система"),
                "drive-harddisk-symbolic",
                &root,
                Kind::Folder,
            );
            let mut seen = std::collections::HashSet::from([root.uri()]);
            let mut mounts = m.mounts();
            mounts.sort_by_key(|mount| glib::FilenameCollationKey::from(mount.name().as_str()));
            for mount in mounts {
                let file = mount.default_location();
                if !mount.is_shadowed() && seen.insert(file.uri()) {
                    sidebar.row(
                        &list,
                        &mount.name(),
                        "drive-harddisk-symbolic",
                        &file,
                        Kind::Folder,
                    );
                }
            }
            sidebar.restore_selection();
        };
        rebuild(&monitor);
        let added = rebuild.clone();
        let id1 = monitor.connect_mount_added(move |m, _| added(m));
        let changed = rebuild.clone();
        let id2 = monitor.connect_mount_changed(move |m, _| changed(m));
        let id3 = monitor.connect_mount_removed(move |m, _| rebuild(m));
        list.add_weak_ref_notify_local(move || {
            for id in [id1, id2, id3] {
                monitor.disconnect(id);
            }
        });
    }
}
