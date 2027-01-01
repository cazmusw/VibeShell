//! Per-tab search state. Path payloads live in a private on-disk session; GTK
//! keeps counters, one preview and at most one 200-row page.
use crate::locale::{self, tr};
use gtk::{gio, glib, pango, prelude::*};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};
use tempfile::TempDir;
mod results;
mod scheduler;
mod worker;

fn label(ru: &'static str, en: &'static str) -> &'static str {
    if locale::current() == locale::Language::English {
        en
    } else {
        ru
    }
}
const SCOPES: [&str; 6] = ["folder", "recursive", "disk", "home", "system", "selected"];
type Action = Rc<dyn Fn(&Path)>;
struct Live {
    strip: gtk::Box,
    preview: gtk::Button,
    summary: gtk::Button,
    scope: gtk::DropDown,
    locations: RefCell<Vec<PathBuf>>,
    entry: glib::WeakRef<gtk::SearchEntry>,
    current: Box<dyn Fn() -> Option<PathBuf>>,
    hidden: Box<dyn Fn() -> bool>,
    open: Action,
    reveal: Action,
    key: RefCell<Option<worker::Request>>,
    generation: Cell<u64>,
    stop: RefCell<Option<worker::Stop>>,
    session: RefCell<Option<Arc<TempDir>>>,
    first: RefCell<Option<worker::Row>>,
    checking: RefCell<Option<worker::Stop>>,
    action: RefCell<Option<worker::Stop>>,
    found: Cell<u64>,
    checked: Cell<u64>,
    status: RefCell<String>,
    full: RefCell<Option<Rc<results::Window>>>,
    system_files: Cell<bool>,
    monitor: RefCell<Option<worker::Stop>>,
    monitor_note: RefCell<String>,
    pending_update: Cell<bool>,
}
impl Drop for Live {
    fn drop(&mut self) {
        for slot in [&mut self.action, &mut self.checking, &mut self.monitor] {
            if let Some(s) = slot.get_mut().take() {
                s.cancel();
            }
        }
        if let Some(stop) = self.stop.get_mut().take() {
            stop.cancel();
        }
    }
}
pub(super) fn install(
    parent: &gtk::Box,
    after: &gtk::Label,
    entry: &gtk::SearchEntry,
    hidden: impl Fn() -> bool + 'static,
    current: impl Fn() -> Option<PathBuf> + 'static,
    open: impl Fn(&Path) + 'static,
    reveal: impl Fn(&Path) + 'static,
) {
    let strip = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    strip.set_visible(false);
    let scope = gtk::DropDown::from_strings(&[
        label("Текущая папка", "Current folder"),
        label("Папка и подпапки", "Folder and subfolders"),
        label("Текущий диск", "Current disk"),
        label("Домашняя папка", "Home folder"),
        label("Вся система", "Entire system"),
        label("Выбранные папки", "Selected locations"),
    ]);
    scope.set_selected(1);
    scope.update_property(&[gtk::accessible::Property::Label(label(
        "Область поиска",
        "Search scope",
    ))]);
    let summary = gtk::Button::new();
    let preview = gtk::Button::new();
    preview.set_hexpand(true);
    let txt = gtk::Label::new(None);
    txt.set_ellipsize(pango::EllipsizeMode::Middle);
    txt.set_xalign(0.);
    preview.set_child(Some(&txt));
    summary.add_css_class("flat");
    preview.add_css_class("flat");
    strip.append(&scope);
    strip.append(&summary);
    strip.append(&preview);
    parent.insert_child_after(&strip, Some(after));
    let live = Rc::new(Live {
        strip,
        scope: scope.clone(),
        preview: preview.clone(),
        summary: summary.clone(),
        entry: entry.downgrade(),
        current: Box::new(current),
        hidden: Box::new(hidden),
        open: Rc::new(open),
        reveal: Rc::new(reveal),
        locations: Default::default(),
        key: Default::default(),
        generation: Default::default(),
        stop: Default::default(),
        session: Default::default(),
        first: Default::default(),
        checking: Default::default(),
        action: Default::default(),
        found: Default::default(),
        checked: Default::default(),
        status: Default::default(),
        full: Default::default(),
        system_files: Default::default(),
        monitor: Default::default(),
        monitor_note: Default::default(),
        pending_update: Default::default(),
    });
    let target = Rc::downgrade(&live);
    preview.connect_clicked(move |_| {
        if let Some(l) = target.upgrade() {
            let hit = l.first.borrow().clone();
            if let Some(row) = hit {
                l.validate(vec![row.path], |l, rows| {
                    if let Some(p) = rows.first().and_then(worker::Row::file) {
                        (l.reveal)(&p);
                    }
                });
            }
        }
    });
    let target = Rc::downgrade(&live);
    summary.connect_clicked(move |_| {
        if let Some(l) = target.upgrade() {
            l.expand();
        }
    });
    let l = live.clone();
    entry.connect_changed(move |entry| {
        l.reset();
        l.strip.set_visible(!entry.text().trim().is_empty());
        l.render();
    });
    let l = live.clone();
    entry.connect_search_changed(move |_| l.begin(false));
    let l = live.clone();
    entry.connect_activate(move |_| {
        l.begin(false);
        l.expand();
    });
    let target = Rc::downgrade(&live);
    scope.connect_selected_notify(move |scope| {
        let Some(l) = target.upgrade() else { return };
        if scope.selected() != 5 {
            l.begin(false);
            return;
        }
        let Some(win) = l.strip.root().and_downcast::<gtk::Window>() else {
            return;
        };
        let chooser = gtk::FileDialog::builder()
            .title(label("Выберите папки", "Select folders"))
            .build();
        let target = Rc::downgrade(&l);
        chooser.select_multiple_folders(Some(&win), None::<&gio::Cancellable>, move |result| {
            let Some(l) = target.upgrade() else {
                return;
            };
            if l.scope.selected() != 5 {
                return;
            }
            if let Ok(files) = result {
                let paths: Vec<_> = (0..files.n_items())
                    .filter_map(|i| files.item(i).and_downcast::<gio::File>()?.path())
                    .collect();
                if !paths.is_empty() {
                    *l.locations.borrow_mut() = paths;
                    l.begin(false);
                    return;
                }
            }
            l.scope.set_selected(1);
        });
    });
    let weak = Rc::downgrade(&live);
    glib::timeout_add_seconds_local(3, move || {
        let Some(l) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if l.strip.is_mapped() && l.found.get() > 0 {
            l.preview_now();
            if let Some(f) = l.full.borrow().as_ref() {
                f.load();
            }
        }
        glib::ControlFlow::Continue
    });
    // Do not cancel when a notebook page is unmapped: that is an ordinary tab switch.
    let target = Rc::downgrade(&live);
    parent.connect_destroy(move |_| {
        if let Some(l) = target.upgrade() {
            l.reset();
        }
    });
}
impl Live {
    fn reset(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        if let Some(stop) = self.stop.borrow_mut().take() {
            stop.cancel();
        }
        for slot in [&self.action, &self.checking, &self.monitor] {
            if let Some(s) = slot.borrow_mut().take() {
                s.cancel();
            }
        }
        let full = self.full.borrow_mut().take();
        if let Some(f) = full {
            f.win.close();
        }
        self.pending_update.set(false);
        self.monitor_note.borrow_mut().clear();
        self.key.borrow_mut().take();
        self.session.borrow_mut().take();
        self.first.borrow_mut().take();
        self.found.set(0);
        self.checked.set(0);
        *self.status.borrow_mut() = tr("Поиск по доступным каталогам…").into();
    }
    fn begin(self: &Rc<Self>, reindex: bool) {
        self.launch(reindex, false);
    }
    fn launch(self: &Rc<Self>, reindex: bool, refresh: bool) {
        let Some(entry) = self.entry.upgrade() else {
            return;
        };
        let text = entry.text();
        let query = text.trim();
        if query.is_empty() {
            return;
        }
        let scope = SCOPES
            .get(self.scope.selected() as usize)
            .copied()
            .unwrap_or("recursive");
        let req = worker::Request {
            query: query.into(),
            root: (self.current)().unwrap_or_else(glib::home_dir),
            scope,
            locations: self.locations.borrow().clone(),
            hidden: (self.hidden)(),
            system_files: self.system_files.get(),
        };
        if !refresh && !reindex && self.key.borrow().as_ref() == Some(&req) {
            return;
        }
        let saved = refresh.then(|| {
            (
                self.full.take(),
                self.monitor.take(),
                self.monitor_note.take(),
            )
        });
        self.reset();
        if let Some((full, monitor, note)) = saved {
            self.monitor.replace(monitor);
            self.monitor_note.replace(note);
            if let Some(f) = &full {
                f.invalidate();
            }
            self.full.replace(full);
        }
        self.strip.set_visible(true);
        *self.key.borrow_mut() = Some(req.clone());
        let generation = self.generation.get();
        let (stop, rx) = worker::start(req, reindex);
        *self.stop.borrow_mut() = Some(stop);
        self.render();
        let target = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(event) = rx.recv().await {
                let Some(l) = target.upgrade() else {
                    return;
                };
                if l.generation.get() != generation {
                    return;
                }
                match event {
                    worker::Event::Session(dir) => *l.session.borrow_mut() = Some(dir),
                    worker::Event::Progress(p) => {
                        l.found.set(p.found);
                        l.checked.set(p.checked);
                        if p.found > 0 && (p.done || l.first.borrow().is_none()) {
                            l.preview_now();
                        }
                        if p.done {
                            *l.status.borrow_mut() = tr("Поиск завершён").into();
                            l.stop.borrow_mut().take();
                        }
                        let full = l.full.borrow().clone();
                        if let Some(f) = full
                            && (p.done || f.needs_more(p.found))
                        {
                            f.load();
                        }
                    }
                    worker::Event::Failed(error) => {
                        *l.status.borrow_mut() =
                            format!("{}: {}", label("Ошибка поиска", "Search failed"), error);
                        l.stop.borrow_mut().take();
                    }
                }
                l.render();
                if l.pending_update.get() && l.stop.borrow().is_none() {
                    l.pending_update.set(false);
                    l.launch(false, true);
                    return;
                }
            }
        });
    }
    fn watch(self: &Rc<Self>, enabled: bool) {
        if let Some(s) = self.monitor.take() {
            s.cancel();
        }
        self.monitor_note.borrow_mut().clear();
        self.pending_update.set(false);
        if !enabled {
            self.render();
            return;
        }
        let Some(req) = self.key.borrow().clone() else {
            return;
        };
        let (stop, rx) = worker::observe(req);
        self.monitor.replace(Some(stop.clone()));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(event) = rx.recv().await {
                let Some(l) = weak.upgrade() else {
                    return;
                };
                if !stop.live() {
                    return;
                }
                match event {
                    Ok(observed) => {
                        *l.monitor_note.borrow_mut() = format!(
                            "{}: {}{}",
                            label("Под наблюдением", "Watched"),
                            observed.watching,
                            if observed.partial {
                                label(" (частично)", " (partial)")
                            } else {
                                ""
                            }
                        );
                        if observed.changed {
                            if l.stop.borrow().is_none() {
                                l.launch(false, true);
                            } else {
                                l.pending_update.set(true);
                            }
                        }
                    }
                    Err(e) => {
                        l.monitor.take();
                        if let Some(f) = l.full.borrow().as_ref() {
                            f.uncheck_monitor();
                        }
                        *l.monitor_note.borrow_mut() = e;
                    }
                }
                l.render();
            }
        });
    }
    fn preview_now(self: &Rc<Self>) {
        let Some(dir) = self.session.borrow().clone() else {
            return;
        };
        if self.checking.borrow().is_some() {
            return;
        }
        let stop = worker::Stop::default();
        *self.checking.borrow_mut() = Some(stop.clone());
        let target = Rc::downgrade(self);
        let generation = self.generation.get();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                worker::read(dir.path(), worker::ReadPage::Preview, &stop)
            })
            .await;
            if let Some(l) = target.upgrade()
                && l.generation.get() == generation
            {
                l.checking.borrow_mut().take();
                *l.first.borrow_mut() = result
                    .ok()
                    .and_then(Result::ok)
                    .and_then(|v| v.into_iter().next());
                l.render();
            }
        });
    }
    fn validate(
        self: &Rc<Self>,
        paths: Vec<String>,
        action: impl FnOnce(&Rc<Self>, Vec<worker::Row>) + 'static,
    ) {
        if paths.is_empty() {
            return;
        }
        let Some(dir) = self.session.borrow().clone() else {
            return;
        };
        let stop = worker::Stop::default();
        if let Some(old) = self.action.replace(Some(stop.clone())) {
            old.cancel();
        }
        let target = Rc::downgrade(self);
        let generation = self.generation.get();
        glib::spawn_future_local(async move {
            let token = stop.clone();
            let result = gio::spawn_blocking(move || {
                worker::read(dir.path(), worker::ReadPage::Verify(paths), &token)
            })
            .await;
            if let Some(l) = target.upgrade()
                && l.generation.get() == generation
                && stop.live()
            {
                l.action.borrow_mut().take();
                if let Ok(Ok(rows)) = result
                    && !rows.is_empty()
                {
                    action(&l, rows);
                } else {
                    l.first.borrow_mut().take();
                    l.render();
                    l.preview_now();
                }
            }
        });
    }
    fn render(&self) {
        self.summary.set_label(&format!(
            "{}: {}",
            label("Результаты", "Results"),
            self.found.get()
        ));
        let mut status = format!(
            "{} · {}: {} · {}: {}",
            self.status.borrow(),
            label("Найдено", "Found"),
            self.found.get(),
            label("Проверено", "Checked"),
            self.checked.get()
        );
        if !self.monitor_note.borrow().is_empty() {
            status.push_str(" · ");
            status.push_str(&self.monitor_note.borrow());
        }
        let path = self.first.borrow().as_ref().and_then(worker::Row::file);
        self.preview.set_sensitive(path.is_some());
        let text = path
            .as_deref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.status.borrow().clone());
        if let Some(txt) = self.preview.child().and_downcast::<gtk::Label>() {
            txt.set_text(&text);
        }
        self.preview
            .update_property(&[gtk::accessible::Property::Label(&text)]);
        self.preview.set_tooltip_text(Some(&text));
        self.summary
            .update_property(&[gtk::accessible::Property::Description(&status)]);
        if let Some(full) = self.full.borrow().as_ref() {
            full.update(&status, self.found.get(), self.stop.borrow().is_some());
        }
    }
    fn expand(self: &Rc<Self>) {
        if let Some(full) = self.full.borrow().as_ref() {
            full.win.present();
            return;
        }
        let Some(parent) = self.strip.root().and_downcast::<gtk::Window>() else {
            return;
        };
        if self.key.borrow().is_none() {
            return;
        }
        let full = results::Window::new(self, &parent);
        *self.full.borrow_mut() = Some(full.clone());
        self.render();
        full.load();
        full.win.present();
    }
}
