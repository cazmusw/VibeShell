use super::*;

// This is a navigation preview, not a second file manager. Never populate a whole disk on expand.
const MAX_VISIBLE: usize = 32;
const MAX_INSPECTED: usize = 512;

impl Sidebar {
    pub(super) fn branch(
        self: &Rc<Self>,
        parent: &gtk::Box,
        row: &gtk::Box,
        title: &str,
        file: &gio::File,
    ) -> gtk::ToggleButton {
        let (button, children) = disclosure(parent, row, title);
        let pending: Rc<RefCell<Option<glib::JoinHandle<()>>>> = Rc::default();
        let cancel = pending.clone();
        children.add_weak_ref_notify_local(move || {
            if let Some(task) = cancel.take() {
                task.abort();
            }
        });
        let file = file.clone();
        let weak_children = children.downgrade();
        let sidebar = self.clone();
        button.connect_toggled(move |button| {
            let Some(children) = weak_children.upgrade() else {
                return;
            };
            let open = button.is_active();
            set_disclosure(button, open);
            if let Some(task) = pending.take() {
                task.abort();
            }
            clear(&children);
            children.set_tooltip_text(None);
            children.set_visible(open);
            if !open {
                sidebar.restore_selection();
                return;
            }
            hint(&children, tr("Загрузка…"));
            let file = file.clone();
            let children = weak_children.clone();
            let sidebar = sidebar.clone();
            pending.replace(Some(glib::spawn_future_local(async move {
                let listing = list_children(&file).await;
                let Some(children) = children.upgrade() else {
                    return;
                };
                clear(&children);
                match listing {
                    Ok((folders, more)) => {
                        if folders.is_empty() && !more {
                            hint(&children, tr("Нет вложенных папок"));
                        }
                        for (name, child) in folders {
                            sidebar.row(&children, &name, "folder-symbolic", &child, Kind::Folder);
                        }
                        if more {
                            let all = gtk::Button::with_label(tr("Открыть папку целиком"));
                            all.add_css_class("flat");
                            let weak = sidebar.browser.clone();
                            all.connect_clicked(move |_| {
                                if let Some(tab) = weak.upgrade().and_then(|b| b.current_tab()) {
                                    tab.open_directory(file.clone());
                                }
                            });
                            children.append(&all);
                        }
                    }
                    Err(error) => {
                        hint(&children, tr("Не удалось прочитать папку"));
                        children.set_tooltip_text(Some(&error.to_string()));
                    }
                }
                sidebar.restore_selection();
            })));
        });
        button
    }

    pub(super) fn volume_branch(
        self: &Rc<Self>,
        parent: &gtk::Box,
        row: &gtk::Box,
        title: &str,
    ) -> gtk::ToggleButton {
        let (button, children) = disclosure(parent, row, title);
        self.mounts(&children);
        let children = children.downgrade();
        let sidebar = self.clone();
        button.connect_toggled(move |button| {
            let open = button.is_active();
            set_disclosure(button, open);
            if let Some(children) = children.upgrade() {
                children.set_visible(open);
            }
            sidebar.restore_selection();
        });
        button.set_active(true);
        button
    }
}

fn set_disclosure(button: &gtk::ToggleButton, open: bool) {
    button.set_icon_name(if open {
        "go-down-symbolic"
    } else {
        "go-next-symbolic"
    });
    button.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
}

fn disclosure(parent: &gtk::Box, row: &gtk::Box, title: &str) -> (gtk::ToggleButton, gtk::Box) {
    let button = gtk::ToggleButton::new();
    button.add_css_class("flat");
    button.add_css_class("files-place-disclosure");
    button.set_width_request(DISCLOSURE_WIDTH);
    let text = format!("{}: {title}", tr("Вложенные папки"));
    button.set_tooltip_text(Some(&text));
    button.update_property(&[gtk::accessible::Property::Label(&text)]);
    set_disclosure(&button, false);
    row.prepend(&button);
    let children = gtk::Box::new(gtk::Orientation::Vertical, 0);
    children.add_css_class("files-place-children");
    children.set_margin_start(8);
    children.set_visible(false);
    parent.append(&children);
    (button, children)
}

async fn list_children(
    dir: &gio::File,
) -> Result<(Vec<(glib::GString, gio::File)>, bool), glib::Error> {
    let enumerator = dir
        .enumerate_children_future(
            "standard::name,standard::display-name,standard::type,standard::is-hidden",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT_IDLE,
        )
        .await?;
    let mut list = Vec::new();
    let mut inspected = 0;
    let more = 'read: loop {
        let batch = enumerator
            .next_files_future(32, glib::Priority::DEFAULT_IDLE)
            .await?;
        if batch.is_empty() {
            break false;
        }
        for item in batch {
            inspected += 1;
            if !item.is_hidden() && item.file_type() == gio::FileType::Directory {
                if list.len() == MAX_VISIBLE {
                    break 'read true;
                }
                list.push((item.display_name(), dir.child(item.name())));
            }
            if inspected >= MAX_INSPECTED {
                break 'read true;
            }
        }
    };
    list.sort_by_cached_key(|(name, _)| glib::FilenameCollationKey::from(name.as_str()));
    Ok((list, more))
}
