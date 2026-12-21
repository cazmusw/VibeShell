pub use mosaic_core::dock_preview::*;

#[cfg(feature = "desktop")]
pub(crate) fn capture(identifier: &str) -> Option<Vec<u8>> {
    capture_source("-T", identifier)
}

#[cfg(feature = "desktop")]
pub(crate) fn capture_source(option: &str, identifier: &str) -> Option<Vec<u8>> {
    use std::{process::Command, time::Duration};

    let mut command = Command::new(option_env!("MOSAIC_GRIM").unwrap_or("grim"));
    command.args([
        "-t", "png", "-l", "1", "-s", "0.25", option, identifier, "-",
    ]);
    crate::process::capture_bytes(&mut command, Duration::from_millis(900), 2 * 1024 * 1024).ok()
}

#[cfg(feature = "desktop")]
pub(crate) fn texture(bytes: Vec<u8>) -> Option<gtk::gdk::Texture> {
    use gtk::{gdk, prelude::Cast};

    let pixbuf = crate::dock_icons::decode_png(bytes, 384, 2048, 2 * 1024 * 1024, true).ok()?;
    let format = if pixbuf.has_alpha() {
        gdk::MemoryFormat::R8g8b8a8
    } else {
        gdk::MemoryFormat::R8g8b8
    };
    Some(
        gdk::MemoryTexture::new(
            pixbuf.width(),
            pixbuf.height(),
            format,
            &pixbuf.read_pixel_bytes(),
            pixbuf.rowstride() as usize,
        )
        .upcast(),
    )
}
