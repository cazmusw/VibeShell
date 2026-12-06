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
        dim: 32,
        high_quality: true,
        pause_for_fullscreen_elsewhere: false,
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
    assert_eq!(value.dim, 0);
    assert!(!value.high_quality);
    assert!(value.pause_for_fullscreen_elsewhere);
}

#[test]
fn decodes_gif_frames_with_their_delays() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("preview.gif");
    // Two 1×1 frames using the red and blue entries of the global palette.
    let gif = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\x00\x00\x00\x00\xff\
        \x21\xf9\x04\x00\x0a\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\
        \x21\xf9\x04\x00\x14\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x4c\x01\x00\x3b";
    std::fs::write(&file, gif).unwrap();
    let frames = decode(&file).unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].rgba, [255, 0, 0, 255]);
    assert_eq!(frames[1].rgba, [0, 0, 255, 255]);
    assert_eq!(frames[0].milliseconds, 100);
    assert_eq!(frames[1].milliseconds, 200);

    let mut oversized = gif.to_vec();
    oversized[32..36].copy_from_slice(&[0xff; 4]);
    std::fs::write(&file, oversized).unwrap();
    assert!(decode(&file).is_err());
}
