use super::*;

impl Sidebar {
    pub(super) fn bind_pins(self: &Rc<Self>, pinned: &gtk::Box, target: &gtk::Box) {
        let actions = gio::SimpleActionGroup::new();
        let select = gio::SimpleAction::new("select", Some(glib::VariantTy::STRING));
        let sidebar = self.clone();
        select.connect_activate(move |_, arg| {
            if let Some(uri) = arg.and_then(glib::Variant::str) {
                sidebar.select(&gio::File::for_uri(uri));
            }
        });
        actions.add_action(&select);
        let reload = gio::SimpleAction::new("reload", None);
        let weak = pinned.downgrade();
        let sidebar = self.clone();
        reload.connect_activate(move |_, _| {
            let Some(list) = weak.upgrade() else { return };
            let Some(browser) = sidebar.browser.upgrade() else {
                return;
            };
            clear(&list);
            list.set_tooltip_text(None);
            match browser.bookmarked_paths() {
                Ok(paths) if paths.is_empty() => hint(&list, tr("Перетащите папку сюда")),
                Ok(paths) => {
                    for path in paths {
                        let file = gio::File::for_path(path);
                        sidebar.row(
                            &list,
                            &filesystem::display_location(&file),
                            "folder-symbolic",
                            &file,
                            Kind::Folder,
                        );
                    }
                }
                Err(message) => {
                    hint(&list, tr("Не удалось загрузить закладки"));
                    list.set_tooltip_text(Some(&message));
                }
            }
            sidebar.restore_selection();
        });
        actions.add_action(&reload);
        pinned.insert_action_group("places", Some(&actions));
        reload.activate(None);

        // GDK also deserializes external text/uri-list offers as a FileList. Never request MOVE:
        // a drop on this section changes bookmarks, not the underlying files or directories.
        let formats = gdk::ContentFormats::builder()
            .add_type(gdk::FileList::static_type())
            .add_mime_type("text/uri-list")
            .build();
        let drop_target = gtk::DropTargetAsync::new(Some(formats), gdk::DragAction::COPY);
        let weak = self.browser.clone();
        drop_target.connect_drop(move |_, drop, _, _| {
            let weak = weak.clone();
            let drop = drop.clone();
            glib::spawn_future_local(async move {
                let paths = drop_folders(&drop).await;
                let result = if let Some(browser) = weak.upgrade() {
                    let result = paths
                        .and_then(|paths| browser.edit_bookmarks(|store| store.pin_all(&paths)));
                    if let Err(message) = &result
                        && let Some(tab) = browser.current_tab()
                    {
                        tab.bookmark_error(message);
                    }
                    result.is_ok()
                } else {
                    false
                };
                drop.finish(if result {
                    gdk::DragAction::COPY
                } else {
                    gdk::DragAction::empty()
                });
            });
            true
        });
        target.add_controller(drop_target);
    }
}

async fn drop_folders(drop: &gdk::Drop) -> Result<Vec<PathBuf>, String> {
    let value = drop
        .read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT)
        .await
        .map_err(|e| e.to_string())?;
    let list = value
        .get::<gdk::FileList>()
        .map_err(|e| e.to_string())?
        .files();
    if list.is_empty() || list.len() > crate::bookmarks::MAX_BOOKMARKS {
        return Err(tr("Недопустимое количество папок").to_owned());
    }
    let mut paths = Vec::new();
    for file in list {
        let path = file
            .path()
            .ok_or_else(|| tr("Можно закрепить только локальные папки").to_owned())?;
        let info = file
            .query_info_future(
                "standard::type",
                gio::FileQueryInfoFlags::NONE,
                glib::Priority::DEFAULT,
            )
            .await
            .map_err(|e| e.to_string())?;
        if info.file_type() != gio::FileType::Directory {
            return Err(tr("Можно закрепить только локальные папки").to_owned());
        }
        paths.push(path);
    }
    Ok(paths)
}
