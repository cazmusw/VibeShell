//! All seven Windows 11 Task Manager pages.

pub mod app_history;
pub mod details;
pub mod performance;
pub mod processes;
pub mod services;
pub mod settings;
pub mod startup;
pub mod users;

use crate::model::{GroupRow, ServiceItem, Settings, Snapshot, StartupItem, UsageStore};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PerfSelection {
    Cpu,
    Memory,
    Disk(usize),
    Net(usize),
    Gpu(usize),
}

pub struct AppState {
    pub settings: Settings,
    pub snapshot: Option<Snapshot>,
    pub groups: Vec<GroupRow>,
    pub expanded_sections: [bool; 3],
    pub expanded_groups: HashSet<String>,
    pub search: String,
    pub usage: UsageStore,
    pub startup: Vec<StartupItem>,
    pub services: Vec<ServiceItem>,
    pub perf: PerfSelection,
    pub show_logical: bool,
    pub only_my: bool,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            settings: Settings::load(),
            snapshot: None,
            groups: Vec::new(),
            expanded_sections: [true, true, true],
            expanded_groups: HashSet::new(),
            search: String::new(),
            usage: UsageStore::load(),
            startup: Vec::new(),
            services: Vec::new(),
            perf: PerfSelection::Cpu,
            show_logical: false,
            only_my: false,
        }
    }

    pub fn install_groups(&mut self, mut groups: Vec<GroupRow>) {
        // Expansion may change while the sampler is running. Apply the
        // latest state and discard keys of applications that exited.
        if !self.expanded_groups.is_empty() {
            for group in &mut groups {
                group.expanded = self.expanded_groups.contains(&group.key);
            }
            if groups.iter().filter(|g| g.expanded).count() != self.expanded_groups.len() {
                self.expanded_groups = groups
                    .iter()
                    .filter(|g| g.expanded)
                    .map(|g| g.key.clone())
                    .collect();
            }
        }
        self.groups = groups;
    }

    pub fn expand_groups(&mut self, expanded: bool) {
        self.expanded_groups.clear();
        for group in &mut self.groups {
            group.expanded = expanded;
            if expanded {
                self.expanded_groups.insert(group.key.clone());
            }
        }
    }

    pub fn toggle_section(&mut self, idx: usize) {
        if let Some(v) = self.expanded_sections.get_mut(idx) {
            *v = !*v;
        }
    }

    pub fn toggle_group(&mut self, idx: usize) {
        if let Some(g) = self.groups.get_mut(idx) {
            g.expanded = !g.expanded;
            if g.expanded {
                self.expanded_groups.insert(g.key.clone());
            } else {
                self.expanded_groups.remove(&g.key);
            }
        }
    }
}

pub type Shared = Rc<RefCell<AppState>>;

pub fn my_uid() -> u32 {
    read_uid()
}

fn read_uid() -> u32 {
    // getuid() via /proc/self/status avoids libc dependency and unsafe code.
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(1000)
}
