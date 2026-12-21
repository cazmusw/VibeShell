use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowIndicator {
    Empty,
    Pending,
    Dots { count: u8, overflow: bool },
}

impl WindowIndicator {
    pub fn new(windows: usize, pending: bool) -> Self {
        match windows {
            0 if pending => Self::Pending,
            0 => Self::Empty,
            _ => Self::Dots {
                count: windows.min(3) as u8,
                overflow: windows > 3,
            },
        }
    }
}

#[derive(Default)]
pub struct Launches {
    next: u64,
    pending: HashMap<String, u64>,
}
impl Launches {
    pub fn start(&mut self, id: &str) -> u64 {
        self.next = self.next.wrapping_add(1);
        if self.next == 0 {
            self.pending.clear();
            self.next = 1;
        }
        self.pending.insert(id.to_owned(), self.next);
        self.next
    }
    pub fn expire(&mut self, id: &str, token: u64) -> bool {
        if self.pending.get(id) == Some(&token) {
            self.pending.remove(id);
            true
        } else {
            false
        }
    }
    pub fn contains(&self, id: &str) -> bool {
        self.pending.contains_key(id)
    }
    pub fn acknowledge(&mut self, opened: &HashSet<String>) {
        self.pending.retain(|id, _| !opened.contains(id));
    }
}
