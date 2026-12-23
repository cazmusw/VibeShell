mod playback;

pub(super) use playback::{Players, VideoOutput};

pub(super) use super::render_policy::Quality;
use super::{
    Frame,
    render_policy::{Rate, frame_dimensions},
};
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
    codec_name: Option<String>,
    color_transfer: Option<String>,
    avg_frame_rate: Option<String>,
    nb_frames: Option<String>,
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
    rate: Rate,
    looped: bool,
    loop_ticks: Option<u64>,
    quality: Quality,
    hardware: bool,
    tone_map: bool,
}

impl Quality {
    fn scale_filter(self) -> &'static str {
        match self {
            Self::High | Self::Native => "lanczos",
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
        Self::prepare_with(path, fps, looped, quality, super::DecoderOptions::default())
    }
    pub(super) fn prepare_with(
        path: PathBuf,
        fps: u32,
        looped: bool,
        quality: Quality,
        opts: super::DecoderOptions,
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
                    "stream=codec_name,color_transfer,avg_frame_rate,nb_frames,width,height,duration:stream_side_data=rotation:format=duration",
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
        let tone_map = matches!(
            stream.color_transfer.as_deref(),
            Some("smpte2084" | "arib-std-b67")
        );
        if tone_map && !opts.tone_map_hdr {
            return Err(io::Error::other(super::tr(
                "Источник HDR, а выход GTK работает в SDR. Включите преобразование HDR в SDR.",
                "This source is HDR; the GTK output is SDR. Enable HDR-to-SDR tone mapping.",
            )));
        }
        let (mut width, mut height) = (stream.width, stream.height);
        if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("avif"))
            && (stream.codec_name.as_deref() != Some("av1")
                || stream
                    .nb_frames
                    .as_deref()
                    .and_then(|v| v.parse::<u64>().ok())
                    .is_none_or(|n| n != 1))
        {
            return Err(io::Error::other(
                "Only single-frame AVIF images are supported",
            ));
        }
        if stream
            .side_data_list
            .iter()
            .filter_map(|data| data.rotation)
            .any(|rotation| rotation.rem_euclid(180) == 90)
        {
            std::mem::swap(&mut width, &mut height);
        }
        let (width, height) = frame_dimensions(width, height, quality)
            .ok_or_else(|| io::Error::other("Video exceeds the 8192 × 4320 pixel budget"))?;
        let rate = Rate::capped(fps, stream.avg_frame_rate.as_deref());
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
            (duration * f64::from(rate.numerator) * FRAME_TICKS as f64)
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
            rate,
            looped,
            loop_ticks,
            quality,
            hardware: opts.allow_hardware,
            tone_map,
        };
        let rgba = process::capture_bytes(
            Command::new(FFMPEG).args(clip.arguments(false, 0)),
            Duration::from_secs(if quality == Quality::Native { 12 } else { 4 }),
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
        let next = position.saturating_add(FRAME_TICKS * u64::from(self.rate.denominator));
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
        if self.hardware {
            args.extend(["-hwaccel".into(), "auto".into()]);
        }
        if playback {
            args.push("-re".into());
            if position > 0 {
                let micros = position / u64::from(self.rate.numerator);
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
        let scale = if self.tone_map {
            format!(
                "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=mobius:desat=2,zscale=t=bt709:m=bt709:r=tv,format=yuv444p,{scale}"
            )
        } else {
            scale
        };
        args.push(
            if playback {
                format!(
                    "fps={}/{},{}",
                    self.rate.numerator, self.rate.denominator, scale
                )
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

#[cfg(test)]
mod tests {
    use super::*;
    fn file(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/wallpaper-media")
            .join(name)
    }
    #[test]
    fn avif_uses_a_real_decoded_native_frame() {
        let frame = crate::wallpaper::decode(&file("solid.avif"))
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!((frame.width, frame.height), (16, 8));
        assert!(frame.rgba[0] > 180 && frame.rgba[1] < 40 && frame.rgba[2] < 40);
    }
    #[test]
    fn hdr_requires_explicit_tone_mapping() {
        let file = file("hdr-pq.mp4");
        let err = Clip::prepare(file.clone(), 24, false, Quality::Native)
            .err()
            .unwrap();
        assert!(err.to_string().contains("HDR"));
        let (clip, frame) = Clip::prepare_with(
            file,
            24,
            false,
            Quality::Native,
            crate::wallpaper::DecoderOptions {
                allow_hardware: false,
                tone_map_hdr: true,
            },
        )
        .unwrap();
        assert_eq!((frame.width, frame.height), (64, 64));
        assert_eq!(frame.rgba.len(), 64 * 64 * 4);
        assert!(clip.tone_map);
        assert!(!clip.hardware);
        assert!(!clip.arguments(true, 0).iter().any(|a| a == "-hwaccel"));
    }
}
