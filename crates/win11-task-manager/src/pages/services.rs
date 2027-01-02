//! Services page: systemd services with start/stop/restart and properties.

use crate::actions;
use crate::i18n::tr;
use crate::model::{ColumnId, ColumnSpec, RowKind, TableRow};
use crate::pages::Shared;
use crate::widgets::dialogs::{MenuEntry, error_dialog, properties_dialog, show_menu};
use crate::widgets::table::{HeatBasis, HeatMode, Table};
use gtk::prelude::*;

#[derive(Clone)]
pub struct ServicesPage {
    pub widget: gtk::Box,
    pub table: Table,
    state: Shared,
    window: gtk::Window,
}

impl ServicesPage {
    pub fn new(state: Shared, window: &gtk::Window) -> Self {
        let columns = vec![
            ColumnSpec::with_width(ColumnId::Name, 200, true),
            ColumnSpec::with_width(ColumnId::Pid, 70, true),
            ColumnSpec::with_width(ColumnId::Description, 280, true),
            ColumnSpec::with_width(ColumnId::Status, 120, true),
            ColumnSpec::with_width(ColumnId::Group, 160, true),
        ];
        let table = Table::new(columns, Some((ColumnId::Name, true)));
        table.set_heat_mode(HeatMode::Off);
        table.set_on_selection_changed(|| crate::app::refresh_selection_ui());
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("page-body");
        widget.append(&table.widget);
        let st = state.clone();
        let win = window.clone();
        let tbl = table.clone();
        table.set_on_context(move |idx, x, y| {
            let Some(row) = tbl.rows().get(idx).cloned() else { return };
            if matches!(row.kind, RowKind::Section(_)) {
                return;
            }
            let name = row.id.clone();
            let entries = vec![
                MenuEntry::tr("start", "start"),
                MenuEntry::tr("stop", "stop"),
                MenuEntry::tr("restart", "restart"),
                MenuEntry::sep(),
                MenuEntry::tr("properties", "properties"),
                MenuEntry::tr("open_services", "open_services"),
            ];
            let st = st.clone();
            let win = win.clone();
            let tbl = tbl.clone();
            show_menu(&tbl.widget, x, y, entries, move |action| {
                match action {
                    "start" | "stop" | "restart" => {
                        if let Err(e) = actions::service_action(&name, action) {
                            error_dialog(&win, &e);
                        }
                    }
                    "properties" => {
                        if let Some(s) = st.borrow().services.iter().find(|s| s.name == name).cloned() {
                            properties_dialog(
                                &win,
                                &s.name,
                                vec![("general", vec![
                                    (tr("name").to_string(), s.name.clone()),
                                    (tr("description").to_string(), s.description.clone()),
                                    (tr("status").to_string(), s.status.clone()),
                                    (tr("pid").to_string(), if s.pid > 0 { s.pid.to_string() } else { "—".into() }),
                                    (tr("startup_type").to_string(), s.start_type.clone()),
                                    (tr("group").to_string(), s.group.clone()),
                                ])],
                            );
                        }
                    }
                    "open_services" => {
                        let _ = actions::run_task("systemctl list-units --type=service --all", false);
                    }
                    _ => {}
                }
            });
        });
        Self { widget, table, state, window: window.clone() }
    }

    pub fn refresh(&self) {
        self.state.borrow_mut().services = actions::services();
    }

    pub fn selected_row(&self) -> Option<TableRow> {
        self.table.selected_row()
    }

    pub fn control_selected(&self, action: &str) {
        let Some(row) = self.table.selected_row() else { return };
        if let Err(e) = actions::service_action(&row.id, action) {
            error_dialog(&self.window, &e);
        }
    }

    pub fn properties_selected(&self) {
        let Some(row) = self.table.selected_row() else { return };
        let st = self.state.borrow();
        let Some(s) = st.services.iter().find(|s| s.name == row.id).cloned() else { return };
        properties_dialog(
            &self.window,
            &s.name,
            vec![("general", vec![
                (tr("name").to_string(), s.name.clone()),
                (tr("description").to_string(), s.description.clone()),
                (tr("status").to_string(), s.status.clone()),
                (tr("pid").to_string(), if s.pid > 0 { s.pid.to_string() } else { "—".into() }),
                (tr("startup_type").to_string(), s.start_type.clone()),
                (tr("group").to_string(), s.group.clone()),
            ])],
        );
    }

    pub fn open_services(&self) {
        if let Err(e) = actions::run_task("systemctl list-units --type=service --all", false) {
            error_dialog(&self.window, &e);
        }
    }

    pub fn update(&self) {
        let st = self.state.borrow();
        let filter = st.search.to_lowercase();
        let mut rows = Vec::new();
        for s in &st.services {
            if !filter.is_empty()
                && !s.name.to_lowercase().contains(&filter)
                && !s.description.to_lowercase().contains(&filter)
            {
                continue;
            }
            let mut r = TableRow::from_process(
                &crate::model::ProcessSample {
                    pid: s.pid,
                    ppid: 0,
                    uid: 0,
                    user: String::new(),
                    name: s.name.clone(),
                    comm: String::new(),
                    exe: String::new(),
                    cmdline: String::new(),
                    description: s.description.clone(),
                    publisher: String::new(),
                    state: 'S',
                    cpu: 0.0,
                    cpu_time: 0.0,
                    mem_rss: 0,
                    mem_private: 0,
                    disk_read: 0.0,
                    disk_write: 0.0,
                    net_rx: 0.0,
                    net_tx: 0.0,
                    gpu: 0.0,
                    threads: 0,
                    handles: 0,
                    nice: 0,
                    start_time: 0,
                    category: crate::model::Category::Windows,
                    efficiency: false,
                },
                0,
                0,
            );
            r.status = s.status.clone();
            r.type_label = s.group.clone();
            r.id = s.name.clone();
            rows.push(r);
        }
        self.table.set_rows(rows, HeatBasis::default());
    }
}
