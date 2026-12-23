use mosaic_core::desktop::Window;
use mosaic_core::settings::Settings;
use std::{
    sync::{Arc, Mutex, mpsc},
    time::Instant,
};

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.mosaic.Error1")]
pub enum ApiError {
    #[zbus(error)]
    ZBus(zbus::Error),
    InvalidArgument(String),
    Conflict(String),
    PermissionDenied(String),
    NoSavedProfile(String),
    SecretsUnavailable(String),
    Timeout(String),
    Cancelled(String),
    Failed(String),
}
pub type Reply<T> = mpsc::SyncSender<Result<T, ApiError>>;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, zbus::zvariant::Type)]
pub struct DockInfo {
    pub visible: bool,
    pub auto_hide: bool,
    pub icon_size: u32,
    pub reduced_motion: bool,
    pub magnification: bool,
    pub animation_active: bool,
    pub frames: u64,
    pub layout_revision: u64,
    pub width: i32,
    pub height: i32,
    pub exclusive_zone: i32,
    pub max_scale: f64,
    pub trigger_mapped: bool,
    pub trigger_width: i32,
    pub trigger_height: i32,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, zbus::zvariant::Type)]
pub struct OutputInfo {
    pub connector: String,
    pub manufacturer: String,
    pub model: String,
    pub description: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f64,
    pub panel_mapped: bool,
    pub panel_width: i32,
    pub panel_height: i32,
    pub dock_selected: bool,
    pub dock_mapped: bool,
}
#[derive(Default, Debug, serde::Serialize, serde::Deserialize, zbus::zvariant::Type)]
pub struct DialogInfo {
    pub kind: String,
    pub connector: String,
    pub mapped: bool,
}
#[derive(Debug)]
pub enum Command {
    TrashStatus(Reply<String>),
    TrayState(Reply<String>),
    Outputs(Reply<Vec<OutputInfo>>),
    Launcher(String),
    ControlCenter(String),
    Wifi(String),
    Bluetooth(String),
    Brightness(String),
    Temperatures(String),
    Power(String),
    Notifications(String),
    Settings(String),
    WallpaperRuntime(Reply<String>),
    WallpaperAccent(Reply<String>),
    PreviewWallpaper(String, String, Reply<()>),
    DialogInfo(Reply<DialogInfo>),
    CloseDialog,
    Dock(String, Reply<()>),
    Quit,
    Launch(String),
    Pin(String, bool),
    Window(u64, u32, String),
    ReadConfig(Reply<Settings>),
    ReplaceConfig(u64, String, Instant, Reply<Settings>),
    ResetConfig(u64, String, Instant, Reply<Settings>),
    RecoverConfig(Instant, Reply<Settings>),
    ValidatePatch(String, Reply<String>),
    ApplyPatch(u64, String, Instant, Reply<Settings>),
    Reorder(u64, String, String, Instant, Reply<Settings>),
    Reload(Reply<Settings>),
    DockInfo(String, Reply<DockInfo>),
    DockCards(String, Reply<Vec<u32>>),
}
pub type Shared = Arc<Mutex<Vec<Window>>>;
