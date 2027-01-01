//! Shared GTK file operations used by Mosaic Files and the desktop shell.

#[cfg(feature = "file-ui")]
use mosaic_platform::diagnostics;

#[cfg(feature = "file-ui")]
pub mod archive_integration;
#[cfg(feature = "file-ui")]
pub mod file_actions;
#[cfg(feature = "file-ui")]
pub mod file_clipboard;
#[cfg(feature = "file-ui")]
pub mod file_drag;
#[cfg(feature = "file-ui")]
pub mod file_properties;
#[cfg(feature = "file-ui")]
pub mod file_templates;
#[cfg(feature = "transfer-engine")]
pub mod file_transfer;
#[cfg(feature = "file-ui")]
pub mod files_locale;
#[cfg(feature = "file-ui")]
pub mod trash;
#[cfg(feature = "file-ui")]
pub mod windows_launch;
