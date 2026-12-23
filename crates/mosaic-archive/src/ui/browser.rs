use super::{
    actions, commands,
    data::{Index, Item, Source, bytes, clean, parent},
    rows::row,
    shell::{Tab, Window, wipe},
    table::{self, COLS},
    tr,
};
use gtk::{gio, glib, prelude::*};
use std::{
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
pub fn wire(w: &Rc<Window>) {
    let weak = Rc::downgrade(w);
    w.notebook.connect_switch_page(move |_, _, i| {
        if let Some(w) = weak.upgrade() {
            w.active.set(Some(i));
            let this = Rc::downgrade(&w);
            glib::idle_add_local_once(move || {
                if let Some(w) = this.upgrade() {
                    w.show_tab()
                }
            });
        }
    });
    let weak = Rc::downgrade(w);
    w.notebook.connect_page_reordered(move |n, _, _| {
        if let Some(w) = weak.upgrade() {
            w.active.set(n.current_page());
            w.app().session();
        }
    });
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
            w.table.view.grab_focus();
        }
    });
    let weak = Rc::downgrade(w);
    w.address.connect_activate(move |s| {
        if let Some(w) = weak.upgrade() {
            let dest = s.text().trim().trim_matches('/').to_owned();
            if w.go(dest) {
                s.set_visible(false);
            }
        }
    });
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
        if w.current()
            .and_then(|t| t.index.borrow().clone())
            .is_some_and(|i| i.update)
        {
            actions::add_files(&w, paths);
        } else {
            for path in paths {
                w.open(Source::plain(path));
            }
        }
        true
    });
    w.table.stack.add_controller(drop);
}
fn context(w: &Rc<Window>, x: i32, y: i32) {
    let m = gio::Menu::new();
    for id in [
        "preview",
        "edit",
        "copy-member",
        "drag-copy",
        "extract",
        "rename",
        "remove",
        "copy",
        "info",
    ] {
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
        self.address.set_visible(false);
        self.render();
    }
    pub fn load(self: &Rc<Self>, t: &Rc<Tab>) {
        self.load_secret(t, None)
    }
    pub fn load_secret(self: &Rc<Self>, t: &Rc<Tab>, secret: Option<zeroize::Zeroizing<String>>) {
        let Some(path) = t.source.borrow().as_ref().map(|s| s.file.clone()) else {
            return;
        };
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
        let initial = rev == 1;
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
                    t.index.replace(Some(data));
                    if initial
                        && let Some(s) = t.source.borrow().as_ref().filter(|s| s.temp.is_none())
                    {
                        w.keep_recent(&s.file);
                    }
                }
                Err(e) => {
                    t.error.replace(e.to_string());
                }
            }
            if w.current().is_some_and(|c| Rc::ptr_eq(&c, &t)) {
                w.render();
            }
            w.app().session();
        });
    }
    pub fn go(self: &Rc<Self>, dest: String) -> bool {
        let Some(t) = self.current() else {
            return false;
        };
        let Some(ind) = t.index.borrow().clone() else {
            return false;
        };
        if !ind.is_dir(&dest) {
            self.notice(tr("Каталог не найден", "Folder not found"));
            return false;
        }
        t.nav.borrow_mut().go(dest);
        t.query.replace(String::new());
        self.show_tab();
        true
    }
    pub fn enter(self: &Rc<Self>, r: &Item) {
        let Some(t) = self.current() else { return };
        if t.index.borrow().as_ref().is_some_and(|i| i.directory) {
            if let Some(file) = self.file() {
                self.open(Source::plain(file.join(&r.path)));
            }
            return;
        }
        if r.folder {
            self.go(clean(&r.path));
        } else {
            actions::tool(self, "preview", Some(PathBuf::from(&r.path)));
        }
    }
    pub fn render(self: &Rc<Self>) {
        let Some(t) = self.current() else { return };
        let i = t.index.borrow().clone();
        let title = t.source.borrow().as_ref().map(|s| s.label.clone());
        let appname = tr("Архиватор Mosaic", "Mosaic Archive Manager");
        self.win.set_title(Some(
            &title
                .as_ref()
                .map(|s| {
                    format!(
                        "{}{} · {appname}",
                        s,
                        i.as_ref()
                            .map(|i| format!(" · {}", i.format))
                            .unwrap_or_default()
                    )
                })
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
        self.breadcrumb();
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
        if let Some(ix) = i {
            for (k, col) in &self.table.cols {
                if !ix.has_column(k) {
                    col.set_visible(false);
                }
            }
        }
        self.tree();
        self.relist();
    }
    pub fn relist(self: &Rc<Self>) {
        let token = self.generation.get().wrapping_add(1);
        self.generation.set(token);
        let Some(t) = self.current() else { return };
        let Some(index) = t.index.borrow().clone() else {
            self.table.rows.replace(vec![]);
            self.summary();
            return;
        };
        let query = t.query.borrow().clone();
        let dir = t.nav.borrow().at.clone();
        if query.trim().is_empty() {
            self.table.rows.replace(index.rows(&dir, ""));
            self.summary();
            return;
        }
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
                w.table.rows.replace(rows);
                w.summary();
            }
        });
    }
    fn breadcrumb(self: &Rc<Self>) {
        wipe(&self.crumb);
        let Some(t) = self.current() else { return };
        let at = t.nav.borrow().at.clone();
        let root = t
            .source
            .borrow()
            .as_ref()
            .map(|s| s.label.clone())
            .unwrap_or_else(|| tr("Архив", "Archive").into());
        let mut buttons = vec![(root, String::new())];
        let mut chain = String::new();
        for s in at.split('/').filter(|s| !s.is_empty()) {
            if !chain.is_empty() {
                chain.push('/')
            }
            chain.push_str(s);
            buttons.push((s.into(), chain.clone()));
        }
        for (name, dest) in buttons {
            let b = gtk::Button::new();
            let l = table::label(&name);
            l.set_max_width_chars(24);
            b.set_child(Some(&l));
            b.set_tooltip_text(Some(&name));
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    w.go(dest.clone());
                }
            });
            self.crumb.append(&b);
        }
        self.address.set_text(&format!("/{at}"));
    }
    pub fn tree(&self) {
        if !self.side.is_visible() {
            return;
        }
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
    }
    pub fn summary(&self) {
        let Some(t) = self.current() else { return };
        let data = t.index.borrow().clone();
        let rows = self.table.selected();
        actions::sensitivity(self, &t, data.as_deref(), &rows);
        let Some(ix) = data else {
            self.status.set_text("");
            wipe(&self.details);
            return;
        };
        let mut bits = vec![format!(
            "{}: {} · {}: {}",
            tr("Файлы", "Files"),
            ix.files,
            tr("Папки", "Folders"),
            ix.dirs
        )];
        if !t.query.borrow().is_empty() {
            bits.push(format!(
                "{}: {}",
                tr("Найдено", "Matches"),
                self.table.rows.n_items()
            ));
        }
        if !rows.is_empty() {
            let size = rows
                .iter()
                .filter(|r| !r.folder)
                .try_fold(0u64, |sum, r| sum.checked_add(r.size?));
            bits.push(format!(
                "{}: {}{}",
                tr("Выбрано", "Selected"),
                rows.len(),
                size.map(|n| format!(" ({})", bytes(n))).unwrap_or_default()
            ));
        }
        if let Some(n) = ix.bytes {
            bits.push(format!("{}: {}", tr("Архив", "Archive"), bytes(n)));
        }
        if let Some(n) = ix.unpacked {
            bits.push(format!("{}: {}", tr("Без сжатия", "Unpacked"), bytes(n)));
        }
        let line = bits.join("   ·   ");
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
        } else {
            fields.push((tr("Формат", "Format").into(), ix.format.clone()));
            fields.extend(bits.into_iter().map(|s| (String::new(), s)));
            if let (Some(a), Some(n)) = (ix.bytes, ix.unpacked)
                && n != 0
            {
                fields.push((
                    tr("Архив / данные", "Archive / data").into(),
                    format!("{:.1}%", 100. * a as f64 / n as f64),
                ));
            }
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
