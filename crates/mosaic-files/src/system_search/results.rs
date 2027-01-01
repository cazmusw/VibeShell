use super::{Live, label, tr, worker};
use gtk::{gdk, gio, glib, pango, prelude::*};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
};
const PAGE: u64 = 200;
const SORTS: [&str; 6] = ["relevance", "name", "size", "date", "type", "location"];

pub(super) struct Window {
    pub win: gtk::Window,
    owner: Weak<Live>,
    page: Cell<u64>,
    sort: gtk::DropDown,
    model: gio::ListStore,
    selection: gtk::MultiSelection,
    status: gtk::Label,
    previous: gtk::Button,
    next: gtk::Button,
    stop: gtk::Button,
    page_label: gtk::Label,
    monitor_switch: gtk::CheckButton,
    dirty: Cell<bool>,
    busy: Cell<bool>,
    reading: RefCell<Option<worker::Stop>>,
}
fn button(text: &str) -> gtk::Button {
    gtk::Button::with_label(text)
}
fn describe(row: &worker::Row) -> String {
    let date = glib::DateTime::from_unix_local(row.modified)
        .ok()
        .and_then(|v| v.format("%x %X").ok())
        .unwrap_or_default();
    let kind = match row.kind.as_str() {
        "folder" => label("Папка", "Folder"),
        "image" => label("Изображение", "Image"),
        "video" => label("Видео", "Video"),
        "link" => label("Ссылка", "Link"),
        "file" => label("Файл", "File"),
        _ => label("Другое", "Other"),
    };
    format!(
        "{} · {} · {} · {} · {}",
        row.file().unwrap_or_default().display(),
        glib::format_size(row.size),
        kind,
        date,
        row.disk
    )
}
fn selected(model: &gtk::MultiSelection) -> Vec<worker::Row> {
    let set = model.selection();
    (0..set.size() as u32)
        .filter_map(|i| {
            let obj = model
                .item(set.nth(i))
                .and_downcast::<glib::BoxedAnyObject>()?;
            Some(obj.borrow::<worker::Row>().clone())
        })
        .collect()
}
impl Window {
    pub(super) fn new(l: &Rc<Live>, parent: &gtk::Window) -> Rc<Self> {
        let win = gtk::Window::builder()
            .application(parent.application().as_ref().expect("Mosaic Files"))
            .title(tr("Поиск по системе"))
            .transient_for(parent)
            .destroy_with_parent(true)
            .modal(true)
            .default_width(680)
            .default_height(480)
            .build();
        win.add_css_class("mosaic-files");
        let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
        for f in [
            gtk::Widget::set_margin_top,
            gtk::Widget::set_margin_end,
            gtk::Widget::set_margin_bottom,
            gtk::Widget::set_margin_start,
        ] {
            f(body.upcast_ref(), 10);
        }
        let heading = gtk::Label::new(l.key.borrow().as_ref().map(|r| r.query.as_str()));
        heading.set_xalign(0.);
        heading.set_ellipsize(pango::EllipsizeMode::End);
        heading.add_css_class("heading");
        body.append(&heading);
        let sort = gtk::DropDown::from_strings(&[
            label("Релевантность", "Relevance"),
            label("Имя", "Name"),
            label("Размер", "Size"),
            label("Дата", "Date"),
            label("Тип", "Type"),
            label("Расположение", "Location"),
        ]);
        sort.update_property(&[gtk::accessible::Property::Label(label(
            "Сортировка",
            "Sort results",
        ))]);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        bar.append(&sort);
        let reindex = button(label("Переиндексировать", "Reindex"));
        let system = gtk::CheckButton::with_label(label(
            "Системные файлы и кэши",
            "System files and caches",
        ));
        system.set_active(l.system_files.get());
        bar.append(&system);
        bar.append(&reindex);
        body.append(&bar);
        let monitor = gtk::CheckButton::with_label(label(
            "Следить за изменениями в выбранной папке",
            "Watch selected folders for changes",
        ));
        let eligible = l.key.borrow().as_ref().is_some_and(|r| match r.scope {
            "folder" | "recursive" => r.root != std::path::Path::new("/"),
            "selected" => {
                !r.locations.is_empty()
                    && r.locations.iter().all(|p| p != std::path::Path::new("/"))
            }
            _ => false,
        });
        monitor.set_sensitive(eligible);
        monitor.set_active(l.monitor.borrow().is_some());
        body.append(&monitor);
        let weak = Rc::downgrade(l);
        monitor.connect_toggled(move |b| {
            if let Some(l) = weak.upgrade() {
                l.watch(b.is_active());
            }
        });
        let model = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::MultiSelection::new(Some(model.clone()));
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            row.append(&gtk::Image::new());
            let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
            for _ in 0..2 {
                let label = gtk::Label::new(None);
                label.set_xalign(0.);
                label.set_ellipsize(pango::EllipsizeMode::Middle);
                col.append(&label);
            }
            row.append(&col);
            item.set_child(Some(&row));
        });
        factory.connect_bind(|_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(obj) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
                return;
            };
            let r = obj.borrow::<worker::Row>();
            let Some(row) = item.child().and_downcast::<gtk::Box>() else {
                return;
            };
            if let Some(icon) = row.first_child().and_downcast::<gtk::Image>() {
                icon.set_icon_name(Some(match r.kind.as_str() {
                    "folder" => "folder-symbolic",
                    "video" => "video-x-generic-symbolic",
                    "image" => "image-x-generic-symbolic",
                    _ => "text-x-generic-symbolic",
                }));
            }
            if let Some(col) = row.last_child().and_downcast::<gtk::Box>() {
                let details = describe(&r);
                if let Some(name) = col.first_child().and_downcast::<gtk::Label>() {
                    name.set_label(&r.name);
                }
                if let Some(loc) = col.last_child().and_downcast::<gtk::Label>() {
                    loc.set_label(&details);
                }
                row.update_property(&[
                    gtk::accessible::Property::Label(&r.name),
                    gtk::accessible::Property::Description(&details),
                ]);
                row.set_tooltip_text(Some(&details));
            }
        });
        let view = gtk::ListView::new(Some(selection.clone()), Some(factory));
        view.set_single_click_activate(false);
        body.append(
            &gtk::ScrolledWindow::builder()
                .vexpand(true)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(&view)
                .build(),
        );
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let reveal = button(label("Показать в папке", "Show in folder"));
        let copy = button(label("Копировать путь", "Copy path"));
        let props = button(label("Свойства", "Properties"));
        tools.append(&reveal);
        tools.append(&copy);
        tools.append(&props);
        body.append(&tools);
        let nav = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let previous = button(label("Назад", "Previous"));
        let next = button(label("Далее", "Next"));
        let page_label = gtk::Label::new(None);
        let stop = button(tr("Остановить поиск"));
        nav.append(&previous);
        nav.append(&page_label);
        nav.append(&next);
        nav.append(&stop);
        body.append(&nav);
        let status = gtk::Label::new(None);
        status.set_xalign(0.);
        status.set_wrap(true);
        body.append(&status);
        win.set_child(Some(&body));
        let f = Rc::new(Self {
            win: win.clone(),
            owner: Rc::downgrade(l),
            page: Cell::new(0),
            sort: sort.clone(),
            model,
            selection: selection.clone(),
            status,
            previous: previous.clone(),
            next: next.clone(),
            stop: stop.clone(),
            page_label,
            monitor_switch: monitor.clone(),
            dirty: Cell::new(false),
            busy: Cell::new(false),
            reading: Default::default(),
        });
        let weak = Rc::downgrade(&f);
        sort.connect_selected_notify(move |_| {
            if let Some(f) = weak.upgrade() {
                f.page.set(0);
                f.load();
            }
        });
        for (b, forward) in [(previous, false), (next, true)] {
            let weak = Rc::downgrade(&f);
            b.connect_clicked(move |_| {
                if let Some(f) = weak.upgrade() {
                    let n = f.page.get();
                    f.page.set(if forward {
                        n.saturating_add(1)
                    } else {
                        n.saturating_sub(1)
                    });
                    f.load();
                    if let Some(l) = f.owner.upgrade() {
                        l.render();
                    }
                }
            });
        }
        let weak = Rc::downgrade(l);
        reindex.connect_clicked(move |_| {
            if let Some(l) = weak.upgrade() {
                l.begin(true);
                l.expand();
            }
        });
        let weak = Rc::downgrade(l);
        system.connect_toggled(move |b| {
            if let Some(l) = weak.upgrade() {
                l.system_files.set(b.is_active());
                l.begin(false);
                l.expand();
            }
        });
        let weak = Rc::downgrade(l);
        stop.connect_clicked(move |_| {
            if let Some(l) = weak.upgrade() {
                l.watch(false);
                if let Some(s) = l.stop.borrow_mut().take() {
                    s.cancel();
                }
                l.generation.set(l.generation.get().wrapping_add(1));
                *l.status.borrow_mut() = tr("Поиск остановлен").into();
                l.render();
            }
        });
        let weak = Rc::downgrade(&f);
        view.connect_activate(move |_, n| {
            if let Some(f) = weak.upgrade()
                && let Some(obj) = f.model.item(n).and_downcast::<glib::BoxedAnyObject>()
            {
                f.act(
                    vec![obj.borrow::<worker::Row>().path.clone()],
                    |f, l, rows| {
                        if let Some(p) = rows.first().and_then(worker::Row::file) {
                            f.win.close();
                            (l.open)(&p);
                        }
                    },
                );
            }
        });
        let weak = Rc::downgrade(&f);
        reveal.connect_clicked(move |_| {
            if let Some(f) = weak.upgrade() {
                f.act(f.ids(), |f, l, rows| {
                    if let Some(p) = rows.first().and_then(worker::Row::file) {
                        f.win.close();
                        (l.reveal)(&p);
                    }
                });
            }
        });
        let weak = Rc::downgrade(&f);
        copy.connect_clicked(move |_| {
            if let Some(f) = weak.upgrade() {
                f.act(f.ids(), |f, _, rows| {
                    let paths: Vec<_> = rows.iter().filter_map(worker::Row::file).collect();
                    f.win.clipboard().set_text(
                        &paths
                            .iter()
                            .map(|p| p.to_string_lossy())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                });
            }
        });
        let weak = Rc::downgrade(&f);
        props.connect_clicked(move |_| {
            if let Some(f) = weak.upgrade() {
                f.act(f.ids(), |f, _, rows| {
                    if let Some(row) = rows.first()
                        && let Some(p) = row.file()
                    {
                        crate::properties::show(
                            &f.win,
                            &gio::File::for_path(p),
                            &row.name,
                            &describe(row),
                        );
                    }
                });
            }
        });
        let drag = gtk::GestureDrag::new();
        let started = Rc::new(Cell::new(false));
        let reset = started.clone();
        drag.connect_drag_begin(move |_, _, _| reset.set(false));
        let weak = Rc::downgrade(&f);
        drag.connect_drag_update(move |g, dx, dy| {
            let (Some(f), Some(w)) = (weak.upgrade(), g.widget()) else {
                return;
            };
            if started.get() || !w.drag_check_threshold(0, 0, dx.round() as i32, dy.round() as i32)
            {
                return;
            }
            started.set(true);
            let drag = g.downgrade();
            f.act(f.ids(), move |_, _, rows| {
                let Some(g) = drag.upgrade() else {
                    return;
                };
                if !g.is_active() {
                    return;
                }
                let (Some(surface), Some(device)) = (
                    g.widget()
                        .and_then(|w| w.native())
                        .and_then(|n| n.surface()),
                    g.device(),
                ) else {
                    return;
                };
                let files: Vec<_> = rows
                    .iter()
                    .filter_map(worker::Row::file)
                    .map(gio::File::for_path)
                    .collect();
                let offer =
                    gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value());
                if let Some(d) =
                    gdk::Drag::begin(&surface, &device, &offer, gdk::DragAction::COPY, dx, dy)
                {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    d.connect_cancel(|drag, _| drag.drop_done(false));
                    d.connect_dnd_finished(|drag| drag.drop_done(true));
                }
            });
        });
        view.add_controller(drag);
        // Context menu mirrors keyboard-focusable toolbar actions.
        let menu = gtk::Popover::new();
        let options = gtk::Box::new(gtk::Orientation::Vertical, 2);
        for b in [&reveal, &copy, &props] {
            let item = button(b.label().as_deref().unwrap_or(""));
            let origin = b.downgrade();
            let pop = menu.downgrade();
            item.connect_clicked(move |_| {
                if let Some(p) = pop.upgrade() {
                    p.popdown();
                }
                if let Some(b) = origin.upgrade() {
                    b.emit_clicked();
                }
            });
            options.append(&item);
        }
        menu.set_child(Some(&options));
        menu.set_parent(&view);
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        let pop = menu.downgrade();
        click.connect_pressed(move |_, _, x, y| {
            if let Some(p) = pop.upgrade() {
                p.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                p.popup();
            }
        });
        view.add_controller(click);
        let pop = menu.downgrade();
        view.connect_destroy(move |_| {
            if let Some(p) = pop.upgrade() {
                p.unparent();
            }
        });
        let keys = gtk::EventControllerKey::new();
        let winref = win.downgrade();
        let pop = menu.downgrade();
        keys.connect_key_pressed(move |_, key, _, state| {
            if key == gdk::Key::Escape
                && let Some(w) = winref.upgrade()
            {
                w.close();
                return glib::Propagation::Stop;
            }
            if (key == gdk::Key::Menu
                || key == gdk::Key::F10 && state.contains(gdk::ModifierType::SHIFT_MASK))
                && let Some(p) = pop.upgrade()
            {
                p.popup();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        win.add_controller(keys);
        let weak = Rc::downgrade(l);
        win.connect_close_request(move |_| {
            if let Some(l) = weak.upgrade() {
                l.full.borrow_mut().take();
                l.watch(false);
            }
            glib::Propagation::Proceed
        });
        f
    }
    fn ids(&self) -> Vec<String> {
        selected(&self.selection)
            .into_iter()
            .map(|r| r.path)
            .collect()
    }
    fn act(
        self: &Rc<Self>,
        ids: Vec<String>,
        action: impl FnOnce(&Self, &Rc<Live>, Vec<worker::Row>) + 'static,
    ) {
        let Some(l) = self.owner.upgrade() else {
            return;
        };
        let weak = Rc::downgrade(self);
        l.validate(ids, move |l, rows| {
            if let Some(f) = weak.upgrade()
                && f.win.is_visible()
            {
                action(&f, l, rows);
            }
        });
    }
    fn selection_paths(&self) -> Vec<PathBuf> {
        selected(&self.selection)
            .iter()
            .filter_map(worker::Row::file)
            .collect()
    }
    pub(super) fn uncheck_monitor(&self) {
        self.monitor_switch.set_active(false);
    }
    pub(super) fn invalidate(&self) {
        if let Some(s) = self.reading.take() {
            s.cancel();
        }
        self.model.remove_all();
        self.page.set(0);
    }
    pub(super) fn needs_more(&self, found: u64) -> bool {
        u64::from(self.model.n_items()) < found.saturating_sub(self.page.get() * PAGE).min(PAGE)
    }
    pub(super) fn update(&self, status: &str, found: u64, running: bool) {
        self.status.set_text(status);
        self.previous.set_sensitive(self.page.get() > 0);
        self.next
            .set_sensitive((self.page.get() + 1) * PAGE < found);
        self.stop.set_sensitive(running);
        self.page_label.set_text(&format!(
            "{} {}/{}",
            label("Страница", "Page"),
            self.page.get() + 1,
            found.div_ceil(PAGE).max(1)
        ));
    }
    pub(super) fn load(self: &Rc<Self>) {
        let Some(l) = self.owner.upgrade() else {
            return;
        };
        let Some(dir) = l.session.borrow().clone() else {
            return;
        };
        if self.busy.replace(true) {
            self.dirty.set(true);
            return;
        }
        let generation = l.generation.get();
        let n = self.page.get();
        let sort_id = self.sort.selected();
        let sort = SORTS.get(sort_id as usize).copied().unwrap_or("relevance");
        let stop = worker::Stop::default();
        *self.reading.borrow_mut() = Some(stop.clone());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                worker::read(dir.path(), worker::ReadPage::Page(n, sort), &stop)
            })
            .await;
            let Some(f) = weak.upgrade() else {
                return;
            };
            f.reading.borrow_mut().take();
            f.busy.set(false);
            if f.owner
                .upgrade()
                .is_some_and(|l| l.generation.get() == generation)
                && f.page.get() == n
                && f.sort.selected() == sort_id
            {
                match result {
                    Ok(Ok(rows)) => {
                        let same = rows.len() == f.model.n_items() as usize
                            && rows.iter().enumerate().all(|(i, r)| {
                                f.model
                                    .item(i as u32)
                                    .and_downcast::<glib::BoxedAnyObject>()
                                    .is_some_and(|o| *o.borrow::<worker::Row>() == *r)
                            });
                        if !same {
                            let was = f.selection_paths();
                            let objects: Vec<_> = rows
                                .iter()
                                .cloned()
                                .map(glib::BoxedAnyObject::new)
                                .collect();
                            f.model.splice(0, f.model.n_items(), &objects);
                            for (i, row) in rows.iter().enumerate() {
                                if row.file().is_some_and(|p| was.contains(&p)) {
                                    f.selection.select_item(i as u32, false);
                                }
                            }
                        }
                    }
                    Ok(Err(err)) => {
                        f.model.remove_all();
                        f.status.set_text(&err)
                    }
                    Err(_) => f
                        .status
                        .set_text(label("Ошибка чтения страницы", "Page read failed")),
                }
            }
            if f.dirty.replace(false) {
                f.load();
            }
        });
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        if let Some(stop) = self.reading.get_mut().take() {
            stop.cancel();
        }
    }
}
