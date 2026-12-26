mod address;
mod admin;
mod app;
// Keep legacy interoperability fixtures without parsing archive data inside Files.
#[cfg(test)]
mod archive_io;
mod archives;
mod bookmarks;
mod browser;
mod chrome_icons;
mod commands;
mod explorer_icons;
mod file_manager_bus;
mod filesystem;
mod inspector;
mod live_labels;
mod photos;
mod system_search;
mod tab;
mod user_folders;
mod view_preferences;
mod virtual_pages;

use browser::{Browser, PLACES_WIDTH, settings_button};
use mosaic_files::{
    file_properties as properties, file_templates as templates, file_transfer as transfer,
    files_locale as locale,
};
use mosaic_platform::diagnostics;

fn main() -> gtk::glib::ExitCode {
    app::run()
}
