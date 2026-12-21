#[cfg(feature = "desktop")]
mod services;

pub use mosaic_ipc::{
    ApiError, Command, DialogInfo, DockInfo, OutputInfo, Reply, Shared, ShellApi, cli, ui_bus,
};
#[cfg(feature = "desktop")]
pub use services::Services;
