#[path = "table/columns.rs"]
mod columns;
#[path = "table/desktop.rs"]
mod desktop;
#[path = "table/layout.rs"]
mod layout;
#[path = "table/model_update.rs"]
mod model_update;
#[path = "table/projection.rs"]
mod projection;
#[path = "table/query.rs"]
mod query;
#[path = "table/resources.rs"]
mod resources;
#[path = "table/sequence.rs"]
mod sequence;
#[cfg(test)]
#[path = "table/stress.rs"]
pub(crate) mod stress;

use crate::{
    locale::t,
    metrics::Load,
    processes::{Identity, Process},
};
pub use desktop::{Icons, icons};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ops::Deref,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, PartialEq, Eq)]
pub struct Row {
    pub process: Process,
    pub resources: resources::Resources,
    pub name: String,
    pub description: Option<String>,
    pub category: &'static str,
    pub aggregate_cpu: Option<u32>,
    pub aggregate_ram: Option<u64>,
    pub icon: Option<String>,
    pub group: Identity,
    pub members: usize,
    pub nested: bool,
    pub depth: usize,
    pub expanded: bool,
}

#[derive(Clone)]
pub(super) struct Table(Rc<State>);
pub(super) struct WeakTable(std::rc::Weak<State>);
impl WeakTable {
    pub fn upgrade(&self) -> Option<Table> {
        self.0.upgrade().map(Table)
    }
}
pub(super) struct State {
    pub view: gtk::ColumnView,
    pub scroll: gtk::ScrolledWindow,
    pub summary: gtk::Label,
    pub store: gio::ListStore,
    pub selection: gtk::MultiSelection,
    sections: gtk::SortListModel,
    section_sort: gtk::CustomSorter,
    section_header: gtk::SignalListItemFactory,
    cells: columns::Cells,
    raw: RefCell<Arc<[Process]>>,
    items: RefCell<HashMap<Identity, glib::BoxedAnyObject>>,
    order: RefCell<Arc<Vec<Identity>>>,
    expanded: Rc<RefCell<HashSet<Identity>>>,
    grouped: Cell<bool>,
    layout: layout::Layout,
    icons: RefCell<Arc<Icons>>,
    query: RefCell<String>,
    pinned: Cell<Option<Identity>>,
    pending_select: Cell<Option<Identity>>,
    filter: Cell<u32>,
    mine: Cell<bool>,
    extra: RefCell<projection::Extra>,
    search_index: Cell<bool>,
    requested: Cell<u64>,
    intent: Cell<u64>,
    ram_kib: Cell<u64>,
    running: Cell<bool>,
    force_order: Cell<bool>,
    last_sort: Cell<Option<Instant>>,
}
impl Deref for Table {
    type Target = State;
    fn deref(&self) -> &State {
        &self.0
    }
}
impl Table {
    pub fn downgrade(&self) -> WeakTable {
        WeakTable(Rc::downgrade(&self.0))
    }
    pub fn new(
        mine: &gtk::CheckButton,
        search: &gtk::SearchEntry,
        filters: &gtk::DropDown,
    ) -> Self {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let sections = gtk::SortListModel::new(Some(store.clone()), None::<gtk::Sorter>);
        let section_sort = gtk::CustomSorter::new(|a, b| {
            let cat = |x: &glib::Object| {
                x.downcast_ref::<glib::BoxedAnyObject>()
                    .unwrap()
                    .borrow::<Row>()
                    .category
            };
            cat(a).cmp(cat(b)).into()
        });
        let selection = gtk::MultiSelection::new(Some(sections.clone()));
        let view = gtk::ColumnView::new(Some(selection.clone()));
        view.set_reorderable(true);
        view.add_css_class("task-process-table");
        let cells = columns::install(&view);
        let layout = layout::install(&view, mine, filters);
        layout::header_menus(&view, &layout);
        let section_header = columns::headers();
        view.set_header_factory(Some(&section_header));
        sections.set_section_sorter(Some(&section_sort));
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&view)
            .build();
        // A pending post-layout anchor correction must not override explicit input.
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        let cancel = cells.clone();
        wheel.connect_scroll(move |_, _, _| {
            cancel.cancel_anchor();
            glib::Propagation::Proceed
        });
        scroll.add_controller(wheel);
        let press = gtk::GestureClick::new();
        press.set_propagation_phase(gtk::PropagationPhase::Capture);
        let cancel = cells.clone();
        press.connect_pressed(move |_, _, _, _| cancel.cancel_anchor());
        scroll.add_controller(press);
        let keyboard = gtk::EventControllerKey::new();
        keyboard.set_propagation_phase(gtk::PropagationPhase::Capture);
        let cancel = cells.clone();
        keyboard.connect_key_pressed(move |_, _, _, _| {
            cancel.cancel_anchor();
            glib::Propagation::Proceed
        });
        scroll.add_controller(keyboard);
        let summary = gtk::Label::builder().xalign(0.).wrap(true).build();
        summary.add_css_class("task-legend");
        summary.add_css_class("mosaic-muted");
        summary.set_visible(false);
        view.set_tooltip_text(Some(t("Заголовки: вся система без учёта фильтра. Н/д: измерение недоступно. Строки: RSS, чтение + запись, только измеренные TCP-соединения.","Headers: whole system regardless of filter. N/A: measurement unavailable. Rows: RSS, read + write and attributable TCP traffic.")));
        let s = Self(Rc::new(State {
            summary,
            view,
            scroll,
            store,
            selection,
            sections,
            section_sort,
            section_header,
            cells,
            raw: Default::default(),
            items: Default::default(),
            order: Default::default(),
            expanded: layout.expanded.clone(),
            grouped: Cell::new(true),
            layout,
            icons: Default::default(),
            query: Default::default(),
            pinned: Default::default(),
            pending_select: Default::default(),
            filter: Cell::new(filters.selected()),
            mine: Cell::new(mine.is_active()),
            extra: Default::default(),
            search_index: Default::default(),
            requested: Default::default(),
            intent: Default::default(),
            ram_kib: Default::default(),
            running: Default::default(),
            force_order: Default::default(),
            last_sort: Default::default(),
        }));
        let weak = Rc::downgrade(&s.0);
        mine.connect_toggled(move |b| {
            if let Some(inner) = weak.upgrade() {
                let tab = Table(inner);
                tab.mine.set(b.is_active());
                tab.rebuild()
            }
        });
        let weak = Rc::downgrade(&s.0);
        filters.connect_selected_notify(move |b| {
            if let Some(inner) = weak.upgrade() {
                let tab = Table(inner);
                tab.filter.set(b.selected());
                tab.rebuild()
            }
        });
        let weak = Rc::downgrade(&s.0);
        search.connect_search_changed(move |b| {
            if let Some(inner) = weak.upgrade() {
                let tab = Table(inner);
                let q = query::normalize(&b.text());
                if tab
                    .pinned
                    .get()
                    .is_some_and(|id| query::exact(&q) != Some(query::Exact::Pid(id.pid)))
                {
                    tab.pinned.set(None);
                    tab.pending_select.set(None);
                }
                if *tab.query.borrow() != q {
                    *tab.query.borrow_mut() = q;
                    tab.rebuild();
                }
            }
        });
        if let Some(sorter) = s.view.sorter() {
            let weak = Rc::downgrade(&s.0);
            sorter.connect_changed(move |_, _| {
                if let Some(s) = weak.upgrade() {
                    Table(s).rebuild()
                }
            });
        }
        s
    }
    pub fn contains_exact(&self, id: Identity) -> bool {
        self.raw.borrow().iter().any(|r| r.identity == id)
    }
    pub fn snapshot(&self) -> Vec<Process> {
        self.raw.borrow().to_vec()
    }
    pub fn pin_process(&self, id: Identity) -> bool {
        if !self.contains_exact(id) {
            return false;
        }
        *self.query.borrow_mut() = format!("pid:{}", id.pid);
        self.pinned.set(Some(id));
        self.pending_select.set(Some(id));
        self.rebuild();
        true
    }
    pub fn reveal_exact(&self, id: Identity) -> bool {
        if !self.contains_exact(id) {
            return false;
        }
        self.pinned.set(None);
        self.query.borrow_mut().clear();
        self.pending_select.set(Some(id));
        self.rebuild();
        true
    }
    pub fn copy_selection(&self) {
        // Explicit clipboard action; restrict the export to displayed columns. No argv,
        // environment or paths are part of the table schema. Process names may be hostile text.
        let columns = self.view.columns();
        let specs: Vec<_> = (0..columns.n_items())
            .filter_map(|i| {
                let c = columns.item(i).and_downcast::<gtk::ColumnViewColumn>()?;
                if !c.is_visible() {
                    return None;
                }
                columns::clipboard_spec(&c.id()?)
            })
            .collect();
        let selection = self.selection.selection();
        if selection.is_empty() {
            return;
        }
        let mut lines = vec![
            specs
                .iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>()
                .join("\t"),
        ];
        for i in 0..selection.size() as u32 {
            if let Some(item) = self
                .selection
                .item(selection.nth(i))
                .and_downcast::<glib::BoxedAnyObject>()
            {
                let row = item.borrow::<Row>();
                lines.push(
                    specs
                        .iter()
                        .map(|(_, value)| columns::tsv_field(&value(&row)))
                        .collect::<Vec<_>>()
                        .join("\t"),
                );
            }
        }
        self.view.clipboard().set_text(&lines.join("\n"));
    }
    pub fn set_grouped(&self, v: bool) {
        if self.grouped.replace(v) != v {
            self.layout.switch(!v);
            self.rebuild()
        }
    }
    pub fn toggle_group(&self) -> bool {
        let Some(row) = selected_row(&self.selection) else {
            return false;
        };
        if !self.grouped.get() || row.members < 2 || row.nested {
            return false;
        }
        let mut expanded = self.expanded.borrow_mut();
        if !expanded.remove(&row.group) {
            expanded.insert(row.group);
        }
        drop(expanded);
        self.layout.changed();
        self.rebuild();
        true
    }
    pub fn columns_menu(&self) -> gtk::MenuButton {
        layout::chooser(&self.view, &self.layout)
    }
    #[cfg(test)]
    pub fn update(&self, rows: &[Process], icons: Option<Icons>) {
        self.update_rows(Arc::from(rows), icons);
    }
    pub fn update_rows(&self, rows: Arc<[Process]>, icons: Option<Icons>) {
        *self.raw.borrow_mut() = rows;
        if let Some(i) = icons {
            *self.icons.borrow_mut() = Arc::new(i);
        }
        if self.view.is_mapped() || self.store.n_items() == 0 {
            self.request(false)
        }
    }
    pub fn update_headers(&self, load: &Load) {
        self.ram_kib.set(load.memory.map_or(0, |(_, n)| n));
        columns::update_totals(&self.view, load)
    }
    pub fn search_index_enabled(&self) -> bool {
        self.search_index.get()
    }
    pub fn set_search_snapshot(&self, index: projection::Extra) {
        if self.search_index.get() {
            *self.extra.borrow_mut() = index;
        }
    }
    pub fn index_search(&self, enabled: bool) {
        self.search_index.set(enabled);
        if !enabled {
            self.extra.borrow_mut().clone_from(&Arc::default());
        }
        self.rebuild();
    }
    pub fn rebuild(&self) {
        self.request(true)
    }
    fn request(&self, force: bool) {
        self.requested.set(self.requested.get().wrapping_add(1));
        if force {
            self.force_order.set(true);
            self.intent.set(self.intent.get().wrapping_add(1));
        }
        if self.running.replace(true) {
            return;
        }
        let weak = Rc::downgrade(&self.0);
        glib::spawn_future_local(async move {
            loop {
                let Some(state) = weak.upgrade() else { break };
                let tab = Table(state);
                let version = tab.requested.get();
                let intent = tab.intent.get();
                let force = tab.force_order.replace(false)
                    || tab
                        .last_sort
                        .get()
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(3));
                let inp = projection::Input {
                    raw: tab.raw.borrow().clone(),
                    icons: tab.icons.borrow().clone(),
                    grouped: tab.grouped.get(),
                    expanded: tab.expanded.borrow().clone(),
                    query: tab.query.borrow().clone(),
                    pin: if tab.query.borrow().is_empty() {
                        tab.pending_select.get()
                    } else {
                        tab.pinned.get()
                    },
                    mine: tab.mine.get(),
                    filter: tab.filter.get(),
                    extra: tab.extra.borrow().clone(),
                    sort: columns::grouped_sort(&tab.view),
                    old_order: tab.order.borrow().clone(),
                    previous: (!force).then(|| tab.order.borrow().clone()),
                };
                drop(tab);
                let result = gio::spawn_blocking(move || projection::run(inp)).await;
                let Some(state) = weak.upgrade() else { break };
                let tab = Table(state);
                if intent == tab.intent.get() {
                    if let Ok(result) = result {
                        tab.apply(result);
                        if force {
                            tab.last_sort.set(Some(Instant::now()));
                        }
                    }
                    if version == tab.requested.get() {
                        tab.running.set(false);
                        break;
                    }
                } else if force {
                    tab.force_order.set(true);
                }
            }
        });
    }
}
fn selected_ids(s: &gtk::MultiSelection) -> Vec<Identity> {
    let set = s.selection();
    (0..set.size() as u32)
        .filter_map(|n| {
            s.item(set.nth(n))
                .and_downcast::<glib::BoxedAnyObject>()
                .map(|r| r.borrow::<Row>().process.identity)
        })
        .collect()
}
fn restore(s: &gtk::MultiSelection, ids: &[Identity]) {
    if ids.is_empty() {
        if s.selection().size() > 0 {
            s.unselect_all();
        }
        return;
    }
    let wanted: HashSet<_> = ids.iter().copied().collect();
    if selected_ids(s).into_iter().collect::<HashSet<_>>() == wanted {
        return;
    }
    let bits = gtk::Bitset::new_empty();
    for pos in 0..s.n_items() {
        if s.item(pos)
            .and_downcast::<glib::BoxedAnyObject>()
            .is_some_and(|r| wanted.contains(&r.borrow::<Row>().process.identity))
        {
            bits.add(pos);
        }
    }
    s.set_selection(&bits, &gtk::Bitset::new_range(0, s.n_items()));
}
pub fn selected_row(s: &gtk::MultiSelection) -> Option<Row> {
    let set = s.selection();
    if set.size() != 1 {
        return None;
    }
    let item = s
        .item(set.minimum())
        .and_downcast::<glib::BoxedAnyObject>()?;
    Some(item.borrow::<Row>().clone())
}
pub fn selected_process(s: &gtk::MultiSelection) -> Option<Process> {
    selected_row(s).map(|r| r.process)
}
pub(crate) fn preload() {
    layout::preload()
}
pub fn category_label(k: &str) -> &'static str {
    match k {
        "app" => t("Приложение", "App"),
        "system" => t("Системный", "System"),
        _ => t("Фоновый", "Background"),
    }
}
