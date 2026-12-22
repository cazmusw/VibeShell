use super::*;

fn display_size(bytes: u64) -> String {
    if crate::locale::current() == crate::locale::Language::English {
        return glib::format_size(bytes).into();
    }
    let mut value = bytes as f64;
    let mut unit = "Б";
    for next in ["КБ", "МБ", "ГБ", "ТБ", "ПБ", "ЭБ"] {
        if value < 1000.0 {
            break;
        }
        value /= 1000.0;
        unit = next;
    }
    if unit == "Б" {
        format!("{bytes} Б")
    } else {
        format!("{value:.1} {unit}").replace('.', ",")
    }
}

fn command(icon: &str, title: &str) -> gtk::Button {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    row.append(&gtk::Image::from_icon_name(icon));
    row.append(&gtk::Label::new(Some(title)));
    gtk::Button::builder().child(&row).build()
}

fn column(
    view: &gtk::ColumnView,
    title: &str,
    width: i32,
    numeric: bool,
    value: fn(&Member) -> String,
) {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, obj| {
        let row = obj.downcast_ref::<gtk::ListItem>().unwrap();
        let cell = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        if width == 0 {
            cell.append(&gtk::Image::new());
        }
        let label = gtk::Label::builder()
            .hexpand(true)
            .xalign(if numeric { 1.0 } else { 0.0 })
            .ellipsize(pango::EllipsizeMode::Middle)
            .build();
        cell.append(&label);
        row.set_child(Some(&cell));
    });
    factory.connect_bind(move |_, obj| {
        let row = obj.downcast_ref::<gtk::ListItem>().unwrap();
        let Some(item) = row.item().and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };
        let entry = item.borrow::<Member>();
        let cell = row.child().unwrap();
        let label = cell.last_child().and_downcast::<gtk::Label>().unwrap();
        label.set_text(&value(&entry));
        cell.set_tooltip_text(Some(&entry.path.to_string_lossy()));
        if let Some(icon) = cell.first_child().and_downcast::<gtk::Image>() {
            if entry.directory {
                crate::inspector::set_folder(&icon);
            } else {
                let (mime, _) = gio::content_type_guess(Some(&entry.path), None);
                icon.set_from_gicon(&gio::content_type_get_symbolic_icon(&mime));
            }
        }
    });
    let col = gtk::ColumnViewColumn::new(Some(title), Some(factory));
    col.set_resizable(true);
    if width == 0 {
        col.set_expand(true);
    } else {
        col.set_fixed_width(width);
    }
    view.append_column(&col);
}

pub(super) fn viewer(
    parent: &gtk::Window,
    path: PathBuf,
    entries: Vec<Member>,
    copies: OpenCopies,
    refresh: ArchiveRefresh,
) {
    let title = tr("Архив · {name}").replace("{name}", &glib::filename_display_basename(&path));
    let window = dialog(parent, &title, 810);
    window.set_default_height(486);
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    toolbar.add_css_class("files-toolbar");
    let unpack = command("document-save-symbolic", tr("Распаковать…"));
    unpack.set_tooltip_text(Some(tr("Распаковать архив (Ctrl+E)")));
    let open = command("document-open-symbolic", tr("Открыть файл"));
    open.set_tooltip_text(Some(tr(
        "Открыть временную копию в приложении по умолчанию",
    )));
    toolbar.append(&unpack);
    toolbar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    toolbar.append(&open);
    let search = gtk::SearchEntry::builder()
        .placeholder_text(tr("Поиск в архиве"))
        .hexpand(true)
        .build();
    search.set_max_width_chars(28);
    search.set_halign(gtk::Align::End);
    toolbar.append(&search);
    panel.append(&toolbar);

    let total = entries.len();
    let bytes = entries
        .iter()
        .fold(0u64, |sum, e| sum.saturating_add(e.size));
    let model = gio::ListStore::new::<glib::BoxedAnyObject>();
    model.extend_from_slice(
        &entries
            .into_iter()
            .map(glib::BoxedAnyObject::new)
            .collect::<Vec<_>>(),
    );
    let filtered = gtk::FilterListModel::new(Some(model), None::<gtk::Filter>);
    let selection = gtk::SingleSelection::new(Some(filtered.clone()));
    let view = gtk::ColumnView::new(Some(selection.clone()));
    view.set_show_column_separators(false);
    view.add_css_class("files-list");
    column(&view, tr("Имя"), 0, false, |e| {
        glib::filename_display_basename(&e.path).into()
    });
    column(&view, tr("Папка"), 200, false, |e| {
        e.path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map_or_else(|| "—".into(), |p| p.display().to_string())
    });
    column(&view, tr("Размер"), 120, true, |e| {
        if e.directory {
            tr("папка").into()
        } else {
            display_size(e.size)
        }
    });
    column(&view, tr("Сжато"), 120, true, |e| {
        if e.directory {
            "—".into()
        } else {
            display_size(e.compressed)
        }
    });
    let scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .child(&view)
        .build();
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&scroll));
    let empty = gtk::Label::new(Some(if total == 0 {
        tr("Архив пуст")
    } else {
        tr("Ничего не найдено")
    }));
    empty.add_css_class("dim-label");
    empty.set_can_target(false);
    empty.set_visible(total == 0);
    overlay.add_overlay(&empty);
    panel.append(&overlay);
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    footer.add_css_class("files-status");
    let count = gtk::Label::new(None);
    let status = gtk::Label::builder()
        .hexpand(true)
        .xalign(1.0)
        .ellipsize(pango::EllipsizeMode::Middle)
        .build();
    status.set_text(&tr("Без сжатия: {size}").replace("{size}", &display_size(bytes)));
    footer.append(&count);
    footer.append(&status);
    panel.append(&footer);
    count.set_text(&tr("Объектов: {count}").replace("{count}", &total.to_string()));
    search.connect_changed(move |field| {
        let query = field.text().trim().to_lowercase();
        let filter = gtk::CustomFilter::new(move |obj| {
            let item = obj.downcast_ref::<glib::BoxedAnyObject>().unwrap();
            item.borrow::<Member>()
                .path
                .to_string_lossy()
                .to_lowercase()
                .contains(&query)
        });
        filtered.set_filter(Some(&filter));
        empty.set_visible(filtered.n_items() == 0);
        let visible = filtered.n_items();
        let summary = if visible as usize == total {
            total.to_string()
        } else {
            format!("{visible} / {total}")
        };
        count.set_text(&tr("Объектов: {count}").replace("{count}", &summary));
    });
    let table = view.downgrade();
    search.connect_stop_search(move |field| {
        field.set_text("");
        if let Some(table) = table.upgrade() {
            table.grab_focus();
        }
    });
    let table = view.downgrade();
    let activate = open.downgrade();
    search.connect_activate(move |_| {
        if let Some(button) = activate.upgrade()
            && button.is_sensitive()
        {
            if let Some(table) = table.upgrade() {
                table.grab_focus();
            }
            button.emit_clicked();
        }
    });
    let field = search.downgrade();
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, state| {
        if state.contains(gdk::ModifierType::CONTROL_MASK)
            && key == gdk::Key::f
            && let Some(field) = field.upgrade()
        {
            field.grab_focus();
            field.select_region(0, -1);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    let open_button = open.downgrade();
    let update_open = move |selection: &gtk::SingleSelection| {
        if let Some(button) = open_button.upgrade() {
            button.set_sensitive(
                selection
                    .selected_item()
                    .and_downcast::<glib::BoxedAnyObject>()
                    .is_some_and(|item| !item.borrow::<Member>().directory),
            );
        }
    };
    update_open(&selection);
    selection.connect_selected_item_notify(update_open);
    let weak = window.downgrade();
    let open_archive = path.clone();
    let active = selection.clone();
    open.connect_clicked(move |_| {
        let (Some(window), Some(entry)) = (
            weak.upgrade(),
            active
                .selected_item()
                .and_downcast::<glib::BoxedAnyObject>(),
        ) else {
            return;
        };
        let entry = entry.borrow::<Member>();
        if entry.directory {
            return;
        }
        let path = open_archive.clone();
        let entry = entry.clone();
        let copies = copies.clone();
        let cache = glib::user_cache_dir().join("mosaic-files/archive");
        job(
            &window,
            tr("Подготовка файла…"),
            move |cancel| archive_io::stage_member(&path, &entry, &cache, cancel),
            move |window, result| match result {
                Ok((temp, path)) => {
                    copies.borrow_mut().push(temp);
                    let parent = window.downgrade();
                    let window = window.downgrade();
                    glib::spawn_future_local(async move {
                        let file = gio::File::for_path(path);
                        if let Some(path) = windows_launch::executable(&file) {
                            if let Err(error) = windows_launch::launch(&path, parent).await
                                && let Some(window) = window.upgrade()
                            {
                                diagnostics::event("files", "windows_launch_failed", error.code());
                                gtk::AlertDialog::builder()
                                    .message(tr("Не удалось запустить Windows-приложение"))
                                    .detail(error.message())
                                    .modal(true)
                                    .build()
                                    .show(Some(&window));
                            }
                            return;
                        }
                        let context =
                            gdk::Display::default().map(|display| display.app_launch_context());
                        if gio::AppInfo::launch_default_for_uri_future(
                            &file.uri(),
                            context.as_ref(),
                        )
                        .await
                        .is_err()
                            && let Some(window) = window.upgrade()
                        {
                            error_dialog(&window, Error::Io);
                        }
                    });
                }
                Err(error) => error_dialog(window, error),
            },
        );
    });
    let open = open.downgrade();
    view.connect_activate(move |_, position| {
        selection.set_selected(position);
        if let Some(button) = open.upgrade()
            && button.is_sensitive()
        {
            button.emit_clicked();
        }
    });

    let weak = window.downgrade();
    let label = status.downgrade();
    unpack.connect_clicked(move |_| {
        let Some(window) = weak.upgrade() else {
            return;
        };
        let refresh = refresh.clone();
        let label = label.clone();
        unpack_to_folder(&window, path.clone(), move |path| {
            refresh(path);
            if let Some(label) = label.upgrade() {
                label.set_text(
                    &tr("Распаковано в «{path}»")
                        .replace("{path}", &glib::filename_display_basename(path)),
                );
            }
        });
    });
    let action = gio::SimpleAction::new("extract", None);
    let button = unpack.downgrade();
    action.connect_activate(move |_, _| {
        if let Some(button) = button.upgrade() {
            button.emit_clicked();
        }
    });
    let actions = gio::SimpleActionGroup::new();
    actions.add_action(&action);
    window.insert_action_group("archive", Some(&actions));
    let shortcuts = gtk::ShortcutController::new();
    shortcuts.set_scope(gtk::ShortcutScope::Managed);
    shortcuts.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>e"),
        Some(gtk::NamedAction::new("archive.extract")),
    ));
    window.add_controller(shortcuts);
    window.set_child(Some(&panel));
    window.present();
}
