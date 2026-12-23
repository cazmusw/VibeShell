use super::*;

fn file_image(path: &std::path::Path, size: i32, native_raster: bool) -> Option<gtk::Widget> {
    let size = if native_raster {
        let (format, width, height) = gtk::gdk_pixbuf::Pixbuf::file_info(path)?;
        if format.name().as_deref() == Some("svg") {
            size
        } else {
            size.min(width.max(height))
        }
    } else {
        size
    };
    gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(path, size, size, true)
        .ok()
        .map(pixbuf_image)
}

pub(super) fn pixbuf_image(pixels: gtk::gdk_pixbuf::Pixbuf) -> gtk::Widget {
    let format = if pixels.has_alpha() {
        gdk::MemoryFormat::R8g8b8a8
    } else {
        gdk::MemoryFormat::R8g8b8
    };
    let texture = gdk::MemoryTexture::new(
        pixels.width(),
        pixels.height(),
        format,
        &pixels.read_pixel_bytes(),
        pixels.rowstride() as usize,
    );
    gtk::Picture::for_paintable(&texture).upcast()
}

pub(super) fn image(
    info: Option<&gio::AppInfo>,
    id: &str,
    name: &str,
    size: i32,
    dock: bool,
) -> gtk::Widget {
    let icon = info.and_then(|a| a.icon());
    if let Some(file) = icon.and_downcast_ref::<gio::FileIcon>()
        && let Some(path) = file.file().path()
        && let Some(image) = file_image(&path, if dock { 160 } else { size }, dock)
    {
        return image;
    }
    let display_theme =
        gdk::Display::default().map(|display| gtk::IconTheme::for_display(&display));
    let app_id = id.strip_prefix("window:").unwrap_or(id);
    let app_id = app_id.strip_suffix(".desktop").unwrap_or(app_id);
    let base_name = app_id.rsplit('.').next().unwrap_or(app_id);
    let lower_name = base_name.to_lowercase();
    let mut names = icon
        .and_downcast_ref::<gio::ThemedIcon>()
        .map(gio::ThemedIcon::names)
        .unwrap_or_default();
    names.extend([app_id.into(), base_name.into(), lower_name.into()]);
    for name in names
        .iter()
        .filter(|name| !name.is_empty() && !name.contains(['/', '\\', ':']))
    {
        if let Some(theme) = display_theme.as_ref().filter(|theme| theme.has_icon(name)) {
            if dock && !name.ends_with("-symbolic") {
                let icon = theme.lookup_icon(
                    name,
                    &[],
                    size,
                    1,
                    gtk::TextDirection::None,
                    gtk::IconLookupFlags::empty(),
                );
                if let Some(path) = icon.file().and_then(|file| file.path())
                    && !path.to_string_lossy().ends_with(".symbolic.png")
                    && path
                        .extension()
                        .and_then(std::ffi::OsStr::to_str)
                        .is_some_and(|extension| {
                            matches!(extension, "png" | "xpm" | "jpg" | "jpeg" | "webp")
                        })
                    && let Some(image) = file_image(&path, 160, true)
                {
                    return image;
                }
            }
            let image = gtk::Image::from_icon_name(name);
            image.set_pixel_size(size);
            return image.upcast();
        }
        // Some launchers install freestanding icons under XDG pixmaps.
        for dir in std::iter::once(glib::user_data_dir()).chain(glib::system_data_dirs()) {
            for extension in ["png", "svg", "xpm"] {
                let path = dir.join("pixmaps").join(format!("{name}.{extension}"));
                if path.is_file()
                    && let Some(image) = file_image(&path, if dock { 160 } else { size }, dock)
                {
                    return image;
                }
            }
        }
    }
    let text: String = name
        .rsplit('.')
        .next()
        .filter(|name| *name != "desktop")
        .unwrap_or(base_name)
        .chars()
        .find(|character| character.is_alphanumeric())
        .unwrap_or('?')
        .to_uppercase()
        .collect();
    let tile = label(&text);
    tile.add_css_class("fallback-icon");
    tile.set_size_request(size, size);
    tile.upcast()
}
