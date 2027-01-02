//! Users page: per-user resource totals with expandable process lists.

use crate::actions;
use crate::i18n::tr;
use crate::model::{Category, ColumnId, ColumnSpec, RowKind, TableRow, UserItem};
use crate::pages::{Shared, my_uid};
use crate::widgets::dialogs::{
    MenuEntry, confirm_dialog_action, error_dialog, properties_dialog, show_menu,
};
use crate::widgets::table::{HeatBasis, HeatMode, Table};
use gtk::prelude::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Clone)]
pub struct UsersPage {
    pub widget: gtk::Box,
    pub table: Table,
    expanded: Rc<RefCell<std::collections::HashSet<u32>>>,
    state: Shared,
    window: gtk::Window,
}

impl UsersPage {
    pub fn new(state: Shared, window: &gtk::Window) -> Self {
        let columns = vec![
            ColumnSpec::with_width(ColumnId::Name, 200, true).with_title(tr("user")),
            ColumnSpec::with_width(ColumnId::Pid, 80, true).with_title(tr("id")),
            ColumnSpec::with_width(ColumnId::Session, 90, true),
            ColumnSpec::with_width(ColumnId::ClientName, 110, true),
            ColumnSpec::with_width(ColumnId::Status, 120, true),
            ColumnSpec::new(ColumnId::Cpu, true),
            ColumnSpec::new(ColumnId::Memory, true),
            ColumnSpec::new(ColumnId::Disk, true),
            ColumnSpec::new(ColumnId::Network, true),
            ColumnSpec::new(ColumnId::Gpu, true),
        ];
        let table = Table::new(columns, Some((ColumnId::Cpu, false)));
        table.set_heat_mode(HeatMode::GroupsOnly);
        table.set_on_selection_changed(|| crate::app::refresh_selection_ui());
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("page-body");
        widget.append(&table.widget);
        let expanded: Rc<RefCell<std::collections::HashSet<u32>>> =
            Rc::new(RefCell::new(Default::default()));
        let exp = expanded.clone();
        let tbl = table.clone();
        table.set_on_toggle(move |idx| {
            let rows = tbl.rows();
            let Some(row) = rows.get(idx) else { return };
            if matches!(row.kind, RowKind::Group(_)) {
                let uid = row.pid; // user uid stored in pid slot for user groups
                let mut e = exp.borrow_mut();
                if !e.remove(&uid) {
                    e.insert(uid);
                }
            }
        });

        let st = state.clone();
        let win = window.clone();
        let tbl = table.clone();
        table.set_on_context(move |idx, x, y| {
            let rows = tbl.rows();
            let Some(row) = rows.get(idx).cloned() else { return };
            if matches!(row.kind, RowKind::Section(_)) {
                return;
            }
            let is_user = matches!(row.kind, RowKind::Group(_));
            let uid = row.pid;
            let uname = row.label.clone();
            let entries = if is_user {
                vec![
                    MenuEntry::tr("disconnect", "disconnect"),
                    MenuEntry::tr("manage_accounts", "manage"),
                    MenuEntry::sep(),
                    MenuEntry::tr("switch_to", "switch"),
                ]
            } else {
                vec![
                    MenuEntry::tr("end_task", "end"),
                    MenuEntry::sep(),
                    MenuEntry::tr("properties", "properties"),
                ]
            };
            let st = st.clone();
            let win = win.clone();
            let tbl = tbl.clone();
            show_menu(&tbl.widget, x, y, entries, move |action| {
                match action {
                    "disconnect" | "switch" => {
                        let body = format!("{} ({})", tr("disconnect_confirm_body"), uname);
                        let w = win.clone();
                        confirm_dialog_action(
                            &win,
                            tr("disconnect_confirm_title"),
                            &body,
                            tr("disconnect"),
                            move || {
                                error_dialog(&w, tr("not_available"));
                            },
                        );
                    }
                    "manage" => {
                        properties_dialog(
                            &win,
                            tr("manage_accounts"),
                            vec![("general", vec![
                                (tr("user").to_string(), uname.clone()),
                                (tr("id").to_string(), uid.to_string()),
                                (tr("session").to_string(), tr("console").to_string()),
                                (tr("status").to_string(), tr("running").to_string()),
                            ])],
                        );
                    }
                    "end" => {
                        let pid = row.pid;
                        if let Err(e) = actions::end_process(pid) {
                            error_dialog(&win, &e);
                        }
                    }
                    "properties" => {
                        let snap = st.borrow().snapshot.clone();
                        if let Some(p) = snap.as_ref().and_then(|s| s.processes.iter().find(|p| p.pid == row.pid)) {
                            properties_dialog(
                                &win,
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
                    }
                    _ => {}
                }
            });
        });
        Self { widget, table, expanded, state, window: window.clone() }
    }

    pub fn update(&self) {
        let st = self.state.borrow();
        let Some(snap) = st.snapshot.as_ref() else { return };
        let mut by_uid: BTreeMap<u32, UserItem> = BTreeMap::new();
        for (i, p) in snap.processes.iter().enumerate() {
            let e = by_uid.entry(p.uid).or_insert_with(|| UserItem {
                uid: p.uid,
                name: p.user.clone(),
                cpu: 0.0,
                mem: 0,
                disk: 0.0,
                net: 0.0,
                processes: Vec::new(),
            });
            e.cpu += p.cpu;
            e.mem += p.mem_private.max(p.mem_rss / 2);
            e.disk += p.disk_total();
            e.net += p.net_total();
            e.processes.push(i);
        }
        // Always include the current user even if no processes are visible.
        let uid = my_uid();
        by_uid.entry(uid).or_insert_with(|| UserItem {
            uid,
            name: st.snapshot.as_ref()
                .and_then(|s| s.processes.iter().find(|p| p.uid == uid))
                .map(|p| p.user.clone())
                .unwrap_or_else(|| uid.to_string()),
            cpu: 0.0,
            mem: 0,
            disk: 0.0,
            net: 0.0,
            processes: Vec::new(),
        });
        let filter = st.search.to_lowercase();
        let expanded = self.expanded.borrow();
        let mut rows = Vec::new();
        let mut max_cpu = 100.0f64;
        let mut max_mem = snap.sys.mem.total as f64;
        let mut max_disk = 100.0f64;
        let mut max_net = 100.0f64;
        for (i, u) in by_uid.values().enumerate() {
            if !filter.is_empty() && !u.name.to_lowercase().contains(&filter) {
                continue;
            }
            max_cpu = max_cpu.max(u.cpu);
            max_mem = max_mem.max(u.mem as f64);
            max_disk = max_disk.max(u.disk);
            max_net = max_net.max(u.net);
            let mut r = TableRow::from_process(
                &crate::model::ProcessSample {
                    pid: u.uid,
                    ppid: 0,
                    uid: u.uid,
                    user: u.name.clone(),
                    name: u.name.clone(),
                    comm: String::new(),
                    exe: String::new(),
                    cmdline: String::new(),
                    description: String::new(),
                    publisher: String::new(),
                    state: 'S',
                    cpu: u.cpu,
                    cpu_time: 0.0,
                    mem_rss: 0,
                    mem_private: u.mem,
                    disk_read: u.disk,
                    disk_write: 0.0,
                    net_rx: 0.0,
                    net_tx: u.net,
                    gpu: 0.0,
                    threads: 0,
                    handles: 0,
                    nice: 0,
                    start_time: 0,
                    category: Category::Background,
                    efficiency: false,
                },
                0,
                0,
            );
            r.kind = RowKind::Group(i);
            r.status = String::new();
            r.session = tr("console").to_string();
            r.client = "—".to_string();
            let is_expanded = expanded.contains(&u.uid);
            r.expanded = is_expanded;
            rows.push(r);
            if is_expanded {
                for &pi in &u.processes {
                    let mut child = TableRow::from_process(&snap.processes[pi], pi, 1);
                    if filter.is_empty() || child.label.to_lowercase().contains(&filter) {
                        child.session = tr("console").to_string();
                        child.client = "—".to_string();
                        rows.push(child);
                    }
                }
            }
        }
        let _ = (max_cpu, max_disk, max_net);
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

    pub fn disconnect_selected(&self) {
        let Some(row) = self.table.selected_row() else { return };
        let is_user = matches!(row.kind, RowKind::Group(_));
        if is_user {
            let body = format!("{} ({})", tr("disconnect_confirm_body"), row.label);
            let win = self.window.clone();
            confirm_dialog_action(
                &self.window,
                tr("disconnect_confirm_title"),
                &body,
                tr("disconnect"),
                move || error_dialog(&win, tr("not_available")),
            );
        } else if row.pid > 1
            && let Err(e) = actions::end_process(row.pid)
        {
            error_dialog(&self.window, &e);
        }
    }

    pub fn relabel_columns(&self) {
        let mut cols = self.table.columns();
        for c in cols.iter_mut() {
            match c.id {
                ColumnId::Name => c.title = Some(tr("user")),
                ColumnId::Pid => c.title = Some(tr("id")),
                _ => {}
            }
        }
        self.table.set_columns(cols);
    }

    pub fn manage_selected(&self) {
        let Some(row) = self.table.selected_row() else { return };
        if matches!(row.kind, RowKind::Group(_)) {
            properties_dialog(
                &self.window,
                tr("manage_accounts"),
                vec![("general", vec![
                    (tr("user").to_string(), row.label.clone()),
                    (tr("id").to_string(), row.pid.to_string()),
                    (tr("session").to_string(), tr("console").to_string()),
                    (tr("status").to_string(), tr("running").to_string()),
                ])],
            );
        }
    }
}
