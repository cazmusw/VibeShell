use crate::locale::t;
use gtk::{gio, glib, prelude::*};
use std::{
    cell::RefCell,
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
    glib::user_config_dir().join("mosaic-task-manager/columns-v1")
}
fn cols(view: &gtk::ColumnView) -> Vec<gtk::ColumnViewColumn> {
    let l = view.columns();
    (0..l.n_items())
        .filter_map(|i| l.item(i).and_downcast::<gtk::ColumnViewColumn>())
        .collect()
}
fn move_to(v: &gtk::ColumnView, c: &gtk::ColumnViewColumn, p: usize) {
    let all = cols(v);
    if p < all.len() && all.get(p) != Some(c) {
        v.remove_column(c);
        v.insert_column(p as u32, c);
    }
}
thread_local! {static SAVED:RefCell<String>=const{RefCell::new(String::new())};}
pub(super) fn preload() {
    let mut s = String::new();
    if let Ok(f) = fs::File::open(path())
        && f.take(8192).read_to_string(&mut s).is_ok()
    {
        SAVED.with(|v| *v.borrow_mut() = s);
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
pub(super) fn install(view: &gtk::ColumnView) {
    let s = SAVED.with(|v| v.borrow().clone());
    {
        let all = cols(view);
        for (i, item) in state::parse(&s).iter().enumerate() {
            if let Some(c) = all.iter().find(|c| c.id().as_deref() == Some(&item.id)) {
                c.set_visible(item.enabled);
                c.set_fixed_width(if item.width < 0 {
                    super::columns::fit_width(view, c)
                } else {
                    item.width
                });
                move_to(view, c, i);
            }
        }
    }
    if let Some((id, desc)) = state::sort(&s)
        && let Some(c) = cols(view)
            .into_iter()
            .find(|c| c.id().as_deref() == Some(id))
    {
        view.sort_by_column(
            Some(&c),
            if desc {
                gtk::SortType::Descending
            } else {
                gtk::SortType::Ascending
            },
        );
    }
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
        let target = v.downgrade();
        win.connect_close_request(move |win| {
            if let Some(view) = target.upgrade() {
                if let Some(id) = p.borrow_mut().take() {
                    id.remove();
                }
                let text = contents(&view);
                let changed = SAVED.with(|v| *v.borrow() != text);
                if changed || last.borrow().is_some() {
                    SAVED.with(|v| v.borrow_mut().clone_from(&text));
                    *last.borrow_mut() = Some((text, win.application().map(|a| a.hold())));
                    let _ = notify.try_send(());
                }
            }
            glib::Propagation::Proceed
        });
    });
    let target = view.downgrade();
    let later = Rc::new(move || {
        if let Some(id) = pending.borrow_mut().take() {
            id.remove();
        }
        let target = target.clone();
        let pending2 = pending.clone();
        let latest = latest.clone();
        let wake = wake.clone();
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(180), move || {
            pending2.borrow_mut().take();
            if let Some(view) = target.upgrade() {
                let text = contents(&view);
                SAVED.with(|v| v.borrow_mut().clone_from(&text));
                *latest.borrow_mut() = Some((text, None));
                let _ = wake.try_send(());
            }
        });
        *pending.borrow_mut() = Some(id);
    });
    let wake = later.clone();
    view.columns()
        .connect_items_changed(move |_, _, _, _| wake());
    if let Some(sorter) = view.sorter() {
        let wake = later.clone();
        sorter.connect_changed(move |_, _| wake());
    }
    for c in cols(view) {
        let s = later.clone();
        c.connect_fixed_width_notify(move |_| s());
        let s = later.clone();
        c.connect_visible_notify(move |_| s());
    }
}

pub(super) fn chooser(view: &gtk::ColumnView) -> gtk::MenuButton {
    let b = gtk::MenuButton::builder()
        .icon_name("view-list-symbolic")
        .build();
    let cap = t("Настроить столбцы", "Customize columns");
    b.set_tooltip_text(Some(cap));
    b.update_property(&[gtk::accessible::Property::Label(cap)]);
    let pop = gtk::Popover::new();
    let owner = view.downgrade();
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
                c.set_visible(b.is_active());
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
        p.set_child(Some(&body));
        refresh();
    });
    b.set_popover(Some(&pop));
    b
}
