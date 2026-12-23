#[path = "table/columns.rs"]
mod columns;
#[path = "table/layout.rs"]
mod layout;
#[path = "table/query.rs"]
mod query;
#[path = "table/resources.rs"]
mod resources;
#[cfg(test)]
#[path = "table/stress.rs"]
mod stress;
use crate::{
    locale::t,
    processes::{self, Identity, Process},
};
use gtk::{gio, glib, prelude::*};
use mosaic_core::process_list::changed_rows;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};
#[derive(Clone, PartialEq, Eq)]
pub struct Row {
    pub process: Process,
    pub resources: resources::Resources,
    pub name: String,
    pub category: &'static str,
    pub aggregate_cpu: Option<u32>,
    pub aggregate_ram: Option<u64>,
    pub icon: Option<String>,
    pub group: Identity,
    pub members: usize,
    pub nested: bool,
}
pub type Icons = HashMap<String, String>;
pub fn icons() -> Icons {
    gio::AppInfo::all()
        .into_iter()
        .filter(|a| a.should_show())
        .filter_map(|a| {
            let executable = a.executable()?;
            let key = executable.file_name()?.to_str()?.to_owned();
            let icon = a.icon()?.to_string()?.to_string();
            Some((key, icon))
        })
        .collect()
}
#[derive(Clone)]
pub(super) struct Table {
    pub view: gtk::ColumnView,
    pub scroll: gtk::ScrolledWindow,
    pub store: gio::ListStore,
    pub selection: gtk::SingleSelection,
    sorted: gtk::SortListModel,
    raw: Rc<RefCell<Vec<Process>>>,
    shown: Rc<RefCell<Vec<Row>>>,
    expanded: Rc<RefCell<HashSet<Identity>>>,
    grouped: Rc<Cell<bool>>,
    icons: Rc<RefCell<Icons>>,
    predicate: gtk::CustomFilter,
    pinned: Rc<Cell<Option<Identity>>>,
    query: Rc<RefCell<String>>,
    filtered: gtk::FilterListModel,
    restore_id: Rc<Cell<Option<Identity>>>,
    extra: Rc<RefCell<HashMap<Identity, String>>>,
}
impl Table {
    pub fn new(
        mine: &gtk::CheckButton,
        search: &gtk::SearchEntry,
        filters: &gtk::DropDown,
    ) -> Self {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let q = Rc::new(RefCell::new(String::new()));
        let pinned = Rc::new(Cell::new(None::<Identity>));
        let extra: Rc<RefCell<HashMap<Identity, String>>> = Default::default();
        let filter = gtk::CustomFilter::new({
            let q = q.clone();
            let pin = pinned.clone();
            let extra = extra.clone();
            let mine = mine.downgrade();
            let f = filters.downgrade();
            move |obj| {
                let row = obj
                    .downcast_ref::<glib::BoxedAnyObject>()
                    .unwrap()
                    .borrow::<Row>();
                let p = &row.process;
                let q = q.borrow();
                if let Some(exact) = query::exact(&q) {
                    return match exact {
                        query::Exact::Pid(pid) => {
                            p.identity.pid == pid && pin.get().is_none_or(|id| id == p.identity)
                        }
                        query::Exact::Uid(uid) => p.uid == uid,
                        query::Exact::Unit { system, name } => p
                            .service
                            .as_ref()
                            .is_some_and(|s| s.system == system && s.unit == name),
                    };
                }
                let folded = q.to_lowercase();
                let q = &folded;
                let category = f.upgrade().map(|f| f.selected()).unwrap_or_default();
                (!mine.upgrade().is_some_and(|b| b.is_active()) || p.own)
                    && match category {
                        1 => row.category == "app",
                        2 => row.category == "system",
                        3 => p.state == "Работает",
                        4 => row.aggregate_cpu.unwrap_or_default() >= 100,
                        5 => row.aggregate_ram.unwrap_or_default() >= 512 * 1024,
                        6 => p.disk.unwrap_or_default() > 0,
                        7 => {
                            p.gpu_busy_pct.unwrap_or_default() > 0
                                || p.gpu_vram_bytes.unwrap_or_default() > 0
                        }
                        8 => p.tcp_bps.is_some_and(|(rx, tx)| rx > 0 || tx > 0),
                        _ => true,
                    }
                    && (q.is_empty()
                        || row.name.to_lowercase().contains(q.as_str())
                        || p.name.to_lowercase().contains(q.as_str())
                        || p.user.to_lowercase().contains(q.as_str())
                        || p.service
                            .as_ref()
                            .is_some_and(|s| s.unit.to_lowercase().contains(q.as_str()))
                        || p.identity.pid.to_string().contains(q.as_str())
                        || extra
                            .borrow()
                            .get(&p.identity)
                            .is_some_and(|s| s.contains(q.as_str())))
            }
        });
        let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
        filtered.set_incremental(true);
        let f = filter.downgrade();
        mine.connect_toggled(move |_| {
            if let Some(f) = f.upgrade() {
                f.changed(gtk::FilterChange::Different);
            }
        });
        let f = filter.downgrade();
        filters.connect_selected_notify(move |_| {
            if let Some(f) = f.upgrade() {
                f.changed(gtk::FilterChange::Different);
            }
        });
        let f = filter.downgrade();
        let query = q.clone();
        let pin = pinned.clone();
        search.connect_search_changed(move |s| {
            let val = s.text().trim().to_owned();
            if let Some(want) = pin.get()
                && query::exact(&val) != Some(query::Exact::Pid(want.pid))
            {
                pin.set(None);
            }
            *q.borrow_mut() = val;
            if let Some(f) = f.upgrade() {
                f.changed(gtk::FilterChange::Different);
            }
        });
        let view = gtk::ColumnView::new(None::<gtk::SingleSelection>);
        view.set_reorderable(true);
        columns::install(&view);
        layout::install(&view);
        let sorted = gtk::SortListModel::new(Some(filtered.clone()), None::<gtk::Sorter>);
        let selection = gtk::SingleSelection::new(None::<gio::ListModel>);
        selection.set_autoselect(false);
        selection.set_can_unselect(true);
        selection.set_model(Some(&sorted));
        view.set_model(Some(&selection));
        let restore_id: Rc<Cell<Option<Identity>>> = Default::default();
        let wanted = restore_id.clone();
        let weak = selection.downgrade();
        filtered.connect_pending_notify(move |f| {
            if f.pending() == 0
                && let Some(id) = wanted.take()
                && let Some(s) = weak.upgrade()
                && s.selected_item().is_none()
            {
                restore_selection(&s, id);
            }
        });
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&view)
            .build();
        Self {
            view,
            scroll,
            store,
            selection,
            sorted,
            raw: Default::default(),
            shown: Default::default(),
            expanded: Default::default(),
            grouped: Rc::new(Cell::new(true)),
            icons: Default::default(),
            predicate: filter,
            pinned,
            query,
            filtered,
            restore_id,
            extra,
        }
    }
    pub fn snapshot(&self) -> Vec<Process> {
        self.raw.borrow().clone()
    }
    pub fn pin_process(&self, id: Identity) -> bool {
        if self.raw.borrow().iter().all(|p| p.identity != id) {
            return false;
        }
        *self.query.borrow_mut() = format!("pid:{}", id.pid);
        self.pinned.set(Some(id));
        self.restore_id.set(Some(id));
        self.predicate.changed(gtk::FilterChange::Different);
        restore_selection(&self.selection, id);
        true
    }
    pub fn set_grouped(&self, v: bool) {
        if self.grouped.replace(v) == v {
            return;
        }
        if v {
            self.sorted.set_sorter(None::<&gtk::Sorter>);
        } else {
            let sorter = self.view.sorter();
            self.sorted.set_sorter(sorter.as_ref());
        }
        self.rebuild();
    }
    pub fn toggle_group(&self) -> bool {
        let Some(r) = selected_row(&self.selection) else {
            return false;
        };
        if self.grouped.get() && r.members > 1 && !r.nested {
            let mut set = self.expanded.borrow_mut();
            if !set.remove(&r.group) {
                set.insert(r.group);
            }
            drop(set);
            self.rebuild();
            true
        } else {
            false
        }
    }
    pub fn columns_menu(&self) -> gtk::MenuButton {
        layout::chooser(&self.view)
    }
    pub fn update(&self, after: &[Process], icons: Option<Icons>) {
        if let Some(icons) = icons {
            *self.icons.borrow_mut() = icons;
        }
        *self.raw.borrow_mut() = after.to_vec();
        if self.view.is_mapped() || self.store.n_items() == 0 {
            self.rebuild();
        }
    }
    pub fn index_search(&self, enabled: bool, button: &gtk::CheckButton) {
        self.extra.borrow_mut().clear();
        self.predicate.changed(gtk::FilterChange::Different);
        if !enabled {
            return;
        }
        let identities = self
            .raw
            .borrow()
            .iter()
            .filter(|p| p.own)
            .map(|p| p.identity)
            .collect::<Vec<_>>();
        let f = self.predicate.downgrade();
        let extra = self.extra.clone();
        let weak = button.downgrade();
        glib::spawn_future_local(async move {
            let cache = gio::spawn_blocking(move || {
                identities
                    .into_iter()
                    .filter_map(|id| {
                        let p = processes::properties(id).ok()?;
                        Some((
                            id,
                            format!(
                                "{} {} {}",
                                p.argv.join(" "),
                                p.executable
                                    .as_ref()
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_default(),
                                p.cgroup.unwrap_or_default()
                            )
                            .to_lowercase(),
                        ))
                    })
                    .collect()
            })
            .await;
            if weak.upgrade().is_some_and(|c| c.is_active())
                && let Ok(cache) = cache
            {
                *extra.borrow_mut() = cache;
                if let Some(f) = f.upgrade() {
                    f.changed(gtk::FilterChange::Different);
                }
            }
        });
    }
    pub fn rebuild(&self) {
        let raw = self.raw.borrow();
        let icons = self.icons.borrow();
        let get = |p: &Process| icons.get(&p.name).cloned();
        let category = |p: &Process, app: bool| {
            if app {
                "app"
            } else if p.uid == 0 || p.parent == 0 {
                "system"
            } else {
                "background"
            }
        };
        let make = |p: &Process| Row {
            process: p.clone(),
            resources: resources::Resources::one(p),
            name: p.name.clone(),
            category: category(p, p.app_scope.is_some() || get(p).is_some()),
            aggregate_cpu: p.cpu,
            aggregate_ram: p.rss_kib,
            icon: get(p),
            group: p.identity,
            members: 1,
            nested: false,
        };
        let after = if !self.grouped.get() || !self.query.borrow().is_empty() {
            raw.iter().map(make).collect::<Vec<_>>()
        } else {
            let by_id = raw
                .iter()
                .map(|p| (p.identity, p))
                .collect::<HashMap<_, _>>();
            let groups = processes::groups(&raw);
            let ordering = columns::grouped_sort(&self.view);
            let cmp = |a: &Row, b: &Row| {
                let v = ordering.map_or_else(
                    || b.aggregate_cpu.cmp(&a.aggregate_cpu),
                    |(f, desc)| if desc { f(b, a) } else { f(a, b) },
                );
                v.then_with(|| a.process.name.cmp(&b.process.name))
                    .then_with(|| a.process.identity.pid.cmp(&b.process.identity.pid))
            };
            let existing = groups.iter().map(|g| g.root).collect::<HashSet<_>>();
            self.expanded
                .borrow_mut()
                .retain(|id| existing.contains(id));
            let exp = self.expanded.borrow();
            let mut blocks = Vec::with_capacity(groups.len());
            for g in groups {
                let Some(p) = by_id.get(&g.root).copied() else {
                    continue;
                };
                let mut row = make(p);
                row.aggregate_cpu = g.cpu;
                row.aggregate_ram = g.rss_kib;
                row.members = g.members.len();
                row.resources = resources::Resources::group(
                    g.members.iter().filter_map(|id| by_id.get(id).copied()),
                );
                if row.members > 1 {
                    row.name = format!(
                        "{} {} ({})",
                        if exp.contains(&g.root) { "▾" } else { "▸" },
                        g.name,
                        row.members
                    );
                }
                let mut children = Vec::new();
                if exp.contains(&g.root) {
                    for id in &g.members {
                        if id == &g.root {
                            continue;
                        }
                        if let Some(p) = by_id.get(id) {
                            let mut r = make(p);
                            r.group = g.root;
                            r.nested = true;
                            r.name = format!("    {}", p.name);
                            children.push(r);
                        }
                    }
                }
                children.sort_by(&cmp);
                blocks.push((row, children));
            }
            blocks.sort_by(|a, b| cmp(&a.0, &b.0));
            blocks
                .into_iter()
                .flat_map(|(root, children)| std::iter::once(root).chain(children))
                .collect()
        };
        let mut before = self.shown.borrow_mut();
        let Some(patch) = changed_rows(&before, &after) else {
            return;
        };
        let selected = selected_process(&self.selection).map(|p| p.identity);
        if before.len() == after.len()
            && before
                .iter()
                .zip(&after)
                .all(|(a, b)| a.process.identity == b.process.identity)
        {
            let mut end = before.len();
            while end > 0 {
                if before[end - 1] == after[end - 1] {
                    end -= 1;
                    continue;
                }
                let mut start = end - 1;
                while start > 0 && before[start - 1] != after[start - 1] {
                    start -= 1;
                }
                let items = after[start..end]
                    .iter()
                    .cloned()
                    .map(glib::BoxedAnyObject::new)
                    .collect::<Vec<_>>();
                self.store
                    .splice(start as u32, (end - start) as u32, &items);
                end = start;
            }
        } else {
            let items = after[patch.insert]
                .iter()
                .cloned()
                .map(glib::BoxedAnyObject::new)
                .collect::<Vec<_>>();
            self.store
                .splice(patch.remove.start as u32, patch.remove.len() as u32, &items);
        }
        *before = after;
        if let Some(id) = selected {
            let found = restore_selection(&self.selection, id);
            self.restore_id
                .set((!found && self.filtered.pending() > 0).then_some(id));
        }
    }
}
fn restore_selection(selection: &gtk::SingleSelection, id: Identity) -> bool {
    let pos = (0..selection.n_items()).find(|i| {
        selection
            .item(*i)
            .and_downcast::<glib::BoxedAnyObject>()
            .is_some_and(|item| item.borrow::<Row>().process.identity == id)
    });
    selection.set_selected(pos.unwrap_or(gtk::INVALID_LIST_POSITION));
    pos.is_some()
}
pub fn selected_row(s: &gtk::SingleSelection) -> Option<Row> {
    let obj = s.selected_item().and_downcast::<glib::BoxedAnyObject>()?;
    let r = obj.borrow::<Row>().clone();
    Some(r)
}
pub fn selected_process(s: &gtk::SingleSelection) -> Option<Process> {
    selected_row(s).map(|r| r.process)
}
pub fn category_label(k: &str) -> &'static str {
    match k {
        "app" => t("Приложение", "App"),
        "system" => t("Системный", "System"),
        _ => t("Фоновый", "Background"),
    }
}
