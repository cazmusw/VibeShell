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

const MAX_FILE: u64 = 32 * 1024 * 1024;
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
    pub dim: u8,
    pub high_quality: bool,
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
            dim: 0,
            high_quality: false,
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
        toml::from_str(&contents).map_err(io::Error::other)
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if path.is_symlink() {
            return Err(io::Error::other(
                "Wallpaper configuration is managed externally",
            ));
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
    pub width: u32,
    pub height: u32,
    pub milliseconds: u32,
    pub rgba: Vec<u8>,
}

pub fn decode(path: &Path) -> io::Result<Vec<Frame>> {
    decode_image(path, false)
}

fn decode_preview(path: &Path) -> io::Result<Frame> {
    decode_image(path, true)?
        .pop()
        .ok_or_else(|| io::Error::other("Image contains no frames"))
}

fn decode_image(path: &Path, preview: bool) -> io::Result<Vec<Frame>> {
    if !path.is_absolute() || !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("Choose a local image file"));
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(io::Error::other("Image exceeds 32 MiB"));
    }
    let format = image::guess_format(&bytes).map_err(io::Error::other)?;
    let dimensions = |w: u32, h: u32| {
        if w == 0 || h == 0 || w > 4096 || h > 4096 || u64::from(w) * u64::from(h) > 8_388_608 {
            return Err(io::Error::other("Unsupported image dimensions"));
        }
        Ok(())
    };
    match format {
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(Cursor::new(&bytes)).map_err(io::Error::other)?;
            let (w, h) = decoder.dimensions();
            dimensions(w, h)?;
            check_animation_dimensions(w, h)?;
            let mut limits = Limits::default();
            limits.max_alloc = Some(ANIMATION_BYTES as u64);
            decoder.set_limits(limits).map_err(io::Error::other)?;
            return animated(decoder.into_frames(), preview);
        }
        ImageFormat::Png => {
            let decoder = PngDecoder::new(Cursor::new(&bytes)).map_err(io::Error::other)?;
            let (w, h) = decoder.dimensions();
            dimensions(w, h)?;
            if decoder.is_apng().map_err(io::Error::other)? {
                check_animation_dimensions(w, h)?;
                return animated(
                    decoder.apng().map_err(io::Error::other)?.into_frames(),
                    preview,
                );
            }
        }
        ImageFormat::WebP => {
            let decoder = WebPDecoder::new(Cursor::new(&bytes)).map_err(io::Error::other)?;
            let (w, h) = decoder.dimensions();
            dimensions(w, h)?;
            if decoder.has_animation() {
                check_animation_dimensions(w, h)?;
                return animated(decoder.into_frames(), preview);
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

fn check_animation_dimensions(width: u32, height: u32) -> io::Result<()> {
    if u64::from(width) * u64::from(height) > 2_073_600 {
        return Err(io::Error::other("Animation exceeds 2 megapixels"));
    }
    Ok(())
}

fn animated(frames: Frames<'_>, preview: bool) -> io::Result<Vec<Frame>> {
    let mut result = Vec::new();
    let mut retained = 0;
    for next in frames {
        let next = next.map_err(io::Error::other)?;
        let (numerator, denominator) = next.delay().numer_denom_ms();
        let milliseconds = (numerator / denominator.max(1)).clamp(16, 60_000);
        let pixels = next.into_buffer();
        if preview {
            let pixels = DynamicImage::ImageRgba8(pixels).thumbnail(640, 360);
            return Ok(vec![frame(pixels.into_rgba8(), milliseconds)]);
        }
        let pixels = if pixels.width() > 960 || pixels.height() > 540 {
            DynamicImage::ImageRgba8(pixels)
                .resize(960, 540, FilterType::Triangle)
                .into_rgba8()
        } else {
            pixels
        };
        retained += pixels.as_raw().len();
        if result.len() >= MAX_FRAMES || retained > ANIMATION_BYTES {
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
        width: pixels.width(),
        height: pixels.height(),
        milliseconds,
        rgba: pixels.into_raw(),
    }
}

pub mod engine;
mod engine_ui;
mod preview;
pub(crate) mod ui;
mod video;
