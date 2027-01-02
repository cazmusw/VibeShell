//! Shared data model for the Windows 11 Task Manager replica.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Page {
    #[default]
    Processes,
    Performance,
    AppHistory,
    Startup,
    Users,
    Details,
    Services,
}

impl Page {
    pub const ALL: [Page; 7] = [
        Page::Processes,
        Page::Performance,
        Page::AppHistory,
        Page::Startup,
        Page::Users,
        Page::Details,
        Page::Services,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Page::Processes => "processes",
            Page::Performance => "performance",
            Page::AppHistory => "app_history",
            Page::Startup => "startup",
            Page::Users => "users",
            Page::Details => "details",
            Page::Services => "services",
        }
    }
    pub fn label(self) -> &'static str {
        crate::i18n::tr(self.key())
    }
    pub fn icon(self) -> &'static str {
        match self {
            Page::Processes => "processes",
            Page::Performance => "performance",
            Page::AppHistory => "history",
            Page::Startup => "startup",
            Page::Users => "users",
            Page::Details => "details",
            Page::Services => "services",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Accent {
    #[default]
    Blue,
    Purple,
    Teal,
    Orange,
    Pink,
}

impl Accent {
    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            Accent::Blue => (0, 103, 192),
            Accent::Purple => (124, 58, 237),
            Accent::Teal => (0, 138, 148),
            Accent::Orange => (202, 83, 25),
            Accent::Pink => (196, 45, 123),
        }
    }
    pub fn dark_rgb(self) -> (u8, u8, u8) {
        match self {
            Accent::Blue => (76, 194, 255),
            Accent::Purple => (180, 145, 255),
            Accent::Teal => (74, 214, 200),
            Accent::Orange => (255, 167, 113),
            Accent::Pink => (255, 138, 198),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum UpdateSpeed {
    High,
    #[default]
    Normal,
    Low,
    Paused,
}

impl UpdateSpeed {
    pub fn millis(self) -> u64 {
        match self {
            UpdateSpeed::High => 1000,
            UpdateSpeed::Normal => 2000,
            UpdateSpeed::Low => 4000,
            UpdateSpeed::Paused => u64::MAX,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default)]
    pub accent: Accent,
    #[serde(default = "default_true")]
    pub transparency: bool,
    #[serde(default)]
    pub speed: UpdateSpeed,
    #[serde(default)]
    pub default_page: Page,
    #[serde(default)]
    pub language: Option<crate::i18n::Lang>,
    #[serde(default = "default_true")]
    pub show_gpu: bool,
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            accent: Accent::Blue,
            transparency: true,
            speed: UpdateSpeed::Normal,
            default_page: Page::Processes,
            language: None,
            show_gpu: true,
        }
    }
}

impl Settings {
    pub fn path() -> std::path::PathBuf {
        let base = std::env::var("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| {
                std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                    .join(".config")
            });
        base.join("win11-task-manager").join("settings.json")
    }
    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        if let Some(parent) = Self::path().parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = gtk::glib::file_set_contents(Self::path(), text.as_bytes());
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Category {
    App,
    Background,
    Windows,
}

// Only add percentages for the same engine on the same adapter.
// Independent engines may run concurrently, so display the busiest one.
#[derive(Clone, Debug, Default)]
pub struct GpuUsage(Vec<(String, String, f64)>);

impl GpuUsage {
    pub fn add(&mut self, device: &str, engine: &str, value: f64) {
        if let Some((_, _, total)) = self
            .0
            .iter_mut()
            .find(|(d, e, _)| d == device && e == engine)
        {
            *total = (*total + value).min(100.0);
        } else {
            self.0
                .push((device.into(), engine.into(), value.clamp(0.0, 100.0)));
        }
    }

    pub fn peak(&self) -> f64 {
        self.0.iter().map(|(_, _, v)| *v).fold(0., f64::max)
    }

    pub fn device_peak(&self, device: &str) -> Option<f64> {
        self.0
            .iter()
            .filter(|(d, _, _)| d == device)
            .map(|(_, _, v)| *v)
            .reduce(f64::max)
    }

    pub fn combine<'a>(processes: impl Iterator<Item = &'a ProcessSample>) -> Self {
        let mut result = Self::default();
        for p in processes {
            for (device, engine, value) in &p.gpu.0 {
                result.add(device, engine, *value);
            }
        }
        result
    }

    pub fn prefer_driver(&mut self, other: Self) {
        self.0
            .retain(|(dev, _, _)| other.device_peak(dev).is_none());
        self.0.extend(other.0);
    }
}

#[derive(Clone, Debug)]
pub struct ProcessSample {
    pub sid: u32,
    pub arch: String,
    pub pid: u32,
    pub ppid: u32,
    pub uid: u32,
    pub user: String,
    pub name: String,
    pub comm: String,
    pub exe: String,
    pub cmdline: String,
    pub description: String,
    pub publisher: String,
    pub state: char,
    pub cpu: f64,
    pub cpu_time: f64,
    pub mem_rss: u64,
    pub mem_private: u64,
    pub disk_read: f64,
    pub disk_write: f64,
    pub net_rx: f64,
    pub net_tx: f64,
    pub gpu: GpuUsage,
    pub threads: u32,
    pub handles: u32,
    pub nice: i32,
    pub start_time: u64,
    pub category: Category,
    pub efficiency: bool,
}

impl ProcessSample {
    pub fn disk_total(&self) -> f64 {
        self.disk_read + self.disk_write
    }
    pub fn net_total(&self) -> f64 {
        self.net_rx + self.net_tx
    }
    pub fn status_label(&self) -> &'static str {
        match self.state {
            'R' => crate::i18n::tr("running"),
            'T' | 't' => crate::i18n::tr("suspended"),
            _ => "",
        }
    }
}

#[derive(Clone, Debug)]
pub struct CpuInfo {
    pub model: String,
    pub current_mhz: u64,
    pub base_mhz: u64,
    pub sockets: usize,
    pub cores: usize,
    pub logical: usize,
    pub virtualization: String,
    pub total_pct: f64,
    pub per_core: Vec<f64>,
    pub history: VecDeque<Vec<f64>>,
    pub avg_history: VecDeque<f64>,
}

#[derive(Clone, Debug)]
pub struct MemInfo {
    pub total: u64,
    pub available: u64,
    pub used: u64,
    pub committed: u64,
    pub commit_limit: u64,
    pub cached: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub speed_mhz: Option<u64>,
    pub history: VecDeque<f64>,
}

#[derive(Clone, Debug)]
pub struct DiskDevice {
    pub id: String,
    pub model: String,
    pub mount: String,
    pub capacity: u64,
    pub kind: String,
    pub active_pct: f64,
    pub read_bps: f64,
    pub write_bps: f64,
    pub read_hist: VecDeque<f64>,
    pub write_hist: VecDeque<f64>,
    pub active_hist: VecDeque<f64>,
}

#[derive(Clone, Debug)]
pub struct NetDevice {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub link_mbps: u64,
    pub ssid: String,
    pub ipv4: String,
    pub ipv6: String,
    pub rx_bps: f64,
    pub tx_bps: f64,
    pub bytes_rx: u64,
    pub bytes_tx: u64,
    pub rx_hist: VecDeque<f64>,
    pub tx_hist: VecDeque<f64>,
}

#[derive(Clone, Debug)]
pub struct GpuDevice {
    pub pci: String,
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub driver: String,
    pub vram_total: u64,
    pub vram_used: u64,
    pub util_pct: f64,
    pub history: VecDeque<f64>,
    pub engines: [f64; 4],
}

#[derive(Clone, Debug)]
pub struct SystemMetrics {
    pub cpu: CpuInfo,
    pub mem: MemInfo,
    pub disks: Vec<DiskDevice>,
    pub nets: Vec<NetDevice>,
    pub gpus: Vec<GpuDevice>,
    pub uptime_sec: u64,
    pub processes: usize,
    pub threads: usize,
    pub handles: usize,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub sys: SystemMetrics,
    pub processes: Vec<ProcessSample>,
    pub stamp: std::time::Instant,
}

#[derive(Clone, Debug)]
pub struct GroupRow {
    pub key: String,
    pub category: Category,
    pub label: String,
    pub count: usize,
    pub children: Vec<usize>,
    pub expanded: bool,
    pub cpu: f64,
    pub mem: u64,
    pub disk: f64,
    pub net: f64,
    pub gpu: f64,
    pub efficiency: bool,
    pub pid: u32,
    pub uid: u32,
    pub representative: usize,
}

#[derive(Clone, Debug)]
pub enum RowKind {
    Section(Category),
    Group(usize),
    Process(usize),
}

#[derive(Clone, Debug)]
pub struct TableRow {
    pub start: u64,
    pub label: String,
    pub sublabel: String,
    pub kind: RowKind,
    pub expanded: bool,
    pub depth: u8,
    pub status: String,
    pub cpu: f64,
    pub mem: u64,
    pub disk: f64,
    pub net: f64,
    pub gpu: f64,
    pub pid: u32,
    pub user: String,
    pub description: String,
    pub publisher: String,
    pub threads: u32,
    pub handles: u32,
    pub cpu_time: f64,
    pub priority: i32,
    pub efficiency: bool,
    pub category: Category,
    pub impact: u8,
    pub type_label: String,
    pub id: String,
    pub arch: String,
    pub session: String,
    pub client: String,
    pub command: String,
}

impl TableRow {
    pub fn from_process(p: &ProcessSample, idx: usize, depth: u8) -> Self {
        Self {
            start: p.start_time,
            label: p.name.clone(),
            sublabel: p.comm.clone(),
            kind: RowKind::Process(idx),
            expanded: false,
            depth,
            status: p.status_label().to_string(),
            cpu: p.cpu,
            mem: p.mem_private,
            disk: p.disk_total(),
            net: p.net_total(),
            gpu: p.gpu.peak(),
            pid: p.pid,
            user: p.user.clone(),
            description: p.description.clone(),
            publisher: p.publisher.clone(),
            threads: p.threads,
            handles: p.handles,
            cpu_time: p.cpu_time,
            priority: p.nice,
            efficiency: p.efficiency,
            category: p.category,
            impact: 0,
            type_label: String::new(),
            id: format!("pid:{}:{}", p.pid, p.start_time),
            arch: p.arch.clone(),
            session: if p.sid == 0 {
                "—".into()
            } else {
                p.sid.to_string()
            },
            client: "—".into(),
            command: p.cmdline.clone(),
        }
    }
    pub fn from_group(g: &GroupRow, idx: usize) -> Self {
        let label = if g.count > 1 {
            format!("{} ({})", g.label, g.count)
        } else {
            g.label.clone()
        };
        Self {
            start: 0,
            label,
            sublabel: String::new(),
            kind: RowKind::Group(idx),
            expanded: g.expanded,
            depth: 0,
            status: String::new(),
            cpu: g.cpu,
            mem: g.mem,
            disk: g.disk,
            net: g.net,
            gpu: g.gpu,
            pid: g.pid,
            user: String::new(),
            description: String::new(),
            publisher: String::new(),
            threads: 0,
            handles: 0,
            cpu_time: 0.0,
            priority: 0,
            efficiency: g.efficiency,
            category: g.category,
            impact: 0,
            type_label: String::new(),
            id: g.key.clone(),
            arch: String::new(),
            session: String::new(),
            client: String::new(),
            command: String::new(),
        }
    }
    pub fn section(cat: Category, expanded: bool, count: usize) -> Self {
        Self {
            start: 0,
            label: match cat {
                Category::App => crate::i18n::tr("apps").to_string(),
                Category::Background => crate::i18n::tr("background_processes").to_string(),
                Category::Windows => crate::i18n::tr("windows_processes").to_string(),
            },
            sublabel: format!("({count})"),
            kind: RowKind::Section(cat),
            expanded,
            depth: 0,
            status: String::new(),
            cpu: 0.0,
            mem: 0,
            disk: 0.0,
            net: 0.0,
            gpu: 0.0,
            pid: 0,
            user: String::new(),
            description: String::new(),
            publisher: String::new(),
            threads: 0,
            handles: 0,
            cpu_time: 0.0,
            priority: 0,
            efficiency: false,
            category: cat,
            impact: 0,
            type_label: String::new(),
            id: String::new(),
            arch: String::new(),
            session: String::new(),
            client: String::new(),
            command: String::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColumnId {
    Name,
    Status,
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
    Pid,
    User,
    Description,
    Publisher,
    CpuTime,
    Priority,
    Threads,
    Handles,
    Impact,
    Type,
    Group,
    NetworkTotal,
    MeteredNetwork,
    TileUpdates,
    Downloads,
    Uploads,
    Architecture,
    Notifications,
    Session,
    ClientName,
    CommandLine,
}

impl ColumnId {
    pub fn code(self) -> &'static str {
        match self {
            ColumnId::Name => "Name",
            ColumnId::Status => "Status",
            ColumnId::Cpu => "Cpu",
            ColumnId::Memory => "Memory",
            ColumnId::Disk => "Disk",
            ColumnId::Network => "Network",
            ColumnId::Gpu => "Gpu",
            ColumnId::Pid => "Pid",
            ColumnId::User => "User",
            ColumnId::Description => "Description",
            ColumnId::Publisher => "Publisher",
            ColumnId::CpuTime => "CpuTime",
            ColumnId::Priority => "Priority",
            ColumnId::Threads => "Threads",
            ColumnId::Handles => "Handles",
            ColumnId::Impact => "Impact",
            ColumnId::Type => "Type",
            ColumnId::Group => "Group",
            ColumnId::NetworkTotal => "NetworkTotal",
            ColumnId::MeteredNetwork => "MeteredNetwork",
            ColumnId::TileUpdates => "TileUpdates",
            ColumnId::Downloads => "Downloads",
            ColumnId::Uploads => "Uploads",
            ColumnId::Architecture => "Architecture",
            ColumnId::Notifications => "Notifications",
            ColumnId::Session => "Session",
            ColumnId::ClientName => "ClientName",
            ColumnId::CommandLine => "CommandLine",
        }
    }
    pub fn from_code(code: &str) -> Option<Self> {
        Some(match code {
            "Name" => ColumnId::Name,
            "Status" => ColumnId::Status,
            "Cpu" => ColumnId::Cpu,
            "Memory" => ColumnId::Memory,
            "Disk" => ColumnId::Disk,
            "Network" => ColumnId::Network,
            "Gpu" => ColumnId::Gpu,
            "Pid" => ColumnId::Pid,
            "User" => ColumnId::User,
            "Description" => ColumnId::Description,
            "Publisher" => ColumnId::Publisher,
            "CpuTime" => ColumnId::CpuTime,
            "Priority" => ColumnId::Priority,
            "Threads" => ColumnId::Threads,
            "Handles" => ColumnId::Handles,
            "Impact" => ColumnId::Impact,
            "Type" => ColumnId::Type,
            "Group" => ColumnId::Group,
            "NetworkTotal" => ColumnId::NetworkTotal,
            "MeteredNetwork" => ColumnId::MeteredNetwork,
            "TileUpdates" => ColumnId::TileUpdates,
            "Downloads" => ColumnId::Downloads,
            "Uploads" => ColumnId::Uploads,
            "Architecture" => ColumnId::Architecture,
            "Notifications" => ColumnId::Notifications,
            "Session" => ColumnId::Session,
            "ClientName" => ColumnId::ClientName,
            "CommandLine" => ColumnId::CommandLine,
            _ => return None,
        })
    }
    pub fn key(self) -> &'static str {
        match self {
            ColumnId::Name => "column_name",
            ColumnId::Status => "column_status",
            ColumnId::Cpu => "column_cpu",
            ColumnId::Memory => "column_memory",
            ColumnId::Disk => "column_disk",
            ColumnId::Network => "column_network",
            ColumnId::Gpu => "column_gpu",
            ColumnId::Pid => "pid",
            ColumnId::User => "user_name",
            ColumnId::Description => "description",
            ColumnId::Publisher => "publisher",
            ColumnId::CpuTime => "column_cpu_time",
            ColumnId::Priority => "column_priority",
            ColumnId::Threads => "threads",
            ColumnId::Handles => "handles",
            ColumnId::Impact => "startup_impact",
            ColumnId::Type => "startup_type",
            ColumnId::Group => "group",
            ColumnId::NetworkTotal => "network",
            ColumnId::MeteredNetwork => "metered_network",
            ColumnId::TileUpdates => "tile_updates",
            ColumnId::Downloads => "downloads",
            ColumnId::Uploads => "uploads",
            ColumnId::Architecture => "architecture",
            ColumnId::Notifications => "notifications",
            ColumnId::Session => "session",
            ColumnId::ClientName => "client_name",
            ColumnId::CommandLine => "command_line",
        }
    }
    pub fn label(self) -> &'static str {
        crate::i18n::tr(self.key())
    }
    pub fn default_width(self) -> i32 {
        match self {
            ColumnId::Name => 232,
            ColumnId::Status => 120,
            ColumnId::Cpu => 73,
            ColumnId::Memory => 73,
            ColumnId::Disk => 73,
            ColumnId::Network => 73,
            ColumnId::Gpu => 73,
            ColumnId::Pid => 70,
            ColumnId::User => 140,
            ColumnId::Description => 260,
            ColumnId::Publisher => 140,
            ColumnId::CpuTime => 100,
            ColumnId::Priority => 100,
            ColumnId::Threads => 70,
            ColumnId::Handles => 76,
            ColumnId::Impact => 118,
            ColumnId::Type => 110,
            ColumnId::Group => 110,
            ColumnId::NetworkTotal => 115,
            ColumnId::MeteredNetwork => 125,
            ColumnId::TileUpdates => 110,
            ColumnId::Downloads => 110,
            ColumnId::Uploads => 110,
            ColumnId::Architecture => 90,
            ColumnId::Notifications => 110,
            ColumnId::Session => 90,
            ColumnId::ClientName => 110,
            ColumnId::CommandLine => 260,
        }
    }
    pub fn is_numeric(self) -> bool {
        matches!(
            self,
            ColumnId::Cpu
                | ColumnId::Memory
                | ColumnId::Disk
                | ColumnId::Network
                | ColumnId::Gpu
                | ColumnId::Pid
                | ColumnId::CpuTime
                | ColumnId::Priority
                | ColumnId::Threads
                | ColumnId::Handles
                | ColumnId::NetworkTotal
                | ColumnId::MeteredNetwork
                | ColumnId::TileUpdates
                | ColumnId::Downloads
                | ColumnId::Uploads
                | ColumnId::Notifications
        )
    }
    pub fn heat(self) -> bool {
        matches!(
            self,
            ColumnId::Cpu | ColumnId::Memory | ColumnId::Disk | ColumnId::Network
        )
    }
    pub fn has_aggregate(self) -> bool {
        matches!(
            self,
            ColumnId::Cpu | ColumnId::Memory | ColumnId::Disk | ColumnId::Network
        )
    }
}

#[derive(Clone, Debug)]
pub struct ColumnSpec {
    pub id: ColumnId,
    pub width: i32,
    pub visible: bool,
    pub title: Option<&'static str>,
}

impl ColumnSpec {
    pub fn new(id: ColumnId, visible: bool) -> Self {
        Self {
            id,
            width: id.default_width(),
            visible,
            title: None,
        }
    }
    pub fn with_width(id: ColumnId, width: i32, visible: bool) -> Self {
        Self {
            id,
            width,
            visible,
            title: None,
        }
    }
    pub fn with_title(mut self, title: &'static str) -> Self {
        self.title = Some(title);
        self
    }
    pub fn label(&self) -> &'static str {
        self.title.unwrap_or_else(|| self.id.label())
    }
}

#[derive(Clone, Debug)]
pub struct AppUsage {
    pub cpu_seconds: f64,
    pub bytes_rx: u64,
    pub bytes_tx: u64,
    pub metered: u64,
    pub tile_updates: u32,
}

impl Default for AppUsage {
    fn default() -> Self {
        Self {
            cpu_seconds: 0.0,
            bytes_rx: 0,
            bytes_tx: 0,
            metered: 0,
            tile_updates: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct UsageStore {
    #[serde(default)]
    pub apps: std::collections::BTreeMap<String, UsageEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct UsageEntry {
    pub cpu_seconds: f64,
    pub bytes_rx: u64,
    pub bytes_tx: u64,
    pub metered: u64,
    pub tile_updates: u32,
}

impl UsageStore {
    pub fn path() -> std::path::PathBuf {
        let base = std::env::var("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| {
                std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                    .join(".local")
                    .join("share")
            });
        base.join("win11-task-manager").join("app-history.json")
    }
    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        if let Some(parent) = Self::path().parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = gtk::glib::file_set_contents(Self::path(), text.as_bytes());
        }
    }
}

#[derive(Clone, Debug)]
pub struct StartupItem {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub enabled: bool,
    pub impact: u8, // 0 not measured, 1 low, 2 medium, 3 high
    pub kind: String,
    pub source: StartupSource,
    pub command: String,
    pub description: String,
}

#[derive(Clone, Debug)]
pub enum StartupSource {
    Desktop {
        user_file: std::path::PathBuf,
        system_file: std::path::PathBuf,
    },
    SystemdUser(String),
    SystemdSystem(String),
}

#[derive(Clone, Debug)]
pub struct ServiceItem {
    pub active: bool,
    pub name: String,
    pub description: String,
    pub status: String,
    pub group: String,
    pub pid: u32,
    pub start_type: String,
}

#[derive(Clone, Debug)]
pub struct UserItem {
    pub uid: u32,
    pub name: String,
    pub cpu: f64,
    pub mem: u64,
    pub disk: f64,
    pub net: f64,
    pub processes: Vec<usize>,
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["Б", "КБ", "МБ", "ГБ", "ТБ"];
    const EN: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let units = if crate::i18n::lang() == crate::i18n::Lang::Ru {
        UNITS
    } else {
        EN
    };
    let mut value = bytes as f64;
    let mut idx = 0;
    while value >= 1024.0 && idx < units.len() - 1 {
        value /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} {}", units[0])
    } else if value >= 100.0 {
        format!("{value:.0} {}", units[idx])
    } else if value >= 10.0 {
        format!("{value:.1} {}", units[idx])
    } else {
        format!("{value:.2} {}", units[idx])
    }
}

pub fn format_bytes_short(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["КБ", "МБ", "ГБ", "ТБ", "ПБ"];
    const EN: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    let units = if crate::i18n::lang() == crate::i18n::Lang::Ru {
        UNITS
    } else {
        EN
    };
    let mut value = bytes as f64 / 1024.0;
    let mut idx = 0;
    while value >= 1024.0 && idx < units.len() - 1 {
        value /= 1024.0;
        idx += 1;
    }
    if value >= 10.0 {
        format!("{value:.1} {}", units[idx])
    } else {
        format!("{value:.2} {}", units[idx])
    }
}

pub fn format_bps(bps: f64) -> String {
    if bps < 0.5 {
        return "0".into();
    }
    let ru = crate::i18n::lang() == crate::i18n::Lang::Ru;
    let (k, m, g) = if ru {
        ("КБ/с", "МБ/с", "ГБ/с")
    } else {
        ("KB/s", "MB/s", "GB/s")
    };
    let kb = bps / 1024.0;
    if kb >= 1024.0 * 1024.0 {
        format!("{:.2} {}", kb / (1024.0 * 1024.0), g)
    } else if kb >= 1024.0 {
        format!("{:.2} {}", kb / 1024.0, m)
    } else if kb >= 10.0 {
        format!("{:.0} {}", kb, k)
    } else {
        format!("{:.1} {}", kb, k)
    }
}

/// Memory column format used by the Processes/Users/Details pages ("0 MB", "42.5 MB", "2.6 GB").
pub fn format_memory(bytes: u64) -> String {
    let ru = crate::i18n::lang() == crate::i18n::Lang::Ru;
    let units = if ru {
        ["МБ", "ГБ", "ТБ"]
    } else {
        ["MB", "GB", "TB"]
    };
    if bytes == 0 {
        return format!("0 {}", units[0]);
    }
    let mut value = bytes as f64 / (1024.0 * 1024.0);
    let mut idx = 0;
    while value >= 1024.0 && idx < 2 {
        value /= 1024.0;
        idx += 1;
    }
    format!("{value:.1} {}", units[idx])
}

/// Disk throughput column ("0 MB/s", "48.1 MB/s").
pub fn format_disk_rate(bytes_per_sec: f64) -> String {
    let ru = crate::i18n::lang() == crate::i18n::Lang::Ru;
    let mb = if ru { "МБ/с" } else { "MB/s" };
    let mbps = bytes_per_sec / (1024.0 * 1024.0);
    if mbps < 0.05 {
        format!("0 {mb}")
    } else if mbps >= 100.0 {
        format!("{mbps:.0} {mb}")
    } else {
        format!("{mbps:.1} {mb}")
    }
}

/// Network throughput column in megabits per second ("0 Mbps", "0.1 Mbps").
pub fn format_net_rate(bytes_per_sec: f64) -> String {
    let mbps = bytes_per_sec * 8.0 / 1_000_000.0;
    if mbps < 0.05 {
        "0 Mbps".into()
    } else if mbps >= 100.0 {
        format!("{mbps:.0} Mbps")
    } else {
        format!("{mbps:.1} Mbps")
    }
}

pub fn format_pct(pct: f64) -> String {
    if !pct.is_finite() {
        return crate::i18n::tr("n_a").into();
    }
    if pct < 0.05 {
        "0%".into()
    } else if pct < 10.0 {
        format!("{pct:.1}%")
    } else {
        format!("{pct:.0}%")
    }
}

pub fn format_duration(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    let s = secs % 60;
    if days > 0 {
        format!("{days}:{hours:02}:{mins:02}:{s:02}")
    } else {
        format!("{hours:02}:{mins:02}:{s:02}")
    }
}

pub fn format_cpu_time(secs: f64) -> String {
    let total = secs.max(0.0) as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

impl SystemMetrics {
    pub fn network_percent(&self) -> f64 {
        self.nets
            .iter()
            .filter(|n| n.link_mbps > 0)
            .map(|n| (n.rx_bps.max(n.tx_bps) * 8.0 / (n.link_mbps as f64 * 1e6) * 100.0).min(100.0))
            .reduce(f64::max)
            .unwrap_or(f64::NAN)
    }
}
