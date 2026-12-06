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
}

#[derive(Deserialize)]
struct Stream {
    width: u32,
    height: u32,
    #[serde(default)]
    side_data_list: Vec<SideData>,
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
                    "stream=width,height:stream_side_data=rotation",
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
        let clip = Self {
            path,
            identity: FileIdentity {
                device: metadata.dev(),
                inode: metadata.ino(),
                changed: (metadata.ctime(), metadata.ctime_nsec()),
            },
            width,
            height,
            fps: fps.clamp(1, 24),
            looped,
            quality,
        };
        let rgba = process::capture_bytes(
            Command::new(FFMPEG).args(clip.arguments(false)),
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

    fn arguments(&self, playback: bool) -> Vec<OsString> {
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
            if self.looped {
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

#[derive(Default)]
pub(super) struct Players(RefCell<Vec<Weak<Player>>>);

impl Players {
    pub(super) fn subscribe(&self, clip: Clip, picture: gtk::Picture) -> Rc<VideoOutput> {
        let player = if clip.looped {
            let mut players = self.0.borrow_mut();
            players.retain(|player| player.strong_count() != 0);
            if let Some(player) = players
                .iter()
                .filter_map(Weak::upgrade)
                .find(|player| player.clip == clip && !player.ended.get())
            {
                player
            } else {
                let player = Player::new(clip);
                players.push(Rc::downgrade(&player));
                player
            }
        } else {
            Player::new(clip)
        };
        let output = Rc::new(VideoOutput {
            player: player.clone(),
            picture,
            active: Cell::new(false),
        });
        player.outputs.borrow_mut().push(Rc::downgrade(&output));
        output
    }
}

pub(super) struct VideoOutput {
    player: Rc<Player>,
    picture: gtk::Picture,
    active: Cell<bool>,
}

impl VideoOutput {
    pub(super) fn animate(&self, enabled: bool) {
        if self.active.replace(enabled) != enabled {
            self.player.sync();
        }
    }
}

impl Drop for VideoOutput {
    fn drop(&mut self) {
        self.animate(false);
    }
}

struct Player {
    clip: Clip,
    outputs: RefCell<Vec<Weak<VideoOutput>>>,
    process: RefCell<Option<gio::Subprocess>>,
    ended: Cell<bool>,
}

impl Player {
    fn new(clip: Clip) -> Rc<Self> {
        Rc::new(Self {
            clip,
            outputs: RefCell::default(),
            process: RefCell::new(None),
            ended: Cell::new(false),
        })
    }

    fn sync(self: &Rc<Self>) {
        let active = {
            let mut outputs = self.outputs.borrow_mut();
            outputs.retain(|output| output.strong_count() != 0);
            outputs
                .iter()
                .filter_map(Weak::upgrade)
                .any(|output| output.active.get())
        };
        if active {
            self.start();
        } else if let Some(process) = self.process.borrow_mut().take() {
            process.force_exit();
        }
    }

    fn start(self: &Rc<Self>) {
        if self.ended.get() || self.process.borrow().is_some() {
            return;
        }
        let argv = self.clip.arguments(true);
        let argv: Vec<_> = std::iter::once(OsStr::new(FFMPEG))
            .chain(argv.iter().map(OsString::as_os_str))
            .collect();
        let process = gio::Subprocess::newv(
            &argv,
            gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
        );
        let Ok(process) = process else {
            self.ended.set(true);
            diagnostics::event("shell", "wallpaper_video_start_failed", 1);
            return;
        };
        let stream = process
            .stdout_pipe()
            .expect("video requested a stdout pipe");
        self.process.replace(Some(process.clone()));
        let weak = Rc::downgrade(self);
        let size = self.clip.frame_size();
        glib::spawn_future_local(async move {
            loop {
                let read = stream
                    .read_all_future(vec![0; size], glib::Priority::DEFAULT_IDLE)
                    .await;
                let Some(player) = weak.upgrade() else { return };
                if player.process.borrow().as_ref() != Some(&process) {
                    return;
                }
                let Ok((rgba, length, None)) = read else {
                    break;
                };
                if length != size {
                    break;
                }
                let texture = gdk::MemoryTexture::new(
                    player.clip.width as i32,
                    player.clip.height as i32,
                    gdk::MemoryFormat::R8g8b8a8,
                    &glib::Bytes::from_owned(rgba),
                    player.clip.width as usize * 4,
                );
                for output in player.outputs.borrow().iter().filter_map(Weak::upgrade) {
                    if output.active.get() {
                        output.picture.set_paintable(Some(&texture));
                    }
                }
            }
            if let Some(player) = weak.upgrade()
                && player.process.borrow().as_ref() == Some(&process)
            {
                player.process.borrow_mut().take();
                player.ended.set(true);
                if player.clip.looped {
                    diagnostics::event("shell", "wallpaper_video_stream_ended", 1);
                }
            }
        });
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if let Some(process) = self.process.get_mut().take() {
            process.force_exit();
        }
    }
}
