//! Lazily populate one breadcrumb menu. Merely drawing a path never enumerates it.
use crate::locale::tr;
use gtk::{gio, glib, pango, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const MAX_FOLDERS: usize = 60;
const MAX_ENTRIES: usize = 2048;

async fn children(
    directory: &gio::File,
    show_hidden: bool,
) -> Result<(Vec<(glib::GString, gio::File)>, bool), glib::Error> {
    let enumerator = directory
        .enumerate_children_future(
            "standard::name,standard::display-name,standard::type,standard::is-hidden",
            gio::FileQueryInfoFlags::NONE,
            glib::Priority::DEFAULT,
        )
        .await?;
    let mut folders = Vec::new();
    let mut scanned = 0;
    let limited = 'pages: loop {
        let batch = enumerator
            .next_files_future(64, glib::Priority::DEFAULT)
            .await?;
        if batch.is_empty() {
            break false;
        }
        for item in batch {
            scanned += 1;
            if item.file_type() == gio::FileType::Directory && (show_hidden || !item.is_hidden()) {
                if folders.len() == MAX_FOLDERS {
                    break 'pages true;
                }
                folders.push((item.display_name(), directory.child(item.name())));
            }
            if scanned == MAX_ENTRIES {
                break 'pages true;
            }
        }
    };
    folders.sort_by_cached_key(|(name, _)| glib::FilenameCollationKey::from(name.as_str()));
    Ok((folders, limited))
}

fn note(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_max_width_chars(32);
    label
}

// With GtkPolicyType::Never the scrolled window follows the minimum width of
// its child, not min-content-width. An ellipsized label's minimum is just an
// ellipsis; after the loading row is removed that can collapse the whole menu.
// Give the actual content a readable minimum and bound its natural width via
// each label's max-width-chars. Both breadcrumb menus use the same contract.
fn folder_scroll(rows: &gtk::Box) -> gtk::ScrolledWindow {
    rows.set_size_request(192, -1);
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_width(true)
        .propagate_natural_height(true)
        .max_content_height(320)
        .child(rows)
        .build()
}

pub(super) fn button(
    directory: &gio::File,
    hidden: Rc<Cell<bool>>,
    navigate: impl Fn(&gio::File) + Clone + 'static,
    bind_drop: impl Fn(&gtk::Button, &gio::File) + Clone + 'static,
) -> gtk::MenuButton {
    let tooltip = format!(
        "{}: {}",
        tr("Вложенные папки"),
        crate::filesystem::display_location(directory)
    );
    let button = gtk::MenuButton::builder()
        .has_frame(false)
        .tooltip_text(&tooltip)
        .build();
    let arrow = gtk::Image::from_icon_name("go-next-symbolic");
    arrow.set_pixel_size(12);
    button.set_child(Some(&arrow));
    button.update_property(&[gtk::accessible::Property::Label(&tooltip)]);
    button.add_css_class("files-crumb-menu");
    let popup = gtk::Popover::new();
    popup.set_has_arrow(false);
    popup.add_css_class("files-context-menu");
    button.set_popover(Some(&popup));

    let request = Rc::new(RefCell::new(None::<glib::JoinHandle<()>>));
    let on_close = request.clone();
    popup.connect_hide(move |_| {
        if let Some(task) = on_close.borrow_mut().take() {
            task.abort();
        }
    });
    let directory = directory.clone();
    popup.connect_show(move |popup| {
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
        rows.add_css_class("files-crumb-list");
        let status = note(tr("Загрузка…"));
        rows.append(&status);
        let scroll = folder_scroll(&rows);
        popup.set_child(Some(&scroll));
        let weak = popup.downgrade();
        let directory = directory.clone();
        let show_hidden = hidden.get();
        let navigate = navigate.clone();
        let bind_drop = bind_drop.clone();
        let task = glib::spawn_future_local(async move {
            let result = children(&directory, show_hidden).await;
            if weak.upgrade().is_none_or(|popup| !popup.is_visible()) {
                return;
            }
            match result {
                Err(error) => {
                    status.set_text(tr("Не удалось открыть папку"));
                    status.set_tooltip_text(Some(error.message()));
                }
                Ok((folders, limited)) => {
                    if folders.is_empty() && !limited {
                        status.set_text(tr("Нет вложенных папок"));
                        return;
                    }
                    rows.remove(&status);
                    for (name, folder) in folders {
                        let label = gtk::Label::new(Some(&name));
                        label.set_max_width_chars(32);
                        label.set_ellipsize(pango::EllipsizeMode::Middle);
                        label.set_xalign(0.0);
                        let item = gtk::Button::builder()
                            .has_frame(false)
                            .child(&label)
                            .build();
                        item.set_tooltip_text(Some(&folder.parse_name()));
                        bind_drop(&item, &folder);
                        let weak = weak.clone();
                        let navigate = navigate.clone();
                        item.connect_clicked(move |_| {
                            if let Some(popup) = weak.upgrade() {
                                popup.popdown();
                            }
                            navigate(&folder);
                        });
                        rows.append(&item);
                    }
                    if limited {
                        let open = gtk::Button::with_label(tr("Открыть папку целиком"));
                        open.set_has_frame(false);
                        open.connect_clicked(move |_| {
                            if let Some(popup) = weak.upgrade() {
                                popup.popdown();
                            }
                            navigate(&directory);
                        });
                        rows.append(&open);
                    }
                }
            }
        });
        if let Some(old) = request.replace(Some(task)) {
            old.abort();
        }
    });
    button
}

/// Reach every omitted ancestor without forcing a deep directory into one row.
pub(super) fn ancestors(
    parents: &[gio::File],
    navigate: impl Fn(&gio::File) + Clone + 'static,
    bind_drop: impl Fn(&gtk::Button, &gio::File) + Clone + 'static,
) -> gtk::MenuButton {
    let title = tr("Родительские папки");
    let button = gtk::MenuButton::builder()
        .icon_name("view-more-horizontal-symbolic")
        .has_frame(false)
        .tooltip_text(title)
        .build();
    button.add_css_class("files-crumb-menu");
    button.update_property(&[gtk::accessible::Property::Label(title)]);
    let popup = gtk::Popover::new();
    popup.add_css_class("files-context-menu");
    popup.set_has_arrow(false);
    button.set_popover(Some(&popup));
    let parents = parents.to_vec();
    popup.connect_show(move |popup| {
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
        rows.add_css_class("files-crumb-list");
        for file in &parents {
            let name = crate::filesystem::display_location(file);
            let label = gtk::Label::new(Some(&name));
            label.set_xalign(0.0);
            label.set_max_width_chars(32);
            label.set_ellipsize(pango::EllipsizeMode::Middle);
            let item = gtk::Button::builder()
                .has_frame(false)
                .child(&label)
                .build();
            item.set_tooltip_text(Some(&file.parse_name()));
            bind_drop(&item, file);
            let target = file.clone();
            let open = navigate.clone();
            let weak = popup.downgrade();
            item.connect_clicked(move |_| {
                if let Some(popup) = weak.upgrade() {
                    popup.popdown();
                }
                open(&target);
            });
            rows.append(&item);
        }
        let scroll = folder_scroll(&rows);
        popup.set_child(Some(&scroll));
    });
    button
}
