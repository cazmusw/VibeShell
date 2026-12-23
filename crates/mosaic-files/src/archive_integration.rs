//! Explicit user choices. Never install a MIME default or overwrite mimeapps.list.
use gtk::{gio, prelude::*};
use std::cell::OnceCell;

thread_local! { static PREFS: OnceCell<Option<gio::Settings>>=const {OnceCell::new()};}
pub fn preferences() -> Option<gio::Settings> {
    PREFS.with(|cell| {
        cell.get_or_init(|| {
            const ID: &str = "org.mosaic.Archive.Integration";
            let parent = gio::SettingsSchemaSource::default();
            let own = option_env!("MOSAIC_ARCHIVE_SCHEMA_DIR").and_then(|path| {
                gio::SettingsSchemaSource::from_directory(path, parent.as_ref(), true).ok()
            });
            let schema = own.or(parent)?.lookup(ID, true)?;
            Some(gio::Settings::new_full(
                &schema,
                None::<&gio::SettingsBackend>,
                None,
            ))
        })
        .clone()
    })
}
pub fn file_actions() -> bool {
    preferences().is_none_or(|s| s.boolean("file-actions"))
}
pub fn prefer_mosaic() -> bool {
    preferences().is_some_and(|s| s.boolean("prefer-mosaic"))
}
