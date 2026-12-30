//! One cancellable process per active search; one bounded catalog writer across
//! processes. The producer emits counters, not a path for every match.
use super::scheduler::Queue;
use async_channel::{Receiver, Sender};
use gtk::{gio, glib};
use serde::Deserialize;
use std::{
    cell::RefCell,
    ffi::OsString,
    io::{BufRead, BufReader, Read},
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tempfile::TempDir;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Request {
    pub query: String,
    pub root: PathBuf,
    pub scope: &'static str,
    pub locations: Vec<PathBuf>,
    pub hidden: bool,
    pub system_files: bool,
}
#[derive(Deserialize)]
pub(super) struct Progress {
    pub found: u64,
    pub checked: u64,
    pub done: bool,
}
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub(super) struct Row {
    pub path: String,
    pub name: String,
    pub kind: String,
    pub size: u64,
    pub modified: i64,
    pub disk: String,
}
impl Row {
    pub fn file(&self) -> Option<PathBuf> {
        decode(&self.path)
    }
}
pub(super) fn decode(hex: &str) -> Option<PathBuf> {
    let chunks = hex.as_bytes().chunks_exact(2);
    if !chunks.remainder().is_empty() {
        return None;
    }
    let v: Option<Vec<u8>> = chunks
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
        .collect();
    v.map(|v| PathBuf::from(OsString::from_vec(v)))
        .filter(|p| p.is_absolute())
}
#[derive(Deserialize)]
struct Page {
    rows: Vec<Row>,
}
pub(super) enum Event {
    Session(Arc<TempDir>),
    Progress(Progress),
    Failed(String),
}
#[derive(Clone, Default)]
pub(super) struct Stop {
    cancelled: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}
impl Stop {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some(proc) = self
            .child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            let _ = proc.kill();
        }
    }
    pub(super) fn live(&self) -> bool {
        !self.cancelled.load(Ordering::Acquire)
    }
}
struct Job {
    request: Request,
    reindex: bool,
    stop: Stop,
    tx: Sender<Event>,
}
thread_local! { static QUEUE:RefCell<Queue<Job>>=RefCell::default(); }

fn command() -> Command {
    if let Some(bin) = option_env!("MOSAIC_SEARCH_WORKER") {
        Command::new(bin)
    } else {
        let mut cmd = Command::new("python3");
        cmd.args(["-B", "-E", "-s"]).arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../mosaic-search/service.py"
        ));
        cmd
    }
}

impl Job {
    fn consume(&self) -> Result<(), String> {
        if !self.stop.live() {
            return Ok(());
        }
        let dir = Arc::new(session_dir().map_err(|e| e.to_string())?);
        let mut cmd = command();
        let r = &self.request;
        cmd.arg("scan");
        if r.hidden {
            cmd.arg("--hidden");
        }
        if r.system_files {
            cmd.arg("--system-files");
        }
        if self.reindex {
            cmd.arg("--reindex");
        }
        for p in &r.locations {
            cmd.arg("--location").arg(p);
        }
        cmd.arg("--")
            .arg(dir.path())
            .arg(r.scope)
            .arg(&r.root)
            .arg(&r.query);
        let mut guard = self.stop.child.lock().unwrap_or_else(|e| e.into_inner());
        if !self.stop.live() {
            return Ok(());
        }
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let stdout = child.stdout.take().ok_or("missing worker stdout")?;
        *guard = Some(child);
        drop(guard);
        let _ = self.tx.send_blocking(Event::Session(dir.clone()));
        let mut complete = false;
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else {
                break;
            };
            if !self.stop.live() {
                break;
            }
            let Ok(event) = serde_json::from_str::<Progress>(&line) else {
                break;
            };
            complete = event.done;
            if self.tx.send_blocking(Event::Progress(event)).is_err() {
                break;
            }
        }
        let proc = self
            .stop
            .child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .ok_or("missing child")?;
        let out = proc.wait_with_output().map_err(|e| e.to_string())?;
        if self.stop.live() && (!complete || !out.status.success()) {
            let text = String::from_utf8_lossy(&out.stderr);
            return Err(if text.trim().is_empty() {
                format!("Search worker: {}", out.status)
            } else {
                text.trim().chars().take(500).collect()
            });
        }
        Ok(())
    }
}
pub(super) fn start(request: Request, reindex: bool) -> (Stop, Receiver<Event>) {
    let (tx, rx) = async_channel::bounded(8);
    let stop = Stop::default();
    let first = QUEUE.with_borrow_mut(|q| {
        q.submit(
            Job {
                request,
                reindex,
                stop: stop.clone(),
                tx,
            },
            |j| j.stop.live(),
        )
    });
    if let Some(first) = first {
        glib::spawn_future_local(async move {
            let mut active = first;
            loop {
                let _ = gio::spawn_blocking(move || {
                    if let Err(e) = active.consume() {
                        let _ = active.tx.send_blocking(Event::Failed(e));
                    }
                })
                .await;
                let Some(next) = QUEUE.with_borrow_mut(|q| q.next(|j| j.stop.live())) else {
                    break;
                };
                active = next;
            }
        });
    }
    (stop, rx)
}
pub(super) enum ReadPage {
    Page(u64, &'static str),
    Preview,
    Verify(Vec<String>),
}
pub(super) fn read(session: &Path, request: ReadPage, stop: &Stop) -> Result<Vec<Row>, String> {
    let mut cmd = command();
    match request {
        ReadPage::Page(n, sort) => {
            cmd.arg("page")
                .arg("--")
                .arg(session)
                .arg(n.to_string())
                .arg(sort);
        }
        ReadPage::Preview => {
            cmd.arg("preview").arg("--").arg(session);
        }
        ReadPage::Verify(paths) => {
            cmd.arg("verify").arg("--").arg(session).args(paths);
        }
    }
    let mut guard = stop.child.lock().unwrap_or_else(|e| e.into_inner());
    if !stop.live() {
        return Err("cancelled".into());
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdout = child.stdout.take().ok_or("missing stdout")?;
    *guard = Some(child);
    drop(guard);
    let mut bytes = Vec::new();
    let result = stdout.take(8_388_609).read_to_end(&mut bytes);
    if result.is_err() || bytes.len() > 8_388_608 {
        stop.cancel();
    }
    let proc = stop
        .child
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .ok_or("missing child")?;
    let out = proc.wait_with_output().map_err(|e| e.to_string())?;
    if !stop.live() || !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr)
            .trim()
            .chars()
            .take(500)
            .collect());
    }
    let page: Page = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    Ok(page.rows)
}

fn session_dir() -> std::io::Result<TempDir> {
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, MetadataExt},
    };
    let uid = rustix::process::geteuid().as_raw();
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map_or_else(
            || std::env::temp_dir().join(format!("mosaic-search-sessions-{uid}")),
            |p| p.join("mosaic-search-sessions"),
        );
    match fs::DirBuilder::new().mode(0o700).create(&base) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let metadata = base.symlink_metadata()?;
    if !metadata.is_dir() || metadata.uid() != uid || metadata.mode() & 0o077 != 0 {
        return Err(std::io::Error::other(
            "search session directory is not private",
        ));
    }
    tempfile::Builder::new().prefix("session-").tempdir_in(base)
}
#[derive(Deserialize)]
pub(super) struct Observation {
    pub changed: bool,
    pub partial: bool,
    pub watching: u64,
}
pub(super) fn observe(r: Request) -> (Stop, Receiver<Result<Observation, String>>) {
    let stop = Stop::default();
    let token = stop.clone();
    let (tx, rx) = async_channel::bounded(2);
    gio::spawn_blocking(move || {
        let run = || -> Result<(), String> {
            let mut cmd = command();
            cmd.arg("observe");
            if r.hidden {
                cmd.arg("--hidden");
            }
            if r.system_files {
                cmd.arg("--system-files");
            }
            for p in &r.locations {
                cmd.arg("--location").arg(p);
            }
            cmd.arg("--").arg(r.scope).arg(&r.root);
            let mut guard = token.child.lock().unwrap_or_else(|e| e.into_inner());
            if !token.live() {
                return Ok(());
            }
            let mut child = cmd
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())?;
            let stdout = child.stdout.take().ok_or("missing stdout")?;
            *guard = Some(child);
            drop(guard);
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else {
                    break;
                };
                if !token.live() {
                    break;
                }
                let Ok(event) = serde_json::from_str::<Observation>(&line) else {
                    token.cancel();
                    break;
                };
                if tx.send_blocking(Ok(event)).is_err() {
                    token.cancel();
                    break;
                }
            }
            let proc = token
                .child
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .ok_or("missing child")?;
            let out = proc.wait_with_output().map_err(|e| e.to_string())?;
            if !out.status.success() && token.live() {
                return Err(String::from_utf8_lossy(&out.stderr)
                    .trim()
                    .chars()
                    .take(500)
                    .collect());
            }
            Ok(())
        };
        if let Err(e) = run() {
            let _ = tx.send_blocking(Err(e));
        }
    });
    (stop, rx)
}
