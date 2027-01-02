//! Startup apps page: XDG autostart + systemd user units, enable/disable.

use crate::actions;
use crate::i18n::tr;
use crate::model::{ColumnId, ColumnSpec, RowKind, TableRow};
use crate::pages::Shared;
use crate::widgets::dialogs::{MenuEntry, error_dialog, properties_dialog, show_menu};
use crate::widgets::table::{HeatBasis, HeatMode, Table};
use gtk::prelude::*;

#[derive(Clone)]
pub struct StartupPage {
    pub widget: gtk::Box,
    pub table: Table,
    state: Shared,
    window: gtk::Window,
}

impl StartupPage {
    pub fn new(state: Shared, window: &gtk::Window) -> Self {
        let columns = vec![
            ColumnSpec::with_width(ColumnId::Name, 280, true),
            ColumnSpec::with_width(ColumnId::Publisher, 180, true),
            ColumnSpec::with_width(ColumnId::Status, 130, true),
            ColumnSpec::with_width(ColumnId::Impact, 140, true),
            ColumnSpec::with_width(ColumnId::Type, 140, true),
            ColumnSpec::with_width(ColumnId::Pid, 80, false),
            ColumnSpec::with_width(ColumnId::CommandLine, 260, false),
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
            let Some(row) = tbl.row(idx) else { return };
            if matches!(row.kind, RowKind::Section(_)) {
                return;
            }
            let id = row.id.clone();
            let items = st.borrow().startup.clone();
            let Some(item) = items.iter().find(|i| i.id == id) else {
                return;
            };
            let toggle_id = if item.enabled { "disable" } else { "enable" };
            let entries = vec![
                MenuEntry::tr(toggle_id, "toggle"),
                MenuEntry::sep(),
                MenuEntry::tr("open_file_location", "location"),
                MenuEntry::tr("properties", "properties"),
            ];
            let win = win.clone();
            let tbl = tbl.clone();
            let item = item.clone();
            show_menu(&tbl.widget, x, y, entries, move |action| match action {
                "toggle" => {
                    toggle(&win, item.clone());
                }
                "location" => location(&win, item.clone()),
                "properties" => show_item_properties(&win, &item),
                _ => {}
            });
        });
        Self {
            widget,
            table,
            state,
            window: window.clone(),
        }
    }

    pub fn refresh_items(&self) {
        let page = self.clone();
        crate::app::background(actions::startup_items, move |items| {
            page.state.borrow_mut().startup = items;
            page.update();
            crate::app::refresh_selection_ui();
        });
    }

    pub fn selected_row(&self) -> Option<crate::model::TableRow> {
        self.table.selected_row()
    }

    fn selected_item(&self) -> Option<crate::model::StartupItem> {
        let row = self.table.selected_row()?;
        let st = self.state.borrow();
        st.startup.iter().find(|i| i.id == row.id).cloned()
    }

    pub fn toggle_selected(&self) -> Result<(), String> {
        let Some(item) = self.selected_item() else {
            return Ok(());
        };
        toggle(&self.window, item);
        Ok(())
    }

    pub fn properties_selected(&self) {
        if let Some(item) = self.selected_item() {
            show_item_properties(&self.window, &item);
        }
    }

    pub fn open_location_selected(&self) {
        if let Some(item) = self.selected_item() {
            location(&self.window, item);
        }
    }

    pub fn update(&self) {
        let st = self.state.borrow();
        let filter = st.search.to_lowercase();
        let mut rows = Vec::new();
        for item in &st.startup {
            if !filter.is_empty()
                && !item.name.to_lowercase().contains(&filter)
                && !item.publisher.to_lowercase().contains(&filter)
            {
                continue;
            }
            let mut r = TableRow::from_process(&blank_process(&item.name), 0, 0);
            r.status = if item.enabled {
                tr("enabled").to_string()
            } else {
                tr("disabled").to_string()
            };
            r.id = item.id.clone();
            r.impact = item.impact;
            r.publisher = item.publisher.clone();
            r.type_label = item.kind.clone();
            r.command = item.command.clone();
            rows.push(r);
        }
        self.table.set_rows(rows, HeatBasis::default());
    }
}

fn show_item_properties(win: &gtk::Window, item: &crate::model::StartupItem) {
    properties_dialog(
        win,
        &item.name,
        vec![(
            "general",
            vec![
                (tr("name").to_string(), item.name.clone()),
                (
                    tr("publisher").to_string(),
                    if item.publisher.is_empty() {
                        "—".into()
                    } else {
                        item.publisher.clone()
                    },
                ),
                (
                    tr("status").to_string(),
                    if item.enabled {
                        tr("enabled").into()
                    } else {
                        tr("disabled").into()
                    },
                ),
                (
                    tr("startup_impact").to_string(),
                    actions::impact_label(item.impact).into(),
                ),
                (tr("startup_type").to_string(), item.kind.clone()),
                (tr("command_line").to_string(), item.command.clone()),
            ],
        )],
    );
}

fn blank_process(name: &str) -> crate::model::ProcessSample {
    crate::model::ProcessSample {
        arch: String::new(),
        sid: 0,
        pid: 0,
        ppid: 0,
        uid: 0,
        user: String::new(),
        name: name.to_string(),
        comm: String::new(),
        exe: String::new(),
        cmdline: String::new(),
        description: String::new(),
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
        gpu: Default::default(),
        threads: 0,
        handles: 0,
        nice: 0,
        start_time: 0,
        category: crate::model::Category::Background,
        efficiency: false,
    }
}

fn toggle(win: &gtk::Window, item: crate::model::StartupItem) {
    let win = win.clone();
    crate::app::background(
        move || actions::set_startup_enabled(&item, !item.enabled),
        move |res| {
            if let Err(e) = res {
                error_dialog(&win, &e);
            }
            crate::app::refresh_lists();
        },
    );
}

fn location(win: &gtk::Window, item: crate::model::StartupItem) {
    let win = win.clone();
    crate::app::background(
        move || actions::startup_location(&item),
        move |res| {
            if let Err(e) = res {
                error_dialog(&win, &e);
            }
        },
    );
}
