use super::{
    data::{Item, bytes, stamp},
    prefs::Prefs,
    rows::{Rows, row},
    tr,
};
use gtk::prelude::*;
use std::{cell::Cell, cmp::Ordering, sync::Arc};
pub const COLS: [(&str, &str, &str, i32); 13] = [
    ("name", "Имя", "Name", 240),
    ("size", "Размер", "Size", 98),
    ("packed", "Сжато", "Packed", 98),
    ("ratio", "Сжато / исходный", "Packed / original", 116),
    ("type", "Тип", "Type", 150),
    ("modified", "Изменён", "Modified", 145),
    ("created", "Создан", "Created", 145),
    ("method", "Метод", "Method", 102),
    ("crc", "CRC32", "CRC32", 100),
    ("mode", "Права", "Permissions", 96),
    ("owner", "Владелец", "Owner", 116),
    ("encrypted", "Зашифрован", "Encrypted", 115),
    ("comment", "Комментарий", "Comment", 200),
];
pub fn value(r: &Item, key: &str) -> Option<String> {
    if (r.is_parent() && !matches!(key, "name" | "type"))
        || (r.folder && matches!(key, "size" | "packed" | "ratio" | "crc"))
    {
        return None;
    }
    match key {
        "name" => Some(r.name.clone()),
        "size" => r.size.map(bytes),
        "packed" => r.packed.map(bytes),
        "ratio" => r.ratio().map(|x| format!("{x:.1}%")),
        "type" => Some(r.kind_label().to_owned()),
        "modified" => r.modified.and_then(stamp),
        "created" => r.created.and_then(stamp),
        "method" => r.method.clone(),
        "crc" if r.folder => None,
        "crc" => r.crc.map(|x| format!("{x:08X}")),
        "mode" => r.mode.map(|x| format!("{:04o}", x & 0o7777)),
        "owner" => r.owner.clone(),
        "encrypted" => r.encrypted.map(|x| {
            if x {
                tr("Да", "Yes")
            } else {
                tr("Нет", "No")
            }
            .into()
        }),
        "comment" => r.comment.clone(),
        _ => None,
    }
}
fn cmp(a: &Item, b: &Item, k: &str) -> Ordering {
    match k {
        "size" => a.size.cmp(&b.size),
        "packed" => a.packed.cmp(&b.packed),
        "ratio" => a.ratio().partial_cmp(&b.ratio()).unwrap_or(Ordering::Equal),
        "modified" => a.modified.cmp(&b.modified),
        "created" => a.created.cmp(&b.created),
        "crc" => a.crc.cmp(&b.crc),
        "mode" => a.mode.cmp(&b.mode),
        "encrypted" => a.encrypted.cmp(&b.encrypted),
        "type" => a.kind_label().cmp(b.kind_label()),
        "name" => a.name.cmp(&b.name),
        _ => value(a, k).cmp(&value(b, k)),
    }
}
pub fn label(s: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(s)
        .xalign(0.)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build()
}
fn factory(k: &'static str, size: i32, tile: bool) -> gtk::SignalListItemFactory {
    let f = gtk::SignalListItemFactory::new();
    f.connect_setup(move |_, o| {
        let i = o.downcast_ref::<gtk::ListItem>().unwrap();
        let b = gtk::Box::new(
            if tile {
                gtk::Orientation::Vertical
            } else {
                gtk::Orientation::Horizontal
            },
            if tile { 6 } else { 4 },
        );
        if !tile {
            b.add_css_class("archive-file-cell");
        }
        if k == "name" {
            let im = gtk::Image::new();
            im.set_pixel_size(size);
            b.append(&im)
        }
        let l = label("");
        l.set_hexpand(true);
        if matches!(
            k,
            "size" | "packed" | "ratio" | "crc" | "mode" | "modified" | "created"
        ) {
            l.set_xalign(1.);
            l.add_css_class("archive-number");
        }
        if tile {
            l.set_max_width_chars(17);
            l.set_xalign(0.5);
            l.set_wrap(true);
            l.set_lines(2);
            b.set_size_request(size.max(72), -1);
        }
        b.append(&l);
        i.set_child(Some(&b));
        i.connect_position_notify(|i| {
            if let Some(w) = i.child() {
                w.set_widget_name(&format!("archive-row-{}", i.position()));
            }
        });
    });
    f.connect_bind(move |_, o| {
        let i = o.downcast_ref::<gtk::ListItem>().unwrap();
        let (Some(b), Some(o)) = (i.child(), i.item()) else {
            return;
        };
        let r = row(&o);
        b.set_widget_name(&format!("archive-row-{}", i.position()));
        let text = value(&r, k).unwrap_or_else(|| {
            if r.is_parent() || r.folder {
                String::new()
            } else {
                "—".into()
            }
        });
        let l = b.last_child().and_downcast::<gtk::Label>().unwrap();
        l.set_text(&text);
        b.set_tooltip_text(Some(if k == "name" && r.is_parent() {
            r.kind_label()
        } else if k == "name" {
            &r.path
        } else {
            &text
        }));
        if k == "name" {
            b.first_child()
                .and_downcast::<gtk::Image>()
                .unwrap()
                .set_from_gicon(&r.icon());
        }
    });
    f
}
pub struct Table {
    pub rows: Rows,
    pub sel: gtk::MultiSelection,
    pub view: gtk::ColumnView,
    pub grid: gtk::GridView,
    pub stack: gtk::Stack,
    pub cols: Vec<(&'static str, gtk::ColumnViewColumn)>,
    pub search_pending: Cell<bool>,
}
impl Table {
    pub fn new(p: &Prefs) -> Self {
        let rows = Rows::new();
        let sort = gtk::SortListModel::new(Some(rows.clone()), None::<gtk::Sorter>);
        sort.set_incremental(true);
        let sel = gtk::MultiSelection::new(Some(sort.clone()));
        let view = gtk::ColumnView::new(Some(sel.clone()));
        view.set_enable_rubberband(true);
        view.set_reorderable(true);
        view.add_css_class("archive-file-table");
        view.set_show_column_separators(true);
        view.set_show_row_separators(false);
        view.update_property(&[gtk::accessible::Property::Label(tr(
            "Содержимое архива",
            "Archive contents",
        ))]);
        let mut specs = COLS;
        specs.sort_by_key(|(k, _, _, _)| p.column_order.iter().position(|v| v == k).unwrap_or(100));
        let mut cols = Vec::new();
        for (k, ru, en, w) in specs {
            let c = gtk::ColumnViewColumn::new(Some(tr(ru, en)), Some(factory(k, 16, false)));
            c.set_resizable(true);
            c.set_fixed_width(p.widths.get(k).copied().unwrap_or(w).clamp(60, 900));
            c.set_expand(k == "name");
            c.set_visible(k == "name" || p.columns.iter().any(|v| v == k));
            let order = gtk::CustomSorter::new(move |a, b| cmp(&row(a), &row(b), k).into());
            c.set_sorter(Some(&order));
            view.append_column(&c);
            cols.push((k, c));
        }
        // The synthetic parent belongs above every sortable column in both
        // directions. It is not reversed when a column changes sort direction.
        let priority = gtk::CustomSorter::new(|a, b| {
            let (a, b) = (row(a), row(b));
            b.is_parent()
                .cmp(&a.is_parent())
                .then_with(|| b.folder.cmp(&a.folder))
                .into()
        });
        let combined = gtk::MultiSorter::new();
        combined.append(priority);
        if let Some(column_sort) = view.sorter() {
            combined.append(column_sort);
        }
        sort.set_sorter(Some(&combined));
        let grid = gtk::GridView::new(Some(sel.clone()), Some(factory("name", 44, true)));
        grid.set_enable_rubberband(true);
        grid.set_min_columns(1);
        grid.set_max_columns(30);
        let stack = gtk::Stack::new();
        for (k, w) in [
            ("table", view.clone().upcast::<gtk::Widget>()),
            ("grid", grid.clone().upcast()),
        ] {
            let sw = gtk::ScrolledWindow::builder()
                .child(&w)
                .hexpand(true)
                .vexpand(true)
                .build();
            stack.add_named(&sw, Some(k));
        }
        Self {
            rows,
            sel,
            view,
            grid,
            stack,
            cols,
            search_pending: Cell::new(false),
        }
    }
    pub fn mode(&self, m: u32, p: &Prefs) {
        self.view.remove_css_class("archive-compact");
        if m == 1 {
            self.view.add_css_class("archive-compact");
        }
        for (k, c) in &self.cols {
            c.set_visible(*k == "name" || (m != 2 && p.columns.iter().any(|v| v == k)));
        }
        if (3..=5).contains(&m) {
            self.grid
                .set_factory(Some(&factory("name", [24, 44, 72][m as usize - 3], true)));
            self.stack.set_visible_child_name("grid");
        } else {
            self.stack.set_visible_child_name("table");
        }
    }
    pub fn selected(&self) -> Vec<Arc<Item>> {
        let set = self.sel.selection();
        let Some((it, first)) = gtk::BitsetIter::init_first(&set) else {
            return vec![];
        };
        std::iter::once(first)
            .chain(it)
            .filter_map(|n| self.sel.item(n).map(|o| row(&o)))
            .filter(|r| !r.is_parent())
            .collect()
    }
    pub fn position_at(&self, x: f64, y: f64) -> Option<u32> {
        let mut widget = self.stack.pick(x, y, gtk::PickFlags::DEFAULT);
        while let Some(w) = widget {
            if let Some(p) = w
                .widget_name()
                .strip_prefix("archive-row-")
                .and_then(|n| n.parse::<u32>().ok())
            {
                return (p < self.sel.n_items()).then_some(p);
            }
            widget = w.parent();
        }
        None
    }
    pub fn parent_at(&self, position: u32) -> bool {
        self.sel.item(position).is_some_and(|o| row(&o).is_parent())
    }
    fn parent_position(&self) -> Option<u32> {
        if self.rows.item(0).is_some_and(|o| row(&o).is_parent()) {
            // Sorting is incremental. Check the actual sorted positions rather
            // than assuming position zero during a pending sort transition.
            (0..self.sel.n_items()).find(|&p| self.parent_at(p))
        } else {
            None
        }
    }
    pub fn parent_selected(&self) -> bool {
        self.parent_position()
            .is_some_and(|p| self.sel.is_selected(p))
    }
    fn member_mask(&self) -> gtk::Bitset {
        let set = gtk::Bitset::new_range(0, self.sel.n_items());
        if let Some(p) = self.parent_position() {
            set.remove(p);
        }
        set
    }
    pub fn select_all_members(&self) {
        self.sel.set_selection(
            &self.member_mask(),
            &gtk::Bitset::new_range(0, self.sel.n_items()),
        );
    }
    pub fn invert_selection(&self) {
        let set = self.member_mask();
        set.subtract(&self.sel.selection());
        self.sel
            .set_selection(&set, &gtk::Bitset::new_range(0, self.sel.n_items()));
    }
}
