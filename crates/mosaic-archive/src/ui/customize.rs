use super::{
    actions, commands,
    prefs::Prefs,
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
    win.add_css_class("mosaic-surface");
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
    let apply = gtk::Button::with_label(tr("Применить", "Apply"));
    b.append(&apply);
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
fn group(b: &gtk::Box, s: &str) {
    let l = label(s);
    l.add_css_class("mosaic-section-title");
    b.append(&l);
}
fn repaint(w: &Rc<Window>) {
    w.toolbar();
    w.render();
    w.app().accels();
    w.app().save();
}
pub fn show(w: &Rc<Window>) {
    let (win, b) = dialog(w, commands::title("interface"));
    let a = w.app();
    let cur = a.prefs.borrow().clone();
    group(&b, tr("Сеанс", "Session"));
    for (k, txt, val) in [
        (
            "restore",
            tr("Восстанавливать открытые архивы", "Restore open archives"),
            cur.restore,
        ),
        (
            "recent",
            tr("Записывать недавние архивы", "Remember recent archives"),
            cur.recent_on,
        ),
        (
            "icons",
            tr("Только значки на панели", "Show toolbar icons only"),
            cur.icons,
        ),
        (
            "small",
            tr("Малые кнопки на панели", "Compact toolbar buttons"),
            cur.small,
        ),
    ] {
        let weak = Rc::downgrade(w);
        check(&b, txt, val, move |on| {
            if let Some(w) = weak.upgrade() {
                let a = w.app();
                let mut p = a.prefs.borrow_mut();
                match k {
                    "restore" => {
                        p.restore = on;
                        if !on {
                            p.session.clear();
                        }
                    }
                    "recent" => {
                        p.recent_on = on;
                        if !on {
                            p.recent.clear();
                        }
                    }
                    "icons" => p.icons = on,
                    _ => p.small = on,
                }
                drop(p);
                w.toolbar();
                a.session();
            }
        });
    }
    group(&b, tr("Панель инструментов", "Toolbar"));
    let current = gtk::Label::builder().wrap(true).xalign(0.).build();
    let set_summary = |lab: &gtk::Label, ids: &[String]| {
        lab.set_text(
            &ids.iter()
                .map(|k| commands::title(k))
                .collect::<Vec<_>>()
                .join("  ›  "),
        )
    };
    set_summary(&current, &cur.toolbar);
    b.append(&current);
    let keys = [
        "add", "extract", "test", "preview", "remove", "find", "wizard", "info", "convert",
        "repair", "open", "create", "checksum", "jobs", "advanced",
    ];
    let texts = keys.map(commands::title);
    let pick = gtk::DropDown::from_strings(&texts);
    b.append(&pick);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    for (op, s) in [
        ("toggle", tr("Показать / скрыть", "Show / hide")),
        ("left", tr("Раньше", "Earlier")),
        ("right", tr("Позже", "Later")),
        ("reset", tr("Сброс", "Reset")),
    ] {
        let btn = gtk::Button::with_label(s);
        row.append(&btn);
        let pick = pick.clone();
        let weak = Rc::downgrade(w);
        let lab = current.clone();
        btn.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                let a = w.app();
                let mut p = a.prefs.borrow_mut();
                let key = keys[pick.selected() as usize];
                let pos = p.toolbar.iter().position(|v| v == key);
                match (op, pos) {
                    ("toggle", Some(i)) => {
                        p.toolbar.remove(i);
                    }
                    ("toggle", None) => p.toolbar.push(key.into()),
                    ("left", Some(i)) if i > 0 => p.toolbar.swap(i - 1, i),
                    ("right", Some(i)) if i + 1 < p.toolbar.len() => p.toolbar.swap(i, i + 1),
                    ("reset", _) => p.toolbar = Prefs::default().toolbar,
                    _ => {}
                }
                set_summary(&lab, &p.toolbar);
                drop(p);
                w.toolbar();
                a.save();
            }
        });
    }
    b.append(&row);
    group(&b, tr("Столбцы таблицы", "Table columns"));
    for (k, ru, en, _) in COLS.iter().copied().filter(|x| x.0 != "name") {
        let weak = Rc::downgrade(w);
        check(
            &b,
            tr(ru, en),
            cur.columns.iter().any(|v| v == k),
            move |on| {
                if let Some(w) = weak.upgrade() {
                    let a = w.app();
                    let mut p = a.prefs.borrow_mut();
                    p.columns.retain(|x| x != k);
                    if on {
                        p.columns.push(k.into());
                    }
                    drop(p);
                    w.render();
                    a.save();
                }
            },
        );
    }
    group(&b, tr("Сочетания клавиш", "Keyboard shortcuts"));
    let names = commands::COMMANDS
        .iter()
        .map(|c| commands::title(c.0))
        .collect::<Vec<_>>();
    let keys = gtk::DropDown::from_strings(&names);
    b.append(&keys);
    let e = gtk::Entry::new();
    e.set_placeholder_text(Some("<Control><Shift>e"));
    b.append(&e);
    let display = {
        let a = a.clone();
        let e = e.clone();
        move |d: &gtk::DropDown| {
            let c = commands::COMMANDS[d.selected() as usize];
            e.set_text(
                a.prefs
                    .borrow()
                    .keys
                    .get(c.0)
                    .map(String::as_str)
                    .unwrap_or(c.4),
            );
        }
    };
    display(&keys);
    keys.connect_selected_notify(display);
    let save = gtk::Button::with_label(tr("Назначить сочетание", "Assign shortcut"));
    let weak = Rc::downgrade(w);
    let error = label("");
    let msg = error.clone();
    save.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            let id = commands::COMMANDS[keys.selected() as usize].0;
            let key = e.text().trim().to_owned();
            let a = w.app();
            let p = a.prefs.borrow();
            let parsed = gtk::accelerator_parse(&key);
            if !key.is_empty()
                && (parsed.is_none()
                    || commands::COMMANDS.iter().filter(|c| c.0 != id).any(|c| {
                        let s = p.keys.get(c.0).map(String::as_str).unwrap_or(c.4);
                        !s.is_empty() && gtk::accelerator_parse(s) == parsed
                    }))
            {
                msg.set_text(tr(
                    "Недопустимое или занятое сочетание",
                    "Invalid or conflicting shortcut",
                ));
                return;
            }
            drop(p);
            a.prefs.borrow_mut().keys.insert(id.into(), key);
            repaint(&w);
            msg.set_text(tr("Сохранено", "Saved"));
        }
    });
    b.append(&save);
    b.append(&error);
    win.present();
}
pub fn track_columns(w: &Rc<Window>) {
    let update = |w: &Window| {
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
    };
    let weak = Rc::downgrade(w);
    w.table
        .view
        .columns()
        .connect_items_changed(move |_, _, _, _| {
            if let Some(w) = weak.upgrade() {
                update(&w);
            }
        });
    for (_, c) in &w.table.cols {
        let weak = Rc::downgrade(w);
        c.connect_fixed_width_notify(move |_| {
            if let Some(w) = weak.upgrade() {
                update(&w);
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
