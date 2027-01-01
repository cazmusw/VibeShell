#![cfg(feature = "desktop")]
// This is an optical-size check rather than a widget source-text assertion.
// Actual box allocation/layout is independently tested on the graphical seat.
use gtk::{gio, glib};
#[test]
fn sidebar_rasters_are_not_small_glyphs_inside_empty_22px_canvases() {
    let bundle =
        glib::Bytes::from_static(include_bytes!("../src/explorer_icons/artwork.gresource"));
    let resource = gio::Resource::from_data(&bundle).unwrap();
    for stem in [
        "home",
        "folder",
        "gallery",
        "nav-downloads",
        "nav-documents",
        "nav-music",
        "nav-videos",
        "monitor",
        "drive",
        "trash",
    ] {
        for (scale, suffix) in [(1, ""), (2, "@2")] {
            let path =
                format!("/org/mosaic/Files/artwork/22x22{suffix}/places/mosaic-files-{stem}.png");
            let bytes = resource
                .lookup_data(&path, gio::ResourceLookupFlags::NONE)
                .unwrap();
            let rgba = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                .unwrap()
                .to_rgba8();
            assert_eq!(rgba.dimensions(), (22 * scale, 22 * scale));
            let (mut x0, mut y0, mut x1, mut y1) = (rgba.width(), rgba.height(), 0, 0);
            for (x, y, color) in rgba.enumerate_pixels() {
                if color[3] >= 128 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1)
                }
            }
            assert!(x1 > x0 && y1 > y0);
            let (w, h) = (x1 - x0, y1 - y0);
            assert!(
                w.max(h) >= 16 * scale && w.min(h) >= 11 * scale,
                "{stem}@{scale}: visible {w}×{h}"
            );
        }
    }
}
