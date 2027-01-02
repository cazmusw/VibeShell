//! App history page: accumulated CPU time and network usage per application.

use crate::i18n::tr;
use crate::model::{ColumnId, ColumnSpec, RowKind, TableRow};
use crate::pages::Shared;
use crate::widgets::dialogs::{MenuEntry, show_menu};
use crate::widgets::table::{HeatBasis, HeatMode, Table};
use gtk::prelude::*;

thread_local! {
    static PENDING_CLEAR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PENDING_REMOVE: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Take pending history deletions so the monitor's in-memory usage store can be
/// synchronized with the UI state on the next tick.
pub fn take_pending() -> (bool, Vec<String>) {
    let clear = PENDING_CLEAR.with(|c| c.replace(false));
    let names = PENDING_REMOVE.with(|v| std::mem::take(&mut *v.borrow_mut()));
    (clear, names)
}

#[derive(Clone)]
pub struct AppHistoryPage {
    pub widget: gtk::Box,
    pub table: Table,
    state: Shared,
}

impl AppHistoryPage {
    pub fn new(state: Shared) -> Self {
        let columns = vec![
            ColumnSpec::new(ColumnId::Name, true),
            ColumnSpec::with_width(ColumnId::CpuTime, 120, true),
            ColumnSpec::with_width(ColumnId::NetworkTotal, 120, true),
            ColumnSpec::with_width(ColumnId::MeteredNetwork, 130, true),
            ColumnSpec::with_width(ColumnId::Notifications, 110, true),
            ColumnSpec::new(ColumnId::TileUpdates, false),
        ];
        let table = Table::new(columns, Some((ColumnId::CpuTime, false)));
        table.set_heat_mode(HeatMode::Off);
        table.set_on_selection_changed(|| crate::app::refresh_selection_ui());
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("page-body");
        widget.append(&table.widget);
        let st = state.clone();
        let tbl = table.clone();
        table.set_on_context(move |idx, x, y| {
            let Some(row) = tbl.row(idx) else { return };
            if matches!(row.kind, RowKind::Section(_)) {
                return;
            }
            let name = row.label.clone();
            let entries = vec![MenuEntry::tr("reset", "reset")];
            let st = st.clone();
            let tbl = tbl.clone();
            show_menu(&tbl.widget, x, y, entries, move |action| {
                if action == "reset" {
                    st.borrow_mut().usage.apps.remove(&name);
                    PENDING_REMOVE.with(|v| v.borrow_mut().push(name.clone()));
                    crate::app::refresh_now();
                }
            });
        });
        Self {
            widget,
            table,
            state,
        }
    }

    pub fn update(&self) {
        let st = self.state.borrow();
        let filter = st.search.to_lowercase();
        let mut rows = Vec::new();
        for (name, e) in &st.usage.apps {
            if !filter.is_empty() && !name.to_lowercase().contains(&filter) {
                continue;
            }
            let mut r = TableRow::from_process(
                &crate::model::ProcessSample {
                    arch: String::new(),
                    sid: 0,
                    pid: 0,
                    ppid: 0,
                    uid: 0,
                    user: String::new(),
                    name: name.clone(),
                    comm: String::new(),
                    exe: String::new(),
                    cmdline: String::new(),
                    description: String::new(),
                    publisher: String::new(),
                    state: 'S',
                    cpu: 0.0,
                    cpu_time: e.cpu_seconds,
                    mem_rss: 0,
                    mem_private: e.bytes_tx,
                    disk_read: e.bytes_rx as f64,
                    disk_write: 0.0,
                    net_rx: 0.0,
                    net_tx: 0.0,
                    gpu: Default::default(),
                    threads: (e.metered / 1024).min(u32::MAX as u64) as u32,
                    handles: e.tile_updates,
                    nice: 0,
                    start_time: 0,
                    category: crate::model::Category::App,
                    efficiency: false,
                },
                0,
                0,
            );
            r.id = name.clone();
            r.net = (e.bytes_rx + e.bytes_tx) as f64;
            rows.push(r);
        }
        self.table.set_rows(rows, HeatBasis::default());
    }

    pub fn delete_all(&self) {
        let mut st = self.state.borrow_mut();
        st.usage.apps.clear();
        PENDING_CLEAR.with(|c| c.set(true));
    }
}

pub fn delete_label() -> &'static str {
    tr("delete_usage_history")
}
