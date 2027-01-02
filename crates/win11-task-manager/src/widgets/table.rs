//! Sortable, resizable Windows 11 Fluent table with grouping and heat-shaded cells.

use crate::model::{ColumnId, ColumnSpec, RowKind, TableRow};
use crate::widgets::dialogs::select_columns_dialog;
use crate::widgets::glyph::glyph;
use crate::widgets::icons::AppIcon;
use gtk::gio;
use gtk::glib::prelude::ObjectExt;
use gtk::prelude::*;
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// System-wide values used for the aggregate header row.
#[derive(Clone, Debug)]
pub struct HeatBasis {
    pub cpu_total: f64,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disk_pct: f64,
    pub net_pct: f64,
}

impl Default for HeatBasis {
    fn default() -> Self {
        Self {
            cpu_total: 0.0,
            mem_used: 0,
            mem_total: 1,
            disk_pct: 0.0,
            net_pct: 0.0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HeatMode {
    All,
    GroupsOnly,
    Off,
}

type ContextFn = Box<dyn Fn(usize, f64, f64)>;
type ToggleFn = Box<dyn Fn(usize)>;
type SelectionFn = Box<dyn Fn()>;

struct Callbacks {
    context: Option<ContextFn>,
    toggle: Option<ToggleFn>,
    selection: Vec<SelectionFn>,
}

struct Inner {
    selection: gtk::MultiSelection,
    store: gio::ListStore,
    rows: Rc<RefCell<Rows>>,
    columns: Rc<RefCell<Vec<ColumnSpec>>>,
    sort: Rc<RefCell<Option<(ColumnId, bool)>>>,
    basis: Rc<RefCell<HeatBasis>>,
    heat_mode: Rc<RefCell<HeatMode>>,
    callbacks: Rc<RefCell<Callbacks>>,
    bound: RefCell<BTreeMap<usize, Rc<RowWidgets>>>,
    adjustment: gtk::Adjustment,
    paint_pending: Cell<bool>,
    generation: Cell<u64>,
    arrows: RefCell<Vec<(ColumnId, gtk::Overlay, gtk::Widget, gtk::Widget)>>,
}

#[derive(Clone)]
pub struct Table {
    pub widget: gtk::ScrolledWindow,
    pub header: gtk::Box,
    pub view: gtk::ListView,
    pub selection: gtk::MultiSelection,
    inner: Rc<Inner>,
}

const HEADER_H: i32 = 46;

impl Table {
    pub fn new(columns: Vec<ColumnSpec>, sort: Option<(ColumnId, bool)>) -> Self {
        let store: gtk::gio::ListStore = gtk::gio::ListStore::new::<gtk::StringObject>();
        let selection = gtk::MultiSelection::new(Some(store.clone()));
        let view = gtk::ListView::new(Some(selection.clone()), None::<gtk::ListItemFactory>);
        view.add_css_class("win-table");
        view.set_vexpand(true);
        view.set_hexpand(true);
        view.set_single_click_activate(false);
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        header.add_css_class("table-header");
        header.set_hexpand(true);
        header.set_vexpand(false);
        header.set_valign(gtk::Align::Start);
        header.set_size_request(-1, HEADER_H + 1);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        scroll.set_vexpand(true);
        scroll.set_hexpand(true);
        scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
        let table_root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        table_root.add_css_class("table-root");
        table_root.set_vexpand(true);
        table_root.set_hexpand(true);
        table_root.append(&header);
        table_root.append(&scroll);
        // Horizontal scroller only: keeps the table's minimum width from
        // forcing the window wider than the screen.
        let table_widget = gtk::ScrolledWindow::new();
        table_widget.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
        table_widget.set_child(Some(&table_root));
        table_widget.set_vexpand(true);
        table_widget.set_hexpand(true);

        let inner = Rc::new(Inner {
            selection: selection.clone(),
            store: store.clone(),
            rows: Rc::new(RefCell::new(Rows::default())),
            columns: Rc::new(RefCell::new(columns)),
            sort: Rc::new(RefCell::new(sort)),
            basis: Rc::new(RefCell::new(HeatBasis::default())),
            heat_mode: Rc::new(RefCell::new(HeatMode::All)),
            callbacks: Rc::new(RefCell::new(Callbacks {
                context: None,
                toggle: None,
                selection: Vec::new(),
            })),
            bound: Default::default(),
            paint_pending: Cell::new(false),
            generation: Cell::new(1),
            adjustment: scroll.vadjustment(),
            arrows: Default::default(),
        });

        let factory = gtk::SignalListItemFactory::new();
        // GTK prebinds many rows outside the viewport. Keep a lightweight
        // slot for those, and reuse the cell widgets for the lifetime of the item.
        let pool = Rc::new(RefCell::new(HashMap::new()));
        let setup = pool.clone();
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            root.add_css_class("win-row");
            item.set_child(Some(&root));
            setup.borrow_mut().insert(
                item.clone(),
                Rc::new(RowWidgets {
                    root,
                    cells: Default::default(),
                    generation: Cell::new(0),
                    index: Cell::new(usize::MAX),
                }),
            );
        });
        let weak = Rc::downgrade(&inner);
        let bind = pool.clone();
        factory.connect_bind(move |_, item| {
            let Some(inner) = weak.upgrade() else { return };
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let slot = bind.borrow()[item].clone();
            let i = item.position() as usize;
            slot.index.set(i);
            slot.root.set_widget_name(&i.to_string());
            slot.generation.set(0);
            inner.bound.borrow_mut().insert(i, slot.clone());
            if inner.visible().contains(&i) {
                inner.paint(i, &slot);
            }
        });
        let weak = Rc::downgrade(&inner);
        let unbind = pool.clone();
        factory.connect_unbind(move |_, item| {
            let Some(inner) = weak.upgrade() else { return };
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let pool = unbind.borrow();
            let slot = &pool[item];
            let mut bound = inner.bound.borrow_mut();
            let i = slot.index.get();
            if bound.get(&i).is_some_and(|s| Rc::ptr_eq(s, slot)) {
                bound.remove(&i);
            }
        });
        factory.connect_teardown(move |_, item| {
            pool.borrow_mut()
                .remove(item.downcast_ref::<gtk::ListItem>().unwrap());
        });
        let weak = Rc::downgrade(&inner);
        inner.adjustment.connect_value_changed(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.queue_paint();
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.adjustment.connect_changed(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.queue_paint();
            }
        });
        view.set_factory(Some(&factory));

        let cb = inner.callbacks.clone();
        view.connect_activate(move |_, pos| {
            if let Some(f) = cb.borrow().toggle.as_ref() {
                f(pos as usize);
            }
        });

        // Left-click on the chevron zone of a row toggles group expansion.
        let vtoggle = gtk::GestureClick::new();
        vtoggle.set_button(1);
        vtoggle.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak_view2 = view.downgrade();
        let cb_toggle = inner.callbacks.clone();
        let rows_toggle = inner.rows.clone();
        vtoggle.connect_pressed(move |g, _, x, y| {
            let Some(view_w) = weak_view2.upgrade() else {
                return;
            };
            let view_up: gtk::Widget = view_w.clone().upcast();
            let mut picked = view_w.pick(x, y, gtk::PickFlags::DEFAULT);
            while let Some(w) = picked {
                if w.has_css_class("win-row") {
                    if let Some((rx, _)) = view_w.translate_coordinates(&w, x, y)
                        && (8.0..34.0).contains(&rx)
                    {
                        let idx: usize = w.widget_name().parse().unwrap_or(0);
                        if idx < rows_toggle.borrow().len() {
                            if let Some(f) = cb_toggle.borrow().toggle.as_ref() {
                                f(idx);
                            }
                            g.set_state(gtk::EventSequenceState::Claimed);
                        }
                    }
                    break;
                }
                if w == view_up {
                    break;
                }
                picked = w.parent();
            }
        });
        view.add_controller(vtoggle);

        // Right-click on the list view: pick the actual row widget under the pointer.
        let vclick = gtk::GestureClick::new();
        vclick.set_button(3);
        let weak_view = view.downgrade();
        let selection_ctx = selection.clone();
        let weak_widget = table_widget.downgrade();
        let rows_ctx = inner.rows.clone();
        let cb_ctx = inner.callbacks.clone();
        vclick.connect_pressed(move |g, _, x, y| {
            let Some(widget) = weak_widget.upgrade() else {
                return;
            };
            let Some(view_w) = weak_view.upgrade() else {
                return;
            };
            let borrowed = cb_ctx.borrow();
            let Some(f) = borrowed.context.as_ref() else {
                return;
            };
            let view_up: gtk::Widget = view_w.clone().upcast();
            let mut picked = view_w.pick(x, y, gtk::PickFlags::DEFAULT);
            let mut idx_opt = None;
            while let Some(w) = picked {
                if w.has_css_class("win-row") {
                    idx_opt = w.widget_name().parse::<usize>().ok();
                    break;
                }
                if w == view_up {
                    break;
                }
                picked = w.parent();
            }
            let Some(idx) = idx_opt else { return };
            if idx < rows_ctx.borrow().len() {
                g.set_state(gtk::EventSequenceState::Claimed);
                let bits = gtk::Bitset::new_range(idx as u32, 1);
                let mask = gtk::Bitset::new_range(0, selection_ctx.n_items());
                selection_ctx.set_selection(&bits, &mask);
                let pos = view_w
                    .translate_coordinates(&widget, x, y)
                    .unwrap_or((x, y));
                f(idx, pos.0, pos.1);
            }
        });
        view.add_controller(vclick);

        let sel_cb = inner.callbacks.clone();
        selection.connect_selection_changed(move |_, _, _| {
            for f in &sel_cb.borrow().selection {
                f();
            }
        });

        let table = Self {
            widget: table_widget,
            header,
            view,
            selection,
            inner,
        };
        // Right-click on the header opens the Select columns dialog.
        let hclick = gtk::GestureClick::new();
        hclick.set_button(3);
        let weak_header = table.header.downgrade();
        let weak_inner = Rc::downgrade(&table.inner);
        hclick.connect_pressed(move |_, _, _, _| {
            if let (Some(header), Some(inner)) = (weak_header.upgrade(), weak_inner.upgrade()) {
                open_select_columns(&header, &inner);
            }
        });
        table.header.add_controller(hclick);
        table.rebuild_header();
        table
    }

    pub fn set_on_context(&self, f: impl Fn(usize, f64, f64) + 'static) {
        self.inner.callbacks.borrow_mut().context = Some(Box::new(f));
    }
    pub fn set_on_toggle(&self, f: impl Fn(usize) + 'static) {
        self.inner.callbacks.borrow_mut().toggle = Some(Box::new(f));
    }
    pub fn set_on_selection_changed(&self, f: impl Fn() + 'static) {
        self.inner
            .callbacks
            .borrow_mut()
            .selection
            .push(Box::new(f));
    }

    pub fn set_heat_mode(&self, mode: HeatMode) {
        *self.inner.heat_mode.borrow_mut() = mode;
        self.rebuild_header();
        self.rebind();
    }
    /// Show a vertical separator between the Name and Status columns (Processes page).
    pub fn set_lined(&self, on: bool) {
        if on {
            self.widget.add_css_class("table-lined");
        } else {
            self.widget.remove_css_class("table-lined");
        }
    }

    pub fn columns(&self) -> Vec<ColumnSpec> {
        self.inner.columns.borrow().clone()
    }
    pub fn set_columns(&self, cols: Vec<ColumnSpec>) {
        *self.inner.columns.borrow_mut() = cols;
        self.rebuild_header();
        self.rebind();
    }
    pub fn sort(&self) -> Option<(ColumnId, bool)> {
        *self.inner.sort.borrow()
    }
    pub fn set_sort(&self, sort: Option<(ColumnId, bool)>) {
        self.inner.resort(sort);
    }
    pub fn row(&self, i: usize) -> Option<TableRow> {
        self.inner.rows.borrow().get(i).cloned()
    }
    pub fn rows(&self) -> Vec<TableRow> {
        self.inner.rows.borrow().iter().cloned().collect()
    }

    pub fn set_rows(&self, rows: Vec<TableRow>, basis: HeatBasis) {
        let n = rows.len();
        let store = &self.inner.store;
        let selected = selected_ids(&self.inner);
        *self.inner.basis.borrow_mut() = basis;
        let mut data = self.inner.rows.borrow_mut();
        data.data = rows;
        data.sort(*self.inner.sort.borrow());
        drop(data);
        self.inner.invalidate();
        let old = store.n_items();
        if old > n as u32 {
            store.splice(n as u32, old - n as u32, &[] as &[gtk::StringObject]);
        } else if old < n as u32 {
            let added: Vec<_> = (old..n as u32)
                .map(|i| gtk::StringObject::new(&i.to_string()))
                .collect();
            store.splice(old, 0, &added);
        }
        self.inner.paint_visible();
        update_header_agg(&self.header, &self.inner.basis.borrow());
        restore_ids(&self.inner, &selected);
    }

    pub fn rebind(&self) {
        self.inner.invalidate();
        self.inner.paint_visible();
    }
    pub fn rebuild_header(&self) {
        rebuild_header(&self.header, &self.inner);
    }

    /// Open the "Select columns" dialog (used by the Details "..." menu).
    pub fn open_column_dialog(&self) {
        open_select_columns(&self.header, &self.inner);
    }

    pub fn selected_indices(&self) -> Vec<usize> {
        let bitset = self.selection.selection();
        (0..bitset.size())
            .map(|i| bitset.nth(i as u32) as usize)
            .collect()
    }
    pub fn selected_row(&self) -> Option<TableRow> {
        self.selected_indices()
            .first()
            .and_then(|&i| self.inner.rows.borrow().get(i).cloned())
    }
    pub fn selected_rows(&self) -> Vec<TableRow> {
        let rows = self.inner.rows.borrow();
        self.selected_indices()
            .iter()
            .filter_map(|&i| rows.get(i).cloned())
            .collect()
    }
    #[cfg(test)]
    pub(crate) fn check_viewport(&self) {
        let data = self.inner.rows.borrow();
        let mut visible = 0;
        for y in (4..self.view.height()).step_by(10) {
            let mut picked = self.view.pick(32., y as f64, gtk::PickFlags::DEFAULT);
            while let Some(w) = picked {
                if w.has_css_class("win-row") {
                    let idx = w.widget_name().parse::<usize>().unwrap();
                    let slots = self.inner.bound.borrow();
                    let slot = &slots[&idx];
                    visible += 1;
                    let cells = slot.cells.borrow();
                    assert!(
                        !cells.is_empty(),
                        "empty visible row {idx} in {:?}",
                        self.inner.visible()
                    );
                    let row = data.get(idx).unwrap();
                    assert_eq!(
                        cells[0].label.label().as_str(),
                        cell_text(row, ColumnId::Name),
                        "row {idx} in {:?}",
                        self.inner.visible()
                    );
                    assert_eq!(slot.generation.get(), self.inner.generation.get());
                    break;
                }
                picked = w.parent();
            }
        }
        assert!(visible > 0);
    }

    pub fn select_index(&self, idx: usize) {
        if (idx as u32) < self.selection.n_items() {
            let bits = gtk::Bitset::new_range(idx as u32, 1);
            let mask = gtk::Bitset::new_range(0, self.selection.n_items());
            self.selection.set_selection(&bits, &mask);
        }
    }
}

struct RowWidgets {
    root: gtk::Box,
    cells: RefCell<Vec<CellWidgets>>,
    generation: Cell<u64>,
    index: Cell<usize>,
}

struct NameWidgets {
    chevron: gtk::Box,
    right: gtk::DrawingArea,
    down: gtk::DrawingArea,
    content: gtk::Box,
    icon: AppIcon,
    holder: gtk::Box,
}

struct CellWidgets {
    column: ColumnId,
    cell: gtk::Box,
    label: gtk::Label,
    name: Option<NameWidgets>,
    leaf: Option<gtk::DrawingArea>,
    heat: usize,
    text: String,
}

impl CellWidgets {
    fn new(column: ColumnId) -> Self {
        let cell = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        cell.add_css_class("win-cell");
        cell.set_widget_name(column.code());
        if column.is_numeric() {
            cell.add_css_class("numeric");
        }
        let label = gtk::Label::new(None);
        label.set_widget_name("text");
        label.set_hexpand(true);
        label.set_xalign(if column.is_numeric() { 1.0 } else { 0.0 });
        label.set_valign(gtk::Align::Center);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_single_line_mode(true);
        let name = if column == ColumnId::Name {
            cell.add_css_class("name-cell");
            let chevron = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            chevron.set_size_request(16, 16);
            chevron.set_valign(gtk::Align::Center);
            chevron.add_css_class("name-chevron");
            let right = glyph("chevron_right", 11);
            let down = glyph("chevron_down", 11);
            chevron.append(&right);
            chevron.append(&down);
            cell.append(&chevron);
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            content.set_hexpand(true);
            content.set_valign(gtk::Align::Center);
            let icon = AppIcon::new(16);
            let holder = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            holder.set_size_request(18, 18);
            holder.set_valign(gtk::Align::Center);
            holder.set_halign(gtk::Align::Center);
            holder.append(&icon.widget);
            content.append(&holder);
            content.append(&label);
            cell.append(&content);
            Some(NameWidgets {
                chevron,
                right,
                down,
                content,
                icon,
                holder,
            })
        } else {
            cell.append(&label);
            None
        };
        let leaf = (column == ColumnId::Status).then(|| {
            let leaf = glyph("leaf", 14);
            leaf.add_css_class("eff-leaf");
            leaf.set_size_request(16, 16);
            leaf.set_margin_end(2);
            cell.append(&leaf);
            leaf
        });
        Self {
            column,
            cell,
            label,
            name,
            leaf,
            heat: 0,
            text: String::new(),
        }
    }

    fn update(&mut self, row: &TableRow, width: i32, basis: &HeatBasis, mode: HeatMode) {
        let section = matches!(row.kind, RowKind::Section(_));
        let group = matches!(row.kind, RowKind::Group(_));
        if self.cell.width_request() != width {
            self.cell.set_size_request(width, 0);
            self.label.set_max_width_chars(
                ((width - if self.name.is_some() { 56 } else { 16 }) / 7).max(2),
            );
        }
        let text = if section && self.column != ColumnId::Name {
            String::new()
        } else {
            cell_text(row, self.column)
        };
        if let Some(name) = &self.name {
            name.chevron.set_visible(!section);
            name.right.set_visible(group && !row.expanded);
            name.down.set_visible(group && row.expanded);
            name.content
                .set_margin_start(if row.depth > 0 { 14 } else { 0 });
            name.holder.set_visible(!section);
            if !section && self.text != text {
                name.icon.update(&row.label);
            }
        }
        if let Some(leaf) = &self.leaf {
            leaf.set_visible(row.efficiency && !section);
        }
        if text != self.text {
            self.label.set_label(&text);
            self.text = text;
        }
        if self.column.heat() {
            let level =
                if !section && (mode == HeatMode::All || mode == HeatMode::GroupsOnly && group) {
                    heat_level(row, self.column, basis)
                } else {
                    0
                };
            const CLASSES: [&str; 5] = ["", "heat-1", "heat-2", "heat-3", "heat-4"];
            if level != self.heat {
                if self.heat != 0 {
                    self.cell.remove_css_class(CLASSES[self.heat]);
                }
                if level != 0 {
                    self.cell.add_css_class(CLASSES[level]);
                }
                self.heat = level;
            }
        }
    }
}

impl Inner {
    fn invalidate(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
    }

    // GTK may emit adjustment signals during size allocation. Defer widget
    // changes until allocation is finished and coalesce rapid scroll events.
    fn queue_paint(self: &Rc<Self>) {
        if self.paint_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        gtk::glib::idle_add_local_full(gtk::glib::Priority::HIGH_IDLE, move || {
            if let Some(inner) = weak.upgrade() {
                inner.paint_pending.set(false);
                inner.paint_visible();
            }
            gtk::glib::ControlFlow::Break
        });
    }

    fn visible(&self) -> std::ops::Range<usize> {
        // All rows have the same single-line height. Derive it from GTK's
        // scroll extent so zoom and font settings are respected.
        let a = &self.adjustment;
        let n = self.rows.borrow().len().max(1);
        let h = (a.upper() / n as f64).max(28.0);
        let first = (a.value() / h) as usize;
        let count = if a.page_size() > 0.0 {
            (a.page_size() / h).ceil() as usize
        } else {
            30
        };
        first.saturating_sub(5)..first + count + 6
    }

    fn paint_visible(&self) {
        for (&i, slot) in self.bound.borrow().range(self.visible()) {
            self.paint(i, slot);
        }
    }

    fn paint(&self, i: usize, slot: &RowWidgets) {
        if slot.generation.get() == self.generation.get() {
            return;
        }
        let data = self.rows.borrow();
        let Some(row) = data.get(i) else { return };
        let cols = self.columns.borrow();
        let mut cells = slot.cells.borrow_mut();
        let visible = cols.iter().filter(|c| c.visible);
        if !cells
            .iter()
            .map(|c| c.column)
            .eq(visible.clone().map(|c| c.id))
        {
            for c in cells.drain(..) {
                slot.root.remove(&c.cell);
            }
            for spec in visible.clone() {
                let c = CellWidgets::new(spec.id);
                slot.root.append(&c.cell);
                cells.push(c);
            }
        }
        for (class, active) in [
            ("section-row", matches!(row.kind, RowKind::Section(_))),
            ("group-row", matches!(row.kind, RowKind::Group(_))),
            ("child-row", row.depth > 0),
        ] {
            if active {
                slot.root.add_css_class(class);
            } else {
                slot.root.remove_css_class(class);
            }
        }
        let basis = self.basis.borrow();
        let mode = *self.heat_mode.borrow();
        for (c, spec) in cells.iter_mut().zip(visible) {
            c.update(row, spec.width, &basis, mode);
        }
        slot.generation.set(self.generation.get());
    }

    fn resort(&self, sort: Option<(ColumnId, bool)>) {
        let ids = selected_ids(self);
        *self.sort.borrow_mut() = sort;
        self.rows.borrow_mut().sort(sort);
        self.invalidate();
        self.paint_visible();
        restore_ids(self, &ids);
        for (col, wrapper, up, down) in self.arrows.borrow().iter() {
            if sort.is_some_and(|(id, _)| id == *col) {
                wrapper.add_css_class("sorted");
            } else {
                wrapper.remove_css_class("sorted");
            }
            up.set_visible(sort == Some((*col, true)));
            down.set_visible(sort == Some((*col, false)));
        }
    }
}

fn selected_ids(inner: &Inner) -> std::collections::HashSet<String> {
    let bits = inner.selection.selection();
    let rows = inner.rows.borrow();
    (0..bits.size())
        .filter_map(|i| rows.get(bits.nth(i as u32) as usize))
        .filter(|r| !r.id.is_empty())
        .map(|r| r.id.clone())
        .collect()
}

fn restore_ids(inner: &Inner, selected: &std::collections::HashSet<String>) {
    if selected.is_empty() {
        inner.selection.unselect_all();
        return;
    }
    let bits = gtk::Bitset::new_empty();
    for (i, r) in inner.rows.borrow().iter().enumerate() {
        if selected.contains(&r.id) {
            bits.add(i as u32);
        }
    }
    inner
        .selection
        .set_selection(&bits, &gtk::Bitset::new_range(0, inner.store.n_items()));
}

fn open_select_columns(header: &gtk::Box, inner: &Rc<Inner>) {
    let Some(window) = header.root().and_downcast::<gtk::Window>() else {
        return;
    };
    let cols = inner.columns.borrow().clone();
    let columns = inner.columns.clone();
    let header_c = header.clone();
    let inner_c = inner.clone();
    select_columns_dialog(&window, cols, move |visible| {
        for c in columns.borrow_mut().iter_mut() {
            c.visible = c.id == ColumnId::Name || visible.contains(&c.id);
        }
        rebuild_header(&header_c, &inner_c);
        inner_c.invalidate();
        inner_c.paint_visible();
    });
}

fn update_header_agg(header: &gtk::Box, basis: &HeatBasis) {
    let mut cur = header.first_child();
    while let Some(wrapper) = cur {
        if let Some(col) = ColumnId::from_code(&wrapper.widget_name())
            && let Some(overlay) = wrapper.downcast_ref::<gtk::Overlay>()
            && let Some(child) = overlay.child()
        {
            let mut stack = vec![child];
            while let Some(w) = stack.pop() {
                if let Some(l) = w.downcast_ref::<gtk::Label>()
                    && l.has_css_class("agg-value")
                {
                    l.set_label(&aggregate_text(basis, col));
                }
                let mut c = w.first_child();
                while let Some(ch) = c {
                    stack.push(ch.clone());
                    c = ch.next_sibling();
                }
            }
        }
        cur = wrapper.next_sibling();
    }
}

fn aggregate_text(basis: &HeatBasis, col: ColumnId) -> String {
    use crate::model::format_pct;
    match col {
        ColumnId::Cpu => format_pct(basis.cpu_total),
        ColumnId::Memory => {
            format_pct(basis.mem_used as f64 / basis.mem_total.max(1) as f64 * 100.0)
        }
        ColumnId::Disk => format_pct(basis.disk_pct),
        ColumnId::Network => format_pct(basis.net_pct),
        _ => String::new(),
    }
}

fn rebuild_header(header: &gtk::Box, inner: &Rc<Inner>) {
    inner.arrows.borrow_mut().clear();
    while let Some(child) = header.first_child() {
        header.remove(&child);
    }
    let cols = inner.columns.borrow().clone();
    let cur_sort = *inner.sort.borrow();
    let basis = inner.basis.borrow().clone();
    let show_agg = matches!(*inner.heat_mode.borrow(), HeatMode::All);
    let visible_cols: Vec<ColumnSpec> = cols.into_iter().filter(|c| c.visible).collect();
    for (vis_idx, c) in visible_cols.iter().enumerate() {
        let wrapper = gtk::Overlay::new();
        wrapper.add_css_class("col-header-cell");
        wrapper.set_widget_name(c.id.code());
        if let Some((s, _)) = cur_sort
            && s == c.id
        {
            wrapper.add_css_class("sorted");
        }
        wrapper.set_size_request(c.width, HEADER_H);
        wrapper.set_hexpand(false);
        wrapper.set_vexpand(false);
        wrapper.set_valign(gtk::Align::Start);
        let btn = gtk::Button::new();
        btn.add_css_class("col-header");
        btn.set_hexpand(true);
        btn.set_vexpand(true);
        btn.set_halign(gtk::Align::Fill);
        btn.set_valign(gtk::Align::Fill);
        let vbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
        vbox.set_margin_start(if c.id == ColumnId::Name { 16 } else { 8 });
        vbox.set_margin_end(8);
        vbox.set_margin_top(3);
        vbox.set_margin_bottom(4);
        let align = if c.id.is_numeric() { 1.0 } else { 0.0 };
        if show_agg && c.id.has_aggregate() {
            let agg = gtk::Label::new(Some(&aggregate_text(&basis, c.id)));
            agg.add_css_class("agg-value");
            agg.set_xalign(1.0);
            agg.set_halign(gtk::Align::End);
            agg.set_ellipsize(gtk::pango::EllipsizeMode::End);
            vbox.append(&agg);
        }
        let title = gtk::Label::new(Some(c.label()));
        title.add_css_class("col-title");
        title.set_xalign(align);
        title.set_hexpand(true);
        title.set_valign(gtk::Align::End);
        title.set_vexpand(true);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        vbox.append(&title);
        btn.set_child(Some(&vbox));

        let weak = Rc::downgrade(inner);
        let col_id = c.id;
        btn.connect_clicked(move |_| {
            let Some(inner_c) = weak.upgrade() else {
                return;
            };
            let asc = match *inner_c.sort.borrow() {
                Some((s, asc)) if s == col_id => !asc,
                _ => !col_id.is_numeric(),
            };
            inner_c.resort(Some((col_id, asc)));
        });
        wrapper.set_child(Some(&btn));
        let arrow = |asc: bool| {
            let g = glyph(if asc { "chevron_up" } else { "chevron_down" }, 10);
            g.set_halign(gtk::Align::Start);
            g.set_valign(gtk::Align::Start);
            g.set_margin_start(7);
            g.set_margin_top(5);
            g.set_can_target(false);
            g.set_visible(cur_sort == Some((col_id, asc)));
            wrapper.add_overlay(&g);
            g.upcast::<gtk::Widget>()
        };
        inner
            .arrows
            .borrow_mut()
            .push((col_id, wrapper.clone(), arrow(true), arrow(false)));

        // Resize handle overlays the right edge without adding layout width.
        let handle = gtk::DrawingArea::new();
        handle.add_css_class("col-resize");
        handle.set_size_request(7, -1);
        handle.set_halign(gtk::Align::End);
        handle.set_valign(gtk::Align::Fill);
        handle.set_cursor_from_name(Some("ew-resize"));
        let drag = gtk::GestureDrag::new();
        let start_width = std::rc::Rc::new(std::cell::Cell::new(c.width));
        let width = start_width.clone();
        let initial = inner.columns.clone();
        let id = c.id;
        drag.connect_drag_begin(move |_, _, _| {
            if let Some(col) = initial.borrow().iter().find(|s| s.id == id) {
                width.set(col.width);
            }
        });
        let col_id = c.id;
        let weak_d = Rc::downgrade(inner);
        let header_d = header.downgrade();
        drag.connect_drag_update(move |_, dx, _| {
            let (Some(inner_d), Some(header_d)) = (weak_d.upgrade(), header_d.upgrade()) else {
                return;
            };
            let new_w = ((start_width.get() as f64 + dx).round() as i32).clamp(54, 640);
            if let Some(spec) = inner_d
                .columns
                .borrow_mut()
                .iter_mut()
                .find(|s| s.id == col_id)
            {
                spec.width = new_w;
            }
            if let Some(w) = header_d.first_child() {
                let mut i = 0usize;
                let mut cur = Some(w);
                while let Some(w) = cur {
                    if i == vis_idx {
                        if let Some(overlay) = w.downcast_ref::<gtk::Overlay>() {
                            overlay.set_size_request(new_w, HEADER_H);
                        }
                        break;
                    }
                    i += 1;
                    cur = w.next_sibling();
                }
            }
            inner_d.invalidate();
            inner_d.paint_visible();
        });
        handle.add_controller(drag);
        wrapper.add_overlay(&handle);
        header.append(&wrapper);
    }
}

pub fn heat_level(row: &TableRow, col: ColumnId, basis: &HeatBasis) -> usize {
    let level = |v: f64, t1: f64, t2: f64, t3: f64| -> usize {
        if v < t1 {
            1
        } else if v < t2 {
            2
        } else if v < t3 {
            3
        } else {
            4
        }
    };
    match col {
        ColumnId::Cpu => level(row.cpu, 0.1, 1.0, 5.0),
        ColumnId::Memory => {
            let pct = row.mem as f64 / basis.mem_total.max(1) as f64 * 100.0;
            level(pct, 0.5, 3.0, 12.0)
        }
        ColumnId::Disk => {
            let mbps = row.disk / (1024.0 * 1024.0);
            level(mbps, 0.05, 1.0, 20.0)
        }
        ColumnId::Network => {
            let mbps = row.net * 8.0 / 1_000_000.0;
            level(mbps, 0.05, 1.0, 10.0)
        }
        _ => 1,
    }
}

fn cell_text(row: &TableRow, col: ColumnId) -> String {
    use crate::model::{
        format_bytes_short, format_cpu_time, format_disk_rate, format_memory, format_net_rate,
        format_pct,
    };
    match col {
        ColumnId::Name => {
            if matches!(row.kind, RowKind::Section(_)) {
                format!("{} {}", row.label, row.sublabel)
            } else {
                row.label.clone()
            }
        }
        ColumnId::Status => row.status.clone(),
        ColumnId::Cpu => format_pct(row.cpu),
        ColumnId::Memory => format_memory(row.mem),
        ColumnId::Disk => format_disk_rate(row.disk),
        ColumnId::Network => format_net_rate(row.net),
        ColumnId::Gpu => format_pct(row.gpu),
        ColumnId::Pid => {
            if row.pid > 0 {
                row.pid.to_string()
            } else {
                String::new()
            }
        }
        ColumnId::User => row.user.clone(),
        ColumnId::Description => row.description.clone(),
        ColumnId::Publisher => row.publisher.clone(),
        ColumnId::CpuTime => format_cpu_time(row.cpu_time),
        ColumnId::Priority => priority_label(row.priority).to_string(),
        ColumnId::Threads => {
            if row.threads > 0 {
                row.threads.to_string()
            } else {
                String::new()
            }
        }
        ColumnId::Handles => {
            if row.handles > 0 {
                row.handles.to_string()
            } else {
                String::new()
            }
        }
        ColumnId::Impact => impact_label(row.impact).to_string(),
        ColumnId::Type => row.type_label.clone(),
        ColumnId::Group => row.type_label.clone(),
        ColumnId::NetworkTotal => format_bytes_short(row.net as u64),
        ColumnId::MeteredNetwork if row.threads == 0 => crate::i18n::tr("n_a").into(),
        ColumnId::MeteredNetwork => format_bytes_short(row.threads as u64 * 1024),
        ColumnId::TileUpdates if row.handles == 0 => crate::i18n::tr("n_a").into(),
        ColumnId::TileUpdates => row.handles.to_string(),
        ColumnId::Downloads => format_bytes_short(row.disk as u64),
        ColumnId::Uploads => format_bytes_short(row.mem),
        ColumnId::Architecture => row.arch.clone(),
        ColumnId::Notifications => crate::i18n::tr("n_a").into(),
        ColumnId::Session => row.session.clone(),
        ColumnId::ClientName => row.client.clone(),
        ColumnId::CommandLine => row.command.clone(),
    }
}

fn impact_label(level: u8) -> &'static str {
    match level {
        3 => crate::i18n::tr("impact_high"),
        2 => crate::i18n::tr("impact_medium"),
        1 => crate::i18n::tr("impact_low"),
        _ => crate::i18n::tr("impact_not_measured"),
    }
}

fn priority_label(nice: i32) -> &'static str {
    match nice {
        i32::MIN..=-15 => crate::i18n::tr("priority_high"),
        -14..=-5 => crate::i18n::tr("priority_above_normal"),
        -4..=4 => crate::i18n::tr("priority_normal"),
        5..=9 => crate::i18n::tr("priority_below_normal"),
        _ => crate::i18n::tr("priority_low"),
    }
}

fn sort_value(row: &TableRow, col: ColumnId) -> f64 {
    match col {
        ColumnId::Cpu => row.cpu,
        ColumnId::Memory => row.mem as f64,
        ColumnId::Disk => row.disk,
        ColumnId::Network => row.net,
        ColumnId::Gpu => row.gpu,
        ColumnId::Pid => row.pid as f64,
        ColumnId::CpuTime => row.cpu_time,
        ColumnId::Priority => row.priority as f64,
        ColumnId::Threads => row.threads as f64,
        ColumnId::Handles => row.handles as f64,
        ColumnId::NetworkTotal => row.net,
        ColumnId::MeteredNetwork => row.threads as f64,
        ColumnId::TileUpdates => row.handles as f64,
        ColumnId::Downloads => row.disk,
        ColumnId::Uploads => row.mem as f64,
        ColumnId::Impact => row.impact as f64,
        ColumnId::Notifications => 0.0,
        _ => 0.0,
    }
}

fn sort_text(row: &TableRow, col: ColumnId) -> &str {
    match col {
        ColumnId::Status => &row.status,
        ColumnId::User => &row.user,
        ColumnId::Description => &row.description,
        ColumnId::Publisher => &row.publisher,
        ColumnId::Type => &row.type_label,
        ColumnId::Group => &row.type_label,
        ColumnId::Architecture => &row.arch,
        ColumnId::Session => &row.session,
        ColumnId::ClientName => &row.client,
        ColumnId::CommandLine => &row.command,
        _ => &row.label,
    }
}

// The list store represents positions only. Keep the snapshot immutable and
// sort compact indices so an expanded subtree never moves independently.
#[derive(Default)]
struct Rows {
    data: Vec<TableRow>,
    order: Vec<usize>,
}

impl Rows {
    fn len(&self) -> usize {
        self.order.len()
    }
    fn get(&self, i: usize) -> Option<&TableRow> {
        self.order.get(i).map(|&j| &self.data[j])
    }
    fn iter(&self) -> impl Iterator<Item = &TableRow> {
        self.order.iter().map(|&i| &self.data[i])
    }

    fn sort(&mut self, sort: Option<(ColumnId, bool)>) {
        self.order.clear();
        let rows = &self.data;
        let Some((col, asc)) = sort else {
            self.order.extend(0..rows.len());
            return;
        };
        let keys = (!(col.is_numeric() || col == ColumnId::Impact)).then(|| {
            rows.iter()
                .map(|row| sort_text(row, col).to_lowercase())
                .collect::<Vec<_>>()
        });
        let compare = |&a: &usize, &b: &usize| {
            let ord = if let Some(keys) = &keys {
                keys[a].cmp(&keys[b])
            } else {
                sort_value(&rows[a], col).total_cmp(&sort_value(&rows[b], col))
            };
            if asc { ord } else { ord.reverse() }
        };
        let mut heads = Vec::new();
        let mut i = 0;
        while i < rows.len() {
            if matches!(rows[i].kind, RowKind::Section(_)) {
                self.order.push(i);
                i += 1;
                continue;
            }
            heads.clear();
            while i < rows.len() && !matches!(rows[i].kind, RowKind::Section(_)) {
                let start = i;
                i += 1;
                while i < rows.len() && rows[i].depth > 0 {
                    i += 1;
                }
                heads.push(start..i);
            }
            heads.sort_by(|a, b| compare(&a.start, &b.start));
            for range in &heads {
                let children = self.order.len() + 1;
                self.order.extend(range.clone());
                self.order[children..].sort_by(compare);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Category;

    fn row(name: &str, depth: u8, load: f64) -> TableRow {
        let mut r = TableRow::section(Category::App, true, 0);
        r.label = name.into();
        r.depth = depth;
        r.kind = if depth == 0 {
            RowKind::Group(0)
        } else {
            RowKind::Process(0)
        };
        r.gpu = load;
        r
    }

    #[test]
    fn sort_keeps_sections_and_children_and_restores_original_order() {
        let mut rows = Rows::default();
        rows.data = vec![
            TableRow::section(Category::App, true, 2),
            row("beta", 0, 10.0),
            row("one", 1, 1.0),
            row("two", 1, 9.0),
            row("Alpha", 0, 40.0),
            row("three", 1, 40.0),
            TableRow::section(Category::Background, true, 1),
            row("other", 0, 90.0),
        ];
        rows.sort(Some((ColumnId::Gpu, false)));
        assert_eq!(rows.order, [0, 4, 5, 1, 3, 2, 6, 7]);
        rows.sort(Some((ColumnId::Name, true)));
        assert_eq!(rows.order, [0, 4, 5, 1, 2, 3, 6, 7]);
        rows.sort(Some((ColumnId::Gpu, true)));
        assert_eq!(rows.order, [0, 1, 2, 3, 4, 5, 6, 7]);
        rows.sort(None);
        assert!(rows.order.iter().copied().eq(0..8));
    }

    #[test]
    fn flat_sort_is_stable_across_header_changes() {
        let mut rows = Rows::default();
        rows.data = vec![row("b", 0, 0.0), row("a", 0, 0.0), row("c", 0, 70.0)];
        for r in &mut rows.data {
            r.kind = RowKind::Process(0);
        }
        rows.sort(Some((ColumnId::Name, true)));
        assert_eq!(rows.order, [1, 0, 2]);
        rows.sort(Some((ColumnId::Gpu, false)));
        assert_eq!(rows.order, [2, 0, 1]);
    }
}
