//! A continuously drained latest-frame mailbox. GTK never waits on the browser pipe.
use crate::wallpaper::{
    Frame,
    engine::{ProjectKind, properties},
};
use std::{
    io::{self, Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

#[derive(Clone, PartialEq, Eq)]
pub(in crate::wallpaper) struct Spec {
    pub path: PathBuf,
    pub connector: Option<String>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub kind: ProjectKind,
    pub desktop_audio: bool,
    pub panorama: bool,
}
pub(in crate::wallpaper) struct Worker {
    child: Arc<Mutex<Child>>,
    pub(super) pid: u32,
    pub(super) pointer: mpsc::SyncSender<serde_json::Value>,
    last: Arc<Mutex<Option<Vec<u8>>>>,
    dead: Arc<AtomicBool>,
    audio_enabled: Arc<AtomicBool>,
    width: u32,
    height: u32,
}
impl Worker {
    pub(in crate::wallpaper) fn start(s: &Spec) -> io::Result<(Self, Frame)> {
        if s.kind == ProjectKind::Web {
            super::control("trusted", &s.path)?;
        }
        let consent = if s.kind == ProjectKind::Web {
            Some(PathBuf::from(super::control("permission-path", &s.path)?))
        } else {
            None
        };
        let consent_token = consent.as_ref().map(std::fs::read).transpose()?;
        let cfg = properties::effective_for(&s.path, s.connector.as_deref())?;
        let mut process = Command::new(super::helper())
            .arg("run")
            .arg(&s.path)
            .args([
                s.width.to_string(),
                s.height.to_string(),
                s.fps.clamp(1, 120).to_string(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = process
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("Missing browser input"))?;
        let mut output = process
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("Missing browser pixels"))?;
        let first = serde_json::to_string(&serde_json::json!({"properties":cfg}))?;
        let pid = process.id();
        let child = Arc::new(Mutex::new(process));
        let last = Arc::new(Mutex::new(None));
        let dead = Arc::new(AtomicBool::new(false));
        let audio_enabled = Arc::new(AtomicBool::new(false));
        let (pointer, events) = mpsc::sync_channel(24);
        let this = Self {
            pointer,
            pid,
            audio_enabled: audio_enabled.clone(),
            child: child.clone(),
            last: last.clone(),
            dead: dead.clone(),
            width: s.width,
            height: s.height,
        };
        writeln!(input, "{first}")?;
        let (ready, rx) = mpsc::sync_channel(1);
        let n = (s.width as usize) * (s.height as usize) * 4;
        let stopped = dead.clone();
        thread::spawn(move || {
            let mut first = Some(ready);
            loop {
                let mut bytes = vec![0; n];
                if output.read_exact(&mut bytes).is_err() {
                    break;
                }
                if let Some(tx) = first.take() {
                    if tx.send(bytes).is_err() {
                        break;
                    }
                } else {
                    *last.lock().unwrap_or_else(|e| e.into_inner()) = Some(bytes);
                }
                if stopped.load(Ordering::Acquire) {
                    break;
                }
            }
            stopped.store(true, Ordering::Release);
        });
        let path = s.path.clone();
        let connector = s.connector.clone();
        let kind = s.kind;
        let stamp = |p: &std::path::Path| std::fs::metadata(p).ok().and_then(|m| m.modified().ok());
        let properties_file = properties::settings_path();
        let initial_stamp = stamp(&properties_file);
        let desktop_audio = s.desktop_audio && kind == ProjectKind::Web;
        thread::spawn(move || {
            let mut previous = initial_stamp;
            let mut audio = None;
            let mut tried = false;
            let mut ticks = 0;
            while !dead.load(Ordering::Acquire) {
                if desktop_audio && !tried && audio_enabled.load(Ordering::Acquire) {
                    tried = true;
                    match super::audio::Monitor::start() {
                        Ok(a) => audio = Some(a),
                        Err(_) => {
                            crate::diagnostics::event("shell", "wallpaper_spectrum_unavailable", 1)
                        }
                    }
                }
                if let Ok(event) = events.recv_timeout(Duration::from_millis(if audio.is_some() {
                    50
                } else {
                    250
                })) && writeln!(input, "{}", serde_json::json!({"pointer":event})).is_err()
                {
                    break;
                }
                if let Some(a) = audio.as_mut()
                    && let Some(spectrum) = a.take()
                    && writeln!(input, "{}", serde_json::json!({"spectrum":spectrum})).is_err()
                {
                    break;
                }
                ticks += 1;
                if audio.is_some() && ticks % 5 != 0 {
                    continue;
                }
                if let Some(p) = &consent
                    && (consent_token.is_none() || std::fs::read(p).ok() != consent_token)
                {
                    let _ = child.lock().unwrap_or_else(|e| e.into_inner()).kill();
                    break;
                }
                let now = stamp(&properties_file);
                if now != previous {
                    previous = now;
                    if let Ok(values) = properties::effective_for(&path, connector.as_deref())
                        && writeln!(input, "{}", serde_json::json!({"properties":values})).is_err()
                    {
                        break;
                    }
                }
            }
        });
        let raw = rx.recv_timeout(Duration::from_secs(12)).map_err(|_| {
            io::Error::other("No frames from isolated renderer (sandbox or project unavailable)")
        })?;
        Ok((this, into_frame(s.width, s.height, raw)))
    }
    pub(super) fn enable_audio(&self) {
        self.audio_enabled.store(true, Ordering::Release);
    }
    pub(super) fn take(&self) -> Option<Frame> {
        let b = self.last.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        Some(into_frame(self.width, self.height, b))
    }
    pub(super) fn finished(&self) -> bool {
        self.dead.load(Ordering::Acquire)
    }
}
fn into_frame(width: u32, height: u32, mut rgba: Vec<u8>) -> Frame {
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Frame {
        rec2100_pq: false,
        width,
        height,
        milliseconds: 0,
        rgba,
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.dead.store(true, Ordering::Release);
        let child = self.child.clone();
        thread::spawn(move || {
            let mut p = child.lock().unwrap_or_else(|e| e.into_inner());
            let _ = p.kill();
            let _ = p.wait();
        });
    }
}
