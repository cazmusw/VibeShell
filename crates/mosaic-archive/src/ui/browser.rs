use super::{
    actions, commands,
    data::{Index, Item, Route, Source, archive_location, bytes, clean, parent, resolve_address},
    rows::row,
    shell::{Tab, Window, wipe},
    table::{self, COLS},
    tr,
};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
pub fn wire(w: &Rc<Window>) {
    let weak = Rc::downgrade(w);
    w.search.connect_search_changed(move |s| {
        if let Some(w) = weak.upgrade()
            && !w.updating.get()
            && let Some(t) = w.current()
        {
            t.query.replace(s.text().into());
            w.relist();
        }
    });
    let weak = Rc::downgrade(w);
    w.search.connect_stop_search(move |s| {
        s.set_text("");
        if let Some(w) = weak.upgrade() {
            if w.narrow.get() {
                s.set_visible(false);
                w.filter_button.set_visible(true);
            }
            w.table.view.grab_focus();
        }
    });
    let weak = Rc::downgrade(w);
    let decoration = gtk::EventControllerFocus::new();
    let entry = w.address.downgrade();
    decoration.connect_enter(move |_| {
        if let Some(e) = entry.upgrade() {
            e.set_attributes(&gtk::pango::AttrList::new());
        }
    });
    let focus_done = Rc::downgrade(w);
    decoration.connect_leave(move |_| {
        let weak = focus_done.clone();
        glib::idle_add_local_once(move || {
            if let Some(w) = weak.upgrade() {
                w.decorate_address();
            }
        });
    });
    w.address.add_controller(decoration);
    w.address.connect_activate(move |s| {
        if let Some(w) = weak.upgrade()
            && w.navigate_address(s.text().as_str())
        {
            // Canonicalize a deliberately submitted relative entry even when
            // it resolved to the currently displayed location.
            if let Some(address) = w.display_address() {
                let previous = w.updating.replace(true);
                s.set_text(&address);
                w.updating.set(previous);
            }
            w.table.view.grab_focus();
        }
    });
    wire_completion(w);
    let weak = Rc::downgrade(w);
    w.mode.connect_selected_notify(move |m| {
        if let Some(w) = weak.upgrade() {
            let a = w.app();
            a.prefs.borrow_mut().mode = m.selected();
            w.table.mode(m.selected(), &a.prefs.borrow());
            w.side
                .set_visible(m.selected() == 6 || a.prefs.borrow().tree);
            w.tree();
            a.save();
        }
    });
    let weak = Rc::downgrade(w);
    w.dirs.connect_activate(move |_, i| {
        if let Some(w) = weak.upgrade()
            && let Some(s) = w.dir_names.string(i)
        {
            w.go(s.into());
        }
    });
    let weak = Rc::downgrade(w);
    w.table.sel.connect_selection_changed(move |_, _, _| {
        if let Some(w) = weak.upgrade() {
            w.summary();
        }
    });
    for grid in [false, true] {
        let weak = Rc::downgrade(w);
        let go = move |p| {
            if let Some(w) = weak.upgrade()
                && let Some(obj) = w.table.sel.item(p)
            {
                w.enter(&row(&obj));
            }
        };
        if grid {
            w.table.grid.connect_activate(move |_, p| go(p));
        } else {
            w.table.view.connect_activate(move |_, p| go(p));
        }
    }
    // Same menu is available through the Menu key and secondary click, operating only on the explicit current selection.
    let weak = Rc::downgrade(w);
    let g = gtk::GestureClick::new();
    g.set_button(3);
    g.connect_pressed(move |_, _, x, y| {
        if let Some(w) = weak.upgrade() {
            if let Some(p) = w.table.position_at(x, y) {
                if w.table.parent_at(p) || !w.table.sel.is_selected(p) {
                    w.table.sel.select_item(p, true);
                }
            } else {
                w.table.sel.unselect_all();
            }
            context(&w, x as i32, y as i32)
        }
    });
    w.table.stack.add_controller(g);
    let weak = Rc::downgrade(w);
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, state| {
        if (key == gtk::gdk::Key::Menu
            || (key == gtk::gdk::Key::F10 && state.contains(gtk::gdk::ModifierType::SHIFT_MASK)))
            && let Some(w) = weak.upgrade()
        {
            context(&w, 16, 16);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    w.table.stack.add_controller(keys);
    let weak = Rc::downgrade(w);
    let drop = gtk::DropTarget::new(
        gtk::gdk::FileList::static_type(),
        gtk::gdk::DragAction::COPY,
    );
    drop.connect_drop(move |_, v, _, _| {
        let Some(w) = weak.upgrade() else {
            return false;
        };
        let Ok(fl) = v.get::<gtk::gdk::FileList>() else {
            return false;
        };
        let paths = fl
            .files()
            .iter()
            .filter_map(|f| f.path())
            .collect::<Vec<_>>();
        if paths.is_empty() {
            return false;
        }
        let Some(t) = w.current() else {
            return false;
        };
        let inspected = t.index.borrow().clone();
        if inspected.as_deref().is_some_and(|i| !i.directory) {
            if actions::identity(&w).is_none() {
                w.notice(tr(
                    "Нельзя добавлять файлы в этот архив",
                    "Files cannot be added to this archive",
                ));
                return false;
            }
            actions::add_files(&w, paths);
        } else if t.source.borrow().is_none() || inspected.as_deref().is_some_and(|i| i.directory) {
            for path in paths {
                w.open(Source::plain(path));
            }
        } else {
            // A named but not yet inspected document is not a blank drop target.
            return false;
        }
        true
    });
    w.table.stack.add_controller(drop);
}
const COMPLETION_LIMIT: usize = 40;
static COMPLETION_WORKERS: AtomicUsize = AtomicUsize::new(0);
fn candidates(
    input: &str,
    current: Option<&Route>,
    index: Option<&Index>,
    directory: bool,
    nested: Option<&str>,
) -> Vec<String> {
    if let Some((route, ix)) = current.zip(index).filter(|(_, ix)| !ix.directory) {
        let prefix = Route::root(route.file.clone()).address(false, nested);
        let member = if let Some(raw) = input.strip_prefix(&prefix) {
            Some((raw, "", prefix.clone()))
        } else if !input.starts_with('/') {
            Some((input, route.at.as_str(), String::new()))
        } else {
            None
        };
        if let Some((raw, base, display)) = member {
            let (path, needle) = raw.rsplit_once('/').map_or(("", raw), |(p, n)| (p, n));
            let Some(folder) = archive_location(base, path) else {
                return vec![];
            };
            return ix
                .children
                .get(&folder)
                .into_iter()
                .flatten()
                .filter_map(|&id| {
                    let item = &ix.items[id];
                    (item.folder && item.name.starts_with(needle)).then(|| {
                        format!(
                            "{display}{}{}{}",
                            path,
                            if path.is_empty() { "" } else { "/" },
                            item.name
                        )
                    })
                })
                .take(COMPLETION_LIMIT)
                .collect();
        }
    }
    let (parent, needle) = input
        .rfind('/')
        .map_or(("", input), |i| (&input[..=i], &input[i + 1..]));
    let parent_path = Path::new(parent);
    let folder = if parent_path.is_absolute() {
        parent_path.to_path_buf()
    } else if directory {
        current
            .map(|p| p.file.join(parent_path))
            .unwrap_or_else(|| PathBuf::from(".").join(parent_path))
    } else if current.is_none() {
        PathBuf::from(".").join(parent_path)
    } else {
        return vec![];
    };
    let Ok(iter) = std::fs::read_dir(folder) else {
        return vec![];
    };
    let mut list = iter
        .take(4096)
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if !name.starts_with(needle) {
                return None;
            }
            let kind = entry.file_type().ok()?;
            if !(kind.is_dir() || kind.is_file()) {
                return None;
            }
            Some(format!(
                "{parent}{name}{}",
                if kind.is_dir() { "/" } else { "" }
            ))
        })
        .take(COMPLETION_LIMIT)
        .collect::<Vec<_>>();
    list.sort();
    list
}
// GTK Entry delegates editing/focus to its GtkText child. The logical
// address field is focused when either widget owns the window's focus.
fn address_focused(w: &Window) -> bool {
    gtk::prelude::GtkWindowExt::focus(&w.win).is_some_and(|focus| {
        focus.eq(w.address.upcast_ref::<gtk::Widget>()) || focus.is_ancestor(&w.address)
    })
}
// Keep real asynchronously generated suggestions in native focusable GTK rows.
// A non-grabbing popover permits continued typing; Down/Up explicitly enter
// the list, Return commits the highlighted real path and Escape leaves it.
fn wire_completion(w: &Rc<Window>) {
    let pop = gtk::Popover::new();
    pop.set_autohide(false);
    pop.set_has_arrow(false);
    pop.set_position(gtk::PositionType::Bottom);
    pop.set_parent(&w.address);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::Single);
    list.set_activate_on_single_click(true);
    list.update_property(&[gtk::accessible::Property::Label(tr(
        "Варианты пути",
        "Path completions",
    ))]);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .min_content_width(220)
        .max_content_height(260)
        .propagate_natural_height(true)
        .build();
    pop.set_child(Some(&scroll));
    let weak = Rc::downgrade(w);
    let popup = pop.downgrade();
    let accept = Rc::new(move |row: &gtk::ListBoxRow| {
        let Some(w) = weak.upgrade() else {
            return;
        };
        let Some(label) = row.child().and_downcast::<gtk::Label>() else {
            return;
        };
        let path = label.text().to_string();
        if let Some(popup) = popup.upgrade() {
            popup.popdown();
        }
        if w.navigate_address(&path) {
            w.table.view.grab_focus();
        } else {
            let previous = w.updating.replace(true);
            w.address.set_text(&path);
            w.updating.set(previous);
            w.address.grab_focus();
        }
    });
    let selected = accept.clone();
    list.connect_row_activated(move |_, row| selected(row));
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let control = list.downgrade();
    let popup = pop.downgrade();
    let weak = Rc::downgrade(w);
    keys.connect_key_pressed(move |_, key, _, _| {
        let (Some(popup), Some(w)) = (popup.upgrade(), weak.upgrade()) else {
            return glib::Propagation::Proceed;
        };
        if !popup.is_mapped()
            || gtk::prelude::GtkWindowExt::focus(&w.win).is_some_and(|focus| {
                focus.eq(popup.upcast_ref::<gtk::Widget>()) || focus.is_ancestor(&popup)
            })
        {
            return glib::Propagation::Proceed;
        }
        if matches!(key, gtk::gdk::Key::Tab | gtk::gdk::Key::ISO_Left_Tab) {
            popup.popdown();
            return glib::Propagation::Proceed;
        }
        if key == gtk::gdk::Key::Escape {
            popup.popdown();
            return glib::Propagation::Stop;
        }
        if let Some(l) = control.upgrade()
            && matches!(key, gtk::gdk::Key::Down | gtk::gdk::Key::Up)
        {
            let row = if key == gtk::gdk::Key::Down {
                l.row_at_index(0)
            } else {
                l.last_child().and_downcast::<gtk::ListBoxRow>()
            };
            if let Some(r) = row {
                l.select_row(Some(&r));
                r.grab_focus();
                return glib::Propagation::Stop;
            }
        }
        glib::Propagation::Proceed
    });
    w.address.add_controller(keys);
    let keys = gtk::EventControllerKey::new();
    // Capture while list children own focus, before their native activation.
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let control = list.downgrade();
    let popup = pop.downgrade();
    let weak = Rc::downgrade(w);
    keys.connect_key_pressed(move |_, key, _, state| {
        let Some(popup) = popup.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let Some(l) = control.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let Some(w) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        if matches!(key, gtk::gdk::Key::Tab | gtk::gdk::Key::ISO_Left_Tab) {
            popup.popdown();
            w.address.grab_focus();
            let direction = if key == gtk::gdk::Key::ISO_Left_Tab
                || state.contains(gtk::gdk::ModifierType::SHIFT_MASK)
            {
                gtk::DirectionType::TabBackward
            } else {
                gtk::DirectionType::TabForward
            };
            w.win.child_focus(direction);
            return glib::Propagation::Stop;
        }
        if key == gtk::gdk::Key::Escape {
            popup.popdown();
            w.address.grab_focus();
            return glib::Propagation::Stop;
        }
        if matches!(key, gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter)
            && let Some(row) = l.selected_row()
        {
            accept(&row);
            return glib::Propagation::Stop;
        }
        if matches!(key, gtk::gdk::Key::Down | gtk::gdk::Key::Up) {
            let index = l.selected_row().map_or(-1, |r| r.index());
            let next = if key == gtk::gdk::Key::Down {
                index + 1
            } else {
                index - 1
            };
            if next < 0 {
                l.unselect_all();
                w.address.grab_focus();
            } else if let Some(row) = l.row_at_index(next) {
                l.select_row(Some(&row));
                row.grab_focus();
            }
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    list.add_controller(keys);
    // Leaving the entire entry/popup subtree dismisses it; Tab is not trapped.
    let focus = gtk::EventControllerFocus::new();
    let popup = pop.clone();
    let weak = Rc::downgrade(w);
    focus.connect_leave(move |_| {
        let popup = popup.clone();
        let weak = weak.clone();
        glib::idle_add_local_once(move || {
            if weak.upgrade().is_none_or(|w| !address_focused(&w)) {
                popup.popdown();
            }
        });
    });
    w.address.add_controller(focus);
    let popup = pop.clone();
    w.win.connect_close_request(move |_| {
        popup.popdown();
        if popup.parent().is_some() {
            popup.unparent();
        }
        glib::Propagation::Proceed
    });
    let popup = pop.clone();
    w.address.connect_destroy(move |_| {
        if popup.parent().is_some() {
            popup.unparent();
        }
    });
    let serial = Rc::new(Cell::new(0u64));
    let weak = Rc::downgrade(w);
    w.address.connect_changed(move |entry| {
        let token = serial.get().wrapping_add(1);
        serial.set(token);
        pop.popdown();
        while let Some(row) = list.first_child() {
            list.remove(&row);
        }
        let Some(w) = weak.upgrade() else {
            return;
        };
        if w.updating.get() || !address_focused(&w) || entry.text().is_empty() {
            return;
        }
        let input = entry.text().to_string();
        let list = list.clone();
        let popup = pop.clone();
        let serial = serial.clone();
        let weak = weak.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(140), move || {
            let Some(w) = weak.upgrade() else {
                return;
            };
            if serial.get() != token || !address_focused(&w) {
                return;
            }
            let t = w.current();
            let current = t.as_ref().and_then(|t| t.nav.borrow().route());
            let index = t.as_ref().and_then(|t| t.index.borrow().clone());
            let directory = index.as_ref().is_some_and(|ix| ix.directory);
            let nested = t.as_ref().and_then(|t| {
                t.source
                    .borrow()
                    .as_ref()
                    .filter(|s| s.temp.is_some())
                    .map(|s| s.label.clone())
            });
            if COMPLETION_WORKERS
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                    (n < 2).then_some(n + 1)
                })
                .is_err()
            {
                return;
            }
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                struct Ticket;
                impl Drop for Ticket {
                    fn drop(&mut self) {
                        COMPLETION_WORKERS.fetch_sub(1, Ordering::Release);
                    }
                }
                let _ticket = Ticket;
                let items = candidates(
                    &input,
                    current.as_ref(),
                    index.as_deref(),
                    directory,
                    nested.as_deref(),
                );
                let _ = tx.send_blocking(items);
            });
            glib::spawn_future_local(async move {
                if let Ok(items) = rx.recv().await
                    && let Some(w) = weak.upgrade()
                    && serial.get() == token
                    && address_focused(&w)
                    && popup.parent().is_some()
                    && w.win.is_mapped()
                    && !items.is_empty()
                {
                    for entry in items {
                        let row = gtk::ListBoxRow::new();
                        row.set_focusable(true);
                        let label = table::label(&entry);
                        label.set_max_width_chars(55);
                        row.set_child(Some(&label));
                        row.set_tooltip_text(Some(&entry));
                        list.append(&row);
                    }
                    list.unselect_all();
                    popup.popup();
                    w.address.grab_focus();
                }
            });
        });
    });
}
fn context(w: &Rc<Window>, x: i32, y: i32) {
    let m = gio::Menu::new();
    let ids: &[&str] = if w.table.parent_selected() && w.table.selected().is_empty() {
        &["up"]
    } else {
        &[
            "preview",
            "open-default",
            "copy-member",
            "drag-copy",
            "extract",
            "rename",
            "remove",
            "copy",
            "copy-paths",
            "select-all",
            "invert-selection",
            "info",
        ]
    };
    for id in ids {
        m.append(Some(commands::title(id)), Some(&format!("win.{id}")));
    }
    let pop = gtk::PopoverMenu::from_model(Some(&m));
    pop.set_parent(&w.table.stack);
    pop.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x, y, 1, 1)));
    pop.connect_closed(|p| p.unparent());
    pop.popup();
}
impl Window {
    pub fn show_tab(self: &Rc<Self>) {
        self.updating.set(true);
        let q = self
            .current()
            .map(|t| t.query.borrow().clone())
            .unwrap_or_default();
        if self.search.text().as_str() != q {
            self.search.set_text(&q);
        }
        self.updating.set(false);
        self.render();
    }
    pub fn load(self: &Rc<Self>, t: &Rc<Tab>) {
        self.load_secret(t, None)
    }
    pub fn load_secret(self: &Rc<Self>, t: &Rc<Tab>, secret: Option<zeroize::Zeroizing<String>>) {
        let Some(path) = t.source.borrow().as_ref().map(|s| s.file.clone()) else {
            return;
        };
        t.nav.borrow_mut().attach(path.clone());
        t.cancel.borrow().store(true, Ordering::Release);
        let cancel = Arc::new(AtomicBool::new(false));
        t.cancel.replace(cancel.clone());
        let rev = t.revision.get().wrapping_add(1);
        t.revision.set(rev);
        t.loading.set(true);
        t.error.replace(String::new());
        t.index.replace(None);
        self.render();
        let weak = Rc::downgrade(self);
        let tt = Rc::downgrade(t);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let r = if path.is_dir() {
                Index::folder(&path)
            } else {
                {
                    let stamp = Index::fingerprint(&path);
                    mosaic_archive::backend::inspect(
                        &path,
                        secret.as_ref().map(|s| s.as_str()),
                        &cancel,
                    )
                    .and_then(|cat| {
                        let mut result = Index::archive(cat);
                        result.fingerprint = stamp;
                        result.writable_location =
                            mosaic_archive::backend::writable_existing_archive(&path);
                        if !result.matches(&path) {
                            return Err(std::io::Error::other(tr(
                                "Файл изменился при чтении",
                                "File changed during inspection",
                            )));
                        }
                        Ok(result)
                    })
                }
            };
            let _ = tx.send_blocking(r.map(Arc::new));
        });
        glib::spawn_future_local(async move {
            let Ok(r) = rx.recv().await else { return };
            let (Some(w), Some(t)) = (weak.upgrade(), tt.upgrade()) else {
                return;
            };
            if t.revision.get() != rev {
                return;
            }
            t.loading.set(false);
            match r {
                Ok(data) => {
                    if !data.is_dir(&t.nav.borrow().at) {
                        t.nav.borrow_mut().fallback_root();
                        t.error.replace(
                            tr(
                                "Каталог не найден; открыт корень",
                                "Folder not found; opened root",
                            )
                            .into(),
                        );
                    }
                    t.index.replace(Some(data));
                    if let Some(s) = t.source.borrow().as_ref()
                        && s.temp.is_none()
                    {
                        w.keep_recent(&s.file);
                    }
                }
                Err(e) => {
                    let msg = e.to_string();
                    let hint = if msg.contains("index exceeds") || msg.contains("resource limit") {
                        tr(
                            "Попробуйте «Команды → Большой архив по страницам…».",
                            "Try Commands → Browse large archive by page…",
                        )
                    } else {
                        ""
                    };
                    t.error.replace(if hint.is_empty() {
                        msg
                    } else {
                        format!("{msg}. {hint}")
                    });
                }
            }
            if w.current().is_some_and(|c| Rc::ptr_eq(&c, &t)) {
                w.render();
            }
            w.app().session();
        });
    }
    pub fn display_address(&self) -> Option<String> {
        let t = self.current()?;
        let source = t.source.borrow();
        let src = source.as_ref()?;
        let route = t
            .nav
            .borrow()
            .route()
            .unwrap_or_else(|| Route::root(src.file.clone()));
        let directory = t
            .index
            .borrow()
            .as_ref()
            .map_or_else(|| src.file.is_dir(), |i| i.directory);
        Some(route.address(directory, src.temp.as_ref().map(|_| src.label.as_str())))
    }
    pub fn navigate_address(self: &Rc<Self>, input: &str) -> bool {
        let Some(t) = self.current() else {
            return false;
        };
        let current = t.nav.borrow().route();
        let directory = t.index.borrow().as_ref().is_some_and(|i| i.directory)
            || current.as_ref().is_some_and(|p| p.file.is_dir());
        let nested = t
            .source
            .borrow()
            .as_ref()
            .filter(|s| s.temp.is_some())
            .map(|s| s.label.clone());
        let Some(route) = resolve_address(input, current.as_ref(), directory, nested.as_deref())
        else {
            self.notice(tr("Расположение не найдено", "Location not found"));
            return false;
        };
        self.navigate_to(route)
    }
    fn valid_route(&self, t: &Tab, route: &Route) -> bool {
        let same = t
            .source
            .borrow()
            .as_ref()
            .is_some_and(|s| s.file == route.file);
        if same {
            if t.index
                .borrow()
                .as_ref()
                .is_some_and(|ix| !ix.is_dir(&route.at))
            {
                self.notice(tr("Каталог не найден", "Folder not found"));
                return false;
            }
        } else if !route.file.exists() {
            self.notice(tr("Расположение не найдено", "Location not found"));
            return false;
        }
        true
    }
    fn show_route(self: &Rc<Self>, t: &Rc<Tab>, route: &Route) {
        let same = t
            .source
            .borrow()
            .as_ref()
            .is_some_and(|s| s.file == route.file);
        t.query.replace(String::new());
        t.error.replace(String::new());
        if same {
            self.show_tab();
            return;
        }
        t.expanded.borrow_mut().clear();
        let src = Source::plain(route.file.clone());
        t.source.replace(Some(src));
        t.index.replace(None);
        self.updating.set(true);
        self.search.set_text("");
        self.updating.set(false);
        self.load(t);
    }
    fn navigate_to(self: &Rc<Self>, route: Route) -> bool {
        let Some(t) = self.current() else {
            return false;
        };
        if !self.valid_route(&t, &route) {
            return false;
        }
        // A temporary nested archive retains ownership of its materialized file.
        // Leaving it for a filesystem location opens a separate ordinary window.
        if t.source
            .borrow()
            .as_ref()
            .is_some_and(|s| s.temp.is_some() && s.file != route.file)
        {
            let window = self.app().window(true);
            window.open(Source::plain(route.file.clone()));
            window.document.nav.borrow_mut().go_to(route);
            window.render();
        } else {
            t.nav.borrow_mut().go_to(route.clone());
            self.show_route(&t, &route);
        }
        true
    }
    pub fn go(self: &Rc<Self>, dest: String) -> bool {
        let Some(t) = self.current() else {
            return false;
        };
        let Some(current) = t.nav.borrow().route() else {
            return false;
        };
        if t.index.borrow().as_ref().is_some_and(|i| i.directory) {
            if dest.is_empty() {
                return true;
            }
            return self.navigate_address(current.file.join(dest).to_string_lossy().as_ref());
        }
        if !self.valid_route(
            &t,
            &Route {
                file: current.file.clone(),
                at: dest.clone(),
            },
        ) {
            return false;
        }
        t.nav.borrow_mut().go(dest);
        t.query.replace(String::new());
        t.error.replace(String::new());
        self.show_tab();
        true
    }
    pub fn can_up(&self) -> bool {
        let Some(t) = self.current() else {
            return false;
        };
        if !t.nav.borrow().at.is_empty() {
            return true;
        }
        let source = t.source.borrow();
        let Some(src) = source.as_ref() else {
            return false;
        };
        if src.temp.is_some() {
            return src
                .parent_tab
                .as_ref()
                .and_then(std::rc::Weak::upgrade)
                .is_some();
        }
        src.file.parent().is_some()
    }
    pub fn navigate_up(self: &Rc<Self>) {
        let Some(t) = self.current() else {
            return;
        };
        let at = t.nav.borrow().at.clone();
        if !at.is_empty() {
            self.go(parent(&at).into());
            return;
        }
        let source = t.source.borrow();
        let Some(src) = source.as_ref() else {
            return;
        };
        if src.temp.is_some() {
            let parent = src.parent_tab.as_ref().and_then(std::rc::Weak::upgrade);
            let route = src.parent_route.clone();
            drop(source);
            let win = parent.and_then(|doc| {
                self.app()
                    .windows
                    .borrow()
                    .iter()
                    .find(|win| Rc::ptr_eq(&win.document, &doc))
                    .cloned()
            });
            if let Some(win) = win {
                if let Some(route) = route {
                    win.navigate_to(route);
                }
                win.win.present();
            }
        } else if let Some(path) = src.file.parent().map(Path::to_path_buf) {
            drop(source);
            self.navigate_to(Route::root(path));
        }
    }
    pub fn navigate_root(self: &Rc<Self>) {
        self.go(String::new());
    }
    pub fn navigate_back(self: &Rc<Self>) {
        let Some(t) = self.current() else {
            return;
        };
        let route = t.nav.borrow().previous().cloned();
        if let Some(route) = route.filter(|r| self.valid_route(&t, r)) {
            t.nav.borrow_mut().prev();
            self.show_route(&t, &route);
        }
    }
    pub fn navigate_forward(self: &Rc<Self>) {
        let Some(t) = self.current() else {
            return;
        };
        let route = t.nav.borrow().following().cloned();
        if let Some(route) = route.filter(|r| self.valid_route(&t, r)) {
            t.nav.borrow_mut().forward();
            self.show_route(&t, &route);
        }
    }
    pub fn select_drive(self: &Rc<Self>) {
        // Native monitor supplies only mounted locations; no mounting or system
        // changes occur. A root entry is available even without a volume monitor.
        let mut locations = std::collections::BTreeMap::new();
        locations.insert(
            PathBuf::from("/"),
            tr("Файловая система", "File system").to_owned(),
        );
        for mount in gio::VolumeMonitor::get().mounts() {
            if let Some(path) = mount.root().path() {
                locations
                    .entry(path)
                    .or_insert_with(|| mount.name().to_string());
            }
        }
        let dialog = gtk::Window::builder()
            .title(tr("Выбор диска", "Select drive"))
            .transient_for(self.base())
            .application(&self.app().gtk)
            .modal(true)
            .default_width(420)
            .default_height(220)
            .build();
        dialog.add_css_class("archive-dialog");
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        for setter in [
            gtk::prelude::WidgetExt::set_margin_top,
            gtk::prelude::WidgetExt::set_margin_bottom,
            gtk::prelude::WidgetExt::set_margin_start,
            gtk::prelude::WidgetExt::set_margin_end,
        ] {
            setter(&content, 8);
        }
        let list = gtk::Box::new(gtk::Orientation::Vertical, 4);
        for (path, name) in locations {
            let b = gtk::Button::with_label(&format!("{name} — {}", path.display()));
            b.set_tooltip_text(Some(path.to_string_lossy().as_ref()));
            let weak = Rc::downgrade(self);
            let dlg = dialog.downgrade();
            b.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade()
                    && w.navigate_to(Route::root(path.clone()))
                    && let Some(d) = dlg.upgrade()
                {
                    d.close();
                }
            });
            list.append(&b);
        }
        content.append(
            &gtk::ScrolledWindow::builder()
                .child(&list)
                .vexpand(true)
                .build(),
        );
        let cancel = gtk::Button::with_label(tr("Отмена", "Cancel"));
        cancel.set_halign(gtk::Align::End);
        let dlg = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(d) = dlg.upgrade() {
                d.close();
            }
        });
        content.append(&cancel);
        dialog.set_child(Some(&content));
        let keys = gtk::EventControllerKey::new();
        let dlg = dialog.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk::gdk::Key::Escape
                && let Some(d) = dlg.upgrade()
            {
                d.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        dialog.add_controller(keys);
        dialog.present();
    }
    pub fn enter(self: &Rc<Self>, r: &Item) {
        if r.is_parent() {
            self.navigate_up();
            return;
        }
        let Some(t) = self.current() else {
            return;
        };
        if t.index.borrow().as_ref().is_some_and(|i| i.directory) {
            if let Some(file) = self.file() {
                self.navigate_address(file.join(&r.path).to_string_lossy().as_ref());
            }
            return;
        }
        if r.folder {
            self.go(clean(&r.path));
        } else {
            actions::tool(self, "preview", Some(r.path.clone().into()));
        }
    }
    pub fn render(self: &Rc<Self>) {
        let Some(t) = self.current() else { return };
        let title = t
            .source
            .borrow()
            .as_ref()
            .map(|s| s.nested_name.as_ref().unwrap_or(&s.label).clone());
        let appname = tr("Архиватор Mosaic", "Mosaic Archive Manager");
        self.win.set_title(Some(
            &title
                .as_ref()
                .map(|s| format!("{s} — {appname}"))
                .unwrap_or_else(|| appname.into()),
        ));
        let error = t.error.borrow();
        self.notice(if t.loading.get() {
            tr("Чтение каталога…", "Reading directory…")
        } else if !error.is_empty() {
            &error
        } else if title.is_none() {
            tr(
                "Откройте архив (Ctrl+O) или создайте новый (Ctrl+N).",
                "Open an archive (Ctrl+O) or create one (Ctrl+N).",
            )
        } else {
            ""
        });
        drop(error);
        self.refresh_address();
        let a = self.app();
        self.table.mode(self.mode.selected(), &a.prefs.borrow());
        self.side
            .set_visible(self.mode.selected() == 6 || a.prefs.borrow().tree);
        let entering_info = !self.info.is_visible() && a.prefs.borrow().details;
        self.info.set_visible(a.prefs.borrow().details);
        if entering_info {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
                if let Some(w) = weak.upgrade() {
                    w.right.set_position(if w.narrow.get() {
                        (w.right.height() * 57 / 100).max(100)
                    } else {
                        (w.right.width() - 230).max(140)
                    });
                }
            });
        }
        self.tree();
        self.relist();
    }
    pub fn relist(self: &Rc<Self>) {
        let token = self.generation.get().wrapping_add(1);
        self.generation.set(token);
        let Some(t) = self.current() else { return };
        let Some(index) = t.index.borrow().clone() else {
            self.table.search_pending.set(false);
            self.table.rows.replace(vec![]);
            self.summary();
            return;
        };
        let query = t.query.borrow().clone();
        let dir = t.nav.borrow().at.clone();
        if query.trim().is_empty() {
            self.table.search_pending.set(false);
            let mut rows = index.rows(&dir, "");
            if dir.is_empty() && self.can_up() {
                rows.insert(0, Item::parent_row());
            }
            self.table.sel.unselect_all();
            self.table.rows.replace(rows);
            self.summary();
            return;
        }
        self.table.search_pending.set(true);
        self.table.sel.unselect_all();
        self.table.rows.replace(vec![]);
        self.summary();
        let (tx, rx) = async_channel::bounded(1);
        let weak = Rc::downgrade(self);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(index.rows(&dir, &query));
        });
        glib::spawn_future_local(async move {
            if let Ok(rows) = rx.recv().await
                && let Some(w) = weak.upgrade()
                && w.generation.get() == token
            {
                w.table.search_pending.set(false);
                w.table.sel.unselect_all();
                w.table.rows.replace(rows);
                w.summary();
            }
        });
    }
    fn decorate_address(&self) {
        let attrs = gtk::pango::AttrList::new();
        if !address_focused(self) {
            let source = self.document.source.borrow();
            if let Some(s) = &*source
                && !s.file.is_dir()
            {
                let prefix = if s.temp.is_some() {
                    s.label.clone()
                } else {
                    s.file.to_string_lossy().into_owned()
                };
                if self.address.text().starts_with(&prefix) {
                    let name = if s.temp.is_some() {
                        prefix.rsplit(" › ").next().unwrap_or(&prefix)
                    } else {
                        prefix.rsplit('/').next().unwrap_or(&prefix)
                    };
                    let mut weight = gtk::pango::AttrInt::new_weight(gtk::pango::Weight::Bold);
                    weight.set_start_index((prefix.len() - name.len()) as u32);
                    weight.set_end_index(prefix.len() as u32);
                    attrs.insert(weight);
                }
            }
        }
        self.address.set_attributes(&attrs);
    }
    fn refresh_address(self: &Rc<Self>) {
        let Some(t) = self.current() else {
            return;
        };
        let address = self.display_address().unwrap_or_default();
        let previous = self.updating.replace(true);
        // A refresh of the same location must not erase text currently being
        // typed while catalog inspection finishes in the background.
        if !address_focused(self)
            || self.address.tooltip_text().as_deref() != Some(address.as_str())
            || self.address.text().as_str() == address
        {
            self.address.set_text(&address);
        }
        self.address
            .set_tooltip_text((!address.is_empty()).then_some(address.as_str()));
        self.updating.set(previous);
        self.decorate_address();
        let source = t.source.borrow();
        let directory = t.index.borrow().as_ref().is_some_and(|i| i.directory)
            || source.as_ref().is_some_and(|s| s.file.is_dir());
        self.address_icon
            .set_tooltip_text((!address.is_empty()).then_some(address.as_str()));
        self.address_icon
            .set_icon_name(Some(if directory || source.is_none() {
                "mosaic-files-folder"
            } else {
                "mosaic-files-archive"
            }));
        let popover = gtk::Popover::new();
        let list = gtk::Box::new(gtk::Orientation::Vertical, 1);
        let nav = t.nav.borrow();
        let history: Vec<_> = nav.history().cloned().collect();
        for route in &history {
            let nested = source
                .as_ref()
                .filter(|s| s.file == route.file && s.temp.is_some())
                .map(|s| s.label.as_str());
            let display = route.address(route.file.is_dir(), nested);
            let b = gtk::Button::new();
            let label = table::label(&display);
            label.set_max_width_chars(55);
            b.set_child(Some(&label));
            b.set_tooltip_text(Some(&display));
            let route = route.clone();
            let weak = Rc::downgrade(self);
            let pop = popover.downgrade();
            b.connect_clicked(move |_| {
                if let Some(p) = pop.upgrade() {
                    p.popdown();
                }
                if let Some(w) = weak.upgrade() {
                    w.navigate_to(route.clone());
                }
            });
            list.append(&b);
        }
        popover.set_child(Some(
            &gtk::ScrolledWindow::builder()
                .child(&list)
                .max_content_height(280)
                .propagate_natural_height(true)
                .build(),
        ));
        self.history.set_popover(Some(&popover));
        self.history.set_sensitive(!history.is_empty());
    }
    pub fn tree(&self) {
        if self.side.is_visible() || self.peek.is_active() {
            self.populate_tree();
        }
    }
    pub fn populate_tree(&self) {
        let Some(t) = self.current() else { return };
        let Some(index) = t.index.borrow().clone() else {
            self.dir_names.splice(0, self.dir_names.n_items(), &[]);
            return;
        };
        let at = t.nav.borrow().at.clone();
        let mut expanded = t.expanded.borrow_mut();
        expanded.insert(String::new());
        let mut f = at.as_str();
        while !f.is_empty() {
            expanded.insert(f.to_owned());
            f = parent(f);
        }
        let mut list = vec![String::new()];
        let mut stack = vec![(String::new(), 0usize)];
        while let Some((dir, pos)) = stack.pop() {
            let Some(ids) = index.children.get(&dir) else {
                continue;
            };
            if let Some(idx) = ids.get(pos) {
                stack.push((dir, pos + 1));
                let item = &index.items[*idx];
                if item.folder {
                    let path = clean(&item.path);
                    if !path.is_empty() {
                        list.push(path.clone());
                        if expanded.contains(&path) {
                            stack.push((path, 0));
                        }
                    }
                }
            }
        }
        let refs = list.iter().map(String::as_str).collect::<Vec<_>>();
        self.dir_names.splice(0, self.dir_names.n_items(), &refs);
        if let Some(i) = refs.iter().position(|path| *path == at) {
            self.dir_selection.set_selected(i as u32);
        }
    }
    pub fn summary(&self) {
        let Some(t) = self.current() else { return };
        let data = t.index.borrow().clone();
        let rows = self.table.selected();
        actions::sensitivity(self, &t, data.as_deref(), &rows);
        let Some(ix) = data else {
            self.status.set_text("");
            for part in &self.status_parts {
                part.set_text("");
                part.set_tooltip_text(None);
            }
            wipe(&self.details);
            return;
        };
        let mut counts = format!(
            "{}: {} · {}: {}",
            tr("Файлы", "Files"),
            ix.files,
            tr("Папки", "Folders"),
            ix.dirs
        );
        if !t.query.borrow().is_empty() {
            counts.push_str(&format!(
                " · {}: {}",
                tr("Найдено", "Matches"),
                if self.table.search_pending.get() {
                    "…".into()
                } else {
                    self.table.rows.n_items().to_string()
                }
            ));
        }
        let size = ix.selection_bytes(&rows);
        let selected = format!(
            "{}: {} ({})",
            tr("Выбрано", "Selected"),
            rows.len(),
            size.map(bytes).unwrap_or_else(|| "—".into())
        );
        let data = format!(
            "{}: {}",
            if ix.directory {
                tr("Файлы здесь", "Files here")
            } else {
                tr("Данные", "Data")
            },
            ix.unpacked.map(bytes).unwrap_or_else(|| "—".into())
        );
        let archive = format!(
            "{}: {}",
            tr("Архив", "Archive"),
            ix.bytes.map(bytes).unwrap_or_else(|| "—".into())
        );
        // Only whole-container measurements may be compared; selection is independent.
        let change = if ix.directory {
            String::new()
        } else {
            change_text(super::classic::size_change(
                ix.unpacked,
                ix.bytes,
                ix.files == 0 && ix.dirs == 0,
            ))
        };
        let temporary = t.source.borrow().as_ref().is_some_and(|s| s.temp.is_some());
        let container = if ix.directory {
            String::new()
        } else {
            let readonly = if temporary || !ix.writable_location || !ix.update {
                tr(" · Только чтение", " · Read-only")
            } else {
                ""
            };
            format!("{} · {archive}{readonly}", ix.format)
        };
        let bits = vec![selected, counts, data, container, change];
        let line = bits
            .iter()
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("   ·   ");
        for (part, text) in self.status_parts.iter().zip(&bits) {
            part.set_text(text);
            part.set_tooltip_text(Some(&line));
        }
        self.status.set_text(&line);
        self.status.set_tooltip_text(Some(&line));
        if !self.info.is_visible() {
            return;
        }
        wipe(&self.details);
        let heading = table::label(if rows.len() == 1 {
            tr("Сведения об элементе", "Member details")
        } else {
            tr("Сведения об архиве", "Archive details")
        });
        heading.add_css_class("archive-section");
        self.details.append(&heading);
        let mut fields = Vec::new();
        if rows.len() == 1 {
            let r = &rows[0];
            let icon = gtk::Image::from_gicon(&r.icon());
            icon.set_pixel_size(36);
            icon.set_halign(gtk::Align::Start);
            self.details.append(&icon);
            for (k, ru, en, _) in COLS {
                if let Some(v) = table::value(r, k) {
                    fields.push((tr(ru, en).to_string(), v))
                }
            }
            fields.push((tr("Путь", "Path").into(), r.path.clone()));
            if r.inferred {
                fields.push((
                    tr("Источник", "Source").into(),
                    tr(
                        "Папка следует из путей записей",
                        "Folder inferred from member paths",
                    )
                    .into(),
                ));
            }
            if !ix.directory {
                // In a narrow window the summary cells are collapsed. Retain the
                // archive-wide context even while inspecting a single member.
                fields.push((tr("Весь архив", "Whole archive").into(), bits[3].clone()));
                fields.push((String::new(), bits[4].clone()));
            }
        } else {
            fields.push((tr("Формат", "Format").into(), ix.format.clone()));
            fields.extend(bits.into_iter().map(|s| (String::new(), s)));
            if !ix.methods.is_empty() {
                fields.push((tr("Методы", "Methods").into(), ix.methods.join(", ")));
            }
            if let Some(e) = ix.crypt {
                fields.push((
                    tr("Шифрование", "Encryption").into(),
                    if e {
                        tr("Есть зашифрованные записи", "Encrypted members present")
                    } else {
                        tr("Нет", "No")
                    }
                    .into(),
                ));
            }
        }
        for (k, v) in fields {
            if !k.is_empty() {
                let l = table::label(&k);
                l.add_css_class("archive-meta-key");
                l.set_margin_top(3);
                self.details.append(&l);
            }
            let l = gtk::Label::builder()
                .label(&v)
                .xalign(0.)
                .wrap(true)
                .selectable(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .build();
            self.details.append(&l);
        }
    }
}

fn change_text(change: super::classic::SizeChange) -> String {
    use super::classic::SizeChange::*;
    let decimal = |tenths: u128| {
        if tenths.is_multiple_of(10) {
            (tenths / 10).to_string()
        } else {
            format!("{}{}{}", tenths / 10, tr(",", "."), tenths % 10)
        }
    };
    match change {
        Saved {
            bytes: n,
            percent_tenths,
        } => {
            let percent = if percent_tenths == 0 {
                tr("<0,1", "<0.1").to_owned()
            } else {
                decimal(percent_tenths)
            };
            format!("{} {percent}% · {}", tr("Экономия", "Saved"), bytes(n))
        }
        Grew {
            bytes: n,
            factor_tenths,
        } => {
            let growth = format!(
                "{} {}",
                tr("Размер вырос на", "Size increased by"),
                bytes(n)
            );
            if factor_tenths <= 10 {
                growth
            } else if tr("ru", "en") == "ru" {
                format!(
                    "{growth} · в {} {}",
                    decimal(factor_tenths),
                    super::classic::times_ru(factor_tenths)
                )
            } else {
                format!("{growth} · {}×", decimal(factor_tenths))
            }
        }
        Equal => tr("Размер не изменился", "Size unchanged").into(),
        NoData { container, empty } => format!(
            "{} · {}: {}",
            if empty {
                tr("Пустой архив", "Empty archive")
            } else {
                tr("Нет данных для сжатия", "No payload bytes")
            },
            tr("Служебные данные", "Container overhead"),
            bytes(container)
        ),
        Unknown => tr("Экономия недоступна", "Savings unavailable").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classic_completion_uses_actual_children_and_paths() {
        use mosaic_archive::backend::{Catalog, Entry};
        let route = Route::root(PathBuf::from("/tmp/fixture.zip"));
        let index = Index::archive(Catalog {
            entries: vec![
                Entry {
                    id: 1,
                    path: "alpha/inner/file".into(),
                    kind: "file".into(),
                    ..Default::default()
                },
                Entry {
                    id: 2,
                    path: "beta/file".into(),
                    kind: "file".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        assert_eq!(
            candidates("a", Some(&route), Some(&index), false, None),
            vec!["alpha"]
        );
        assert_eq!(
            candidates(
                "/tmp/fixture.zip!/alpha/i",
                Some(&route),
                Some(&index),
                false,
                None
            ),
            vec!["/tmp/fixture.zip!/alpha/inner"]
        );
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("project")).unwrap();
        std::fs::write(d.path().join("program.zip"), b"fixture").unwrap();
        let route = Route::root(d.path().to_path_buf());
        assert_eq!(
            candidates("pro", Some(&route), None, true, None),
            vec!["program.zip", "project/"]
        );
        assert!(candidates("missing", Some(&route), None, true, None).is_empty());
    }
}
