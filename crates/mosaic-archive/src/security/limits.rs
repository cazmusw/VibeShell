use super::{invalid, io};
#[derive(Clone, Debug)]
pub struct Limits {
    pub max_bytes: u64,
    pub max_file_bytes: u64,
    pub max_entries: u64,
    pub max_depth: usize,
    pub reserve_bytes: u64,
    pub timeout_seconds: u64,
    pub memory_mib: u32,
    pub threads: u16,
    pub nice: u8,
    pub io_idle: bool,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 16 << 30,
            max_file_bytes: 8 << 30,
            max_entries: 250_000,
            max_depth: 64,
            reserve_bytes: 64 << 20,
            timeout_seconds: 1800,
            memory_mib: 512,
            threads: 2,
            nice: 5,
            io_idle: false,
        }
    }
}
impl Limits {
    pub fn preview() -> Self {
        Self {
            max_bytes: 32 << 20,
            max_file_bytes: 32 << 20,
            timeout_seconds: 30,
            ..Self::default()
        }
    }
    pub(super) fn validate(&self) -> io::Result<()> {
        if self.max_bytes == 0
            || self.max_bytes > 1 << 48
            || self.max_file_bytes == 0
            || self.max_entries == 0
            || self.max_entries > 5_000_000
            || self.max_depth == 0
            || self.max_depth > 256
            || !(1..=86400).contains(&self.timeout_seconds)
            || !(64..=32768).contains(&self.memory_mib)
            || !(1..=256).contains(&self.threads)
            || self.nice > 19
        {
            return Err(invalid("invalid archive resource limits"));
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub enum Conflict {
    #[default]
    Ask,
    Replace,
    Skip,
    RenameIncoming,
    RenameExisting,
    Newer,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateMode {
    #[default]
    Replace,
    Update,
    Fresh,
}
#[derive(Clone, Debug)]
pub struct ExtractOptions {
    pub update: UpdateMode,
    pub keep_broken: bool,
    pub folder: Option<String>,
    pub require_new_folder: bool,
    pub selected: Option<Vec<u64>>,
    pub flatten: bool,
    pub preserve_times: bool,
    pub preserve_permissions: bool,
    pub conflict: Conflict,
    pub limits: Limits,
}
impl Default for ExtractOptions {
    fn default() -> Self {
        Self {
            update: UpdateMode::Replace,
            keep_broken: false,
            folder: None,
            require_new_folder: false,
            selected: None,
            flatten: false,
            preserve_times: true,
            preserve_permissions: false,
            conflict: Conflict::Ask,
            limits: Limits::default(),
        }
    }
}
#[derive(Clone, Debug)]
pub struct EntryMeta {
    pub path: String,
    pub directory: bool,
    pub size: Option<u64>,
    pub modified: Option<i64>,
    pub mode: Option<u32>,
}
