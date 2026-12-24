use super::{
    actions, commands,
    prefs::{Prefs, Theme},
    shell::Window,
    table::{COLS, label},
    tr,
};
use gtk::prelude::*;
use std::rc::Rc;
fn dialog(w: &Window, title: &str) -> (gtk::Window, gtk::Box) {
    let win = gtk::Window::builder()
        .transient_for(w.base())
        .application(&w.app().gtk)
        .title(title)
        .default_width(510)
        .default_height(440)
        .build();
    win.add_css_class("archive-dialog");
    let keys = gtk::EventControllerKey::new();
    let weak = win.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape {
            if let Some(w) = weak.upgrade() {
                w.close();
            }
            gtk::glib::Propagation::Stop
        } else {
            gtk::glib::Propagation::Proceed
        }
    });
    win.add_controller(keys);
    let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
    for f in [
        gtk::prelude::WidgetExt::set_margin_bottom,
        gtk::prelude::WidgetExt::set_margin_top,
        gtk::prelude::WidgetExt::set_margin_start,
        gtk::prelude::WidgetExt::set_margin_end,
    ] {
        f(&b, 12)
    }
    let sc = gtk::ScrolledWindow::builder()
        .child(&b)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .build();
    win.set_child(Some(&sc));
    (win, b)
}
pub fn prompt(
    w: &Rc<Window>,
    title: &str,
    value: &str,
    done: impl FnOnce(&Rc<Window>, String) + 'static,
) {
    let (win, b) = dialog(w, title);
    win.set_default_size(420, 130);
    win.set_modal(true);
    let e = gtk::Entry::builder()
        .text(value)
        .activates_default(true)
        .build();
    e.update_property(&[gtk::accessible::Property::Label(title)]);
    b.append(&e);
    let apply = gtk::Button::with_label("OK");
    let cancel = gtk::Button::with_label(tr("Отмена", "Cancel"));
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.set_halign(gtk::Align::End);
    row.append(&apply);
    row.append(&cancel);
    let cancel_window = win.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(w) = cancel_window.upgrade() {
            w.close();
        }
    });
    b.append(&row);
    win.set_default_widget(Some(&apply));
    let weak = Rc::downgrade(w);
    let close = win.downgrade();
    let done = std::cell::RefCell::new(Some(done));
    apply.connect_clicked(move |_| {
        if let (Some(w), Some(f)) = (weak.upgrade(), done.take()) {
            f(&w, e.text().to_string());
            if let Some(c) = close.upgrade() {
                c.close();
            }
        }
    });
    win.present();
}
pub fn locations(w: &Rc<Window>, recent: bool) {
    let (win, b) = dialog(
        w,
        commands::title(if recent { "recent" } else { "favorites" }),
    );
    let a = w.app();
    let paths = if recent {
        a.prefs.borrow().recent.clone()
    } else {
        a.prefs.borrow().favorites.clone()
    };
    if paths.is_empty() {
        b.append(&label(if recent {
            tr(
                "История пуста. Запись включается в параметрах интерфейса.",
                "No history. Recording is opt-in in interface settings.",
            )
        } else {
            tr("Избранных расположений пока нет.", "No favorites yet.")
        }));
    }
    for path in paths {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let name = gtk::Button::new();
        let l = label(&path.display().to_string());
        name.set_child(Some(&l));
        name.set_hexpand(true);
        let p = path.clone();
        let weak = Rc::downgrade(w);
        let exit = win.downgrade();
        name.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                w.open(super::data::Source::plain(p.clone()));
                if let Some(s) = exit.upgrade() {
                    s.close();
                }
            }
        });
        line.append(&name);
        let rem = gtk::Button::from_icon_name("list-remove-symbolic");
        rem.set_tooltip_text(Some(tr("Удалить из списка", "Remove from list")));
        let ww = Rc::downgrade(w);
        let refline = line.downgrade();
        rem.connect_clicked(move |_| {
            if let Some(w) = ww.upgrade() {
                let a = w.app();
                if recent {
                    a.prefs.borrow_mut().recent.retain(|v| v != &path);
                } else {
                    a.prefs.borrow_mut().favorites.retain(|v| v != &path);
                }
                a.save();
                if let Some(r) = refline.upgrade() {
                    r.set_visible(false);
                }
            }
        });
        line.append(&rem);
        b.append(&line);
    }
    win.present();
}
fn check(box_: &gtk::Box, txt: &str, initial: bool, f: impl Fn(bool) + 'static) {
    let b = gtk::CheckButton::with_label(txt);
    b.set_active(initial);
    b.connect_toggled(move |b| f(b.is_active()));
    box_.append(&b);
}
fn frame(parent: &gtk::Box, title: &str) -> gtk::Box {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 5);
    body.set_margin_start(6);
    body.set_margin_end(6);
    body.set_margin_top(6);
    body.set_margin_bottom(6);
    let frame = gtk::Frame::new(Some(title));
    frame.set_child(Some(&body));
    frame.add_css_class("archive-dialog-group");
    parent.append(&frame);
    body
}
fn dropdown(parent: &gtk::Box, title: &str, values: &[&str], initial: u32) -> gtk::DropDown {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let title_label = label(title);
    title_label.set_hexpand(true);
    let control = gtk::DropDown::from_strings(values);
    control.set_selected(initial);
    control.update_property(&[
        gtk::accessible::Property::Label(title),
        gtk::accessible::Property::Description(title),
    ]);
    control.update_relation(&[gtk::accessible::Relation::LabelledBy(&[title_label
        .upcast_ref::<gtk::Accessible>(
    )])]);
    row.append(&title_label);
    row.append(&control);
    parent.append(&row);
    control
}
pub fn themes(w: &Rc<Window>) {
    let (win, body) = dialog(w, commands::title("themes"));
    win.set_modal(true);
    win.set_default_size(360, 170);
    let app = w.app();
    let list = gtk::DropDown::from_strings(&["Classic Light", "Classic Dark", "System"]);
    list.set_selected(match app.prefs.borrow().theme {
        Theme::ClassicLight => 0,
        Theme::ClassicDark => 1,
        Theme::System => 2,
    });
    list.update_property(&[gtk::accessible::Property::Label(tr("Тема", "Theme"))]);
    body.append(&list);
    let ok = gtk::Button::with_label("OK");
    let cancel = gtk::Button::with_label(tr("Отмена", "Cancel"));
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    buttons.set_halign(gtk::Align::End);
    buttons.append(&ok);
    buttons.append(&cancel);
    body.append(&buttons);
    let close = win.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(w) = close.upgrade() {
            w.close();
        }
    });
    let close = win.downgrade();
    ok.connect_clicked(move |_| {
        let theme = match list.selected() {
            1 => Theme::ClassicDark,
            2 => Theme::System,
            _ => Theme::ClassicLight,
        };
        let mut next = app.prefs.borrow().clone();
        next.theme = theme;
        if let Err(e) = next.save() {
            if let Some(parent) = close.upgrade() {
                gtk::AlertDialog::builder()
                    .modal(true)
                    .message(tr("Не удалось сохранить тему", "Could not save theme"))
                    .detail(e.to_string())
                    .build()
                    .show(Some(&parent));
            }
            return;
        }
        app.prefs.replace(next);
        super::apply_theme(theme);
        if let Some(w) = close.upgrade() {
            w.close();
        }
    });
    win.set_default_widget(Some(&ok));
    win.present();
}
fn integration_preferences() -> Option<gtk::gio::Settings> {
    let parent = gtk::gio::SettingsSchemaSource::default();
    let own = option_env!("MOSAIC_ARCHIVE_SCHEMA_DIR").and_then(|path| {
        gtk::gio::SettingsSchemaSource::from_directory(path, parent.as_ref(), true).ok()
    });
    let schema = own
        .or(parent)?
        .lookup("org.mosaic.Archive.Integration", true)?;
    Some(gtk::gio::Settings::new_full(
        &schema,
        None::<&gtk::gio::SettingsBackend>,
        None,
    ))
}
/// Build the interface pages inside the same classic settings notebook as the
/// real engine settings. Nothing is written until the enclosing OK callback.
pub fn settings(w: &Rc<Window>, page: u32) {
    let app = w.app();
    let parent = w.clone();
    let initial = app.prefs.borrow().clone();
    app.dialogs.settings_with_ui(w.base(), move |_, pages| {
        let draft = Rc::new(std::cell::RefCell::new(initial.clone()));
        let appearance = frame(pages.general, tr("Оформление", "Appearance"));
        let theme = dropdown(
            &appearance,
            tr("Тема", "Theme"),
            &["Classic Light", "Classic Dark", "System"],
            match initial.theme {
                Theme::ClassicLight => 0,
                Theme::ClassicDark => 1,
                Theme::System => 2,
            },
        );
        let d = draft.clone();
        theme.connect_selected_notify(move |s| {
            d.borrow_mut().theme = match s.selected() {
                1 => Theme::ClassicDark,
                2 => Theme::System,
                _ => Theme::ClassicLight,
            }
        });
        let language = dropdown(
            &appearance,
            tr("Язык", "Language"),
            &[tr("Системный", "System"), "Русский", "English"],
            match initial.language {
                Some(false) => 1,
                Some(true) => 2,
                None => 0,
            },
        );
        let d = draft.clone();
        language.connect_selected_notify(move |s| {
            d.borrow_mut().language = match s.selected() {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            }
        });
        let restart = label(tr(
            "Язык применяется при следующем запуске приложения.",
            "Language takes effect on the next application launch.",
        ));
        restart.set_wrap(true);
        appearance.append(&restart);
        let sizes = dropdown(
            &appearance,
            tr("Размер значков", "Icon size"),
            &["32 px", "36 px", "40 px"],
            if initial.toolbar_icon_size <= 32 {
                0
            } else if initial.toolbar_icon_size >= 40 {
                2
            } else {
                1
            },
        );
        let d = draft.clone();
        sizes.connect_selected_notify(move |s| {
            let mut p = d.borrow_mut();
            p.toolbar_icon_size = [32, 36, 40][s.selected().min(2) as usize];
            p.small = false;
        });
        let d = draft.clone();
        check(
            &appearance,
            tr("Только значки панели", "Toolbar icons only"),
            initial.icons,
            move |v| d.borrow_mut().icons = v,
        );
        let session = frame(pages.general, tr("Сеанс", "Session"));
        let d = draft.clone();
        check(
            &session,
            tr("Показывать единственную вкладку", "Show single tab"),
            initial.show_single_tab,
            move |v| d.borrow_mut().show_single_tab = v,
        );
        let d = draft.clone();
        check(
            &session,
            tr("Восстанавливать открытые архивы", "Restore open archives"),
            initial.restore,
            move |v| d.borrow_mut().restore = v,
        );
        let d = draft.clone();
        check(
            &session,
            tr("Записывать недавние архивы", "Remember recent archives"),
            initial.recent_on,
            move |v| d.borrow_mut().recent_on = v,
        );
        let toolbar = frame(pages.general, tr("Панель инструментов", "Toolbar"));
        let summary = gtk::Label::builder().wrap(true).xalign(0.).build();
        let set_summary = |lab: &gtk::Label, ids: &[String]| {
            lab.set_text(
                &ids.iter()
                    .map(|k| commands::title(k))
                    .collect::<Vec<_>>()
                    .join("  ›  "),
            );
        };
        set_summary(&summary, &initial.toolbar);
        toolbar.append(&summary);
        let keys = [
            "add", "extract", "test", "preview", "remove", "find", "wizard", "info", "repair",
            "comment", "sfx", "convert", "open", "create", "checksum", "jobs", "advanced",
        ];
        let captions = keys.map(commands::title);
        let pick = dropdown(&toolbar, tr("Команда", "Command"), &captions, 0);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        for (op, caption) in [
            ("toggle", tr("Показать / скрыть", "Show / hide")),
            ("left", tr("Раньше", "Earlier")),
            ("right", tr("Позже", "Later")),
            ("reset", tr("Сброс", "Reset")),
        ] {
            let button = gtk::Button::with_label(caption);
            let d = draft.clone();
            let pick = pick.clone();
            let summary = summary.clone();
            button.connect_clicked(move |_| {
                let mut p = d.borrow_mut();
                let Some(&key) = keys.get(pick.selected() as usize) else {
                    return;
                };
                let idx = p.toolbar.iter().position(|v| v == key);
                match (op, idx) {
                    ("toggle", Some(i)) => {
                        p.toolbar.remove(i);
                    }
                    ("toggle", None) => p.toolbar.push(key.into()),
                    ("left", Some(i)) if i > 0 => p.toolbar.swap(i - 1, i),
                    ("right", Some(i)) if i + 1 < p.toolbar.len() => p.toolbar.swap(i, i + 1),
                    ("reset", _) => p.toolbar = Prefs::default().toolbar,
                    _ => {}
                }
                set_summary(&summary, &p.toolbar);
            });
            buttons.append(&button);
        }
        toolbar.append(&buttons);
        let keyboard = frame(pages.general, tr("Сочетания клавиш", "Keyboard shortcuts"));
        let names = commands::COMMANDS
            .iter()
            .map(|c| commands::title(c.0))
            .collect::<Vec<_>>();
        let key_command = dropdown(&keyboard, tr("Команда", "Command"), &names, 0);
        let key_entry = gtk::Entry::new();
        key_entry.update_property(&[gtk::accessible::Property::Label(tr(
            "Сочетание клавиш",
            "Keyboard shortcut",
        ))]);
        key_entry.set_placeholder_text(Some("<Control><Shift>e"));
        keyboard.append(&key_entry);
        let display = {
            let d = draft.clone();
            let entry = key_entry.clone();
            move |pick: &gtk::DropDown| {
                if let Some(c) = commands::COMMANDS.get(pick.selected() as usize) {
                    entry.set_text(d.borrow().keys.get(c.0).map(String::as_str).unwrap_or(c.4));
                }
            }
        };
        display(&key_command);
        key_command.connect_selected_notify(display);
        let assign = gtk::Button::with_label(tr("Назначить сочетание", "Assign shortcut"));
        let error = label("");
        let e = error.clone();
        let d = draft.clone();
        assign.connect_clicked(move |_| {
            let Some(c) = commands::COMMANDS.get(key_command.selected() as usize) else {
                return;
            };
            let value = key_entry.text().trim().to_owned();
            let parsed = gtk::accelerator_parse(&value);
            let mut p = d.borrow_mut();
            if !value.is_empty()
                && (parsed.is_none()
                    || commands::COMMANDS
                        .iter()
                        .filter(|cmd| cmd.0 != c.0)
                        .any(|cmd| {
                            let value = p.keys.get(cmd.0).map(String::as_str).unwrap_or(cmd.4);
                            !value.is_empty() && gtk::accelerator_parse(value) == parsed
                        }))
            {
                e.set_text(tr(
                    "Недопустимое или занятое сочетание",
                    "Invalid or conflicting shortcut",
                ));
                return;
            }
            p.keys.insert(c.0.into(), value);
            e.set_text(tr("Будет применено после OK", "Will apply after OK"));
        });
        keyboard.append(&assign);
        keyboard.append(&error);
        let views = frame(pages.file_list, tr("Представление", "View"));
        let mode = dropdown(
            &views,
            tr("Режим", "Mode"),
            &[
                tr("Таблица", "Details"),
                tr("Компактно", "Compact"),
                tr("Список", "List"),
                tr("Мелкие значки", "Small icons"),
                tr("Средние значки", "Medium icons"),
                tr("Крупные значки", "Large icons"),
                tr("Дерево", "Tree"),
            ],
            initial.mode.min(6),
        );
        let d = draft.clone();
        mode.connect_selected_notify(move |w| d.borrow_mut().mode = w.selected().min(6));
        let d = draft.clone();
        check(
            &views,
            tr("Дерево каталогов", "Directory tree"),
            initial.tree,
            move |v| d.borrow_mut().tree = v,
        );
        let d = draft.clone();
        check(
            &views,
            tr("Панель сведений", "Details pane"),
            initial.details,
            move |v| d.borrow_mut().details = v,
        );
        let cols = frame(pages.file_list, tr("Столбцы таблицы", "Table columns"));
        for (k, ru, en, _) in COLS.iter().copied().filter(|x| x.0 != "name") {
            let d = draft.clone();
            check(
                &cols,
                tr(ru, en),
                initial.columns.iter().any(|v| v == k),
                move |v| {
                    let mut p = d.borrow_mut();
                    p.columns.retain(|p| p != k);
                    if v {
                        p.columns.push(k.into());
                    }
                },
            );
        }
        let integration = frame(
            pages.integration,
            tr("Интеграция с Mosaic Files", "Mosaic Files integration"),
        );
        let integration_settings = integration_preferences();
        let file_actions = gtk::CheckButton::with_label(tr(
            "Команды архиватора в контекстном меню",
            "Archive commands in the file manager context menu",
        ));
        let prefer_mosaic = gtk::CheckButton::with_label(tr(
            "Предпочитать Mosaic Archive Manager для известных архивов",
            "Prefer Mosaic Archive Manager for known archives",
        ));
        for (b, key) in [
            (&file_actions, "file-actions"),
            (&prefer_mosaic, "prefer-mosaic"),
        ] {
            if let Some(settings) = integration_settings.as_ref() {
                b.set_active(settings.boolean(key));
                b.set_sensitive(settings.is_writable(key));
            } else {
                b.set_sensitive(false);
                b.set_tooltip_text(Some(tr(
                    "Схема интеграции отсутствует в пакете",
                    "Integration schema is not installed",
                )));
            }
            integration.append(b);
        }
        let associations = gtk::Button::with_label(tr(
            "Системные файловые ассоциации…",
            "System file associations…",
        ));
        let weak = Rc::downgrade(&parent);
        associations.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                actions::run(&w, "associations");
            }
        });
        pages.integration.append(&associations);
        pages.notebook.set_current_page(Some(page.min(6)));
        let app = parent.app();
        Box::new(move || {
            let old = app.prefs.borrow().clone();
            let edit = draft.borrow();
            let mut next = old.clone();
            next.theme = edit.theme;
            next.language = edit.language;
            next.show_single_tab = edit.show_single_tab;
            next.toolbar_icon_size = edit.toolbar_icon_size;
            next.icons = edit.icons;
            next.small = edit.small;
            next.toolbar.clone_from(&edit.toolbar);
            next.columns.clone_from(&edit.columns);
            next.keys.clone_from(&edit.keys);
            next.tree = edit.tree;
            next.details = edit.details;
            next.mode = edit.mode;
            next.restore = edit.restore;
            next.recent_on = edit.recent_on;
            if !next.restore {
                next.session.clear();
            }
            if !next.recent_on {
                next.recent.clear();
            }
            next.save()?;
            if let Some(settings) = integration_settings.as_ref() {
                settings.delay();
                for (b, key) in [
                    (&file_actions, "file-actions"),
                    (&prefer_mosaic, "prefer-mosaic"),
                ] {
                    if b.is_sensitive()
                        && let Err(e) = settings.set_boolean(key, b.is_active())
                    {
                        settings.revert();
                        old.save()?;
                        return Err(std::io::Error::other(e));
                    }
                }
                settings.apply();
            }
            let theme = next.theme;
            let mode = next.mode;
            app.prefs.replace(next);
            super::apply_theme(theme);
            app.accels();
            for w in app.windows.borrow().iter() {
                w.update_tab_visibility();
                w.mode.set_selected(mode);
                w.toolbar();
                w.render();
            }
            app.session();
            Ok(())
        })
    });
}
pub fn shortcuts(w: &Rc<Window>) {
    let (win, body) = dialog(w, commands::title("shortcuts"));
    win.set_modal(true);
    let app = w.app();
    for c in commands::COMMANDS {
        let p = app.prefs.borrow();
        let key = p.keys.get(c.0).map(String::as_str).unwrap_or(c.4);
        if !key.is_empty() {
            body.append(&label(&format!("{}: {}", commands::title(c.0), key)));
        }
    }
    let ok = gtk::Button::with_label("OK");
    let close = win.downgrade();
    ok.connect_clicked(move |_| {
        if let Some(w) = close.upgrade() {
            w.close();
        }
    });
    body.append(&ok);
    win.set_default_widget(Some(&ok));
    win.present();
}
pub fn track_columns(w: &Rc<Window>) {
    // Width notifications can fire for every drag pixel. Debounce durable
    // saving while keeping the latest geometry in memory immediately.
    let pending = Rc::new(std::cell::RefCell::new(None::<gtk::glib::SourceId>));
    let update = Rc::new(move |w: &Rc<Window>| {
        let app = w.app();
        let mut p = app.prefs.borrow_mut();
        let list = w.table.view.columns();
        p.column_order = (0..list.n_items())
            .filter_map(|i| list.item(i)?.downcast::<gtk::ColumnViewColumn>().ok())
            .filter_map(|c| {
                w.table
                    .cols
                    .iter()
                    .find(|(_, col)| *col == c)
                    .map(|(k, _)| k.to_string())
            })
            .collect();
        for (k, c) in &w.table.cols {
            p.widths.insert(k.to_string(), c.fixed_width());
        }
        drop(p);
        if let Some(old) = pending.borrow_mut().take() {
            old.remove();
        }
        let weak = Rc::downgrade(w);
        let finished = pending.clone();
        let timer =
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
                finished.borrow_mut().take();
                if let Some(w) = weak.upgrade() {
                    w.app().save();
                }
            });
        pending.replace(Some(timer));
    });
    let weak = Rc::downgrade(w);
    let changed = update.clone();
    w.table
        .view
        .columns()
        .connect_items_changed(move |_, _, _, _| {
            if let Some(w) = weak.upgrade() {
                changed(&w);
            }
        });
    for (_, c) in &w.table.cols {
        let weak = Rc::downgrade(w);
        let changed = update.clone();
        c.connect_fixed_width_notify(move |_| {
            if let Some(w) = weak.upgrade() {
                changed(&w);
            }
        });
    }
}
pub fn formats(w: &Window) {
    let s = format!(
        "{}\n\n{}\n\n{}",
        tr(
            "Доступность чтения и записи различается по формату. Наличие метаданных зависит от исходного архива.",
            "Read and write capabilities vary by format. Metadata availability depends on the source archive."
        ),
        mosaic_archive::backend::FORMATS_AND_LICENSES,
        option_env!("MOSAIC_ARCHIVE_COMPONENTS").unwrap_or_else(|| tr(
            "Версии системных компонентов не указаны в этой сборке.",
            "System component versions were not supplied in this build."
        ))
    );
    actions::alert(w, commands::title("formats"), &s);
}
pub fn password(w: &Rc<Window>, tab: Rc<super::shell::Tab>) {
    let (win, b) = dialog(w, commands::title("unlock"));
    win.set_modal(true);
    win.set_default_size(420, 135);
    let e = gtk::PasswordEntry::new();
    e.set_show_peek_icon(true);
    e.set_activates_default(true);
    e.update_property(&[gtk::accessible::Property::Label(tr(
        "Пароль архива",
        "Archive password",
    ))]);
    b.append(&e);
    let btn = gtk::Button::with_label(tr("Открыть", "Open"));
    b.append(&btn);
    win.set_default_widget(Some(&btn));
    let weak = Rc::downgrade(w);
    let exit = win.downgrade();
    btn.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            let pass = zeroize::Zeroizing::new(e.text().to_string());
            e.set_text("");
            if !pass.is_empty() {
                w.load_secret(&tab, Some(pass));
            }
            if let Some(c) = exit.upgrade() {
                c.close();
            }
        }
    });
    win.present();
}
