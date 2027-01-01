use super::*;
use crate::{filesystem, virtual_pages::Page};
use std::path::PathBuf;

#[path = "places/context.rs"]
mod context;
#[path = "places/pins.rs"]
mod pins;
#[path = "places/rows.rs"]
mod rows;
#[path = "places/tree.rs"]
mod tree;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Location,
    Folder,
    Gallery,
    Pinned,
    Computer,
}

// Reserve the same disclosure column for plain and expandable locations.
const DISCLOSURE_WIDTH: i32 = 20;

struct Sidebar {
    browser: Weak<Browser>,
    entries: RefCell<Vec<rows::Entry>>,
    current: RefCell<Option<gio::File>>,
    preferred: RefCell<glib::WeakRef<gtk::Button>>,
    popup: RefCell<glib::WeakRef<gtk::PopoverMenu>>,
}

// The pinned widget belongs to this tab, including while its notebook page is inactive.
pub(crate) fn sync_place_selection(pinned: &gtk::Box, directory: &gio::File) {
    let _ = pinned.activate_action(
        "places.select",
        Some(&directory.uri().as_str().to_variant()),
    );
}

impl Browser {
    pub(crate) fn places(self: &Rc<Self>, pinned: &gtk::Box) -> gtk::ScrolledWindow {
        let sidebar = Rc::new(Sidebar {
            browser: Rc::downgrade(self),
            entries: RefCell::default(),
            current: RefCell::default(),
            preferred: RefCell::default(),
            popup: RefCell::default(),
        });
        let places = gtk::Box::new(gtk::Orientation::Vertical, 0);
        places.add_css_class("files-places");
        let user_home = home();
        sidebar.static_row(
            &places,
            "Главная",
            "go-home-symbolic",
            &Page::Home.location(),
            Kind::Location,
        );
        crate::user_folders::prepare();
        if let Some(path) = crate::user_folders::location(glib::UserDirectory::Pictures) {
            // XDG may point to a not-yet-created directory or a disconnected home mount.
            let slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
            places.append(&slot);
            let slot = slot.downgrade();
            let sidebar = sidebar.clone();
            let file = gio::File::for_path(path);
            glib::spawn_future_local(async move {
                crate::user_folders::when_ready().await;
                let info = file
                    .query_info_future(
                        "standard::type",
                        gio::FileQueryInfoFlags::NONE,
                        glib::Priority::DEFAULT_IDLE,
                    )
                    .await;
                if info.is_ok_and(|i| i.file_type() == gio::FileType::Directory)
                    && let Some(slot) = slot.upgrade()
                {
                    sidebar.static_row(
                        &slot,
                        "Галерея",
                        "image-x-generic-symbolic",
                        &file,
                        Kind::Gallery,
                    );
                    sidebar.restore_selection();
                }
            });
        }
        sidebar.static_row(
            &places,
            "Домашний каталог",
            "user-home-symbolic",
            &user_home,
            Kind::Folder,
        );
        let folders = section(&places, "Личные папки");
        let mut seen = std::collections::HashSet::from([user_home.uri()]);
        for (dir, label, icon) in [
            (
                glib::UserDirectory::Desktop,
                "Рабочий стол",
                "user-desktop-symbolic",
            ),
            (
                glib::UserDirectory::Downloads,
                "Загрузки",
                "folder-download-symbolic",
            ),
            (
                glib::UserDirectory::Documents,
                "Документы",
                "folder-documents-symbolic",
            ),
            (
                glib::UserDirectory::Pictures,
                "Изображения",
                "folder-pictures-symbolic",
            ),
            (
                glib::UserDirectory::Music,
                "Музыка",
                "folder-music-symbolic",
            ),
            (
                glib::UserDirectory::Videos,
                "Видео",
                "folder-videos-symbolic",
            ),
        ] {
            if let Some(path) = crate::user_folders::location(dir)
                && let file = gio::File::for_path(path)
                && seen.insert(file.uri())
            {
                sidebar.static_row(&folders, label, icon, &file, Kind::Folder);
            }
        }
        sidebar.static_row(
            &folders,
            "Корзина",
            "user-trash-symbolic",
            &gio::File::for_uri(trash::URI),
            Kind::Location,
        );
        let favorites = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .accessible_role(gtk::AccessibleRole::Group)
            .build();
        crate::live_labels::accessible(&favorites, "Закреплённые");
        folders.append(&favorites);
        favorites.append(pinned);
        // Keep a useful drop area even with no bookmarks; don't show an empty row.
        folders.update_property(&[gtk::accessible::Property::Description(tr(
            "Перетащите папку сюда",
        ))]);
        sidebar.bind_pins(pinned, &folders);
        let system = section(&places, "Система");
        sidebar.static_row(
            &system,
            "Этот компьютер",
            "computer-symbolic",
            &Page::Computer.location(),
            Kind::Computer,
        );

        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_width(112)
            .vexpand(true)
            .child(&places)
            .build();
        scroll.add_css_class("files-sidebar");
        scroll.update_property(&[gtk::accessible::Property::Label(tr("Места"))]);
        scroll
    }

    pub(crate) fn bookmarked_paths(&self) -> Result<Vec<PathBuf>, String> {
        self.bookmarks
            .borrow()
            .as_ref()
            .map(|b| b.paths().to_vec())
            .map_err(ToString::to_string)
    }

    pub(crate) fn is_bookmarked(&self, path: &Path) -> bool {
        self.bookmarks
            .borrow()
            .as_ref()
            .is_ok_and(|b| b.contains(path))
    }

    pub(crate) fn change_bookmark(
        self: &Rc<Self>,
        path: &Path,
        remove: bool,
    ) -> Result<(), String> {
        self.edit_bookmarks(|b| {
            if remove {
                b.remove(path)
            } else {
                b.toggle(path)
            }
        })
    }

    fn edit_bookmarks(
        self: &Rc<Self>,
        change: impl FnOnce(&mut Bookmarks) -> std::io::Result<()>,
    ) -> Result<(), String> {
        let mut stored = self.bookmarks.borrow_mut();
        if stored.is_err() {
            *stored = Bookmarks::load();
        }
        change(stored.as_mut().map_err(|error| error.to_string())?).map_err(|e| e.to_string())?;
        drop(stored);
        self.refresh_bookmarks();
        Ok(())
    }

    fn refresh_bookmarks(self: &Rc<Self>) {
        let tabs = self.tabs.borrow().clone();
        for tab in tabs {
            let _ = tab.pinned.activate_action("places.reload", None);
            tab.refresh_virtual_page();
        }
    }
}

fn section(parent: &gtk::Box, name: &'static str) -> gtk::Box {
    parent.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    // Group names remain navigable by assistive technologies without taking a visual row.
    let group = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    crate::live_labels::accessible(&group, name);
    parent.append(&group);
    group
}

fn clear(box_: &gtk::Box) {
    while let Some(child) = box_.first_child() {
        box_.remove(&child);
    }
}

fn hint(parent: &gtk::Box, text: &str) {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("files-place-empty");
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_max_width_chars(23);
    parent.append(&label);
}

#[cfg(test)]
#[path = "places/sidebar_fixture.rs"]
mod sidebar_fixture;
