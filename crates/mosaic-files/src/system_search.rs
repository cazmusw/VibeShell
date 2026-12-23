use crate::locale::tr;
use gtk::{glib, pango, prelude::*};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::AtomicBool,
};

mod worker;

type Reveal = Rc<dyn Fn(&Path)>;

struct Full {
    window: gtk::Window,
    results: gtk::ListBox,
    status: gtk::Label,
    stop: gtk::Button,
}

struct Live {
    strip: gtk::Box,
    preview: gtk::Button,
    label: gtk::Label,
    all: gtk::Button,
    full: RefCell<Option<Full>>,
    reveal: Reveal,
    paths: RefCell<Vec<PathBuf>>,
    key: RefCell<Option<(String, bool)>>,
    generation: Cell<u64>,
    stop: RefCell<Option<worker::Stop>>,
    interrupted: Cell<bool>,
    status: Cell<&'static str>,
}

impl Drop for Live {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.get_mut().take() {
            stop.cancel();
        }
    }
}

/// Keep typing in the original entry. Show the first real system match inline and
/// open the existing full results window on Enter, sharing the same scan/results.
pub(super) fn install(
    parent: &gtk::Box,
    after: &gtk::Label,
    entry: &gtk::SearchEntry,
    hidden: impl Fn() -> bool + Clone + 'static,
    reveal: impl Fn(&Path) + 'static,
) {
    let strip = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    strip.set_visible(false);
    let all = gtk::Button::new();
    all.add_css_class("flat");
    all.set_tooltip_text(Some(tr("Показать все результаты")));
    let preview = gtk::Button::new();
    preview.set_hexpand(true);
    preview.add_css_class("flat");
    let label = gtk::Label::new(None);
    label.set_xalign(0.0);
    label.set_ellipsize(pango::EllipsizeMode::Middle);
    preview.set_child(Some(&label));
    strip.append(&all);
    strip.append(&preview);
    parent.insert_child_after(&strip, Some(after));
    let live = Rc::new(Live {
        strip,
        preview,
        label,
        all,
        reveal: Rc::new(reveal),
        full: RefCell::default(),
        paths: RefCell::default(),
        key: RefCell::default(),
        generation: Cell::new(0),
        stop: RefCell::default(),
        interrupted: Cell::new(false),
        status: Cell::new(tr("Поиск по доступным каталогам…")),
    });
    let target = Rc::downgrade(&live);
    live.preview.connect_clicked(move |_| {
        if let Some(live) = target.upgrade() {
            let path = live.paths.borrow().first().cloned();
            if let Some(path) = path {
                (live.reveal)(&path);
            }
        }
    });
    let target = Rc::downgrade(&live);
    live.all.connect_clicked(move |_| {
        if let Some(live) = target.upgrade() {
            live.expand();
        }
    });
    let current = live.clone();
    entry.connect_changed(move |entry| {
        // Invalidate immediately, before the next debounced search-changed.
        current.reset();
        if entry.text().trim().is_empty() {
            current.strip.set_visible(false);
        }
    });
    let current = live.clone();
    let hidden_for_change = hidden.clone();
    entry.connect_search_changed(move |entry| {
        if entry.is_mapped() {
            current.begin(entry.text().trim(), hidden_for_change());
        }
    });
    let current = live.clone();
    let hidden_for_enter = hidden.clone();
    entry.connect_activate(move |entry| {
        current.begin(entry.text().trim(), hidden_for_enter());
        current.expand();
    });
    let current = live.clone();
    parent.connect_unmap(move |_| {
        current.reset();
        current.strip.set_visible(false);
    });
    let edit = entry.downgrade();
    parent.connect_map(move |_| {
        if let Some(entry) = edit.upgrade() {
            live.begin(entry.text().trim(), hidden());
        }
    });
}

impl Live {
    fn reset(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        if let Some(stop) = self.stop.borrow_mut().take() {
            stop.cancel();
        }
        self.interrupted.set(false);
        self.key.borrow_mut().take();
        self.paths.borrow_mut().clear();
        // Take it out before close: its callback is allowed to borrow full again.
        let full = self.full.borrow_mut().take();
        if let Some(full) = full {
            full.window.close();
        }
        self.status.set(tr("Поиск по доступным каталогам…"));
        self.refresh();
    }

    fn begin(self: &Rc<Self>, query: &str, hidden: bool) {
        if query.is_empty()
            || self
                .key
                .borrow()
                .as_ref()
                .is_some_and(|(q, h)| q == query && *h == hidden)
        {
            return;
        }
        self.start(query, hidden);
    }

    fn start(self: &Rc<Self>, query: &str, hidden: bool) {
        self.reset();
        *self.key.borrow_mut() = Some((query.to_owned(), hidden));
        let generation = self.generation.get();
        let (stop, rx) = worker::start(query, hidden);
        *self.stop.borrow_mut() = Some(stop.clone());
        self.strip.set_visible(true);
        self.refresh();
        let target = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(event) = rx.recv().await {
                let Some(live) = target.upgrade() else { return };
                if stop.is_cancelled() || live.generation.get() != generation {
                    break;
                }
                match event {
                    worker::Event::Found(path) => {
                        if let Some(full) = live.full.borrow().as_ref() {
                            live.append(full, &path);
                        }
                        live.paths.borrow_mut().push(path);
                    }
                    worker::Event::Finished(limited) => {
                        live.status.set(if limited {
                            tr("Достигнут предел результатов. Уточните запрос.")
                        } else if live.paths.borrow().is_empty() {
                            tr("По этому запросу ничего не найдено")
                        } else {
                            tr("Поиск завершён")
                        });
                        live.stop.borrow_mut().take();
                    }
                }
                live.refresh();
            }
            if let Some(live) = target.upgrade() {
                live.interrupt(generation);
            }
        });
    }

    fn interrupt(&self, generation: u64) {
        if self.generation.get() != generation {
            return;
        }
        let stop = self.stop.borrow_mut().take();
        if let Some(stop) = stop {
            stop.cancel();
            self.interrupted.set(true);
            self.status.set(tr("Поиск остановлен"));
            self.refresh();
        }
    }

    fn refresh(&self) {
        let paths = self.paths.borrow();
        self.all
            .set_label(&format!("{}: {}", tr("Поиск по системе"), paths.len()));
        self.preview.set_sensitive(!paths.is_empty());
        if let Some(first) = paths.first() {
            // Path is part of the accessible name, not only a visual tooltip.
            let name = glib::filename_display_basename(first);
            let parent = first.parent().unwrap_or(first).to_string_lossy();
            let text = format!("{name}  ·  {parent}");
            self.label.set_text(&text);
            self.preview
                .update_property(&[gtk::accessible::Property::Label(&text)]);
            self.preview
                .set_tooltip_text(Some(&first.to_string_lossy()));
        } else {
            self.label.set_text(self.status.get());
            self.preview
                .update_property(&[gtk::accessible::Property::Label(self.status.get())]);
            self.preview.set_tooltip_text(None);
        }
        let status = format!("{} · {}", self.status.get(), paths.len());
        self.all
            .update_property(&[gtk::accessible::Property::Description(&status)]);
        if let Some(full) = self.full.borrow().as_ref() {
            full.status.set_text(&status);
            full.stop.set_sensitive(self.stop.borrow().is_some());
        }
    }

    fn append(&self, full: &Full, path: &Path) {
        let button = gtk::Button::new();
        button.add_css_class("flat");
        let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let name = gtk::Label::new(Some(&glib::filename_display_basename(path)));
        let parent = path.parent().unwrap_or(path).to_string_lossy();
        let location = gtk::Label::new(Some(&parent));
        location.add_css_class("dim-label");
        for label in [&name, &location] {
            label.set_xalign(0.0);
            label.set_ellipsize(pango::EllipsizeMode::Middle);
            row.append(label);
        }
        button.set_child(Some(&row));
        button.update_property(&[
            gtk::accessible::Property::Label(&name.text()),
            gtk::accessible::Property::Description(&parent),
        ]);
        button.set_tooltip_text(Some(&path.to_string_lossy()));
        let path = path.to_owned();
        let reveal = self.reveal.clone();
        let win = full.window.downgrade();
        button.connect_clicked(move |_| {
            if let Some(window) = win.upgrade() {
                window.close();
                reveal(&path);
            }
        });
        full.results.append(&button);
    }

    fn expand(self: &Rc<Self>) {
        if let Some(full) = self.full.borrow().as_ref() {
            full.window.present();
            return;
        }
        let Some(parent) = self.strip.root().and_downcast::<gtk::Window>() else {
            return;
        };
        let Some((query, hidden)) = self.key.borrow().clone() else {
            return;
        };
        // Restart interrupted work only on explicit activation, never on a late
        // debounced search-changed or after a completed scan with the same key.
        if self.interrupted.get() {
            self.start(&query, hidden);
        }
        let generation = self.generation.get();
        let window = gtk::Window::builder()
            .application(parent.application().as_ref().expect("Mosaic Files window"))
            .title(tr("Поиск по системе"))
            .transient_for(&parent)
            .destroy_with_parent(true)
            .modal(true)
            .default_width(620)
            .default_height(440)
            .build();
        window.add_css_class("mosaic-files");
        let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
        content.set_margin_top(12);
        content.set_margin_bottom(12);
        content.set_margin_start(12);
        content.set_margin_end(12);
        let heading = gtk::Label::new(Some(&query));
        heading.add_css_class("heading");
        heading.set_xalign(0.0);
        heading.set_ellipsize(pango::EllipsizeMode::End);
        content.append(&heading);
        let results = gtk::ListBox::new();
        results.set_selection_mode(gtk::SelectionMode::None);
        content.append(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vexpand(true)
                .child(&results)
                .build(),
        );
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let status = gtk::Label::new(None);
        status.set_xalign(0.0);
        status.set_hexpand(true);
        status.set_ellipsize(pango::EllipsizeMode::End);
        let stop = gtk::Button::with_label(tr("Остановить поиск"));
        footer.append(&status);
        footer.append(&stop);
        content.append(&footer);
        window.set_child(Some(&content));
        let target = Rc::downgrade(self);
        stop.connect_clicked(move |_| {
            if let Some(live) = target.upgrade() {
                live.interrupt(generation);
            }
        });
        let keys = gtk::EventControllerKey::new();
        let win = window.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk::gdk::Key::Escape
                && let Some(window) = win.upgrade()
            {
                window.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
        let target = Rc::downgrade(self);
        window.connect_close_request(move |_| {
            if let Some(live) = target.upgrade()
                && live.generation.get() == generation
            {
                live.full.borrow_mut().take();
                live.interrupt(generation);
            }
            glib::Propagation::Proceed
        });
        let full = Full {
            window: window.clone(),
            results,
            status,
            stop,
        };
        for path in self.paths.borrow().iter() {
            self.append(&full, path);
        }
        *self.full.borrow_mut() = Some(full);
        self.refresh();
        window.present();
    }
}
fn search(
    root: &Path,
    query: &str,
    hidden: bool,
    cancel: &AtomicBool,
    found: impl FnMut(PathBuf) -> bool,
) -> bool {
    let query = glib::casefold(query);
    let home = (root == Path::new("/")).then(glib::home_dir);
    mosaic_platform::file_search::search_names(
        root,
        home.as_deref(),
        hidden,
        cancel,
        |name| glib::casefold(name.to_string_lossy()).contains(query.as_str()),
        found,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn searches_nested_names_without_entering_symlinks_or_hidden_directories() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("elsewhere/ПЛАН.txt");
        fs::create_dir(target.parent().unwrap()).unwrap();
        fs::write(&target, b"").unwrap();
        fs::create_dir(root.path().join(".private")).unwrap();
        fs::write(root.path().join(".private/план.txt"), b"").unwrap();
        std::os::unix::fs::symlink(root.path().join("elsewhere"), root.path().join("link"))
            .unwrap();
        let cancel = AtomicBool::new(false);
        let mut results = Vec::new();
        let limited = search(root.path(), "план", false, &cancel, |path| {
            results.push(path);
            true
        });
        assert!(!limited);
        assert_eq!(results, [target]);
    }

    #[test]
    fn stops_when_cancelled() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("hit"), b"").unwrap();
        let cancel = AtomicBool::new(true);
        assert!(!search(root.path(), "hit", true, &cancel, |_| panic!(
            "cancelled"
        )));
    }
}
