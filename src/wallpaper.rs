#[cfg(feature = "desktop")]
mod accent;
use image::{
    AnimationDecoder, DynamicImage, Frames, ImageDecoder, ImageFormat, ImageReader, Limits,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
    imageops::FilterType,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, BufReader, Cursor, Read, Write},
    path::{Path, PathBuf},
};

const MAX_FILE: u64 = 96 * 1024 * 1024;
const MAX_CONFIG: u64 = 64 * 1024;
const MAX_FRAMES: usize = 240;
const ANIMATION_BYTES: usize = 24 * 1024 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    #[default]
    Cover,
    Contain,
    Fill,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DecoderOptions {
    /// Allow FFmpeg to select a decoder; the selected device is not reported by its raw pipe.
    pub allow_hardware: bool,
    /// Our GTK texture path is SDR. Do not silently flatten HDR when this is off.
    pub tone_map_hdr: bool,
    /// Keep a tagged Rec.2100 PQ texture; display output is negotiated by GTK/compositor.
    pub color_managed_pq: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preference {
    pub color: [u8; 3],
    pub image: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<PathBuf>,
    pub loop_video: bool,
    pub fit: Fit,
    pub fps: u32,
    pub match_monitor_rate: bool,
    pub dim: u8,
    pub high_quality: bool,
    /// Keep the source pixel grid; reject over-budget media instead of silently resampling.
    pub native_quality: bool,
    pub independent_video: bool,
    pub span_displays: bool,
    pub pause_on_battery: bool,
    pub pause_on_power_saver: bool,
    pub show_metrics: bool,
    pub spectrum_project: Option<PathBuf>,
    #[serde(skip)]
    pub live_viewport: Option<(u32, u32)>,
    #[serde(skip)]
    pub live_connector: Option<String>,
    pub playlist: Playlist,
    pub decoder: DecoderOptions,
    pub pause_for_fullscreen_elsewhere: bool,
}

impl Default for Preference {
    fn default() -> Self {
        Self {
            color: [30, 30, 46],
            image: None,
            video: None,
            loop_video: true,
            fit: Fit::Cover,
            fps: 15,
            match_monitor_rate: false,
            dim: 0,
            high_quality: false,
            native_quality: false,
            independent_video: false,
            span_displays: false,
            pause_on_battery: false,
            pause_on_power_saver: false,
            show_metrics: false,
            spectrum_project: None,
            live_viewport: None,
            live_connector: None,
            playlist: Playlist::default(),
            decoder: DecoderOptions::default(),
            pause_for_fullscreen_elsewhere: true,
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub outputs: BTreeMap<String, Preference>,
}

impl Settings {
    pub fn load(path: &Path) -> io::Result<Self> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let mut contents = String::new();
        file.take(MAX_CONFIG + 1).read_to_string(&mut contents)?;
        if contents.len() as u64 > MAX_CONFIG {
            return Err(io::Error::other(
                "Wallpaper configuration exceeds the size limit",
            ));
        }
        let parsed: Self = toml::from_str(&contents).map_err(io::Error::other)?;
        for p in parsed.outputs.values() {
            p.playlist.validate()?;
        }
        Ok(parsed)
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if path.is_symlink() {
            return Err(io::Error::other(
                "Wallpaper configuration is managed externally",
            ));
        }
        for p in self.outputs.values() {
            p.playlist.validate()?;
        }
        let text = toml::to_string(self).map_err(io::Error::other)?;
        if text.len() as u64 > MAX_CONFIG {
            return Err(io::Error::other(
                "Wallpaper configuration exceeds the size limit",
            ));
        }
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("Missing settings directory"))?;
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(text.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|error| error.error)?;
        Ok(())
    }
}

pub struct Frame {
    pub rec2100_pq: bool,
    pub width: u32,
    pub height: u32,
    pub milliseconds: u32,
    pub rgba: Vec<u8>,
}

pub fn decode(path: &Path) -> io::Result<Vec<Frame>> {
    decode_image(path, false, false)
}

fn decode_preview(path: &Path) -> io::Result<Frame> {
    decode_image(path, true, false)?
        .pop()
        .ok_or_else(|| io::Error::other("Image contains no frames"))
}

fn decode_image(path: &Path, preview: bool, native: bool) -> io::Result<Vec<Frame>> {
    if !path.is_absolute() || !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("Choose a local image file"));
    }
    if path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("avif"))
    {
        let q = if preview {
            render_policy::Quality::Preview
        } else {
            render_policy::Quality::Native
        };
        return video::Clip::prepare(path.to_path_buf(), 1, false, q).map(|(_, frame)| vec![frame]);
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(io::Error::other("Image exceeds 96 MiB"));
    }
    let format = image::guess_format(&bytes).map_err(io::Error::other)?;
    let dimensions = |w: u32, h: u32| {
        if render_policy::frame_dimensions(w, h, render_policy::Quality::Native).is_none() {
            return Err(io::Error::other(
                "Dimensions exceed the 8192 × 4320 pixel budget (maximum edge: 16384)",
            ));
        }
        Ok(())
    };
    match format {
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(Cursor::new(&bytes)).map_err(io::Error::other)?;
            let (w, h) = decoder.dimensions();
            dimensions(w, h)?;
            check_animation_dimensions(w, h, native)?;
            let mut limits = Limits::default();
            limits.max_alloc = Some(animation_budget(native) as u64);
            decoder.set_limits(limits).map_err(io::Error::other)?;
            return animated(decoder.into_frames(), preview, native);
        }
        ImageFormat::Png => {
            let decoder = PngDecoder::new(Cursor::new(&bytes)).map_err(io::Error::other)?;
            let (w, h) = decoder.dimensions();
            dimensions(w, h)?;
            if decoder.is_apng().map_err(io::Error::other)? {
                check_animation_dimensions(w, h, native)?;
                return animated(
                    decoder.apng().map_err(io::Error::other)?.into_frames(),
                    preview,
                    native,
                );
            }
        }
        ImageFormat::WebP => {
            let decoder = WebPDecoder::new(Cursor::new(&bytes)).map_err(io::Error::other)?;
            let (w, h) = decoder.dimensions();
            dimensions(w, h)?;
            if decoder.has_animation() {
                check_animation_dimensions(w, h, native)?;
                return animated(decoder.into_frames(), preview, native);
            }
        }
        ImageFormat::Jpeg => {}
        _ => {
            return Err(io::Error::other(
                "Supported images: GIF, JPEG, PNG, APNG and WebP",
            ));
        }
    }
    let reader = || ImageReader::with_format(BufReader::new(Cursor::new(&bytes)), format);
    let (w, h) = reader().into_dimensions().map_err(io::Error::other)?;
    dimensions(w, h)?;
    let pixels = reader().decode().map_err(io::Error::other)?;
    let pixels = if preview {
        pixels.thumbnail(640, 360)
    } else {
        pixels
    };
    Ok(vec![frame(pixels.into_rgba8(), 0)])
}

fn animation_budget(native: bool) -> usize {
    if native {
        96 * 1024 * 1024
    } else {
        ANIMATION_BYTES
    }
}
fn check_animation_dimensions(width: u32, height: u32, native: bool) -> io::Result<()> {
    let pixel_budget = if native { 8_847_360 } else { 2_073_600 };
    if u64::from(width) * u64::from(height) > pixel_budget {
        return Err(io::Error::other(
            "Animation exceeds the selected profile’s pixel budget",
        ));
    }
    Ok(())
}

fn animated(frames: Frames<'_>, preview: bool, native: bool) -> io::Result<Vec<Frame>> {
    let mut result = Vec::new();
    let mut retained = 0;
    for next in frames {
        let next = next.map_err(io::Error::other)?;
        let (numerator, denominator) = next.delay().numer_denom_ms();
        let milliseconds = (numerator / denominator.max(1)).clamp(1, 60_000);
        let pixels = next.into_buffer();
        if preview {
            let pixels = DynamicImage::ImageRgba8(pixels).thumbnail(640, 360);
            return Ok(vec![frame(pixels.into_rgba8(), milliseconds)]);
        }
        let pixels = if !native && (pixels.width() > 960 || pixels.height() > 540) {
            DynamicImage::ImageRgba8(pixels)
                .resize(960, 540, FilterType::Triangle)
                .into_rgba8()
        } else {
            pixels
        };
        retained += pixels.as_raw().len();
        if result.len() >= MAX_FRAMES || retained > animation_budget(native) {
            return Err(io::Error::other(
                "Animation exceeds the frame or memory limit",
            ));
        }
        result.push(frame(pixels, milliseconds));
    }
    if result.is_empty() {
        return Err(io::Error::other("Animation contains no frames"));
    }
    Ok(result)
}

fn frame(pixels: image::RgbaImage, milliseconds: u32) -> Frame {
    Frame {
        rec2100_pq: false,
        width: pixels.width(),
        height: pixels.height(),
        milliseconds,
        rgba: pixels.into_raw(),
    }
}

pub(crate) mod live;
mod metrics;
mod playlist;
pub use playlist::Playlist;
mod render_policy;
pub(super) fn tr<'a>(ru: &'a str, en: &'a str) -> &'a str {
    if let Some(english) = mosaic_design::language_override() {
        return if english { en } else { ru };
    }
    let english = gtk::glib::language_names()
        .first()
        .is_some_and(|locale| locale.starts_with("en"));
    if english { en } else { ru }
}
pub mod engine;
mod engine_ui;
mod preview;
pub(crate) mod ui;
pub use ui::settings_editor::{preview_in_settings, settings_page};

fn config_path() -> PathBuf {
    gtk::glib::user_config_dir().join("mosaic-shell/wallpapers.toml")
}
mod video;
