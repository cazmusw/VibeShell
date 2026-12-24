//! GTK-independent filesystem size index contracts.
use serde::{Deserialize, Serialize};

// One bounded metadata/SQLite transaction budget for scanner and Store.
const SCAN_BATCH_LIMIT: usize = 2048;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct DirId(pub i64);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct Generation(pub u64);
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Totals {
    pub logical: u64,
    pub allocated: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct Identity {
    pub dev: u64,
    pub ino: u64,
    pub mount_id: u64,
    pub birth: Option<(i64, u32)>,
    pub ctime: (i64, u32),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum EntryKind {
    Directory,
    Regular,
    Symlink,
    Other,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EntryMeta {
    pub identity: Identity,
    pub kind: EntryKind,
    pub totals: Totals,
    pub nlink: u64,
    pub mode: u32,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ScanEntry {
    pub name: Vec<u8>,
    pub meta: EntryMeta,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub enum Priority {
    Background,
    Recent,
    Open,
    Selected,
    Visible,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum MountPolicy {
    SameMount,
    IncludeMounts,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Freshness {
    Verified,
    Stale,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Completeness {
    Unknown,
    Partial,
    Complete,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum WorkState {
    Idle,
    Queued,
    Scanning,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Reason {
    Permission,
    Virtual,
    Unwatched,
    Overflow,
    Disconnected,
    Changed,
    Limit,
    Other,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub last: Option<Totals>,
    pub partial: Option<Totals>,
    pub freshness: Freshness,
    pub completeness: Completeness,
    pub work: WorkState,
    pub reason: Option<Reason>,
    pub generation: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub cache_kib: u32,
    pub max_db_bytes: u64,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            cache_kib: 16 * 1024,
            max_db_bytes: 512 * 1024 * 1024,
        }
    }
}
mod store;
pub use store::Store;
#[cfg(test)]
mod store_tests;

pub mod client;
mod scanner;
mod scheduler;
pub mod service;
mod watch;
