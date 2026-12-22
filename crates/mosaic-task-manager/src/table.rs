#[path = "table/columns.rs"]
mod columns;

use crate::processes::{Identity, Process};
use gtk::{gio, glib, prelude::*};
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
        columns::install(&view);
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
