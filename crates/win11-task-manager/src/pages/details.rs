//! Details page: flat process list with PID, user, priority, I/O and context actions.

use crate::actions;
use crate::i18n::tr;
use crate::model::{ColumnId, ColumnSpec, RowKind, TableRow};
use crate::pages::Shared;
use crate::widgets::dialogs::{MenuEntry, confirm_dialog, error_dialog, properties_dialog, show_menu};
use crate::widgets::table::{HeatBasis, HeatMode, Table};
use gtk::prelude::*;

#[derive(Clone)]
pub struct DetailsPage {
    pub widget: gtk::Box,
    pub table: Table,
    state: Shared,
    window: gtk::Window,
}

impl DetailsPage {
    pub fn new(state: Shared, window: &gtk::Window) -> Self {
        let columns = vec![
            ColumnSpec::new(ColumnId::Name, true),
            ColumnSpec::with_width(ColumnId::Pid, 70, true),
            ColumnSpec::with_width(ColumnId::Status, 120, true),
            ColumnSpec::with_width(ColumnId::User, 140, true),
            ColumnSpec::new(ColumnId::Cpu, true),
            ColumnSpec::new(ColumnId::Memory, true),
            ColumnSpec::with_width(ColumnId::Architecture, 90, true),
            ColumnSpec::with_width(ColumnId::Description, 260, true),
            ColumnSpec::new(ColumnId::Publisher, false),
            ColumnSpec::new(ColumnId::CpuTime, false),
            ColumnSpec::new(ColumnId::Priority, false),
            ColumnSpec::new(ColumnId::Threads, false),
            ColumnSpec::new(ColumnId::Handles, false),
            ColumnSpec::new(ColumnId::Disk, false),
            ColumnSpec::new(ColumnId::Network, false),
            ColumnSpec::new(ColumnId::Gpu, false),
            ColumnSpec::new(ColumnId::Session, false),
            ColumnSpec::new(ColumnId::ClientName, false),
            ColumnSpec::new(ColumnId::Notifications, false),
            ColumnSpec::new(ColumnId::CommandLine, false),
        ];
        let table = Table::new(columns, Some((ColumnId::Pid, true)));
        table.set_heat_mode(HeatMode::Off);
        table.set_on_selection_changed(|| crate::app::refresh_selection_ui());
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("page-body");
        widget.append(&table.widget);
        let st = state.clone();
        let win = window.clone();
        let tbl = table.clone();
        let page_w = widget.clone();
        table.set_on_context(move |idx, x, y| {
            let Some(row) = tbl.rows().get(idx).cloned() else { return };
            if matches!(row.kind, RowKind::Section(_)) || row.pid == 0 {
                return;
            }
            let pid = row.pid;
            let name = row.label.clone();
            let entries = vec![
                MenuEntry::tr("end_task", "end"),
                MenuEntry::tr("end_process_tree", "tree"),
                MenuEntry::sep(),
                MenuEntry::sub_tr("set_priority", vec![
                    MenuEntry::tr("priority_low", "nice:19"),
                    MenuEntry::tr("priority_below_normal", "nice:10"),
                    MenuEntry::tr("priority_normal", "nice:0"),
                    MenuEntry::tr("priority_above_normal", "nice:-5"),
                    MenuEntry::tr("priority_high", "nice:-10"),
                ]),
                MenuEntry::tr("efficiency_mode", "efficiency"),
                MenuEntry::sep(),
                MenuEntry::tr("open_file_location", "location"),
                MenuEntry::tr("properties", "properties"),
                MenuEntry::tr("search_online", "online"),
            ];
            let st = st.clone();
            let win = win.clone();
            show_menu(&page_w, x, y, entries, move |action| {
                match action {
                    "end" => {
                        let w = win.clone();
                        confirm_dialog(&win, tr("end_confirm_title"), tr("end_confirm_body"), move || {
                            if let Err(e) = actions::end_process(pid) {
                                error_dialog(&w, &e);
                            }
                        });
                    }
                    "tree" => {
                        let w = win.clone();
                        confirm_dialog(&win, tr("end_confirm_title"), tr("tree_confirm_body"), move || {
                            if let Err(e) = actions::end_tree(pid) {
                                error_dialog(&w, &e);
                            }
                        });
                    }
                    "efficiency" => {
                        let eff = st.borrow().snapshot.as_ref()
                            .and_then(|s| s.processes.iter().find(|p| p.pid == pid))
                            .map(|p| p.efficiency)
                            .unwrap_or(false);
                        if let Err(e) = crate::app::apply_efficiency(pid, !eff) {
                            error_dialog(&win, &e);
                        } else {
                            crate::app::refresh_now();
                        }
                    }
                    "location" => {
                        let path = st.borrow().snapshot.as_ref()
                            .and_then(|s| s.processes.iter().find(|p| p.pid == pid))
                            .map(|p| p.exe.clone())
                            .unwrap_or_default();
                        if let Err(e) = actions::open_file_location(&path) {
                            error_dialog(&win, &e);
                        }
                    }
                    "properties" => {
                        if let Some(p) = st.borrow().snapshot.as_ref()
                            .and_then(|s| s.processes.iter().find(|p| p.pid == pid))
                        {
                            properties_dialog(
                                &win,
                                &p.name,
                                vec![("general", vec![
                                    (tr("name").to_string(), p.name.clone()),
                                    (tr("description").to_string(), p.description.clone()),
                                    (tr("publisher").to_string(), p.publisher.clone()),
                                    (tr("path").to_string(), p.exe.clone()),
                                    (tr("pid").to_string(), p.pid.to_string()),
                                    (tr("user_name").to_string(), p.user.clone()),
                                ]), ("details", vec![
                                    (tr("command_line").to_string(), p.cmdline.clone()),
                                    (tr("cpu_time").to_string(), crate::model::format_cpu_time(p.cpu_time)),
                                    (tr("threads").to_string(), p.threads.to_string()),
                                    (tr("handles").to_string(), p.handles.to_string()),
                                ])],
                            );
                        }
                    }
                    "online" => { let _ = actions::search_online(&name); }
                    _ => {
                        if let Some(nice) = action.strip_prefix("nice:")
                            && let Ok(n) = nice.parse::<i32>()
                            && let Err(e) = actions::set_priority(pid, n)
                        {
                            error_dialog(&win, &e);
                        }
                    }
                }
            });
        });
        Self { widget, table, state, window: window.clone() }
    }

    pub fn end_selected(&self, tree: bool) {
        let Some(row) = self.table.selected_row() else { return };
        if row.pid == 0 {
            return;
        }
        let pid = row.pid;
        let win = self.window.clone();
        let body = if tree { tr("tree_confirm_body") } else { tr("end_confirm_body") };
        confirm_dialog(&self.window, tr("end_confirm_title"), body, move || {
            let res = if tree { actions::end_tree(pid) } else { actions::end_process(pid) };
            if let Err(e) = res {
                error_dialog(&win, &e);
            }
        });
    }

    pub fn properties_selected(&self) {
        let Some(row) = self.table.selected_row() else { return };
        if row.pid == 0 {
            return;
        }
        let st = self.state.borrow();
        let Some(p) = st
            .snapshot
            .as_ref()
            .and_then(|s| s.processes.iter().find(|p| p.pid == row.pid))
        else {
            return;
        };
        properties_dialog(
            &self.window,
            &p.name,
            vec![
                ("general", vec![
                    (tr("name").to_string(), p.name.clone()),
                    (tr("description").to_string(), p.description.clone()),
                    (tr("publisher").to_string(), p.publisher.clone()),
                    (tr("path").to_string(), p.exe.clone()),
                    (tr("pid").to_string(), p.pid.to_string()),
                    (tr("user_name").to_string(), p.user.clone()),
                ]),
                ("details", vec![
                    (tr("command_line").to_string(), p.cmdline.clone()),
                    (tr("cpu_time").to_string(), crate::model::format_cpu_time(p.cpu_time)),
                    (tr("threads").to_string(), p.threads.to_string()),
                    (tr("handles").to_string(), p.handles.to_string()),
                ]),
            ],
        );
    }

    pub fn update(&self) {
        let st = self.state.borrow();
        let Some(snap) = st.snapshot.as_ref() else { return };
        let filter = st.search.to_lowercase();
        let mut rows = Vec::new();
        for (i, p) in snap.processes.iter().enumerate() {
            if !filter.is_empty()
                && !p.name.to_lowercase().contains(&filter)
                && !p.comm.to_lowercase().contains(&filter)
                && !p.exe.to_lowercase().contains(&filter)
                && !p.user.to_lowercase().contains(&filter)
                && p.pid.to_string() != filter
            {
                continue;
            }
            rows.push(TableRow::from_process(p, i, 0));
        }
        self.table.set_rows(
            rows,
            HeatBasis {
                cpu_total: snap.sys.cpu.total_pct,
                mem_used: snap.sys.mem.used,
                mem_total: snap.sys.mem.total,
                disk_pct: snap.sys.disks.iter().map(|d| d.active_pct).fold(0.0, f64::max),
                net_pct: (snap.sys.nets.iter().map(|n| n.rx_bps + n.tx_bps).sum::<f64>() * 8.0 / 1_000_000.0).min(100.0),
            },
        );
    }
}
