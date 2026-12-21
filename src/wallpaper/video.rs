mod playback;

pub(super) use playback::{Players, VideoOutput};

use super::Frame;
use crate::{diagnostics, process};
use gtk::{gdk, gio, glib, prelude::*};
use serde::Deserialize;
use std::{
    cell::{Cell, RefCell},
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    rc::{Rc, Weak},
    time::Duration,
};

const INPUT_OPTIONS: &[&str] = &[
    "-protocol_whitelist",
    "file,pipe",
    "-format_whitelist",
    "mov,matroska,webm",
    "-probesize",
    "8388608",
    "-analyzeduration",
    "3000000",
];
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
// Position units are microseconds multiplied by FPS. Each complete frame
// advances by this much, without rounding away fractional frame durations.
const FRAME_TICKS: u64 = 1_000_000;
const FFMPEG: &str = match option_env!("MOSAIC_FFMPEG") {
    Some(program) => program,
    None => "ffmpeg",
};
const FFPROBE: &str = match option_env!("MOSAIC_FFPROBE") {
    Some(program) => program,
    None => "ffprobe",
};

#[derive(Deserialize)]
struct Probe {
    streams: Vec<Stream>,
    format: Option<Format>,
}

#[derive(Deserialize)]
struct Stream {
    width: u32,
    height: u32,
    duration: Option<String>,
    #[serde(default)]
    side_data_list: Vec<SideData>,
}

#[derive(Deserialize)]
struct Format {
    duration: Option<String>,
}

#[derive(Deserialize)]
struct SideData {
    rotation: Option<i32>,
}

pub(super) fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "mp4" | "m4v" | "mov" | "webm" | "mkv"
            )
        })
}

#[derive(PartialEq, Eq)]
pub(super) struct Clip {
    path: PathBuf,
    identity: FileIdentity,
    width: u32,
    height: u32,
    fps: u32,
    looped: bool,
    loop_ticks: Option<u64>,
    quality: Quality,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Quality {
    Preview,
    Standard,
    High,
}

impl Quality {
    fn dimensions(self, width: u32, height: u32) -> (u32, u32) {
        let (max_width, max_height) = match self {
            Self::Preview => (640., 360.),
            Self::Standard => (960., 540.),
            Self::High => (1920., 1080.),
        };
        let scale = (max_width / f64::from(width))
            .min(max_height / f64::from(height))
            .min(1.);
        (
            (f64::from(width) * scale).round().max(1.) as u32,
            (f64::from(height) * scale).round().max(1.) as u32,
        )
    }

    fn scale_filter(self) -> &'static str {
        match self {
            Self::High => "lanczos",
            Self::Preview | Self::Standard => "fast_bilinear",
        }
    }
}

#[derive(PartialEq, Eq)]
struct FileIdentity {
    device: u64,
    inode: u64,
    changed: (i64, i64),
}

impl Clip {
    pub(super) fn prepare(
        path: PathBuf,
        fps: u32,
        looped: bool,
        quality: Quality,
    ) -> io::Result<(Self, Frame)> {
        let metadata = fs::metadata(&path)?;
        if !path.is_absolute() || !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
            return Err(io::Error::other("Choose a local video file up to 2 GiB"));
        }
        let output = process::capture_command(
            Command::new(FFPROBE)
                .args(["-v", "error"])
                .args(INPUT_OPTIONS)
                .args([
                    "-select_streams",
                    "V:0",
                    "-show_entries",
                    "stream=width,height,duration:stream_side_data=rotation:format=duration",
                    "-of",
                    "json",
                ])
                .arg(&path),
            Duration::from_secs(3),
        )?;
        let description: Probe = serde_json::from_str(&output).map_err(io::Error::other)?;
        let stream = description
            .streams
            .first()
            .ok_or_else(|| io::Error::other("No video track"))?;
        let (mut width, mut height) = (stream.width, stream.height);
        if width == 0
            || height == 0
            || width > 4096
            || height > 4096
            || u64::from(width) * u64::from(height) > 8_388_608
        {
            return Err(io::Error::other("Unsupported video dimensions"));
        }
        if stream
            .side_data_list
            .iter()
            .filter_map(|data| data.rotation)
            .any(|rotation| rotation.rem_euclid(180) == 90)
        {
            std::mem::swap(&mut width, &mut height);
        }
        let (width, height) = quality.dimensions(width, height);
        let fps = fps.clamp(1, 24);
        let loop_ticks = [
            stream.duration.as_deref(),
            description
                .format
                .as_ref()
                .and_then(|format| format.duration.as_deref()),
        ]
        .into_iter()
        .flatten()
        .filter_map(|duration| duration.parse::<f64>().ok())
        .find(|duration| duration.is_finite() && *duration > 0.)
        .map(|duration| {
            (duration * f64::from(fps) * FRAME_TICKS as f64)
                .round()
                .max(1.) as u64
        });
        let clip = Self {
            path,
            identity: FileIdentity {
                device: metadata.dev(),
                inode: metadata.ino(),
                changed: (metadata.ctime(), metadata.ctime_nsec()),
            },
            width,
            height,
            fps,
            looped,
            loop_ticks,
            quality,
        };
        let rgba = process::capture_bytes(
            Command::new(FFMPEG).args(clip.arguments(false, 0)),
            Duration::from_secs(4),
            clip.frame_size(),
        )?;
        if rgba.len() != clip.frame_size() {
            return Err(io::Error::other("Video produced no complete frame"));
        }
        Ok((
            clip,
            Frame {
                width,
                height,
                rgba,
                milliseconds: 0,
            },
        ))
    }

    fn frame_size(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }

    fn next_frame(&self, position: u64) -> u64 {
        let next = position.saturating_add(FRAME_TICKS);
        if self.looped {
            self.loop_ticks.map_or(0, |length| next % length)
        } else {
            next
        }
    }

    fn arguments(&self, playback: bool, position: u64) -> Vec<OsString> {
        let mut args: Vec<OsString> = [
            "-nostdin",
            "-v",
            "error",
            "-filter_threads",
            "1",
            "-threads",
            "1",
        ]
        .into_iter()
        .chain(INPUT_OPTIONS.iter().copied())
        .map(Into::into)
        .collect();
        if playback {
            args.push("-re".into());
            if position > 0 {
                let micros = position / u64::from(self.fps);
                args.extend(["-ss".into(), format!("{micros}us").into()]);
            } else if self.looped {
                args.extend(["-stream_loop".into(), "-1".into()]);
            }
        }
        args.extend(["-i".into(), self.path.as_os_str().to_owned()]);
        args.extend(["-map", "0:V:0", "-an", "-sn", "-dn", "-vf"].map(Into::into));
        let scale = format!(
            "scale={}:{}:flags={},setsar=1",
            self.width,
            self.height,
            self.quality.scale_filter()
        );
        args.push(
            if playback {
                format!("fps={},{}", self.fps, scale)
            } else {
                scale
            }
            .into(),
        );
        if !playback {
            args.extend(["-frames:v".into(), "1".into()]);
        }
        args.extend(
            [
                "-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1",
            ]
            .map(Into::into),
        );
        args
    }
}
