//! Archive operations stay independent of GTK and of file-manager processes.
pub mod backend;
#[cfg(feature = "desktop")]
pub mod dialogs;
pub mod profiles;
pub mod scheduler;
pub mod security;
#[cfg(feature = "desktop")]
pub mod tools_ui;
pub mod workflows;
