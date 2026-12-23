use super::*;

pub(super) fn named_collection(app: &Rc<App>) {
    let Some(parent) = app.window.upgrade() else {
        return;
    };
    let paths = app
        .catalog
        .selected()
        .into_iter()
        .map(|e| e.path)
        .collect::<Vec<_>>();
    if paths.is_empty() {
        return;
    }
    let window = gtk::Window::builder()
        .transient_for(&parent)
        .destroy_with_parent(true)
        .modal(true)
        .default_width(420)
        .title(t("Мои коллекции", "My collections"))
        .build();
    window.add_css_class("mosaic-surface");
    window.add_css_class("mosaic-settings");
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    pad(&body, 12);
    window.set_child(Some(&body));
    let names = app
        .state
        .borrow()
        .collections
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    let combo = gtk::DropDown::from_strings(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let name = gtk::Entry::builder()
        .max_length(60)
        .placeholder_text(t("Название коллекции", "Collection name"))
        .build();
    body.append(&name);
    if !names.is_empty() {
        body.append(&combo);
        name.set_text(&names[0]);
    }
    let en = name.downgrade();
    combo.connect_selected_notify(move |c| {
        if let (Some(s), Some(e)) = (names.get(c.selected() as usize), en.upgrade()) {
            e.set_text(s);
        }
    });
    for (add_it, label) in [
        (true, t("Добавить выбранные", "Add selected items")),
        (false, t("Исключить из коллекции", "Remove from collection")),
    ] {
        let b = action(label);
        body.append(&b);
        let a = Rc::downgrade(app);
        let en = name.clone();
        let paths = paths.clone();
        let dialog = window.downgrade();
        b.connect_clicked(move |_| {
            let name = en.text().trim().to_string();
            if name.is_empty() {
                return;
            }
            if let Some(app) = a.upgrade() {
                let name = name.clone();
                let paths = paths.clone();
                let dialog = dialog.clone();
                app.edit(
                    move |index| {
                        if add_it {
                            index.collections.entry(name).or_default().extend(paths);
                        } else if let Some(c) = index.collections.get_mut(&name) {
                            for path in paths {
                                c.remove(&path);
                            }
                            if c.is_empty() {
                                index.collections.remove(&name);
                            }
                        }
                        Ok(())
                    },
                    move |_| {
                        if let Some(w) = dialog.upgrade() {
                            w.close()
                        }
                    },
                );
            }
        });
    }
    window.present();
}
pub(super) fn delete_managed(app: &Rc<App>) {
    let Some(parent) = app.window.upgrade() else {
        return;
    };
    let Some(entry) = app.catalog.selected().into_iter().next() else {
        return;
    };
    if !app.state.borrow().managed.contains(&entry.path) {
        return;
    }
    let dialog = gtk::AlertDialog::builder()
        .message(t(
            "Удалить личную копию Mosaic?",
            "Delete this Mosaic-owned copy?",
        ))
        .detail(format!(
            "{}\n{}",
            entry.path.display(),
            t(
                "Исходный файл выбранного импорта и файлы Steam сохранятся.",
                "The original import source and Steam files will be kept."
            )
        ))
        .buttons([t("Отмена", "Cancel"), t("Удалить копию", "Delete copy")])
        .cancel_button(0)
        .default_button(0)
        .build();
    let weak = Rc::downgrade(app);
    let cfg = app.config.clone();
    glib::spawn_future_local(async move {
        if dialog.choose_future(Some(&parent)).await != Ok(1) {
            return;
        }
        let result = gio::spawn_blocking(move || {
            super::super::engine::transfers::remove_copy(
                &super::super::engine::transfers::managed_root(),
                &cfg,
                &entry.path,
            )
        })
        .await;
        if let Some(app) = weak.upgrade() {
            match result {
                Ok(Ok(())) => app.refresh(),
                Ok(Err(e)) => app.status.set_text(&e.to_string()),
                Err(_) => app
                    .status
                    .set_text(t("Удаление прервано", "Removal interrupted")),
            }
        }
    });
}

pub(super) fn trust(app: &Rc<App>, path: PathBuf) {
    let weak = Rc::downgrade(app);
    glib::spawn_future_local(async move {
        let inspect = path.clone();
        let Ok(trusted) =
            gio::spawn_blocking(move || super::super::live::web_trusted(&inspect)).await
        else {
            return;
        };
        let Some(app) = weak.upgrade() else { return };
        let Some(win) = app.window.upgrade() else {
            return;
        };
        let message = if trusted {
            t(
                "Отозвать разрешение для этой версии?",
                "Revoke trust for this version?",
            )
        } else {
            t(
                "Разрешить автономный Web-проект?",
                "Allow this offline web project?",
            )
        };
        let detail = if trusted {
            t(
                "Для следующего запуска проекту вновь понадобится ваше разрешение.",
                "The project will need permission on its next launch.",
            )
        } else {
            t(
                "Выбранный проект сможет выполнять HTML и JavaScript в изолированном проигрывателе без сети. Изменённой версии потребуется новое разрешение.",
                "This version can run HTML and JavaScript in the sandboxed, offline player. Modified projects require a new grant.",
            )
        };
        let yes = if trusted {
            t("Отозвать", "Revoke")
        } else {
            t("Разрешить эту версию", "Allow this version")
        };
        let dialog = gtk::AlertDialog::builder()
            .message(message)
            .detail(format!("{detail}\n{}", path.display()))
            .buttons([t("Отмена", "Cancel"), yes])
            .cancel_button(0)
            .default_button(0)
            .build();
        if dialog.choose_future(Some(&win)).await != Ok(1) {
            return;
        }
        let result =
            gio::spawn_blocking(move || super::super::live::web_trust(&path, !trusted)).await;
        match result {
            Ok(Ok(())) => {
                app.status.set_text(if trusted {
                    t("Разрешение отозвано.", "Permission revoked.")
                } else {
                    t(
                        "Эта версия разрешена для автономного просмотра.",
                        "This version is allowed for offline playback.",
                    )
                });
                app.refresh();
            }
            Ok(Err(e)) => app.status.set_text(&e.to_string()),
            Err(_) => app
                .status
                .set_text(t("Операция прервана", "Operation interrupted")),
        }
    });
}

pub(super) fn context(anchor: &gtk::Widget, x: f64, y: f64) {
    let model = gio::Menu::new();
    for (id, label) in [
        (
            "choose",
            t("Выбрать для предпросмотра", "Select for preview"),
        ),
        ("favorite", t("Изменить избранное", "Toggle favorite")),
        ("collection", t("В коллекцию…", "Organize collection…")),
        ("properties", t("Свойства проекта…", "Project properties…")),
        ("folder", t("Открыть папку", "Open folder")),
        ("remove", t("Убрать ссылку", "Remove reference")),
        ("delete", t("Удалить личную копию…", "Delete managed copy…")),
    ] {
        model.append(Some(label), Some(&format!("wall.{id}")));
    }
    let pop = gtk::PopoverMenu::from_model(Some(&model));
    pop.set_parent(anchor);
    pop.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    pop.connect_closed(|menu| {
        let menu = menu.clone();
        glib::idle_add_local_once(move || {
            if menu.parent().is_some() {
                menu.unparent()
            }
        });
    });
    pop.popup();
}
