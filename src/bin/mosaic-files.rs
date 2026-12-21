#[path = "mosaic_files/address.rs"]
mod address;
#[path = "mosaic_files/admin.rs"]
mod admin;
#[path = "mosaic_files/app.rs"]
mod app;
#[path = "mosaic_files/archive_io.rs"]
mod archive_io;
#[path = "mosaic_files/archives.rs"]
mod archives;
#[path = "mosaic_files/bookmarks.rs"]
mod bookmarks;
#[path = "mosaic_files/browser.rs"]
mod browser;
#[path = "mosaic_files/commands.rs"]
mod commands;
#[path = "mosaic_files/file_manager_bus.rs"]
mod file_manager_bus;
#[path = "mosaic_files/filesystem.rs"]
mod filesystem;
#[path = "mosaic_files/folder_sizes.rs"]
mod folder_sizes;
#[path = "mosaic_files/inspector.rs"]
mod inspector;
#[path = "mosaic_files/photos.rs"]
mod photos;
#[path = "mosaic_files/system_search.rs"]
mod system_search;
#[path = "mosaic_files/tab.rs"]
mod tab;

use browser::{Browser, PLACES_WIDTH, settings_button};
use mosaic_shell_tools::{
    diagnostics, file_properties as properties, file_templates as templates,
    file_transfer as transfer, files_locale as locale,
};

fn main() -> gtk::glib::ExitCode {
    app::run()
}
