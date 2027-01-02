//! Processes page: Apps / Background / Windows sections, expandable app groups.

use crate::actions;
use crate::i18n::tr;
use crate::model::{Category, ColumnId, ColumnSpec, RowKind, TableRow, format_bytes_short};
use crate::pages::{Shared, my_uid};
use crate::widgets::dialogs::{
    MenuEntry, confirm_dialog, error_dialog, properties_dialog, show_menu,
};
use crate::widgets::table::{HeatBasis, HeatMode, Table};
use gtk::prelude::*;

#[derive(Clone)]
pub struct ProcessesPage {
    pub widget: gtk::Box,
    pub table: Table,
    state: Shared,
    window: gtk::Window,
}

impl ProcessesPage {
    pub fn new(state: Shared, window: &gtk::Window) -> Self {
        let show_gpu = state.borrow().settings.show_gpu;
        let columns = vec![
            ColumnSpec::new(ColumnId::Name, true),
            ColumnSpec::new(ColumnId::Status, true),
            ColumnSpec::new(ColumnId::Cpu, true),
            ColumnSpec::new(ColumnId::Memory, true),
            ColumnSpec::new(ColumnId::Disk, true),
            ColumnSpec::new(ColumnId::Network, true),
            ColumnSpec::new(ColumnId::Gpu, show_gpu),
            ColumnSpec::new(ColumnId::Publisher, false),
            ColumnSpec::new(ColumnId::Pid, false),
            ColumnSpec::new(ColumnId::Architecture, false),
            ColumnSpec::new(ColumnId::Notifications, false),
            ColumnSpec::new(ColumnId::Session, false),
            ColumnSpec::new(ColumnId::ClientName, false),
        ];
        let table = Table::new(columns, Some((ColumnId::Cpu, false)));
        table.set_lined(true);
        table.set_heat_mode(HeatMode::All);
        table.set_on_selection_changed(|| crate::app::refresh_selection_ui());

        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("page-body");
        widget.append(&table.widget);

        let page = Self {
            widget,
            table: table.clone(),
            state: state.clone(),
            window: window.clone(),
        };

        let st = state.clone();
        let win = window.clone();
        let tbl = table.clone();
        table.set_on_context(move |idx, x, y| {
            let Some(row) = tbl.row(idx) else { return };
            if matches!(row.kind, RowKind::Section(_)) {
                return;
            }
            let pid = row.pid;
            let label = row.label.clone();
            let efficiency = row.efficiency;
            let kind = row.kind.clone();
            let is_group = matches!(kind, RowKind::Group(_));
            let mut entries = vec![MenuEntry::tr("end_task", "end")];
            if !is_group {
                entries.push(MenuEntry::tr("end_process_tree", "tree"));
            }
            entries.push(MenuEntry::tr("efficiency_mode", "efficiency"));
            if !is_group {
                entries.push(MenuEntry::sub_tr(
                    "set_priority",
                    vec![
                        MenuEntry::tr("priority_low", "nice:19"),
                        MenuEntry::tr("priority_below_normal", "nice:10"),
                        MenuEntry::tr("priority_normal", "nice:0"),
                        MenuEntry::tr("priority_above_normal", "nice:-5"),
                        MenuEntry::tr("priority_high", "nice:-10"),
                    ],
                ));
            }
            entries.push(MenuEntry::sep());
            entries.push(MenuEntry::tr("open_file_location", "location"));
            if !is_group {
                entries.push(MenuEntry::tr("go_to_details", "details"));
            }
            entries.push(MenuEntry::tr("properties", "properties"));
            entries.push(MenuEntry::tr("search_online", "online"));
            let st = st.clone();
            let win = win.clone();
            let tbl = tbl.clone();
            show_menu(&tbl.widget, x, y, entries, move |action| {
                if let RowKind::Group(_) = &kind {
                    let index = st.borrow().groups.iter().position(|g| g.key == row.id);
                    if let Some(g) = index {
                        handle_group_action(&st, &win, g, &label, action);
                    }
                } else {
                    handle_row_action(&st, &win, pid, row.start, &label, efficiency, action);
                }
            });
        });

        let st = state.clone();
        let tbl = table.clone();
        table.set_on_toggle(move |idx| {
            let Some(row) = tbl.row(idx) else { return };
            match row.kind {
                RowKind::Section(cat) => {
                    let i = match cat {
                        Category::App => 0,
                        Category::Background => 1,
                        Category::Windows => 2,
                    };
                    st.borrow_mut().toggle_section(i);
                }
                RowKind::Group(g) => st.borrow_mut().toggle_group(g),
                RowKind::Process(_) => return,
            }
            crate::app::redraw();
        });

        page
    }

    pub fn set_show_gpu(&self, show: bool) {
        let mut cols = self.table.columns();
        for c in cols.iter_mut() {
            if c.id == ColumnId::Gpu {
                c.visible = show;
            }
        }
        self.table.set_columns(cols);
    }

    pub fn update(&self) {
        let st = self.state.borrow();
        let Some(snap) = st.snapshot.as_ref() else {
            return;
        };
        let mut rows = Vec::with_capacity(st.groups.len() + 3 + st.expanded_groups.len());
        let filter = st.search.to_lowercase();
        let only_my = st.only_my;
        let uid = if only_my { my_uid() } else { 0 };
        let matches = |p: &crate::model::ProcessSample| -> bool {
            if only_my && p.uid != uid {
                return false;
            }
            if filter.is_empty() {
                return true;
            }
            p.name.to_lowercase().contains(&filter)
                || p.comm.to_lowercase().contains(&filter)
                || p.exe.to_lowercase().contains(&filter)
                || p.cmdline.to_lowercase().contains(&filter)
                || p.user.to_lowercase().contains(&filter)
                || p.pid.to_string() == filter
        };

        // Groups arrive in category order. Emit each visible row once.
        // For collapsed groups we only inspect children when filtering.
        let mut groups = st.groups.iter().enumerate().peekable();
        let mut matched = Vec::new();
        for (section, cat) in [Category::App, Category::Background, Category::Windows]
            .into_iter()
            .enumerate()
        {
            let expanded = st.expanded_sections[section];
            let header = rows.len();
            rows.push(TableRow::section(cat, expanded, 0));
            let mut count = 0;
            while let Some((gi, g)) = groups.next_if(|(_, g)| g.category == cat) {
                if only_my && g.uid != uid {
                    continue;
                }
                let children = if filter.is_empty() {
                    g.children.as_slice()
                } else {
                    matched.clear();
                    matched.extend(
                        g.children
                            .iter()
                            .copied()
                            .filter(|&i| matches(&snap.processes[i])),
                    );
                    if matched.is_empty() && !g.label.to_lowercase().contains(&filter) {
                        continue;
                    }
                    matched.as_slice()
                };
                count += 1;
                if !expanded {
                    continue;
                }
                let mut row = TableRow::from_group(g, gi);
                let representative = &snap.processes[g.representative];
                row.arch.clone_from(&representative.arch);
                row.publisher.clone_from(&representative.publisher);
                row.session = if representative.sid == 0 {
                    "—".into()
                } else {
                    representative.sid.to_string()
                };
                row.expanded |= !filter.is_empty() && (1..=8).contains(&children.len());
                let show_children = row.expanded;
                rows.push(row);
                if show_children {
                    rows.extend(
                        children
                            .iter()
                            .map(|&i| TableRow::from_process(&snap.processes[i], i, 1)),
                    );
                }
            }
            if count == 0 && !filter.is_empty() {
                rows.pop();
            } else {
                rows[header].sublabel = format!("({count})");
            }
        }

        let disk_pct = snap
            .sys
            .disks
            .iter()
            .map(|d| d.active_pct)
            .fold(0.0, f64::max);
        let basis = HeatBasis {
            cpu_total: snap.sys.cpu.total_pct,
            mem_used: snap.sys.mem.used,
            mem_total: snap.sys.mem.total,
            disk_pct,
            net_pct: snap.sys.network_percent(),
        };
        self.table.set_rows(rows, basis);
    }

    /// End task for the selected row (group rows end every process in the group).
    pub fn end_row(&self, row: &TableRow) {
        match &row.kind {
            RowKind::Group(g) => {
                confirm_end_group(&self.window, group_pids(&self.state, *g), &row.label)
            }
            RowKind::Process(_) => confirm_end(&self.window, row.pid, row.start, false),
            RowKind::Section(_) => {}
        }
    }

    /// Enable or disable efficiency mode for a row (groups apply to all children).
    pub fn set_row_efficiency(&self, row: &TableRow, on: bool) {
        let targets = match row.kind {
            RowKind::Group(g) => group_pids(&self.state, g),
            RowKind::Process(_) => vec![(row.pid, row.start)],
            RowKind::Section(_) => return,
        };
        efficiency(&self.window, targets, on);
    }

    pub fn expand_all(&self) {
        let mut st = self.state.borrow_mut();
        st.expanded_sections = [true; 3];
        st.expand_groups(true);
    }

    pub fn collapse_all(&self) {
        self.state.borrow_mut().expand_groups(false);
    }
}

fn group_pids(state: &Shared, g: usize) -> Vec<(u32, u64)> {
    let st = state.borrow();
    let Some(group) = st.groups.get(g) else {
        return Vec::new();
    };
    let Some(snap) = st.snapshot.as_ref() else {
        return Vec::new();
    };
    group
        .children
        .iter()
        .filter_map(|&i| snap.processes.get(i))
        .filter(|p| p.pid > 1 && p.pid != std::process::id())
        .map(|p| (p.pid, p.start_time))
        .collect()
}

pub fn confirm_end(window: &gtk::Window, pid: u32, start: u64, tree: bool) {
    let win = window.clone();
    let body = if tree {
        tr("tree_confirm_body")
    } else {
        tr("end_confirm_body")
    };
    confirm_dialog(window, tr("end_confirm_title"), body, move || {
        terminate(&win, vec![(pid, start)], tree);
    });
}

fn confirm_end_group(window: &gtk::Window, pids: Vec<(u32, u64)>, label: &str) {
    if pids.is_empty() {
        return;
    }
    let win = window.clone();
    let body = format!("{}\n\n{}: {}", tr("end_confirm_body"), tr("name"), label);
    confirm_dialog(window, tr("end_confirm_title"), &body, move || {
        terminate(&win, pids.clone(), false);
    });
}

fn handle_group_action(state: &Shared, window: &gtk::Window, g: usize, label: &str, action: &str) {
    match action {
        "end" => confirm_end_group(window, group_pids(state, g), label),
        "efficiency" => {
            let on = !state.borrow().groups.get(g).is_some_and(|gr| gr.efficiency);
            efficiency(window, group_pids(state, g), on);
        }
        "location" => {
            let path = {
                let st = state.borrow();
                st.groups
                    .get(g)
                    .and_then(|gr| gr.children.first())
                    .and_then(|&i| st.snapshot.as_ref().and_then(|s| s.processes.get(i)))
                    .map(|p| p.exe.clone())
                    .unwrap_or_default()
            };
            if let Err(e) = actions::open_file_location(&path) {
                error_dialog(window, &e);
            }
        }
        "properties" => {
            let snap = state.borrow().snapshot.clone();
            let pid = state.borrow().groups.get(g).map(|gr| gr.pid).unwrap_or(0);
            if let Some(p) = snap
                .as_ref()
                .and_then(|s| s.processes.iter().find(|p| p.pid == pid))
            {
                properties_dialog(
                    window,
                    label,
                    vec![
                        (
                            "general",
                            vec![
                                (tr("name").to_string(), label.to_string()),
                                (
                                    tr("path").to_string(),
                                    if p.exe.is_empty() {
                                        "—".into()
                                    } else {
                                        p.exe.clone()
                                    },
                                ),
                                (tr("pid").to_string(), p.pid.to_string()),
                                (tr("user_name").to_string(), p.user.clone()),
                            ],
                        ),
                        (
                            "details",
                            vec![
                                (tr("command_line").to_string(), p.cmdline.clone()),
                                (tr("memory").to_string(), format_bytes_short(p.mem_private)),
                                (tr("threads").to_string(), p.threads.to_string()),
                            ],
                        ),
                    ],
                );
            }
        }
        "online" => {
            let _ = actions::search_online(label);
        }
        _ => {}
    }
}

pub fn handle_row_action(
    state: &Shared,
    window: &gtk::Window,
    pid: u32,
    start: u64,
    label: &str,
    efficiency: bool,
    action: &str,
) {
    if actions::start_time(pid) != Some(start) {
        return;
    }
    let result = match action {
        "end" => {
            confirm_end(window, pid, start, false);
            return;
        }
        "tree" => {
            confirm_end(window, pid, start, true);
            return;
        }
        "efficiency" => {
            self::efficiency(window, vec![(pid, start)], !efficiency);
            return;
        }
        "location" => {
            let path = state
                .borrow()
                .snapshot
                .as_ref()
                .and_then(|s| s.processes.iter().find(|p| p.pid == pid))
                .map(|p| p.exe.clone())
                .unwrap_or_default();
            actions::open_file_location(&path)
        }
        "properties" => {
            let snap = state.borrow().snapshot.clone();
            if let Some(p) = snap
                .as_ref()
                .and_then(|s| s.processes.iter().find(|p| p.pid == pid))
            {
                properties_dialog(
                    window,
                    &p.name,
                    vec![
                        (
                            "general",
                            vec![
                                (tr("name").to_string(), p.name.clone()),
                                (
                                    tr("description").to_string(),
                                    if p.description.is_empty() {
                                        p.comm.clone()
                                    } else {
                                        p.description.clone()
                                    },
                                ),
                                (
                                    tr("publisher").to_string(),
                                    if p.publisher.is_empty() {
                                        "—".into()
                                    } else {
                                        p.publisher.clone()
                                    },
                                ),
                                (
                                    tr("path").to_string(),
                                    if p.exe.is_empty() {
                                        "—".into()
                                    } else {
                                        p.exe.clone()
                                    },
                                ),
                                (tr("pid").to_string(), p.pid.to_string()),
                                (tr("user_name").to_string(), p.user.clone()),
                            ],
                        ),
                        (
                            "details",
                            vec![
                                (tr("command_line").to_string(), p.cmdline.clone()),
                                (tr("parent_pid").to_string(), p.ppid.to_string()),
                                (
                                    tr("cpu_time").to_string(),
                                    crate::model::format_cpu_time(p.cpu_time),
                                ),
                                (tr("threads").to_string(), p.threads.to_string()),
                                (tr("handles").to_string(), p.handles.to_string()),
                                (tr("memory").to_string(), format_bytes_short(p.mem_private)),
                            ],
                        ),
                    ],
                );
            }
            return;
        }
        "details" => {
            crate::app::open_details_for(pid);
            return;
        }
        "online" => actions::search_online(label),
        _ => {
            if let Some(nice) = action.strip_prefix("nice:")
                && let Ok(n) = nice.parse::<i32>()
            {
                actions::set_priority(pid, n).map(|_| crate::app::refresh_now())
            } else {
                return;
            }
        }
    };
    if let Err(e) = result {
        error_dialog(window, &e);
    }
}

fn terminate(win: &gtk::Window, targets: Vec<(u32, u64)>, tree: bool) {
    let win = win.clone();
    crate::app::background(
        move || actions::terminate(&targets, tree),
        move |res| {
            if let Err(e) = res {
                error_dialog(&win, &e);
            }
            crate::app::refresh_now();
        },
    );
}

pub fn efficiency(win: &gtk::Window, targets: Vec<(u32, u64)>, on: bool) {
    let win = win.clone();
    crate::app::background(
        move || {
            let mut first = None;
            for (pid, start) in targets {
                if actions::start_time(pid) == Some(start)
                    && let Err(e) = actions::set_efficiency(pid, on)
                {
                    first.get_or_insert(e);
                }
            }
            first
        },
        move |err| {
            if let Some(e) = err {
                error_dialog(&win, &e);
            }
            crate::app::refresh_now();
        },
    );
}
