//! Desktop composition and the stable module paths shared by Mosaic executables.

pub use mosaic_core::{dock_model, outputs, share_sources, tray_model};
pub use mosaic_platform::{diagnostics, doctor, process, temperatures, wayland};

#[cfg(feature = "desktop")]
pub mod audio;
#[cfg(feature = "desktop")]
mod audio_ui;
#[cfg(feature = "desktop")]
pub mod bluetooth;
#[cfg(feature = "desktop")]
mod bluetooth_ui;
#[cfg(feature = "desktop")]
pub mod brightness;
#[cfg(feature = "desktop")]
mod brightness_ui;
pub mod desktop;
#[cfg(feature = "desktop")]
mod desktop_icons;
#[cfg(feature = "desktop")]
pub mod desktop_layout;
#[cfg(feature = "desktop")]
pub mod dock;
pub mod dock_icons;
pub mod dock_preview;
#[cfg(feature = "desktop")]
pub mod file_actions;
#[cfg(feature = "desktop")]
pub mod file_clipboard;
#[cfg(feature = "desktop")]
pub mod file_drag;
#[cfg(feature = "desktop")]
pub mod file_properties;
#[cfg(feature = "desktop")]
pub mod file_templates;
#[cfg(feature = "desktop")]
pub mod file_transfer;
#[cfg(feature = "desktop")]
pub mod files_locale;
#[cfg(feature = "control")]
pub mod ipc;
#[cfg(feature = "desktop")]
pub mod media;
#[cfg(feature = "desktop")]
mod media_ui;
#[cfg(feature = "desktop")]
pub mod network;
#[cfg(feature = "desktop")]
mod network_ui;
#[cfg(feature = "desktop")]
mod notifications;
pub mod power;
#[cfg(feature = "desktop")]
mod power_ui;
#[cfg(feature = "desktop")]
mod session_actions;
pub mod settings;
#[cfg(feature = "desktop")]
pub mod share_picker;
#[cfg(feature = "desktop")]
pub mod shell_style;
#[cfg(feature = "desktop")]
pub mod toplevel;
#[cfg(feature = "desktop")]
pub mod ui;
#[cfg(feature = "desktop")]
pub mod wallpaper;
#[cfg(feature = "desktop")]
pub mod windows_launch;
#[cfg(feature = "desktop")]
pub mod zoom_icon;

#[cfg(feature = "desktop")]
pub mod panel;

#[cfg(feature = "desktop")]
pub mod trash;

#[cfg(feature = "desktop")]
pub mod tray_backend;

#[cfg(feature = "desktop")]
pub mod tray_ui;

#[cfg(feature = "desktop")]
pub mod menu_model;

#[cfg(feature = "desktop")]
pub mod tray_menu;
