use super::*;
use crate::filesystem;

impl Browser {
    pub(crate) fn places(self: &Rc<Self>, pinned: &gtk::Box) -> gtk::ScrolledWindow {
        let places = gtk::Box::new(gtk::Orientation::Vertical, 4);
        places.add_css_class("files-places");
        let title = gtk::Label::new(Some(tr("Места")));
        title.set_xalign(0.0);
        title.add_css_class("files-places-heading");
        let heading = gtk::WindowHandle::new();
        heading.set_child(Some(&title));
        heading.set_cursor_from_name(Some("grab"));
        places.append(&heading);
        let home = home();
        self.add_place(&places, tr("Главная"), "user-home-symbolic", &home);
        places.append(pinned);
        self.populate_bookmarks(pinned);
        for (location, name, icon) in [
            (
                glib::UserDirectory::Downloads,
                tr("Загрузки"),
                "folder-download-symbolic",
            ),
            (
                glib::UserDirectory::Documents,
                tr("Документы"),
                "folder-documents-symbolic",
            ),
            (
                glib::UserDirectory::Pictures,
                tr("Изображения"),
                "folder-pictures-symbolic",
            ),
            (
                glib::UserDirectory::Music,
                tr("Музыка"),
                "folder-music-symbolic",
            ),
            (
                glib::UserDirectory::Videos,
                tr("Видео"),
                "folder-videos-symbolic",
            ),
        ] {
            if let Some(path) = glib::user_special_dir(location) {
                let file = gio::File::for_path(path);
                if !file.equal(&home) {
                    self.add_place(&places, name, icon, &file);
                }
            }
        }
        places.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        self.add_place(
            &places,
            tr("Диск"),
            "drive-harddisk-symbolic",
            &gio::File::for_path("/"),
        );
        self.add_place(
            &places,
            tr("Корзина"),
            "user-trash-symbolic",
            &gio::File::for_uri(trash::URI),
        );
        gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_width(72)
            .child(&places)
            .build()
    }

    fn add_place(self: &Rc<Self>, places: &gtk::Box, name: &str, icon: &str, file: &gio::File) {
        places.append(&self.place_button(name, icon, file));
    }

    fn place_button(self: &Rc<Self>, name: &str, icon: &str, file: &gio::File) -> gtk::Button {
        let place = gtk::Button::new();
        place.add_css_class("flat");
        place.set_has_frame(false);
        place.set_hexpand(true);
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 9);
        let image = gtk::Image::from_icon_name(icon);
        image.add_css_class(icon);
        content.append(&image);
        let label = gtk::Label::new(Some(name));
        label.set_xalign(0.0);
        label.set_max_width_chars(22);
        label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        place.set_tooltip_text(Some(&file.parse_name()));
        content.append(&label);
        place.set_child(Some(&content));
        let browser = Rc::downgrade(self);
        let file = file.clone();
        place.connect_clicked(move |_| {
            if let Some(browser) = browser.upgrade()
                && let Some(tab) = browser.current_tab()
            {
                tab.open_directory(file.clone());
            }
        });
        place
    }

    pub(crate) fn is_bookmarked(&self, path: &Path) -> bool {
        self.bookmarks
            .borrow()
            .as_ref()
            .is_ok_and(|bookmarks| bookmarks.contains(path))
    }

    pub(crate) fn change_bookmark(
        self: &Rc<Self>,
        path: &Path,
        remove: bool,
    ) -> Result<(), String> {
        let mut stored = self.bookmarks.borrow_mut();
        if stored.is_err() {
            *stored = Bookmarks::load();
        }
        let bookmarks = stored.as_mut().map_err(|error| error.to_string())?;
        if remove {
            bookmarks.remove(path)
        } else {
            bookmarks.toggle(path)
        }
        .map_err(|error| error.to_string())?;
        drop(stored);
        self.refresh_bookmarks();
        Ok(())
    }

    fn refresh_bookmarks(self: &Rc<Self>) {
        for tab in self.tabs.borrow().iter() {
            self.populate_bookmarks(&tab.pinned);
        }
    }

    fn populate_bookmarks(self: &Rc<Self>, pinned: &gtk::Box) {
        while let Some(child) = pinned.first_child() {
            pinned.remove(&child);
        }
        let stored = self.bookmarks.borrow();
        let paths = stored.as_ref().map_or(&[][..], Bookmarks::paths);
        pinned.set_visible(!paths.is_empty());
        if paths.is_empty() {
            return;
        }
        let title = gtk::Label::new(Some(tr("Закреплённые")));
        title.set_xalign(0.0);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.add_css_class("files-places-heading");
        pinned.append(&title);
        for path in paths {
            let file = gio::File::for_path(path);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
            row.append(&self.place_button(
                &filesystem::display_location(&file),
                "folder-symbolic",
                &file,
            ));
            let remove = icon_button("window-close-symbolic", tr("Открепить папку"));
            remove.add_css_class("flat");
            let browser = Rc::downgrade(self);
            let path = path.clone();
            remove.connect_clicked(move |_| {
                if let Some(browser) = browser.upgrade()
                    && let Err(error) = browser.change_bookmark(&path, true)
                    && let Some(tab) = browser.current_tab()
                {
                    tab.bookmark_error(&error);
                }
            });
            row.append(&remove);
            pinned.append(&row);
        }
    }
}
