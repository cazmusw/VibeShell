pub use mosaic_core::desktop::*;

#[cfg(feature = "desktop")]
pub async fn resolve_desktop_drop(
    path: &std::path::Path,
    catalog: &[(String, std::path::PathBuf)],
) -> Option<String> {
    use gtk::{gio, glib, prelude::*};

    async fn file_id(path: &std::path::Path) -> Option<glib::GString> {
        let info = gio::File::for_path(path)
            .query_info_future(
                "standard::type,id::file",
                gio::FileQueryInfoFlags::NONE,
                glib::Priority::DEFAULT,
            )
            .await
            .ok()?;
        if info.file_type() != gio::FileType::Regular {
            return None;
        }
        info.attribute_string("id::file")
    }

    if !path.is_absolute() || path.extension()? != "desktop" {
        return None;
    }
    let identity = file_id(path).await?;
    if let Some((id, _)) = catalog.iter().find(|(_, file)| file == path) {
        return Some(id.clone());
    }
    let mut found = None;
    for (id, file) in catalog {
        if file.file_name() == path.file_name()
            && file_id(file).await.as_ref() == Some(&identity)
            && found.replace(id.as_str()).is_some()
        {
            return None;
        }
    }
    found.map(str::to_owned)
}
