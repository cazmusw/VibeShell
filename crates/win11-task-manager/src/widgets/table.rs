//! Sortable, resizable Windows 11 Fluent table with grouping and heat-shaded cells.

use crate::model::{ColumnId, ColumnSpec, RowKind, TableRow};
use crate::widgets::dialogs::select_columns_dialog;
use crate::widgets::glyph::glyph;
use crate::widgets::icons::app_icon;
use gtk::gio;
use gtk::glib::prelude::ObjectExt;
use gtk::prelude::*;
use std::cell::RefCell;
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
    store: gio::ListStore,
    rows: Rc<RefCell<Vec<TableRow>>>,
    columns: Rc<RefCell<Vec<ColumnSpec>>>,
    sort: Rc<RefCell<Option<(ColumnId, bool)>>>,
    basis: Rc<RefCell<HeatBasis>>,
    heat_mode: Rc<RefCell<HeatMode>>,
    callbacks: Rc<RefCell<Callbacks>>,
    bound: Rc<RefCell<Vec<gtk::glib::WeakRef<gtk::Box>>>>,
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
            store: store.clone(),
            rows: Rc::new(RefCell::new(Vec::new())),
            columns: Rc::new(RefCell::new(columns)),
            sort: Rc::new(RefCell::new(sort)),
            basis: Rc::new(RefCell::new(HeatBasis::default())),
            heat_mode: Rc::new(RefCell::new(HeatMode::All)),
            callbacks: Rc::new(RefCell::new(Callbacks {
                context: None,
                toggle: None,
                selection: Vec::new(),
            })),
            bound: Rc::new(RefCell::new(Vec::new())),
        });

        let factory = gtk::SignalListItemFactory::new();
        let cols_setup = inner.columns.clone();
        let cols_bind = inner.columns.clone();
        let rows_bind = inner.rows.clone();
        let basis_bind = inner.basis.clone();
        let heat_bind = inner.heat_mode.clone();
        let cb_bind = inner.callbacks.clone();
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            row.add_css_class("win-row");
            for c in cols_setup.borrow().iter().filter(|c| c.visible) {
                let cell = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                cell.add_css_class("win-cell");
                cell.set_widget_name(c.id.code());
                cell.set_size_request(c.width, 0);
                cell.set_hexpand(false);
                if c.id.is_numeric() {
                    cell.add_css_class("numeric");
                }
                if c.id == ColumnId::Name {
                    cell.add_css_class("name-cell");
                    let chev = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                    chev.set_widget_name("chevron");
                    chev.set_size_request(16, 16);
                    chev.set_valign(gtk::Align::Center);
                    chev.add_css_class("name-chevron");
                    let right = glyph("chevron_right", 11);
                    right.set_widget_name("chev-right");
                    let down = glyph("chevron_down", 11);
                    down.set_widget_name("chev-down");
                    down.set_visible(false);
                    chev.append(&right);
                    chev.append(&down);
                    cell.append(&chev);
                    let content = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                    content.set_widget_name("content");
                    content.set_hexpand(true);
                    content.set_valign(gtk::Align::Center);
                    let icon = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                    icon.set_widget_name("icon");
                    icon.set_size_request(18, 18);
                    icon.set_valign(gtk::Align::Center);
                    icon.set_halign(gtk::Align::Center);
                    content.append(&icon);
                    let label = gtk::Label::new(None);
                    label.set_widget_name("text");
                    label.set_hexpand(true);
                    label.set_xalign(0.0);
                    label.set_valign(gtk::Align::Center);
                    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    label.set_single_line_mode(true);
                    content.append(&label);
                    cell.append(&content);
                } else {
                    let label = gtk::Label::new(None);
                    label.set_widget_name("text");
                    label.set_hexpand(true);
                    label.set_xalign(if c.id.is_numeric() { 1.0 } else { 0.0 });
                    label.set_valign(gtk::Align::Center);
                    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    label.set_single_line_mode(true);
                    if c.id == ColumnId::Status {
                        let leaf = glyph("leaf", 14);
                        leaf.set_widget_name("leaf");
                        leaf.add_css_class("eff-leaf");
                        leaf.set_size_request(16, 16);
                        leaf.set_margin_end(2);
                        leaf.set_visible(false);
                        cell.append(&label);
                        cell.append(&leaf);
                        // keep the label taking the remaining width
                        label.set_hexpand(true);
                    } else {
                        cell.append(&label);
                    }
                }
                row.append(&cell);
            }
            let weak_row = row.downgrade();
            let click = gtk::GestureClick::new();
            click.set_propagation_phase(gtk::PropagationPhase::Capture);
            let cb = cb_bind.clone();
            click.connect_pressed(move |g, button, x, _y| {
                let Some(row) = weak_row.upgrade() else {
                    return;
                };
                let i: usize = row.widget_name().parse().unwrap_or(0);
                if button == 1 && x >= 8.0 && x < 34.0 {
                    if let Some(f) = cb.borrow().toggle.as_ref() {
                        f(i);
                    }
                    g.set_state(gtk::EventSequenceState::Claimed);
                }
            });
            row.add_controller(click);
            item.set_child(Some(&row));
        });
        let bound_bind = inner.bound.clone();
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let Some(obj) = item.item() else {
                item.set_child(None::<&gtk::Widget>);
                return;
            };
            let idx: usize = obj
                .downcast_ref::<gtk::StringObject>()
                .map(|s| s.string().parse().unwrap_or(0))
                .unwrap_or(0);
            let Some(row_data) = rows_bind.borrow().get(idx).cloned() else {
                return;
            };
            let Some(row) = item.child().and_downcast::<gtk::Box>() else {
                return;
            };
            {
                let mut b = bound_bind.borrow_mut();
                if b.len() <= idx {
                    b.resize_with(idx + 1, gtk::glib::WeakRef::new);
                }
                b[idx] = row.downgrade();
            }
            let basis = basis_bind.borrow().clone();
            let heat_mode = *heat_bind.borrow();
            let cols = cols_bind.borrow().clone();
            apply_row(&row, idx, &row_data, &cols, &basis, heat_mode);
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
            let Some(view_w) = weak_view2.upgrade() else { return };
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
            let Some(widget) = weak_widget.upgrade() else { return };
            let Some(view_w) = weak_view.upgrade() else { return };
            let borrowed = cb_ctx.borrow();
            let Some(f) = borrowed.context.as_ref() else { return };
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
                let pos = view_w.translate_coordinates(&widget, x, y).unwrap_or((x, y));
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
        let header_c = table.header.clone();
        let inner_c = table.inner.clone();
        hclick.connect_pressed(move |_, _, _, _| {
            open_select_columns(&header_c, &inner_c);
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
        self.inner.callbacks.borrow_mut().selection.push(Box::new(f));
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
        *self.inner.sort.borrow_mut() = sort;
        {
            let mut rows = self.inner.rows.borrow_mut();
            if let Some((col, asc)) = sort {
                sort_blocks(&mut rows, col, asc);
            }
        }
        self.rebuild_header();
        self.rebind();
    }
    pub fn rows(&self) -> Vec<TableRow> {
        self.inner.rows.borrow().clone()
    }

    pub fn set_rows(&self, mut rows: Vec<TableRow>, basis: HeatBasis) {
        *self.inner.basis.borrow_mut() = basis.clone();
        if let Some((col, asc)) = *self.inner.sort.borrow() {
            sort_blocks(&mut rows, col, asc);
        }
        let n = rows.len();
        let store = &self.inner.store;
        let same_shape = store.n_items() as usize == n && self.inner.rows.borrow().len() == n;
        if same_shape {
            // Same row count: update bound row widgets in place, so the store is
            // untouched and in-flight clicks / selection are not disturbed.
            let cols = self.inner.columns.borrow().clone();
            let heat_mode = *self.inner.heat_mode.borrow();
            let basis_c = basis.clone();
            *self.inner.rows.borrow_mut() = rows;
            let bound = self.inner.bound.borrow();
            for (idx, w) in bound.iter().enumerate() {
                if let Some(row_w) = w.upgrade()
                    && let Some(row_data) = self.inner.rows.borrow().get(idx)
                {
                    apply_row(&row_w, idx, row_data, &cols, &basis_c, heat_mode);
                }
            }
            update_header_agg(&self.header, &basis);
        } else {
            *self.inner.rows.borrow_mut() = rows;
            let n32 = n as u32;
            while store.n_items() > n32 {
                store.remove(store.n_items() - 1);
            }
            while store.n_items() < n32 {
                let i = store.n_items();
                store.append(&gtk::StringObject::new(&i.to_string()));
            }
            self.rebuild_header();
            self.rebind();
        }
    }

    pub fn rebind(&self) {
        let sel = self.selection.selection();
        let has_sel = !sel.is_empty();
        rebind_store(&self.inner.store);
        if has_sel {
            let mask = gtk::Bitset::new_range(0, self.selection.n_items());
            self.selection.set_selection(&sel, &mask);
        }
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
        (0..self.selection.n_items())
            .filter(|&i| bitset.contains(i))
            .map(|i| i as usize)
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
    pub fn select_index(&self, idx: usize) {
        if (idx as u32) < self.selection.n_items() {
            let bits = gtk::Bitset::new_range(idx as u32, 1);
            let mask = gtk::Bitset::new_range(0, self.selection.n_items());
            self.selection.set_selection(&bits, &mask);
        }
    }
}

fn apply_row(
    row: &gtk::Box,
    idx: usize,
    row_data: &TableRow,
    cols: &[ColumnSpec],
    basis: &HeatBasis,
    heat_mode: HeatMode,
) {
    row.set_widget_name(&idx.to_string());
    row.remove_css_class("section-row");
    row.remove_css_class("group-row");
    row.remove_css_class("child-row");
    let is_section = matches!(row_data.kind, RowKind::Section(_));
    match row_data.kind {
        RowKind::Section(_) => row.add_css_class("section-row"),
        RowKind::Group(_) => row.add_css_class("group-row"),
        RowKind::Process(_) if row_data.depth > 0 => row.add_css_class("child-row"),
        _ => {}
    }
    let mut child = row.first_child();
    while let Some(cell) = child {
        let name = cell.widget_name().to_string();
        let Some(col) = ColumnId::from_code(&name) else {
            child = cell.next_sibling();
            continue;
        };
        if let Some(spec) = cols.iter().find(|c| c.id == col) {
            cell.set_size_request(spec.width, 0);
            // Cap label natural width so long text ellipsizes inside the fixed column.
            let avail = if col == ColumnId::Name {
                spec.width - 56
            } else {
                spec.width - 16
            };
            let max_chars = (avail.max(14) / 7).max(1);
            set_label_max_chars(&cell, max_chars);
        }
        for cls in ["heat-1", "heat-2", "heat-3", "heat-4"] {
            cell.remove_css_class(cls);
        }
        let mut inner_w = cell.first_child();
        while let Some(w) = inner_w {
            match w.widget_name().as_str() {
                "chevron" => {
                    if let Some(chev) = w.downcast_ref::<gtk::Box>() {
                        chev.set_visible(!is_section);
                        let expanded = row_data.expanded;
                        let kind = &row_data.kind;
                        let mut cw = chev.first_child();
                        while let Some(g) = cw {
                            match g.widget_name().as_str() {
                                "chev-right" => {
                                    g.set_visible(matches!(kind, RowKind::Group(_)) && !expanded)
                                }
                                "chev-down" => {
                                    g.set_visible(matches!(kind, RowKind::Group(_)) && expanded)
                                }
                                _ => {}
                            }
                            cw = g.next_sibling();
                        }
                    }
                }
                "content" => {
                    if let Some(b) = w.downcast_ref::<gtk::Box>() {
                        b.set_margin_start(if row_data.depth > 0 { 14 } else { 0 });
                        let mut cw2 = b.first_child();
                        while let Some(c2) = cw2 {
                            bind_cell_child(&c2, row_data, col, is_section);
                            cw2 = c2.next_sibling();
                        }
                    }
                }
                _ => bind_cell_child(&w, row_data, col, is_section),
            }
            inner_w = w.next_sibling();
        }
        if !is_section && col.heat() {
            let allowed = match heat_mode {
                HeatMode::All => true,
                HeatMode::GroupsOnly => matches!(row_data.kind, RowKind::Group(_)),
                HeatMode::Off => false,
            };
            if allowed {
                let level = heat_level(row_data, col, basis);
                cell.add_css_class(&format!("heat-{level}"));
            }
        }
        child = cell.next_sibling();
    }
}

fn set_label_max_chars(w: &gtk::Widget, max_chars: i32) {
    if let Some(l) = w.downcast_ref::<gtk::Label>()
        && l.widget_name() == "text"
    {
        l.set_max_width_chars(max_chars);
    }
    let mut c = w.first_child();
    while let Some(ch) = c {
        set_label_max_chars(&ch, max_chars);
        c = ch.next_sibling();
    }
}

fn bind_cell_child(w: &gtk::Widget, row_data: &TableRow, col: ColumnId, is_section: bool) {
    match w.widget_name().as_str() {
        "leaf" => {
            w.set_visible(row_data.efficiency && col == ColumnId::Status && !is_section);
        }
        "icon" => {
            if let Some(icon_box) = w.downcast_ref::<gtk::Box>() {
                icon_box.set_visible(!is_section);
                if !is_section {
                    let key = row_data.label.clone();
                    if icon_box.property::<String>("name") != key {
                        icon_box.set_property("name", &key);
                        let mut old = icon_box.first_child();
                        while let Some(c) = old {
                            let next = c.next_sibling();
                            icon_box.remove(&c);
                            old = next;
                        }
                        icon_box.append(&app_icon(&row_data.label, 16));
                    }
                }
            }
        }
        "text" => {
            if let Some(l) = w.downcast_ref::<gtk::Label>() {
                if is_section && col != ColumnId::Name {
                    l.set_label("");
                } else {
                    l.set_label(&cell_text(row_data, col));
                }
            }
        }
        _ => {}
    }
}

fn rebind_store(store: &gio::ListStore) {
    let n = store.n_items();
    if n > 0 {
        // Replace every item so the ListView re-binds visible rows with fresh data.
        let items: Vec<gtk::StringObject> = (0..n)
            .map(|i| gtk::StringObject::new(&i.to_string()))
            .collect();
        store.splice(0, n, &items);
    }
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
        rebind_store(&inner_c.store);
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
        ColumnId::Memory => format_pct(basis.mem_used as f64 / basis.mem_total.max(1) as f64 * 100.0),
        ColumnId::Disk => format_pct(basis.disk_pct),
        ColumnId::Network => format_pct(basis.net_pct),
        _ => String::new(),
    }
}

fn rebuild_header(header: &gtk::Box, inner: &Rc<Inner>) {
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

        let inner_c = inner.clone();
        let header_c = header.clone();
        let col_id = c.id;
        btn.connect_clicked(move |_| {
            let cur = *inner_c.sort.borrow();
            let next = match cur {
                Some((s, true)) if s == col_id => Some((col_id, false)),
                Some((s, false)) if s == col_id => Some((col_id, true)),
                _ => Some((col_id, !col_id.is_numeric())),
            };
            *inner_c.sort.borrow_mut() = next;
            if let Some((col, asc)) = next {
                let mut rows = inner_c.rows.borrow_mut();
                sort_blocks(&mut rows, col, asc);
            }
            rebind_store(&inner_c.store);
            rebuild_header(&header_c, &inner_c);
        });
        wrapper.set_child(Some(&btn));

        if let Some((s, asc)) = cur_sort
            && s == c.id
        {
            let chev = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            chev.set_halign(gtk::Align::Start);
            chev.set_valign(gtk::Align::Start);
            chev.set_margin_start(7);
            chev.set_margin_top(5);
            chev.set_can_target(false);
            let g = glyph(if asc { "chevron_up" } else { "chevron_down" }, 10);
            g.set_can_target(false);
            chev.append(&g);
            wrapper.add_overlay(&chev);
        }

        // Resize handle overlays the right edge without adding layout width.
        let handle = gtk::DrawingArea::new();
        handle.add_css_class("col-resize");
        handle.set_size_request(7, -1);
        handle.set_halign(gtk::Align::End);
        handle.set_valign(gtk::Align::Fill);
        handle.set_cursor_from_name(Some("ew-resize"));
        let drag = gtk::GestureDrag::new();
        let start_width = c.width;
        let col_id = c.id;
        let inner_d = inner.clone();
        let header_d = header.clone();
        drag.connect_drag_update(move |_, dx, _| {
            let new_w = ((start_width as f64 + dx).round() as i32).clamp(54, 640);
            if let Some(spec) = inner_d.columns.borrow_mut().iter_mut().find(|s| s.id == col_id) {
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
            rebind_store(&inner_d.store);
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
        ColumnId::Pid => if row.pid > 0 { row.pid.to_string() } else { String::new() },
        ColumnId::User => row.user.clone(),
        ColumnId::Description => row.description.clone(),
        ColumnId::Publisher => row.publisher.clone(),
        ColumnId::CpuTime => format_cpu_time(row.cpu_time),
        ColumnId::Priority => priority_label(row.priority).to_string(),
        ColumnId::Threads => if row.threads > 0 { row.threads.to_string() } else { String::new() },
        ColumnId::Handles => if row.handles > 0 { row.handles.to_string() } else { String::new() },
        ColumnId::Impact => impact_label(row.impact).to_string(),
        ColumnId::Type => row.type_label.clone(),
        ColumnId::Group => row.type_label.clone(),
        ColumnId::NetworkTotal => format_bytes_short(row.net as u64),
        ColumnId::MeteredNetwork => format_bytes_short(row.threads as u64 * 1024),
        ColumnId::TileUpdates => row.handles.to_string(),
        ColumnId::Downloads => format_bytes_short(row.disk as u64),
        ColumnId::Uploads => format_bytes_short(row.mem),
        ColumnId::Architecture => row.arch.clone(),
        ColumnId::Notifications => row.handles.to_string(),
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
        ColumnId::Notifications => row.handles as f64,
        _ => 0.0,
    }
}

fn sort_text(row: &TableRow, col: ColumnId) -> String {
    match col {
        ColumnId::Status => row.status.clone(),
        ColumnId::User => row.user.clone(),
        ColumnId::Description => row.description.clone(),
        ColumnId::Publisher => row.publisher.clone(),
        ColumnId::Type => row.type_label.clone(),
        ColumnId::Group => row.type_label.clone(),
        ColumnId::Architecture => row.arch.clone(),
        ColumnId::Session => row.session.clone(),
        ColumnId::ClientName => row.client.clone(),
        ColumnId::CommandLine => row.command.clone(),
        _ => row.label.clone(),
    }
    .to_lowercase()
}

fn cmp_rows(a: &TableRow, b: &TableRow, col: ColumnId, asc: bool) -> std::cmp::Ordering {
    if col.is_numeric() || col == ColumnId::Impact {
        let ord = sort_value(a, col).total_cmp(&sort_value(b, col));
        if asc { ord } else { ord.reverse() }
    } else {
        let ord = sort_text(a, col).cmp(&sort_text(b, col));
        if asc { ord } else { ord.reverse() }
    }
}

/// Sort rows block-by-block, keeping section rows at the top of their block and
/// keeping group rows together with their expanded child processes.
fn sort_blocks(rows: &mut Vec<TableRow>, col: ColumnId, asc: bool) {
    let mut start = 0;
    let mut out: Vec<TableRow> = Vec::with_capacity(rows.len());
    while start < rows.len() {
        if matches!(rows[start].kind, RowKind::Section(_)) {
            out.push(rows[start].clone());
            start += 1;
            continue;
        }
        let mut end = start;
        while end < rows.len() && !matches!(rows[end].kind, RowKind::Section(_)) {
            end += 1;
        }
        let block = &rows[start..end];
        let has_group = block.iter().any(|r| matches!(r.kind, RowKind::Group(_)));
        if has_group {
            // Build (group, children) units.
            let mut units: Vec<(TableRow, Vec<TableRow>)> = Vec::new();
            for r in block {
                if matches!(r.kind, RowKind::Group(_)) {
                    units.push((r.clone(), Vec::new()));
                } else if let Some(last) = units.last_mut() {
                    last.1.push(r.clone());
                } else {
                    units.push((r.clone(), Vec::new()));
                }
            }
            units.sort_by(|a, b| cmp_rows(&a.0, &b.0, col, asc));
            for (g, mut children) in units {
                children.sort_by(|a, b| cmp_rows(a, b, col, asc));
                out.push(g);
                out.extend(children);
            }
        } else {
            let mut sorted: Vec<TableRow> = block.to_vec();
            sorted.sort_by(|a, b| cmp_rows(a, b, col, asc));
            out.extend(sorted);
        }
        start = end;
    }
    *rows = out;
}
