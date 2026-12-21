//! Shell IPC commands and D-Bus adapter, independently of GTK and system services.

mod client;
mod contract;
mod shell;

pub use client::cli;
pub use contract::{ApiError, Command, DialogInfo, DockInfo, OutputInfo, Reply, Shared};
pub use shell::{ShellApi, ui_bus};

pub const SHELL_BUS: &str = "org.mosaic.Shell1";
pub const SHELL_PATH: &str = "/org/mosaic/Shell1";
pub const SERVICES_BUS: &str = "org.mosaic.Services1";
pub const SERVICES_PATH: &str = "/org/mosaic/Services1";
pub const TRAY_BUS: &str = "org.mosaic.Tray1";
pub const TRAY_PATH: &str = "/org/mosaic/Tray1";
