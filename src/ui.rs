use crate::{
    desktop::{self, Application as Desktop, Window},
    ipc::{ApiError, Command, DialogInfo, Shared},
    settings::{self, DockEdge, PanelItem, Settings, SymbolicIconWeight, ThemeMode},
    temperatures::{self, Kind as SensorKind, Snapshot as Temperatures},
    toplevel::Tracker,
};
use crate::{
    dock::{self, Action, Dock},
    dock_model::Launches,
};
use gtk::{gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    future::{Future, poll_fn},
    path::PathBuf,
    rc::Rc,
    task::Poll,
    time::{Duration, Instant},
};

mod app_catalog;
mod appearance;
mod attention;
mod catalog;
mod commands;
mod config_bus;
mod configuration;
mod controls;
mod dialog_state;
mod dialogs;
mod dock_interaction;
mod dock_view;
pub mod gpu;
mod icon_assets;
mod launcher;
mod outputs;
mod preferences;
mod runtime;
mod state;

use app_catalog::{AppCatalog, AppEntry};
use dialog_state::{DialogKind, ShellDialog};
use dock_view::{CachedFrame, CardPreview, DockMenu, DockView, WindowCard, WindowCards};
use icon_assets::{image, pixbuf_image};
pub use runtime::run;

struct View {
    outputs: state::OutputViews,
    thermal: state::ThermalView,
    app: gtk::Application,
    publisher: config_bus::Publisher,
    appearance_css: gtk::CssProvider,
    appearance_style: RefCell<Option<(settings::Panel, settings::Dock, SymbolicIconWeight)>>,
    trash: Rc<crate::trash::Trash>,
    tray: Rc<crate::tray_ui::Tray>,
    notifications: Rc<crate::notifications::Notifications>,
    desktop_icons: Option<crate::desktop_icons::DesktopIcons>,
    wallpapers: Rc<crate::wallpaper::ui::Wallpapers>,
    status_text: RefCell<String>,

    apps: RefCell<AppCatalog>,
    windows: RefCell<Vec<Window>>,
    settings: RefCell<Settings>,
    path: PathBuf,
    tracker: Rc<RefCell<Tracker>>,
    preview_wakeup: async_channel::Sender<()>,
    preview_busy: Cell<bool>,
    preview_cache: RefCell<std::collections::VecDeque<CachedFrame>>,
    shared: Shared,
    pending: RefCell<Launches>,
    attention: RefCell<desktop::attention::Attention>,
    dialog: RefCell<Option<ShellDialog>>,
    dropping_file: Cell<bool>,
}
fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    base.join("mosaic-shell/config.toml")
}
async fn read_desktop_drop(drop: &gdk::Drop) -> Option<PathBuf> {
    let (stream, _) = drop
        .read_future(&[dock::FILE_DROP_MIME], glib::Priority::DEFAULT)
        .await
        .ok()?;
    let (bytes, size, error) = stream
        .read_all_future(
            vec![0; desktop::DESKTOP_DROP_LIMIT + 1],
            glib::Priority::DEFAULT,
        )
        .await
        .ok()?;
    if error.is_some() {
        return None;
    }
    let uri = desktop::dropped_desktop_uri(&bytes[..size])?;
    gio::File::for_uri(uri).path()
}
fn label(text: &str) -> gtk::Label {
    gtk::Label::new(Some(text))
}
