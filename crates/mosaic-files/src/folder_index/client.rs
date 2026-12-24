//! Bounded wire protocol and background GTK-independent client transport.
use super::{Completeness, Freshness, MountPolicy, Priority, Reason, Snapshot, WorkState};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    net::sockopt::socket_peercred,
    process::getuid,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{HashMap, VecDeque},
    ffi::OsStr,
    fs::{self, DirBuilder},
    io::{self, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, FileTypeExt, MetadataExt},
        net::UnixStream,
    },
    path::{Component, Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

pub(super) const MAX_FRAME: usize = 1024 * 1024;
pub(super) const MAX_ROOTS: usize = 128;
pub(super) const MAX_SUBSCRIPTIONS: usize = 64;
pub(super) const MAX_ACTIVE_ROOTS: usize = 4096;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Root {
    pub path: Vec<u8>,
    pub priority: Priority,
    pub policy: MountPolicy,
}
impl Root {
    pub fn new(path: &Path, priority: Priority, policy: MountPolicy) -> Self {
        Self {
            path: path.as_os_str().as_bytes().to_vec(),
            priority,
            policy,
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Subscribe {
        id: u64,
        generation: u64,
        roots: Vec<Root>,
    },
    Unsubscribe {
        id: u64,
        generation: u64,
    },
    Promote {
        id: u64,
        generation: u64,
        roots: Vec<Root>,
    },
    Invalidate {
        paths: Vec<Vec<u8>>,
    },
    Verify {
        parent: Vec<u8>,
    },
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Reply {
    Batch {
        id: u64,
        generation: u64,
        rows: Vec<(Vec<u8>, Snapshot)>,
    },
}

pub(super) fn raw_path(raw: &[u8]) -> io::Result<&Path> {
    if raw.is_empty() || raw.len() > 4096 || raw.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid path length",
        ));
    }
    let path = Path::new(OsStr::from_bytes(raw));
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "absolute normalized path required",
        ));
    }
    Ok(path)
}
impl Request {
    pub fn validate(&self) -> io::Result<()> {
        let verify = |path: &[u8]| raw_path(path).map(|_| ());
        match self {
            Self::Subscribe { roots, .. } | Self::Promote { roots, .. } => {
                if roots.len() > MAX_ROOTS {
                    return Err(io::Error::other("too many roots"));
                }
                for root in roots {
                    verify(&root.path)?;
                }
            }
            Self::Invalidate { paths } => {
                if paths.len() > MAX_ROOTS {
                    return Err(io::Error::other("too many invalidations"));
                }
                for p in paths {
                    verify(p)?;
                }
            }
            Self::Verify { parent } => verify(parent)?,
            Self::Unsubscribe { .. } => {}
        }
        Ok(())
    }
}

pub(super) fn encode<T: Serialize>(v: &T) -> io::Result<Vec<u8>> {
    let body = serde_json::to_vec(v).map_err(io::Error::other)?;
    if body.is_empty() || body.len() > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid frame length",
        ));
    }
    let mut out = Vec::with_capacity(body.len() + 4);
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend(body);
    Ok(out)
}

#[derive(Default)]
pub(super) struct FrameReader {
    buffer: Vec<u8>,
}
impl FrameReader {
    pub fn read<T: DeserializeOwned>(&mut self, stream: &mut UnixStream) -> io::Result<Vec<T>> {
        let mut buf = [0u8; 16384];
        let mut ended = false;
        let mut total = 0;
        while total < 65536 {
            let n = match stream.read(&mut buf) {
                Ok(0) => {
                    ended = true;
                    break;
                }
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            total += n;
            self.buffer.extend_from_slice(&buf[..n]);
            if self.buffer.len() >= 4 {
                let len = u32::from_be_bytes(self.buffer[..4].try_into().expect("header")) as usize;
                if len == 0 || len > MAX_FRAME {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid frame length",
                    ));
                }
            }
            if self.buffer.len() > MAX_FRAME + 65536 + 4 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "receive buffer limit",
                ));
            }
        }
        let mut out = Vec::new();
        let mut offset = 0;
        while self.buffer.len() - offset >= 4 {
            let len =
                u32::from_be_bytes(self.buffer[offset..offset + 4].try_into().expect("header"))
                    as usize;
            if len == 0 || len > MAX_FRAME {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid frame length",
                ));
            }
            if self.buffer.len() - offset - 4 < len {
                break;
            }
            out.push(
                serde_json::from_slice(&self.buffer[offset + 4..offset + 4 + len])
                    .map_err(io::Error::other)?,
            );
            offset += len + 4;
        }
        self.buffer.drain(..offset);
        if ended && out.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "connection ended",
            ));
        }
        Ok(out)
    }
}

#[derive(Default)]
pub(super) struct FrameWriter {
    pending: VecDeque<Vec<u8>>,
    offset: usize,
    bytes: usize,
}
impl FrameWriter {
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
    pub fn push<T: Serialize>(&mut self, v: &T) -> io::Result<()> {
        let encoded = encode(v)?;
        if self.pending.len() >= 64 || self.bytes + encoded.len() > 2 * MAX_FRAME {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "send queue limit",
            ));
        }
        self.bytes += encoded.len();
        self.pending.push_back(encoded);
        Ok(())
    }
    pub fn flush(&mut self, stream: &mut UnixStream) -> io::Result<()> {
        let mut sent = 0;
        while let Some(frame) = self.pending.front() {
            let n = match stream.write(&frame[self.offset..]) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::WriteZero, "socket closed")),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            self.offset += n;
            self.bytes -= n;
            sent += n;
            if self.offset == frame.len() {
                self.offset = 0;
                self.pending.pop_front();
            }
            if sent >= 65536 {
                break;
            }
        }
        Ok(())
    }
}

pub(super) fn private_directory(parent: &Path, name: &str) -> io::Result<PathBuf> {
    let m = fs::symlink_metadata(parent)?;
    let uid = getuid().as_raw();
    if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe parent directory",
        ));
    }
    let path = parent.join(name);
    match DirBuilder::new().mode(0o700).create(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    };
    let m = fs::symlink_metadata(&path)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe private directory",
        ));
    }
    Ok(path)
}

pub(super) fn socket_directory() -> io::Result<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR missing"))?;
    private_directory(Path::new(&dir), "mosaic-folder-index")
}
pub(super) fn peer_is_self(s: &UnixStream) -> bool {
    socket_peercred(s).is_ok_and(|c| c.uid == getuid())
}
fn connect_socket(path: &Path) -> io::Result<UnixStream> {
    let m = fs::symlink_metadata(path)?;
    if !m.file_type().is_socket() || m.uid() != getuid().as_raw() || m.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe service socket",
        ));
    }
    let s = UnixStream::connect(path)?;
    if !peer_is_self(&s) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "foreign service peer",
        ));
    }
    s.set_nonblocking(true)?;
    Ok(s)
}

pub(super) fn wake(socket: &UnixStream) {
    let _ = (&*socket).write(&[1]);
}
pub(super) fn drain_wake(socket: &UnixStream) {
    let mut buf = [0u8; 256];
    while (&*socket).read(&mut buf).is_ok_and(|n| n > 0) {}
}
pub(super) fn timeout(duration: Duration) -> Timespec {
    Timespec {
        tv_sec: duration.as_secs() as i64,
        tv_nsec: duration.subsec_nanos() as _,
    }
}

/// Commands and updates are bounded. All connection setup, spawning and wire I/O occur off the GTK thread.
pub struct Client {
    tx: async_channel::Sender<Request>,
    rx: async_channel::Receiver<Reply>,
    wake: UnixStream,
}
impl Client {
    pub fn new() -> io::Result<Self> {
        let (tx, commands) = async_channel::bounded(64);
        let (updates, rx) = async_channel::bounded(32);
        let (wake, reader) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        reader.set_nonblocking(true)?;
        std::thread::Builder::new()
            .name("mosaic-index-client".into())
            .spawn(move || background(commands, updates, reader))?;
        Ok(Self { tx, rx, wake })
    }
    pub fn try_send(&self, request: Request) -> Result<(), async_channel::TrySendError<Request>> {
        if request.validate().is_err() {
            return Err(async_channel::TrySendError::Closed(request));
        }
        let r = self.tx.try_send(request);
        if r.is_ok() {
            wake(&self.wake);
        }
        r
    }
    pub fn updates(&self) -> async_channel::Receiver<Reply> {
        self.rx.clone()
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        self.tx.close();
        wake(&self.wake);
    }
}

fn remember(active: &mut HashMap<(u64, u64), HashMap<Vec<u8>, Root>>, request: &Request) {
    match request {
        Request::Subscribe {
            id,
            generation,
            roots,
        } => {
            if active
                .keys()
                .any(|(old, g)| *old == *id && *g > *generation)
            {
                return;
            }
            active.retain(|(old, g), _| *old != *id || *g == *generation);
            if active.len() >= MAX_SUBSCRIPTIONS && !active.contains_key(&(*id, *generation)) {
                return;
            }
            let total = active.values().map(HashMap::len).sum::<usize>();
            let entry = active.entry((*id, *generation)).or_default();
            let mut used = total;
            for r in roots {
                if (entry.contains_key(&r.path) || used < MAX_ACTIVE_ROOTS)
                    && entry.insert(r.path.clone(), r.clone()).is_none()
                {
                    used += 1;
                }
            }
        }
        Request::Promote {
            id,
            generation,
            roots,
        } => {
            if let Some(entry) = active.get_mut(&(*id, *generation)) {
                for root in roots {
                    if let Some(r) = entry.get_mut(&root.path) {
                        r.priority = root.priority;
                    }
                }
            }
        }
        Request::Unsubscribe { id, generation } => {
            active.remove(&(*id, *generation));
        }
        _ => {}
    }
}
fn packet_roots(roots: impl Iterator<Item = Root>) -> Vec<Vec<Root>> {
    // JSON byte arrays can expand up to 4x. 32 worst-case paths fit a frame.
    let mut chunks = Vec::new();
    let mut chunk = Vec::new();
    for r in roots {
        chunk.push(r);
        if chunk.len() == 32 {
            chunks.push(std::mem::take(&mut chunk));
        }
    }
    if !chunk.is_empty() {
        chunks.push(chunk);
    }
    chunks
}

// Connection retry policy lives in the background transport, never GTK.
const CONNECT_BACKOFF: Duration = Duration::from_millis(500);
// Only an engine successfully spawned by this worker gets a short,
// bounded startup probe window. There is no polling while connected/idle.
const STARTUP_POLL: Duration = Duration::from_millis(25);
const STARTUP_WINDOW: Duration = Duration::from_millis(500);
const SPAWN_BACKOFF: Duration = Duration::from_secs(2);

struct ConnectRetry {
    next: Instant,
    last_spawn: Option<Instant>,
    startup_until: Option<Instant>,
}
impl ConnectRetry {
    fn new(now: Instant) -> Self {
        Self {
            next: now,
            last_spawn: None,
            startup_until: None,
        }
    }
    fn due(&self, now: Instant) -> bool {
        now >= self.next
    }
    fn wait(&self, now: Instant) -> Duration {
        self.next.saturating_duration_since(now)
    }
    fn attempted(&mut self, now: Instant) {
        let delay = match self.startup_until {
            Some(until) if now < until => STARTUP_POLL.min(until - now),
            _ => {
                self.startup_until = None;
                CONNECT_BACKOFF
            }
        };
        self.next = now + delay;
    }
    fn can_spawn(&self, now: Instant) -> bool {
        self.last_spawn
            .is_none_or(|last| now.saturating_duration_since(last) >= SPAWN_BACKOFF)
    }
    fn spawned(&mut self, now: Instant, success: bool) {
        self.last_spawn = Some(now);
        if success {
            self.startup_until = Some(now + STARTUP_WINDOW);
            self.next = now + STARTUP_POLL;
        }
    }
    fn child_exited(&mut self, now: Instant) {
        if self.startup_until.take().is_some() {
            // Another client may already have won the singleton start.
            // One immediate discovery attempt, then the ordinary backoff.
            self.next = now;
        }
    }
    fn connected(&mut self, now: Instant) {
        self.startup_until = None;
        self.next = now + CONNECT_BACKOFF;
    }
}

fn background(
    commands: async_channel::Receiver<Request>,
    updates: async_channel::Sender<Reply>,
    waker: UnixStream,
) {
    let mut active = HashMap::<(u64, u64), HashMap<Vec<u8>, Root>>::new();
    let mut pending = VecDeque::<Request>::new();
    let mut snapshots = HashMap::<(u64, u64, Vec<u8>), Snapshot>::new();
    let mut connection: Option<(UnixStream, FrameReader, FrameWriter)> = None;
    let mut disconnected_sent = false;
    let mut retry = ConnectRetry::new(Instant::now());
    let mut child: Option<std::process::Child> = None;
    loop {
        drain_wake(&waker);
        while pending.len() < MAX_ACTIVE_ROOTS {
            let Ok(req) = commands.try_recv() else {
                break;
            };
            remember(&mut active, &req);
            if connection.is_none() {
                disconnected_sent = false;
            }
            if connection.is_some() {
                match req {
                    Request::Subscribe {
                        id,
                        generation,
                        roots,
                    } => {
                        for roots in packet_roots(roots.into_iter()) {
                            pending.push_back(Request::Subscribe {
                                id,
                                generation,
                                roots,
                            });
                        }
                    }
                    Request::Promote {
                        id,
                        generation,
                        roots,
                    } => {
                        for roots in packet_roots(roots.into_iter()) {
                            pending.push_back(Request::Promote {
                                id,
                                generation,
                                roots,
                            });
                        }
                    }
                    req => pending.push_back(req),
                }
            }
        }
        if commands.is_closed() {
            // Reap the daemon on a detached waiter if its client closes first.
            if let Some(mut child) = child.take() {
                let _ = std::thread::Builder::new()
                    .name("mosaic-index-reaper".into())
                    .spawn(move || {
                        let _ = child.wait();
                    });
            }
            break;
        }
        if let Some(c) = child.as_mut()
            && c.try_wait().ok().flatten().is_some()
        {
            child = None;
            retry.child_exited(Instant::now());
        }
        let now = Instant::now();
        if connection.is_none() && !active.is_empty() && retry.due(now) {
            retry.attempted(now);
            if let Ok(dir) = socket_directory() {
                match connect_socket(&dir.join("socket")) {
                    Ok(s) => {
                        retry.connected(Instant::now());
                        disconnected_sent = false;
                        connection = Some((s, FrameReader::default(), FrameWriter::default()));
                        pending.clear();
                        for (&(id, generation), map) in &active {
                            for roots in packet_roots(map.values().cloned()) {
                                pending.push_back(Request::Subscribe {
                                    id,
                                    generation,
                                    roots,
                                });
                            }
                        }
                    }
                    Err(_) if child.is_none() && retry.can_spawn(now) => {
                        if let Ok(mut exe) = std::env::current_exe() {
                            exe.set_file_name("mosaic-folder-index");
                            child = Command::new(exe)
                                .stdin(std::process::Stdio::null())
                                .stdout(std::process::Stdio::null())
                                .stderr(std::process::Stdio::null())
                                .spawn()
                                .ok();
                        }
                        retry.spawned(Instant::now(), child.is_some());
                    }
                    Err(_) => {}
                }
            }
        }
        if let Some((stream, reader, writer)) = &mut connection {
            let mut failed = false;
            while let Some(req) = pending.front() {
                match writer.push(req) {
                    Ok(()) => {
                        pending.pop_front();
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            }
            if writer.flush(stream).is_err() {
                failed = true;
            }
            match reader.read::<Reply>(stream) {
                Ok(replies) => {
                    for Reply::Batch {
                        id,
                        generation,
                        rows,
                    } in replies
                    {
                        if let Some(map) = active.get(&(id, generation)) {
                            for (p, snapshot) in rows {
                                if map.contains_key(&p) {
                                    snapshots.insert((id, generation, p), snapshot);
                                }
                            }
                        }
                    }
                }
                Err(_) => failed = true,
            }
            if failed {
                connection = None;
                pending.clear();
                disconnected_sent = false;
            }
        }
        if connection.is_none() && !active.is_empty() && !disconnected_sent {
            for (&(id, generation), map) in &active {
                for path in map.keys() {
                    snapshots.insert(
                        (id, generation, path.clone()),
                        Snapshot {
                            last: None,
                            partial: None,
                            freshness: Freshness::Stale,
                            completeness: Completeness::Unknown,
                            work: WorkState::Queued,
                            reason: Some(Reason::Disconnected),
                            generation: 0,
                        },
                    );
                }
            }
            disconnected_sent = true;
        }
        snapshots.retain(|(id, g, p), _| active.get(&(*id, *g)).is_some_and(|r| r.contains_key(p)));
        // Retry only the latest value of each active row when GTK is busy.
        if let Some((id, generation, _)) = snapshots.keys().next().cloned() {
            let keys: Vec<_> = snapshots
                .keys()
                .filter(|(i, g, _)| *i == id && *g == generation)
                .take(MAX_ROOTS)
                .cloned()
                .collect();
            let rows = keys
                .iter()
                .filter_map(|k| snapshots.get(k).copied().map(|s| (k.2.clone(), s)))
                .collect();
            if updates
                .try_send(Reply::Batch {
                    id,
                    generation,
                    rows,
                })
                .is_ok()
            {
                for k in keys {
                    snapshots.remove(&k);
                }
            }
        }
        let mut fds = vec![PollFd::new(&waker, PollFlags::IN)];
        if let Some((stream, _, writer)) = &connection {
            fds.push(PollFd::new(
                stream,
                PollFlags::IN
                    | if writer.is_empty() {
                        PollFlags::empty()
                    } else {
                        PollFlags::OUT
                    },
            ));
        }
        let retry_wait =
            (connection.is_none() && !active.is_empty()).then(|| retry.wait(Instant::now()));
        let tick = if !snapshots.is_empty() || !pending.is_empty() {
            let frame = Duration::from_millis(50);
            Some(timeout(retry_wait.map_or(frame, |wait| wait.min(frame))))
        } else {
            retry_wait.map(timeout)
        };
        let _ = poll(&mut fds, tick.as_ref());
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::unix::net::UnixStream};
    #[test]
    fn launched_daemon_retries_promptly_without_steady_failure_spin() {
        let start = Instant::now();
        let mut r = ConnectRetry::new(start);
        assert!(r.due(start) && r.can_spawn(start));
        r.attempted(start);
        assert_eq!(r.wait(start), Duration::from_millis(500));
        r.spawned(start, true);
        // Controlled daemon becomes ready at 75 ms; the transport must
        // attempt a connection promptly instead of waiting the steady 500.
        assert!(!r.due(start));
        assert!(r.wait(start) <= Duration::from_millis(50));
        let mut attempts = 0;
        let mut now = start;
        while now < start + Duration::from_millis(75) {
            let delay = r.wait(now);
            assert!(delay > Duration::ZERO);
            now += delay;
            assert!(r.due(now));
            r.attempted(now);
            attempts += 1;
            assert!(attempts <= 8);
        }
        assert!(now <= start + Duration::from_millis(125));
        r.connected(now);
        assert_eq!(r.wait(now), Duration::from_millis(500));
        assert!(!r.can_spawn(start + Duration::from_millis(1999)));
        assert!(r.can_spawn(start + Duration::from_secs(2)));
    }

    #[test]
    fn launch_failure_or_unready_child_reverts_to_bounded_backoff() {
        let start = Instant::now();
        let mut failed = ConnectRetry::new(start);
        failed.attempted(start);
        failed.spawned(start, false);
        assert_eq!(failed.wait(start), Duration::from_millis(500));
        for n in 1..4 {
            let now = start + Duration::from_millis(n * 500);
            assert!(failed.due(now));
            assert!(!failed.can_spawn(now));
            failed.attempted(now);
            assert_eq!(failed.wait(now), Duration::from_millis(500));
        }
        assert!(failed.can_spawn(start + Duration::from_secs(2)));

        let mut unready = ConnectRetry::new(start);
        unready.attempted(start);
        unready.spawned(start, true);
        let mut now = start;
        let mut count = 0;
        while now < start + Duration::from_millis(500) {
            let delay = unready.wait(now);
            assert!(delay > Duration::ZERO && delay <= Duration::from_millis(50));
            now += delay;
            unready.attempted(now);
            count += 1;
            assert!(count <= 25);
        }
        assert_eq!(unready.wait(now), Duration::from_millis(500));
        assert!(!unready.can_spawn(now));

        let mut exited = ConnectRetry::new(start);
        exited.attempted(start);
        exited.spawned(start, true);
        let exit = start + Duration::from_millis(1);
        exited.child_exited(exit);
        // At most one immediate discovery attempt; subsequent failures are
        // throttled and another child cannot be spawned for two seconds.
        assert!(exited.due(exit));
        exited.attempted(exit);
        assert_eq!(exited.wait(exit), Duration::from_millis(500));
        assert!(!exited.can_spawn(exit));
    }

    #[test]
    fn wire_round_trip_non_utf_and_reject_relative_or_oversize() {
        let root = Root {
            path: b"/a/\xff".to_vec(),
            priority: Priority::Visible,
            policy: MountPolicy::SameMount,
        };
        let req = Request::Subscribe {
            id: 1,
            generation: 2,
            roots: vec![root],
        };
        req.validate().unwrap();
        let data = encode(&req).unwrap();
        let (mut a, mut b) = UnixStream::pair().unwrap();
        b.set_nonblocking(true).unwrap();
        let mut read = FrameReader::default();
        a.write_all(&data[..3]).unwrap();
        assert!(read.read::<Request>(&mut b).unwrap().is_empty());
        a.write_all(&data[3..]).unwrap();
        assert_eq!(read.read::<Request>(&mut b).unwrap(), vec![req]);
        assert!(
            Request::Verify {
                parent: b"../x".to_vec()
            }
            .validate()
            .is_err()
        );
        assert!(
            Request::Verify {
                parent: vec![b'/'; 4097]
            }
            .validate()
            .is_err()
        );
        assert!(
            Request::Verify {
                parent: b"/x/../y".to_vec()
            }
            .validate()
            .is_err()
        );
    }
    #[test]
    fn invalid_frame_length_is_rejected_before_body_allocation() {
        let (mut a, mut b) = UnixStream::pair().unwrap();
        b.set_nonblocking(true).unwrap();
        a.write_all(&((MAX_FRAME + 1) as u32).to_be_bytes())
            .unwrap();
        assert!(FrameReader::default().read::<Request>(&mut b).is_err());
    }
    #[test]
    fn actual_slow_socket_backpressure_does_not_block_another_peer() {
        let (mut slow, _unread) = UnixStream::pair().unwrap();
        slow.set_nonblocking(true).unwrap();
        let mut writer = FrameWriter::default();
        let payload = vec![42u8; 100_000];
        let mut limited = false;
        for _ in 0..50 {
            match writer.push(&payload) {
                Ok(()) => writer.flush(&mut slow).unwrap(),
                Err(e) => {
                    assert_eq!(e.kind(), io::ErrorKind::WouldBlock);
                    limited = true;
                    break;
                }
            }
        }
        assert!(limited);
        assert!(!writer.is_empty());
        let (mut fast, mut receiver) = UnixStream::pair().unwrap();
        fast.set_nonblocking(true).unwrap();
        receiver.set_nonblocking(true).unwrap();
        let mut other = FrameWriter::default();
        other
            .push(&Request::Verify {
                parent: b"/fixture".to_vec(),
            })
            .unwrap();
        other.flush(&mut fast).unwrap();
        assert_eq!(
            FrameReader::default()
                .read::<Request>(&mut receiver)
                .unwrap(),
            vec![Request::Verify {
                parent: b"/fixture".to_vec()
            }]
        );
    }
    #[test]
    fn reconnect_remember_ignores_delayed_older_generation() {
        let mut active = HashMap::new();
        let root = Root {
            path: b"/fixture".to_vec(),
            priority: Priority::Visible,
            policy: MountPolicy::SameMount,
        };
        remember(
            &mut active,
            &Request::Subscribe {
                id: 1,
                generation: 2,
                roots: vec![root.clone()],
            },
        );
        remember(
            &mut active,
            &Request::Subscribe {
                id: 1,
                generation: 1,
                roots: vec![root],
            },
        );
        assert!(active.contains_key(&(1, 2)));
        assert!(!active.contains_key(&(1, 1)));
    }
}
