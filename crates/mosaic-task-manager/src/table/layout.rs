use crate::{locale::t, processes::Identity};
use gtk::{gio, glib, prelude::*};
use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::{
    cell::{Cell, RefCell},
    fs,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    rc::Rc,
};
#[path = "layout_state.rs"]
mod state;
pub(super) use state::KEYS;

fn path() -> PathBuf {
    glib::user_config_dir().join("mosaic-task-manager/columns-v2")
}
fn cols(view: &gtk::ColumnView) -> Vec<gtk::ColumnViewColumn> {
    let l = view.columns();
    (0..l.n_items())
        .filter_map(|i| l.item(i).and_downcast::<gtk::ColumnViewColumn>())
        .collect()
}
// GTK 4.22 and 4.24 create newly visible column cells by iterating all
// GtkListView widget children, including GtkListHeaderWidget section headers.
// Those extra cells survive header teardown and leave dangling widget pointers.
// Unsetting the header factory synchronously releases only section-header
// widgets; it leaves the section sorter, row model, selection and sort intact.
// All structural visibility changes share this small, synchronous transaction.
fn without_section_headers(view: &gtk::ColumnView, edit: impl FnOnce()) {
    struct Restore<'a>(&'a gtk::ColumnView, Option<gtk::ListItemFactory>);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            if let Some(factory) = &self.1 {
                self.0.set_header_factory(Some(factory));
            }
        }
    }
    let restore = Restore(view, view.header_factory());
    if restore.1.is_some() {
        view.set_header_factory(None::<&gtk::ListItemFactory>);
    }
    edit();
}
fn set_visible(column: &gtk::ColumnViewColumn, visible: bool) {
    if column.is_visible() == visible {
        return;
    }
    if let Some(view) = column.column_view() {
        without_section_headers(&view, || column.set_visible(visible));
    } else {
        column.set_visible(visible);
    }
}
pub(super) fn move_to(v: &gtk::ColumnView, c: &gtk::ColumnViewColumn, p: usize) {
    let all = cols(v);
    if p < all.len() && all.contains(c) && all.get(p) != Some(c) {
        // GTK's own drag reorder uses insert_column on an existing column.
        // Explicit remove_column destroys its bound cells and clears its sort.
        v.insert_column(p as u32, c);
    }
}
thread_local! {static SAVED: RefCell<state::Profiles>=RefCell::new(state::Profiles::load("",""));}
thread_local! {
    static LEGACY: RefCell<Option<String>> = const { RefCell::new(None) };
    static CONTEXT: RefCell<Option<String>> = const { RefCell::new(None) };
}
#[cfg(test)]
pub(super) fn can_restore_groups() -> bool {
    CONTEXT.with(|v| v.borrow().is_some())
}
fn expansion_context() -> Option<String> {
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let boot = boot.trim();
    if boot.len() != 36 || !boot.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') {
        return None;
    }
    let ns = fs::metadata("/proc/self/ns/pid").ok()?.ino();
    Some(format!("{boot}:{ns}"))
}
pub(super) fn preload() {
    fn read(path: PathBuf) -> String {
        let mut s = String::new();
        fs::File::open(path)
            .and_then(|f| f.take(16384).read_to_string(&mut s))
            .ok();
        s
    }
    let old = read(path().with_file_name("columns-v1"));
    LEGACY.with(|v| *v.borrow_mut() = (!state::parse(&old).is_empty()).then(|| old.clone()));
    CONTEXT.with(|v| *v.borrow_mut() = expansion_context());
    let current = read(path());
    SAVED.with(|v| *v.borrow_mut() = state::Profiles::load(&current, &old));
}
type SaveSignal = Rc<RefCell<Option<std::rc::Weak<dyn Fn()>>>>;
#[derive(Clone)]
pub(super) struct Layout {
    pages: Rc<RefCell<state::Profiles>>,
    details: Rc<Cell<bool>>,
    pub(super) expanded: Rc<RefCell<HashSet<Identity>>>,
    dirty: SaveSignal,
    applying: Rc<Cell<bool>>,
    view: glib::WeakRef<gtk::ColumnView>,
    mine: glib::WeakRef<gtk::CheckButton>,
    filter: glib::WeakRef<gtk::DropDown>,
}
impl Layout {
    fn record(&self) -> String {
        if let (Some(v), Some(m), Some(f)) = (
            self.view.upgrade(),
            self.mine.upgrade(),
            self.filter.upgrade(),
        ) {
            let mut text = format!(
                "{}filters\t{}\t{}\n",
                contents(&v),
                u8::from(m.is_active()),
                f.selected()
            );
            if !self.details.get() {
                CONTEXT.with(|v| {
                    if let Some(ctx) = v.borrow().as_ref() {
                        let mut ids = self
                            .expanded
                            .borrow()
                            .iter()
                            .map(|id| (id.pid, id.start_time))
                            .collect::<Vec<_>>();
                        ids.sort_unstable();
                        let ids = ids
                            .iter()
                            .take(64)
                            .map(|(p, t)| format!("{p}:{t}"))
                            .collect::<Vec<_>>()
                            .join(",");
                        if !ids.is_empty() {
                            text.push_str(&format!("expanded\t{ctx}\t{ids}\n"));
                        }
                    }
                });
            }
            self.pages.borrow_mut().pages[usize::from(self.details.get())] = text;
        }
        let pages = self.pages.borrow().clone();
        let data = pages.encode();
        SAVED.with(|v| *v.borrow_mut() = pages);
        data
    }
    pub(super) fn switch(&self, details: bool) {
        if self.details.get() == details {
            return;
        }
        self.record();
        self.details.set(details);
        self.apply();
    }
    pub(super) fn changed(&self) {
        if let Some(f) = self
            .dirty
            .borrow()
            .as_ref()
            .and_then(std::rc::Weak::upgrade)
        {
            f();
        }
    }
    fn reset(&self, legacy: bool) {
        let i = usize::from(self.details.get());
        self.pages.borrow_mut().pages[i] = if legacy {
            LEGACY
                .with(|s| s.borrow().clone())
                .unwrap_or_else(|| state::defaults(self.details.get()))
        } else {
            state::defaults(self.details.get())
        };
        if !self.details.get() {
            self.expanded.borrow_mut().clear();
        }
        self.apply();
        self.changed();
        // Re-project cleared expansion state even when the filter did not change.
        if let Some(f) = self.filter.upgrade() {
            f.notify("selected");
        }
    }
    fn apply(&self) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        self.applying.set(true);
        let s = self.pages.borrow().pages[usize::from(self.details.get())].clone();
        let all = cols(&view);
        let entries = state::parse(&s);
        without_section_headers(&view, || {
            // Do not hide and re-show unchanged columns: it tears down useful
            // cells, including the currently focused cell.
            for c in &all {
                let show = c.id().is_some_and(|id| {
                    id.as_str() == "name"
                        || entries.iter().any(|e| e.id == id.as_str() && e.enabled)
                });
                c.set_visible(show);
            }
            for (i, item) in entries.iter().enumerate() {
                if let Some(c) = all.iter().find(|c| c.id().as_deref() == Some(&item.id)) {
                    c.set_fixed_width(if item.width < 0 {
                        super::columns::fit_width(&view, c)
                    } else {
                        item.width
                    });
                    move_to(&view, c, i);
                }
            }
        });
        let (key, desc) = state::sort(&s).unwrap_or(("cpu", true));
        if let Some(c) = all.iter().find(|c| c.id().as_deref() == Some(key)) {
            view.sort_by_column(
                Some(c),
                if desc {
                    gtk::SortType::Descending
                } else {
                    gtk::SortType::Ascending
                },
            );
        }
        let (mine, filter) = state::filters(&s);
        if let Some(m) = self.mine.upgrade() {
            m.set_active(mine);
        }
        if let Some(f) = self.filter.upgrade() {
            f.set_selected(filter);
        }
        self.applying.set(false);
    }
}
fn contents(v: &gtk::ColumnView) -> String {
    let order = v
        .sorter()
        .and_downcast::<gtk::ColumnViewSorter>()
        .and_then(|s| {
            Some(format!(
                "sort\t{}\t{}\n",
                s.primary_sort_column()?.id()?,
                if s.primary_sort_order() == gtk::SortType::Descending {
                    "desc"
                } else {
                    "asc"
                }
            ))
        })
        .unwrap_or_default();
    let mut result: String = cols(v)
        .into_iter()
        .filter_map(|c| {
            Some(format!(
                "{}\t{}\t{}\n",
                c.id()?,
                u8::from(c.is_visible()),
                c.fixed_width()
            ))
        })
        .collect();
    result.push_str(&order);
    result
}
fn save(text: String) -> std::io::Result<()> {
    let path = path();
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".cols-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = (|| {
        f.write_all(text.as_bytes())?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
pub(super) fn install(
    view: &gtk::ColumnView,
    mine: &gtk::CheckButton,
    filter: &gtk::DropDown,
) -> Layout {
    let expanded = SAVED.with(|saved| {
        CONTEXT.with(|ctx| {
            state::decode_expanded(ctx.borrow().as_deref(), &saved.borrow().pages[0])
                .into_iter()
                .map(|(pid, start_time)| Identity { pid, start_time })
                .collect()
        })
    });
    let layout = Layout {
        expanded: Rc::new(RefCell::new(expanded)),
        dirty: Default::default(),
        pages: Rc::new(RefCell::new(SAVED.with(|v| v.borrow().clone()))),
        details: Default::default(),
        applying: Default::default(),
        view: view.downgrade(),
        mine: mine.downgrade(),
        filter: filter.downgrade(),
    };
    layout.apply();
    let last_requested = Rc::new(RefCell::new(layout.record()));
    // One writer serializes small snapshots. Debounce drag-resize and coalesce bursts.
    let pending: Rc<RefCell<Option<glib::SourceId>>> = Default::default();
    let (wake, requests) = async_channel::bounded::<()>(1);
    type WriteRequest = (String, Option<gio::ApplicationHoldGuard>);
    let latest: Rc<RefCell<Option<WriteRequest>>> = Default::default();
    let target = view.downgrade();
    let pending_save = latest.clone();
    glib::spawn_future_local(async move {
        while requests.recv().await.is_ok() {
            let text = pending_save.borrow_mut().take();
            let Some((text, _keep_alive)) = text else {
                continue;
            };
            let _guard = target
                .upgrade()
                .and_then(|v| v.root())
                .and_downcast::<gtk::ApplicationWindow>()
                .and_then(|w| w.application())
                .map(|a| a.hold());
            let result = gio::spawn_blocking(move || save(text)).await;
            if let Ok(Err(err)) = result
                && let Some(w) = target
                    .upgrade()
                    .and_then(|v| v.root())
                    .and_downcast::<gtk::ApplicationWindow>()
            {
                crate::workbench::show_text(
                    &w,
                    t(
                        "Настройки таблицы не сохранены",
                        "Column preferences were not saved",
                    ),
                    &err.to_string(),
                );
            }
        }
    });
    // Flush an unfinished drag/sort on close through the SAME writer. Never race
    // an older async rename or block GTK waiting for disk I/O.
    let p = pending.clone();
    let last = latest.clone();
    let notify = wake.clone();
    let attached = std::cell::Cell::new(false);
    let close_layout = layout.clone();
    let close_requested = last_requested.clone();
    view.connect_realize(move |v| {
        if attached.get() {
            return;
        }
        let Some(win) = v.root().and_downcast::<gtk::ApplicationWindow>() else {
            return;
        };
        attached.set(true);
        let p = p.clone();
        let last = last.clone();
        let notify = notify.clone();
        let current = close_layout.clone();
        let requested = close_requested.clone();
        win.connect_close_request(move |win| {
            {
                let dirty = p.borrow().is_some();
                if let Some(id) = p.borrow_mut().take() {
                    id.remove();
                }
                let text = current.record();
                if dirty || *requested.borrow() != text || last.borrow().is_some() {
                    requested.borrow_mut().clone_from(&text);
                    *last.borrow_mut() = Some((text, win.application().map(|a| a.hold())));
                    let _ = notify.try_send(());
                }
            }
            glib::Propagation::Proceed
        });
    });
    let active_layout = layout.clone();
    let later: Rc<dyn Fn()> = Rc::new(move || {
        if active_layout.applying.get() {
            return;
        }
        if let Some(id) = pending.borrow_mut().take() {
            id.remove();
        }
        let active = active_layout.clone();
        let requested = last_requested.clone();
        let pending2 = pending.clone();
        let latest = latest.clone();
        let wake = wake.clone();
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(180), move || {
            pending2.borrow_mut().take();
            if active.view.upgrade().is_some() {
                let text = active.record();
                requested.borrow_mut().clone_from(&text);
                *latest.borrow_mut() = Some((text, None));
                let _ = wake.try_send(());
            }
        });
        *pending.borrow_mut() = Some(id);
    });
    *layout.dirty.borrow_mut() = Some(Rc::downgrade(&later));
    let wake = later.clone();
    view.columns()
        .connect_items_changed(move |_, _, _, _| wake());
    if let Some(sorter) = view.sorter() {
        let wake = later.clone();
        sorter.connect_changed(move |_, _| wake());
    }
    let wake = later.clone();
    mine.connect_toggled(move |_| wake());
    let wake = later.clone();
    filter.connect_selected_notify(move |_| wake());
    for c in cols(view) {
        let s = later.clone();
        c.connect_fixed_width_notify(move |_| s());
        let s = later.clone();
        c.connect_visible_notify(move |_| s());
    }
    layout
}

/// Native header menus (pointer and keyboard) address the same live columns
/// and selected page as the full keyboard-accessible chooser. No shadow copy.
pub(super) fn header_menus(view: &gtk::ColumnView, layout: &Layout) {
    let group = gio::SimpleActionGroup::new();
    let toggles = gio::Menu::new();
    for col in cols(view) {
        let Some(id) = col.id() else { continue };
        let Some(label) = super::columns::title(&id) else {
            continue;
        };
        let name = format!("show-{id}");
        let act = gio::SimpleAction::new_stateful(&name, None, &col.is_visible().to_variant());
        act.set_enabled(id.as_str() != "name");
        let target = col.downgrade();
        act.connect_activate(move |_, _| {
            if let Some(col) = target.upgrade() {
                set_visible(&col, !col.is_visible());
            }
        });
        let weak = act.downgrade();
        col.connect_visible_notify(move |c| {
            if let Some(a) = weak.upgrade() {
                a.set_state(&c.is_visible().to_variant());
            }
        });
        group.add_action(&act);
        toggles.append(Some(label), Some(&format!("columns.{name}")));
    }
    let fit = gio::SimpleAction::new("fit", Some(glib::VariantTy::STRING));
    let target = view.downgrade();
    fit.connect_activate(move |_, v| {
        if let (Some(view), Some(key)) = (target.upgrade(), v.and_then(|v| v.str()))
            && let Some(col) = cols(&view)
                .into_iter()
                .find(|c| c.id().as_deref() == Some(key))
        {
            col.set_fixed_width(super::columns::fit_width(&view, &col));
        }
    });
    group.add_action(&fit);
    let reset = gio::SimpleAction::new("reset", None);
    let current = layout.clone();
    reset.connect_activate(move |_, _| current.reset(false));
    group.add_action(&reset);
    view.insert_action_group("columns", Some(&group));
    for col in cols(view) {
        let Some(id) = col.id() else { continue };
        let menu = gio::Menu::new();
        let size = gio::MenuItem::new(
            Some(t("Подобрать ширину столбца", "Fit column width")),
            None,
        );
        size.set_action_and_target_value(Some("columns.fit"), Some(&id.to_variant()));
        menu.append_item(&size);
        menu.append_submenu(Some(t("Видимые столбцы", "Visible columns")), &toggles);
        menu.append(
            Some(t("Сбросить вид страницы", "Reset page view")),
            Some("columns.reset"),
        );
        col.set_header_menu(Some(&menu));
    }
}

pub(super) fn chooser(view: &gtk::ColumnView, layout: &Layout) -> gtk::MenuButton {
    let b = gtk::MenuButton::builder()
        .icon_name("view-list-symbolic")
        .build();
    let cap = t("Настроить столбцы", "Customize columns");
    b.set_tooltip_text(Some(cap));
    b.update_property(&[gtk::accessible::Property::Label(cap)]);
    let pop = gtk::Popover::new();
    let owner = view.downgrade();
    let layout = layout.clone();
    pop.connect_show(move |p| {
        let Some(v) = owner.upgrade() else { return };
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        body.set_size_request(300, -1);
        let columns = cols(&v);
        let names = columns
            .iter()
            .map(|c| {
                c.id()
                    .and_then(|s| super::columns::title(&s))
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect::<Vec<_>>();
        let names = names.iter().map(String::as_str).collect::<Vec<_>>();
        let picker = gtk::DropDown::from_strings(&names);
        picker.update_property(&[gtk::accessible::Property::Label(t("Столбец", "Column"))]);
        body.append(&picker);
        let toggle = gtk::CheckButton::with_label(t("Показывать столбец", "Show column"));
        body.append(&toggle);
        let cap = gtk::Label::builder()
            .label(t("Ширина (пиксели)", "Width (pixels)"))
            .xalign(0.)
            .build();
        body.append(&cap);
        let width = gtk::SpinButton::with_range(52., 640., 4.);
        width.update_property(&[gtk::accessible::Property::Label(t(
            "Ширина в пикселях",
            "Width in pixels",
        ))]);
        body.append(&width);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        let left = gtk::Button::with_label(t("Левее", "Move left"));
        let right = gtk::Button::with_label(t("Правее", "Move right"));
        let auto = gtk::Button::with_label(t("Автоширина", "Auto width"));
        for b in [&left, &right, &auto] {
            bar.append(b);
        }
        body.append(&bar);
        let status = gtk::Label::builder().xalign(0.).wrap(true).build();
        body.append(&status);
        let locked = Rc::new(std::cell::Cell::new(false));
        let refresh = Rc::new({
            let locked = locked.clone();
            let picker = picker.downgrade();
            let columns = columns.clone();
            let toggle = toggle.downgrade();
            let width = width.downgrade();
            let left = left.downgrade();
            let right = right.downgrade();
            let status = status.downgrade();
            let v = v.downgrade();
            move || {
                let (Some(pk), Some(vis), Some(w), Some(l), Some(r), Some(st), Some(v)) = (
                    picker.upgrade(),
                    toggle.upgrade(),
                    width.upgrade(),
                    left.upgrade(),
                    right.upgrade(),
                    status.upgrade(),
                    v.upgrade(),
                ) else {
                    return;
                };
                let Some(c) = columns.get(pk.selected() as usize) else {
                    return;
                };
                locked.set(true);
                vis.set_active(c.is_visible());
                vis.set_sensitive(c.id().as_deref() != Some("name"));
                w.set_value(f64::from(c.fixed_width().max(52)));
                let live = cols(&v);
                let pos = live.iter().position(|x| x == c).unwrap_or(0);
                l.set_sensitive(pos > 0);
                r.set_sensitive(pos + 1 < live.len());
                st.set_text(&format!(
                    "{} {} / {} · {}",
                    t("Позиция", "Position"),
                    pos + 1,
                    live.len(),
                    if c.fixed_width() < 0 {
                        t("Автоширина", "Auto width").to_owned()
                    } else {
                        format!("{} px", c.fixed_width())
                    }
                ));
                locked.set(false);
            }
        });
        let active = Rc::new({
            let picker = picker.downgrade();
            move || columns.get(picker.upgrade()?.selected() as usize).cloned()
        });
        let rf = refresh.clone();
        picker.connect_selected_notify(move |_| rf());
        let selected = active.clone();
        let lock = locked.clone();
        toggle.connect_toggled(move |b| {
            if !lock.get()
                && let Some(c) = selected()
            {
                set_visible(&c, b.is_active());
            }
        });
        let selected = active.clone();
        let lock = locked.clone();
        let rf = refresh.clone();
        width.connect_value_changed(move |b| {
            if !lock.get()
                && let Some(c) = selected()
            {
                c.set_fixed_width(b.value_as_int());
                rf();
            }
        });
        for (btn, delta) in [(&left, -1isize), (&right, 1)] {
            let v = v.downgrade();
            let selected = active.clone();
            let rf = refresh.clone();
            btn.connect_clicked(move |_| {
                if let (Some(v), Some(c)) = (v.upgrade(), selected())
                    && let Some(pos) = cols(&v).iter().position(|x| x == &c)
                    && let Some(at) = pos.checked_add_signed(delta)
                {
                    move_to(&v, &c, at);
                    rf();
                }
            });
        }
        let selected = active.clone();
        let rf = refresh.clone();
        let fit_view = v.downgrade();
        auto.connect_clicked(move |_| {
            if let Some(c) = selected()
                && let Some(v) = fit_view.upgrade()
            {
                c.set_fixed_width(super::columns::fit_width(&v, &c));
                rf();
            }
        });
        let reset = gtk::Button::with_label(t("Сбросить вид страницы", "Reset page view"));
        let reset_layout = layout.clone();
        let pop = p.downgrade();
        reset.connect_clicked(move |_| {
            reset_layout.reset(false);
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
        });
        body.append(&reset);
        if LEGACY.with(|s| s.borrow().is_some()) {
            let old = gtk::Button::with_label(t("Вернуть прежний вид", "Restore previous layout"));
            let layout = layout.clone();
            let pop = p.downgrade();
            old.connect_clicked(move |_| {
                layout.reset(true);
                if let Some(p) = pop.upgrade() {
                    p.popdown();
                }
            });
            body.append(&old);
        }
        p.set_child(Some(&body));
        refresh();
    });
    b.set_popover(Some(&pop));
    b
}
