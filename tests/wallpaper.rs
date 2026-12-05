#![cfg(feature = "desktop")]

use mosaic_shell_tools::wallpaper::{Fit, Preference, Settings, decode};
use std::io::Cursor;

#[test]
fn stores_each_connector_independently() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("wallpapers.toml");
    let mut settings = Settings::default();
    let preference = Preference {
        image: Some("/wallpapers/night.png".into()),
        fit: Fit::Contain,
        fps: 12,
        ..Preference::default()
    };
    settings.outputs.insert("DP-1".into(), preference.clone());
    settings.save(&file).unwrap();
    let restored = Settings::load(&file).unwrap();
    assert_eq!(restored.outputs.get("DP-1"), Some(&preference));
    assert!(!restored.outputs.contains_key("HDMI-A-1"));
}

#[test]
fn decodes_a_local_still_image_and_rejects_non_images() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("still.png");
    let pixels = image::RgbaImage::from_pixel(16, 8, image::Rgba([1, 2, 3, 255]));
    let mut encoded = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(pixels)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(&file, encoded.into_inner()).unwrap();
    let decoded = decode(&file).unwrap();
    assert_eq!(decoded.len(), 1);
    let first = &decoded[0];
    assert_eq!((first.width, first.height), (16, 8));
    assert_eq!(&first.rgba[..4], &[1, 2, 3, 255]);
    std::fs::write(&file, b"not an image").unwrap();
    assert!(decode(&file).is_err());
}

#[test]
fn restores_a_video_source_and_its_loop_setting() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("wallpapers.toml");
    std::fs::write(
        &file,
        "[outputs.DP-1]\nvideo='/wallpapers/night.mp4'\nloop_video=false\n",
    )
    .unwrap();
    let restored = Settings::load(&file).unwrap();
    let value = &restored.outputs["DP-1"];
    assert_eq!(
        value.video.as_deref(),
        Some(std::path::Path::new("/wallpapers/night.mp4"))
    );
    assert!(!value.loop_video);
    assert!(value.image.is_none());
}
