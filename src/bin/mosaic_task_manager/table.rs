use crate::{
    dashboard, menu,
    processes::{Identity, Process},
};
use gtk::{gio, glib, pango, prelude::*};
use mosaic_core::process_list::{changed_rows, matches_query};
use std::{cell::RefCell, rc::Rc};

pub(super) struct Table {
    pub(super) view: gtk::ColumnView,
    pub(super) scroll: gtk::ScrolledWindow,
    pub(super) store: gio::ListStore,
    pub(super) filtered: gtk::FilterListModel,
    pub(super) selection: gtk::SingleSelection,
}

impl Table {
    pub(super) fn new(mine: &gtk::CheckButton, search: &gtk::SearchEntry) -> Self {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let query = Rc::new(RefCell::new(String::new()));
        let filter = gtk::CustomFilter::new({
            let query = query.clone();
            let mine = mine.clone();
            move |obj| {
                let item = obj.downcast_ref::<glib::BoxedAnyObject>().unwrap();
                let process = item.borrow::<Process>();
                let q = query.borrow();
                matches_query(
                    &q,
                    mine.is_active(),
                    process.own,
                    &process.name,
                    process.identity.pid,
                    &process.user,
                )
            }
        });
        let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
        let weak_filter = filter.downgrade();
        mine.connect_toggled(move |_| {
            if let Some(filter) = weak_filter.upgrade() {
                filter.changed(gtk::FilterChange::Different);
            }
        });
        search.connect_search_changed(move |field| {
            *query.borrow_mut() = field.text().trim().to_lowercase();
            filter.changed(gtk::FilterChange::Different);
        });
        let view = gtk::ColumnView::new(None::<gtk::SingleSelection>);
        let name = text_column("Процесс", 0, |p| p.name.clone(), |a, b| a.name.cmp(&b.name));
        view.append_column(&name);
        view.append_column(&text_column(
            "PID",
            82,
            |p| p.identity.pid.to_string(),
            |a, b| a.identity.pid.cmp(&b.identity.pid),
        ));
        view.append_column(&text_column(
            "Состояние",
            -122,
            |p| p.state.into(),
            |a, b| a.state.cmp(b.state),
        ));
        let cpu = text_column(
            "ЦП",
            90,
            |p| dashboard::pct(p.cpu),
            |a, b| a.cpu.cmp(&b.cpu),
        );
        view.append_column(&cpu);
        view.append_column(&text_column(
            "Память",
            124,
            |p| mem(p.rss_kib),
            |a, b| a.rss_kib.cmp(&b.rss_kib),
        ));
        view.append_column(&text_column(
            "Диск",
            118,
            |p| p.disk.map(dashboard::rate).unwrap_or_else(|| "—".into()),
            |a, b| a.disk.cmp(&b.disk),
        ));
        view.append_column(&text_column(
            "Потоки",
            94,
            |p| p.threads.to_string(),
            |a, b| a.threads.cmp(&b.threads),
        ));
        view.append_column(&text_column(
            "Пользователь",
            -158,
            |p| p.user.clone(),
            |a, b| a.user.cmp(&b.user),
        ));
        view.sort_by_column(Some(&cpu), gtk::SortType::Descending);
        let sorted = gtk::SortListModel::new(Some(filtered.clone()), view.sorter());
        let selection = gtk::SingleSelection::new(None::<gio::ListModel>);
        selection.set_autoselect(false);
        selection.set_can_unselect(true);
        selection.set_model(Some(&sorted));
        view.set_model(Some(&selection));
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&view)
            .build();
        if let Some(sorter) = view.sorter() {
            let weak = view.downgrade();
            sorter.connect_changed(move |_, _| {
                let weak = weak.clone();
                glib::idle_add_local_once(move || {
                    if let Some(view) = weak.upgrade()
                        && view.model().is_some_and(|m| m.n_items() > 0)
                    {
                        view.scroll_to(0, None, gtk::ListScrollFlags::NONE, None);
                    }
                });
            });
        }
        Self {
            view,
            scroll,
            store,
            filtered,
            selection,
        }
    }

    pub(super) fn update(&self, before: &[Process], after: &[Process]) {
        let Some(patch) = changed_rows(before, after) else {
            return;
        };
        let identity = selected_process(&self.selection).map(|p| p.identity);
        let replacement = after[patch.insert]
            .iter()
            .cloned()
            .map(glib::BoxedAnyObject::new)
            .collect::<Vec<_>>();
        self.store.splice(
            patch.remove.start as u32,
            patch.remove.len() as u32,
            &replacement,
        );
        if let Some(identity) = identity {
            select_identity(&self.selection, identity);
        }
    }
}

fn text_column(
    title: &'static str,
    width: i32,
    text: impl Fn(&Process) -> String + 'static,
    compare: fn(&Process, &Process) -> std::cmp::Ordering,
) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let item = item
            .downcast_ref::<gtk::ListItem>()
            .expect("column list item");
        let label = gtk::Label::builder()
            .xalign(if width > 0 { 1. } else { 0. })
            .ellipsize(pango::EllipsizeMode::End)
            .margin_top(3)
            .margin_bottom(3)
            .margin_start(5)
            .margin_end(5)
            .build();
        menu::install(&label, item);
        item.set_child(Some(&label));
    });
    factory.connect_bind(move |_, item| {
        let item = item
            .downcast_ref::<gtk::ListItem>()
            .expect("column list item");
        let label = item
            .child()
            .and_downcast::<gtk::Label>()
            .expect("column label");
        let object = item
            .item()
            .and_downcast::<glib::BoxedAnyObject>()
            .expect("process row");
        let process = object.borrow::<Process>();
        let value = text(&process);
        label.set_text(&value);
        label.set_tooltip_text(Some(&value));
        if title == "ЦП" && process.cpu.unwrap_or_default() >= 30 {
            label.add_css_class("busy");
        } else {
            label.remove_css_class("busy");
        }
    });
    let col = gtk::ColumnViewColumn::new(Some(title), Some(factory));
    if width == 0 {
        col.set_expand(true);
    } else {
        col.set_fixed_width(width.abs());
    }
    col.set_resizable(true);
    col.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| {
        let a = a.downcast_ref::<glib::BoxedAnyObject>().unwrap();
        let b = b.downcast_ref::<glib::BoxedAnyObject>().unwrap();
        compare(&a.borrow(), &b.borrow()).into()
    })));
    col
}

pub(super) fn selected_process(selection: &gtk::SingleSelection) -> Option<Process> {
    let item = selection
        .selected_item()
        .and_downcast::<glib::BoxedAnyObject>()?;
    let process = item.borrow::<Process>().clone();
    Some(process)
}

fn select_identity(selection: &gtk::SingleSelection, identity: Identity) {
    let position = (0..selection.n_items()).find(|position| {
        selection
            .item(*position)
            .and_downcast::<glib::BoxedAnyObject>()
            .is_some_and(|item| item.borrow::<Process>().identity == identity)
    });
    selection.set_selected(position.unwrap_or(gtk::INVALID_LIST_POSITION));
}

pub(super) fn mem(rss: Option<u64>) -> String {
    match rss {
        Some(kib) if kib >= 1024 => format!("{:.1} МиБ", kib as f64 / 1024.).replace('.', ","),
        Some(kib) => format!("{kib} КиБ"),
        None => "—".into(),
    }
}
