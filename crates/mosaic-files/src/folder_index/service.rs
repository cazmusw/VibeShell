//! Session-scoped, bounded index actor. Filesystem I/O runs on two isolated lanes;
//! only this actor owns the database and publishes coherent snapshots.
use super::{
    Completeness, DirId, EntryKind, EntryMeta, Freshness, Generation, Identity, Limits,
    MountPolicy, Priority, Reason, Snapshot, Store, WorkState,
};
use super::{
    client::{
        self, FrameReader, FrameWriter, MAX_ACTIVE_ROOTS, MAX_SUBSCRIPTIONS, Reply, Request, Root,
    },
    scanner::{self, DirectoryScan, MountTable, Restat, ScanBatch},
    scheduler::Scheduler,
    watch::{Events, Watches},
};
use rustix::{
    event::{PollFd, PollFlags, poll},
    fd::OwnedFd,
    fs::inotify::ReadFlags,
    fs::{Mode, OFlags},
    process::getuid,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io,
    os::unix::{
        ffi::OsStrExt,
        fs::{FileTypeExt, MetadataExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

const MAX_PEERS: usize = 16;
const MAX_ALL_ROOTS: usize = 8192;
const MAX_QUEUE: usize = 4096;
const MAX_EDITS: usize = 4096;
const MAX_PROBES: usize = 8192;
const PUBLISH: Duration = Duration::from_millis(60);
const MOVE_WAIT: Duration = Duration::from_millis(120);
const RECHECK_MOUNTS: Duration = Duration::from_secs(30);
const ROOT_RECHECK: Duration = Duration::from_secs(30);
const EDGE_BATCH: usize = 8;
const MAX_EDGE_CHAIN: usize = 64;
const IDLE_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct ProbeKey {
    path: Vec<u8>,
    policy: MountPolicy,
}
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct EntryKey {
    dir: DirId,
    name: Vec<u8>,
}
#[derive(Clone)]
struct StatEntry {
    key: EntryKey,
    path: PathBuf,
    identity: Identity,
    policy: MountPolicy,
}
#[derive(Clone)]
struct Edit {
    key: EntryKey,
    source: Option<EntryKey>,
}
struct PendingEdit {
    edit: Edit,
    first: Instant,
    due: Instant,
}

// A lane never owns the Store. Its single outstanding task and bounded open
// cursor set keep slow/network filesystem metadata outside the actor's loop.
type EdgeStamp = (u64, u64);
type EdgeCheck = (Vec<u8>, EdgeStamp);
enum Task {
    Probe(ProbeKey, Arc<MountTable>, Vec<Vec<u8>>, Vec<EdgeCheck>, u64),
    Open {
        id: DirId,
        path: PathBuf,
        expected: Identity,
        policy: MountPolicy,
        mounts: Arc<MountTable>,
    },
    Slice(DirId),
    Edit {
        dest: StatEntry,
        source: Option<StatEntry>,
        mounts: Arc<MountTable>,
    },
    Close(DirId),
}
struct StatResult {
    key: EntryKey,
    value: io::Result<Restat>,
}
struct ProbedRoot {
    meta: EntryMeta,
    edges: Vec<(Vec<u8>, OwnedFd, EdgeStamp)>,
    checks: Vec<(EdgeCheck, bool)>,
}
enum Done {
    Probe(ProbeKey, io::Result<ProbedRoot>, u64),
    Open(DirId, io::Result<(EntryMeta, OwnedFd, bool)>),
    Slice(DirId, io::Result<ScanBatch>),
    Edit(StatResult, Box<Option<StatResult>>),
    Close(DirId),
}
fn scan_lane(
    rx: mpsc::Receiver<Task>,
    results: mpsc::SyncSender<(usize, Done)>,
    waker: UnixStream,
    index: usize,
) {
    let mut scans = HashMap::<DirId, DirectoryScan>::new();
    while let Ok(task) = rx.recv() {
        let done = match task {
            Task::Probe(key, mounts, missing, checks, epoch) => {
                let result = client::raw_path(&key.path)
                    .and_then(|path| DirectoryScan::open(path, key.policy, &mounts))
                    .map(|d| {
                        let edges = missing
                            .into_iter()
                            .filter_map(|p| {
                                let path = client::raw_path(&p).ok()?;
                                if !mounts.is_local(path) {
                                    return None;
                                }
                                let fd = scanner::open_directory(path).ok()?;
                                let st = rustix::fs::fstat(&fd).ok()?;
                                Some((p, fd, (st.st_dev, st.st_ino)))
                            })
                            .collect();
                        let checks = checks
                            .into_iter()
                            .map(|check| {
                                let matched = client::raw_path(&check.0)
                                    .and_then(scanner::open_directory)
                                    .and_then(|fd| rustix::fs::fstat(&fd).map_err(io::Error::from))
                                    .is_ok_and(|st| (st.st_dev, st.st_ino) == check.1);
                                (check, matched)
                            })
                            .collect();
                        ProbedRoot {
                            meta: d.meta,
                            edges,
                            checks,
                        }
                    });
                Done::Probe(key, result, epoch)
            }
            Task::Open {
                id,
                path,
                expected,
                policy,
                mounts,
            } => {
                let result = DirectoryScan::open(&path, policy, &mounts).and_then(|scan| {
                    if !scanner::same_identity(expected, scan.meta.identity) {
                        return Err(io::Error::other("directory identity changed"));
                    }
                    let result = (scan.meta, scan.descriptor()?, scan.local);
                    scans.insert(id, scan);
                    Ok(result)
                });
                Done::Open(id, result)
            }
            Task::Slice(id) => {
                let result = scans
                    .get_mut(&id)
                    .map(DirectoryScan::slice)
                    .ok_or_else(|| io::Error::other("missing scan cursor"));
                if result.as_ref().is_ok_and(|b| b.finished) {
                    scans.remove(&id);
                }
                Done::Slice(id, result)
            }
            Task::Edit {
                dest,
                source,
                mounts,
            } => {
                let stat = |s: StatEntry| {
                    let value =
                        scanner::restat(&s.path, s.identity, &s.key.name, s.policy, &mounts);
                    StatResult { key: s.key, value }
                };
                Done::Edit(stat(dest), Box::new(source.map(stat)))
            }
            Task::Close(id) => {
                scans.remove(&id);
                Done::Close(id)
            }
        };
        if results.send((index, done)).is_err() {
            break;
        }
        client::wake(&waker);
    }
}
struct Lane {
    tx: mpsc::SyncSender<Task>,
    busy: bool,
    active: usize,
    max_active: usize,
    jobs: Scheduler,
    probes: VecDeque<ProbeKey>,
    edits: VecDeque<EntryKey>,
    closes: VecDeque<DirId>,
    burst: usize,
    next_background: Instant,
}
impl Lane {
    fn new(
        index: usize,
        results: mpsc::SyncSender<(usize, Done)>,
        waker: UnixStream,
    ) -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name(
                if index == 0 {
                    "mosaic-index-local"
                } else {
                    "mosaic-index-remote"
                }
                .into(),
            )
            .spawn(move || scan_lane(rx, results, waker, index))?;
        Ok(Self {
            tx,
            busy: false,
            active: 0,
            max_active: if index == 0 { 16 } else { 4 },
            jobs: Scheduler::new(MAX_QUEUE),
            probes: VecDeque::new(),
            edits: VecDeque::new(),
            closes: VecDeque::new(),
            burst: 0,
            next_background: Instant::now(),
        })
    }
    fn send(&mut self, task: Task) -> io::Result<()> {
        self.tx.try_send(task).map_err(io::Error::other)?;
        self.busy = true;
        Ok(())
    }
}
struct Cursor {
    scan_generation: Generation,
    lane: usize,
    priority: Priority,
    watched: bool,
    finished: bool,
    problem: Option<Reason>,
    unwatched_link: bool,
    invalidated: bool,
    barrier: Option<HashSet<EntryKey>>,
}
struct Row {
    root: Root,
    id: Option<DirId>,
    latest: Snapshot,
    sent: Option<Snapshot>,
    edge_ok: bool,
    checking: bool,
    recheck: Instant,
}
struct Subscription {
    generation: u64,
    rows: HashMap<Vec<u8>, Row>,
}
struct Peer {
    stream: UnixStream,
    reader: FrameReader,
    writer: FrameWriter,
    subs: HashMap<u64, Subscription>,
    blocked_since: Option<Instant>,
}
impl Peer {
    fn new(stream: UnixStream) -> Self {
        Self {
            stream,
            reader: FrameReader::default(),
            writer: FrameWriter::default(),
            subs: HashMap::new(),
            blocked_since: None,
        }
    }
    fn roots(&self) -> usize {
        self.subs.values().map(|s| s.rows.len()).sum()
    }
}
fn unknown(reason: Option<Reason>, work: WorkState) -> Snapshot {
    Snapshot {
        last: None,
        partial: None,
        freshness: Freshness::Stale,
        completeness: Completeness::Unknown,
        work,
        reason,
        generation: 0,
    }
}

struct Actor {
    store: Store,
    mounts: Arc<MountTable>,
    watch: Option<Watches>,
    lanes: [Lane; 2],
    results: mpsc::Receiver<(usize, Done)>,
    waker: UnixStream,
    peers: HashMap<u64, Peer>,
    next_peer: u64,
    cursors: HashMap<DirId, Cursor>,
    opening: HashMap<DirId, Priority>,
    invalid_open: HashSet<DirId>,
    probes: HashSet<ProbeKey>,
    edits: HashMap<EntryKey, PendingEdit>,
    edit_flight: HashSet<EntryKey>,
    moves: HashMap<u32, Vec<(EntryKey, Instant)>>,
    dirty: HashSet<DirId>,
    publish_needed: bool,
    next_publish: Instant,
    next_mount: Instant,
    edge_epoch: u64,
    edge_pending: HashMap<Vec<u8>, EdgeStamp>,
    next_root_check: Instant,
    started: bool,
    #[cfg(test)]
    kernel_losses: usize,
}
fn store_full(error: &io::Error) -> bool {
    let mut cause = error.get_ref().map(|e| e as &dyn std::error::Error);
    while let Some(e) = cause {
        if matches!(e.downcast_ref::<rusqlite::Error>(),Some(rusqlite::Error::SqliteFailure(code,_)) if code.code==rusqlite::ErrorCode::DiskFull)
        {
            return true;
        }
        cause = e.source();
    }
    false
}

impl Actor {
    fn new(store: Store) -> io::Result<Self> {
        let (waker, wake_tx) = UnixStream::pair()?;
        waker.set_nonblocking(true)?;
        wake_tx.set_nonblocking(true)?;
        let (tx, results) = mpsc::sync_channel(2);
        let lanes = [
            Lane::new(0, tx.clone(), wake_tx.try_clone()?)?,
            Lane::new(1, tx, wake_tx)?,
        ];
        Ok(Self {
            store,
            mounts: Arc::new(MountTable::read()?),
            watch: Watches::new(super::watch::MAX_WATCHES).ok(),
            lanes,
            results,
            waker,
            peers: HashMap::new(),
            next_peer: 1,
            cursors: HashMap::new(),
            opening: HashMap::new(),
            invalid_open: HashSet::new(),
            probes: HashSet::new(),
            edits: HashMap::new(),
            edit_flight: HashSet::new(),
            moves: HashMap::new(),
            dirty: HashSet::new(),
            publish_needed: false,
            next_publish: Instant::now(),
            next_mount: Instant::now() + RECHECK_MOUNTS,
            edge_epoch: 0,
            edge_pending: HashMap::new(),
            next_root_check: Instant::now(),
            started: false,
            #[cfg(test)]
            kernel_losses: 0,
        })
    }
    fn lane_for(&self, path: &Path) -> usize {
        usize::from(!self.mounts.is_local(path))
    }
    fn touch(&mut self, id: DirId) {
        if let Ok(ids) = self.store.ancestors(id) {
            self.dirty.extend(ids);
        } else {
            self.dirty.insert(id);
        }
        self.publish_needed = true;
    }
    fn schedule(&mut self, id: DirId, priority: Priority) -> io::Result<()> {
        if let Some(p) = self.opening.get_mut(&id) {
            *p = (*p).max(priority);
            return Ok(());
        }
        if let Some(c) = self.cursors.get_mut(&id) {
            c.priority = c.priority.max(priority);
            if !c.finished {
                self.lanes[c.lane].jobs.push(id, c.priority, true);
            }
            return Ok(());
        }
        for lane in &mut self.lanes {
            if lane.jobs.contains(id) {
                lane.jobs.push(id, priority, false);
                return Ok(());
            }
        }
        if !self.store.directory_pending(id)? {
            return Ok(());
        }
        if let Some(path) = self.store.path(id)? {
            let lane = self.lane_for(&path);
            self.lanes[lane].jobs.push(id, priority, false);
        }
        Ok(())
    }
    fn adjust_priority(&mut self, id: DirId) {
        let priority = self
            .peers
            .values()
            .flat_map(|p| p.subs.values())
            .flat_map(|s| s.rows.values())
            .filter(|row| row.id == Some(id))
            .map(|row| row.root.priority)
            .max()
            .unwrap_or(Priority::Recent);
        if let Some(p) = self.opening.get_mut(&id) {
            *p = priority;
        }
        if let Some(c) = self.cursors.get_mut(&id) {
            c.priority = priority;
        }
        for lane in &mut self.lanes {
            lane.jobs.set_priority(id, priority);
        }
    }
    fn remove_peer(&mut self, id: u64) {
        if let Some(peer) = self.peers.remove(&id) {
            let ids: HashSet<_> = peer
                .subs
                .values()
                .flat_map(|s| s.rows.values())
                .filter_map(|row| row.id)
                .collect();
            for dir in ids {
                self.adjust_priority(dir);
            }
            self.prune_edges();
        }
    }
    fn edge_parents(path: &Path) -> Vec<Vec<u8>> {
        path.ancestors()
            .skip(1)
            .map(|p| p.as_os_str().as_bytes().to_vec())
            .collect()
    }
    fn covered(&self, path: &Path) -> bool {
        let parents = Self::edge_parents(path);
        parents.len() <= MAX_EDGE_CHAIN
            && parents.iter().all(|p| {
                !self.edge_pending.contains_key(p)
                    && self.watch.as_ref().is_some_and(|w| w.has_edge(p))
            })
    }
    fn probe_task(&self, key: ProbeKey) -> io::Result<Task> {
        let path = client::raw_path(&key.path)?;
        let mut parents = Self::edge_parents(path);
        parents.truncate(MAX_EDGE_CHAIN);
        let checks: Vec<_> = parents
            .iter()
            .filter_map(|p| {
                self.edge_pending
                    .get(p)
                    .copied()
                    .map(|stamp| (p.clone(), stamp))
            })
            .take(EDGE_BATCH)
            .collect();
        let missing = parents
            .into_iter()
            .filter(|p| {
                self.mounts
                    .is_local(Path::new(std::ffi::OsStr::from_bytes(p)))
                    && !self.watch.as_ref().is_some_and(|w| w.has_edge(p))
            })
            .take(EDGE_BATCH)
            .collect();
        Ok(Task::Probe(
            key,
            self.mounts.clone(),
            missing,
            checks,
            self.edge_epoch,
        ))
    }
    fn prune_edges(&mut self) {
        if let Some(watch) = &mut self.watch {
            let used: HashSet<_> = self
                .peers
                .values()
                .flat_map(|p| p.subs.values())
                .flat_map(|s| s.rows.values())
                .flat_map(|r| {
                    Self::edge_parents(Path::new(std::ffi::OsStr::from_bytes(&r.root.path)))
                        .into_iter()
                        .take(MAX_EDGE_CHAIN)
                })
                .collect();
            watch.retain_edges(|p| used.contains(p));
            self.edge_pending.retain(|p, _| used.contains(p));
        }
    }
    fn invalidate_edge(&mut self, prefix: &Path) -> io::Result<()> {
        let mut keys = Vec::new();
        for row in self
            .peers
            .values_mut()
            .flat_map(|p| p.subs.values_mut())
            .flat_map(|s| s.rows.values_mut())
        {
            if client::raw_path(&row.root.path)?.starts_with(prefix) {
                row.edge_ok = false;
                row.checking = true;
                row.latest.freshness = Freshness::Stale;
                row.latest.reason = Some(Reason::Changed);
                row.latest.work = WorkState::Queued;
                keys.push(ProbeKey {
                    path: row.root.path.clone(),
                    policy: row.root.policy,
                });
            }
        }
        if keys.is_empty() {
            return Ok(());
        }
        self.edge_epoch = self.edge_epoch.wrapping_add(1);
        if let Some(watch) = &mut self.watch {
            watch.retain_edges(|p| !Path::new(std::ffi::OsStr::from_bytes(p)).starts_with(prefix));
            self.edge_pending
                .retain(|p, _| !Path::new(std::ffi::OsStr::from_bytes(p)).starts_with(prefix));
        }
        self.publish_needed = true;
        for key in keys {
            self.probe(key)?;
        }
        Ok(())
    }
    fn recheck_uncovered(&mut self) -> io::Result<()> {
        let now = Instant::now();
        if now < self.next_root_check {
            return Ok(());
        }
        self.next_root_check = now + Duration::from_secs(1);
        let mut keys = Vec::new();
        for row in self
            .peers
            .values_mut()
            .flat_map(|p| p.subs.values_mut())
            .flat_map(|s| s.rows.values_mut())
            .filter(|r| !r.edge_ok && !r.checking && r.recheck <= now)
            .take(64)
        {
            row.checking = true;
            row.recheck = now + ROOT_RECHECK;
            keys.push(ProbeKey {
                path: row.root.path.clone(),
                policy: row.root.policy,
            });
        }
        for key in keys {
            self.probe(key)?;
        }
        Ok(())
    }
    fn probe(&mut self, key: ProbeKey) -> io::Result<()> {
        if self.probes.contains(&key) {
            return Ok(());
        }
        if self.probes.len() >= MAX_PROBES {
            return Err(io::Error::other("probe queue limit"));
        }
        let lane = self.lane_for(client::raw_path(&key.path)?);
        self.probes.insert(key.clone());
        self.lanes[lane].probes.push_back(key);
        Ok(())
    }
    fn add_peer(&mut self, stream: UnixStream) -> io::Result<()> {
        if self.peers.len() >= MAX_PEERS || !client::peer_is_self(&stream) {
            return Ok(());
        }
        stream.set_nonblocking(true)?;
        let id = self.next_peer;
        self.next_peer = self
            .next_peer
            .checked_add(1)
            .ok_or_else(|| io::Error::other("peer id overflow"))?;
        self.peers.insert(id, Peer::new(stream));
        Ok(())
    }
    fn request(&mut self, peer_id: u64, request: Request) -> io::Result<()> {
        request.validate()?;
        match request {
            Request::Subscribe {
                id,
                generation,
                roots,
            } => {
                let global = self.peers.values().map(Peer::roots).sum::<usize>();
                let Some(peer) = self.peers.get(&peer_id) else {
                    return Ok(());
                };
                let prior = peer.subs.get(&id);
                if prior.is_some_and(|s| s.generation > generation) {
                    return Ok(());
                }
                let replace = prior.is_some_and(|s| s.generation != generation);
                let old_dirs: Vec<_> = if replace {
                    prior
                        .into_iter()
                        .flat_map(|s| s.rows.values())
                        .filter_map(|r| r.id)
                        .collect()
                } else {
                    Vec::new()
                };
                let removed = if replace {
                    prior.map_or(0, |s| s.rows.len())
                } else {
                    0
                };
                let added = roots
                    .iter()
                    .filter(|r| replace || prior.is_none_or(|s| !s.rows.contains_key(&r.path)))
                    .count();
                if peer.roots().saturating_sub(removed) + added > MAX_ACTIVE_ROOTS
                    || global.saturating_sub(removed) + added > MAX_ALL_ROOTS
                    || peer.subs.len() >= MAX_SUBSCRIPTIONS && prior.is_none()
                {
                    return Err(io::Error::other("subscription limit"));
                }
                let mut rows = Vec::new();
                for root in roots {
                    let cached = self
                        .store
                        .lookup_cached(client::raw_path(&root.path)?, root.policy)?;
                    let (dir, mut snapshot) = cached
                        .map_or((None, unknown(None, WorkState::Queued)), |(d, s)| {
                            (Some(d), s)
                        });
                    // Warm values are available immediately, but the absolute
                    // path must be resolved asynchronously before certification.
                    self.probe(ProbeKey {
                        path: root.path.clone(),
                        policy: root.policy,
                    })?;
                    snapshot.freshness = Freshness::Stale;
                    snapshot.reason = Some(Reason::Changed);
                    if let Some(d) = dir
                        && snapshot.work != WorkState::Idle
                    {
                        self.schedule(d, root.priority)?;
                    }
                    rows.push((
                        root.path.clone(),
                        Row {
                            root,
                            id: dir,
                            latest: snapshot,
                            sent: None,
                            edge_ok: false,
                            checking: true,
                            recheck: Instant::now() + ROOT_RECHECK,
                        },
                    ));
                }
                let peer = self.peers.get_mut(&peer_id).expect("peer");
                if replace {
                    peer.subs.remove(&id);
                }
                let sub = peer.subs.entry(id).or_insert_with(|| Subscription {
                    generation,
                    rows: HashMap::new(),
                });
                sub.rows.extend(rows);
                self.publish_needed = true;
                self.started = true;
                for dir in old_dirs {
                    self.adjust_priority(dir);
                }
                self.prune_edges();
            }
            Request::Unsubscribe { id, generation } => {
                let mut dirs = Vec::new();
                if let Some(peer) = self.peers.get_mut(&peer_id)
                    && peer
                        .subs
                        .get(&id)
                        .is_some_and(|s| s.generation == generation)
                    && let Some(removed) = peer.subs.remove(&id)
                {
                    dirs.extend(removed.rows.into_values().filter_map(|row| row.id));
                }
                for dir in dirs {
                    self.adjust_priority(dir);
                }
                self.prune_edges();
            }
            Request::Promote {
                id,
                generation,
                roots,
            } => {
                let mut promote = Vec::new();
                if let Some(sub) = self
                    .peers
                    .get_mut(&peer_id)
                    .and_then(|p| p.subs.get_mut(&id))
                    .filter(|s| s.generation == generation)
                {
                    for root in roots {
                        if let Some(row) = sub.rows.get_mut(&root.path) {
                            row.root.priority = root.priority;
                            if let Some(id) = row.id {
                                promote.push((id, root.priority));
                            }
                        }
                    }
                }
                for (id, _p) in promote {
                    self.adjust_priority(id);
                }
            }
            Request::Invalidate { paths } => {
                for p in paths {
                    self.invalidate_path(&p)?;
                }
            }
            Request::Verify { parent } => self.invalidate_path(&parent)?,
        }
        Ok(())
    }
    fn invalidate_path(&mut self, p: &[u8]) -> io::Result<()> {
        for policy in [MountPolicy::SameMount, MountPolicy::IncludeMounts] {
            if let Some((id, _)) = self.store.lookup_cached(client::raw_path(p)?, policy)? {
                self.store.mark_stale(id, Reason::Changed)?;
                self.touch(id);
                self.schedule(id, Priority::Visible)?;
            }
        }
        Ok(())
    }
    fn collect_requests(&mut self) {
        let mut requests = Vec::new();
        let mut dead = Vec::new();
        for (&id, peer) in &mut self.peers {
            match peer.reader.read::<Request>(&mut peer.stream) {
                Ok(r) => requests.extend(r.into_iter().map(|r| (id, r))),
                Err(_) => dead.push(id),
            }
            if peer.writer.flush(&mut peer.stream).is_err() {
                dead.push(id);
            }
        }
        for id in dead {
            self.remove_peer(id);
        }
        for (id, request) in requests {
            if self.peers.contains_key(&id) && self.request(id, request).is_err() {
                self.remove_peer(id);
            }
        }
    }
    fn publish(&mut self) {
        if !self.publish_needed || Instant::now() < self.next_publish {
            return;
        }
        self.next_publish = Instant::now() + PUBLISH;
        let affected = std::mem::take(&mut self.dirty);
        let mut pending = false;
        let mut dead = Vec::new();
        let mut blocked = HashSet::new();
        for id in self
            .edits
            .values()
            .flat_map(|e| {
                std::iter::once(e.edit.key.dir).chain(e.edit.source.as_ref().map(|s| s.dir))
            })
            .chain(self.edit_flight.iter().map(|k| k.dir))
            .chain(self.moves.values().flatten().map(|(k, _)| k.dir))
        {
            if let Ok(ancestors) = self.store.ancestors(id) {
                blocked.extend(ancestors);
            }
        }
        for (&peer_id, peer) in &mut self.peers {
            for (&id, sub) in &mut peer.subs {
                for row in sub.rows.values_mut() {
                    if row.id.is_some_and(|d| affected.contains(&d))
                        && let Some(d) = row.id
                    {
                        if blocked.contains(&d) {
                            // Interim deltas never replace the last value shown to UI.
                            if let Some(sent) = row.sent {
                                row.latest.last = sent.last.or(row.latest.last);
                            }
                            row.latest.freshness = Freshness::Stale;
                            row.latest.reason = Some(Reason::Changed);
                            row.latest.work = WorkState::Queued;
                        } else if let Ok(s) = self.store.lookup(d) {
                            row.latest = s;
                        }
                    }
                }
                for row in sub.rows.values_mut() {
                    if !row.edge_ok && row.latest.freshness == Freshness::Verified {
                        row.latest.freshness = Freshness::Stale;
                        row.latest.reason = Some(if row.checking {
                            Reason::Changed
                        } else {
                            Reason::Unwatched
                        });
                    }
                }
                let mut keys: Vec<_> = sub
                    .rows
                    .iter()
                    .filter(|(_, r)| r.sent != Some(r.latest))
                    .map(|(p, _)| p.clone())
                    .collect();
                keys.sort();
                for keys in keys.chunks(32) {
                    let rows = keys
                        .iter()
                        .filter_map(|p| sub.rows.get(p).map(|r| (p.clone(), r.latest)))
                        .collect();
                    match peer.writer.push(&Reply::Batch {
                        id,
                        generation: sub.generation,
                        rows,
                    }) {
                        Ok(()) => {
                            for p in keys {
                                if let Some(row) = sub.rows.get_mut(p) {
                                    row.sent = Some(row.latest);
                                }
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            pending = true;
                            peer.blocked_since.get_or_insert_with(Instant::now);
                            break;
                        }
                        Err(_) => {
                            dead.push(peer_id);
                            break;
                        }
                    }
                }
            }
            if peer.writer.is_empty() {
                peer.blocked_since = None;
            } else if peer
                .blocked_since
                .is_some_and(|t| t.elapsed() > Duration::from_secs(5))
            {
                dead.push(peer_id);
            }
        }
        for id in dead {
            self.remove_peer(id);
        }
        self.publish_needed = pending;
    }
    fn enqueue_edit(&mut self, edit: Edit) -> io::Result<()> {
        if !self.edits.contains_key(&edit.key) && self.edits.len() >= MAX_EDITS {
            return self.event_loss();
        }
        // An ordinary modify after a move must not erase the move source.
        let now = Instant::now();
        if let Some(existing) = self.edits.get_mut(&edit.key) {
            if edit.source.is_some() {
                existing.edit.source = edit.source;
            }
            existing.due =
                (now + Duration::from_millis(25)).min(existing.first + Duration::from_millis(100));
            return Ok(());
        }
        self.touch(edit.key.dir);
        if let Some(src) = &edit.source {
            self.touch(src.dir);
        }
        let Some(path) = self.store.path(edit.key.dir)? else {
            return Ok(());
        };
        let lane = self.lane_for(&path);
        self.lanes[lane].edits.push_back(edit.key.clone());
        self.edits.insert(
            edit.key.clone(),
            PendingEdit {
                edit,
                first: now,
                due: now + Duration::from_millis(25),
            },
        );
        Ok(())
    }
    fn event_loss(&mut self) -> io::Result<()> {
        self.edits.clear();
        self.moves.clear();
        for lane in &mut self.lanes {
            lane.edits.clear();
        }
        self.store.mark_all_stale(Reason::Overflow)?;
        for (&id, c) in &mut self.cursors {
            c.invalidated = true;
            c.barrier = None;
            // mark_all_stale resets self work/generation state. The old cursor
            // is no longer allowed to publish data; use an empty recovery
            // generation solely to close its invalidated scan safely.
            if self.store.path(id)?.is_some() {
                c.scan_generation = self.store.begin_directory(id)?;
            }
        }
        self.invalid_open.extend(self.opening.keys().copied()); // only genuinely pre-loss opens
        self.invalidate_edge(Path::new("/"))?;
        let ids: Vec<_> = self
            .peers
            .values()
            .flat_map(|p| p.subs.values())
            .flat_map(|s| s.rows.values())
            .filter_map(|r| r.id)
            .collect();
        self.dirty.extend(ids);
        self.publish_needed = true;
        Ok(())
    }
    fn read_events(&mut self) -> io::Result<()> {
        let Some(watch) = &mut self.watch else {
            return Ok(());
        };
        let events = match watch.drain() {
            Events::Lost { kernel } => {
                #[cfg(test)]
                if kernel {
                    self.kernel_losses += 1;
                }
                #[cfg(not(test))]
                let _ = kernel;
                return self.event_loss();
            }
            Events::Batch(e) => e,
        };
        for event in events {
            let mask = event.mask;
            if let Some(parent) = event.edge_parent {
                let parent = client::raw_path(&parent)?;
                if event.name.is_empty() {
                    if mask.intersects(
                        ReadFlags::UNMOUNT
                            | ReadFlags::DELETE_SELF
                            | ReadFlags::IGNORED
                            | ReadFlags::MOVE_SELF
                            | ReadFlags::ATTRIB,
                    ) {
                        self.invalidate_edge(parent)?;
                    }
                } else if mask.intersects(
                    ReadFlags::CREATE
                        | ReadFlags::DELETE
                        | ReadFlags::MOVED_FROM
                        | ReadFlags::MOVED_TO
                        | ReadFlags::ATTRIB,
                ) {
                    let path = parent.join(std::ffi::OsStr::from_bytes(&event.name));
                    self.invalidate_edge(&path)?;
                }
                continue;
            }
            if event.name.is_empty() {
                if mask.intersects(
                    ReadFlags::UNMOUNT
                        | ReadFlags::DELETE_SELF
                        | ReadFlags::IGNORED
                        | ReadFlags::ATTRIB,
                ) {
                    self.store.mark_stale(event.dir, Reason::Disconnected)?;
                    if let Some(c) = self.cursors.get_mut(&event.dir) {
                        c.invalidated = true;
                    }
                    self.touch(event.dir);
                    self.schedule(event.dir, Priority::Recent)?;
                }
                // MOVE_SELF is reconciled via the watched parent's cookie. A root
                // without known parent is explicitly probed for path rebinding.
                if mask.contains(ReadFlags::MOVE_SELF)
                    && !self
                        .store
                        .parent(event.dir)?
                        .is_some_and(|p| self.watch.as_ref().is_some_and(|w| w.has_dir(p)))
                {
                    self.store.mark_stale(event.dir, Reason::Changed)?;
                    self.touch(event.dir);
                    let keys: Vec<_> = self
                        .peers
                        .values()
                        .flat_map(|p| p.subs.values())
                        .flat_map(|s| s.rows.values())
                        .filter(|r| r.id == Some(event.dir))
                        .map(|r| ProbeKey {
                            path: r.root.path.clone(),
                            policy: r.root.policy,
                        })
                        .collect();
                    for k in keys {
                        self.probe(k)?;
                    }
                }
                continue;
            }
            let key = EntryKey {
                dir: event.dir,
                name: event.name,
            };
            if mask.contains(ReadFlags::MOVED_FROM) && event.cookie != 0 {
                if self.moves.len() >= MAX_EDITS {
                    self.event_loss()?;
                    continue;
                }
                self.moves
                    .entry(event.cookie)
                    .or_default()
                    .push((key, Instant::now() + MOVE_WAIT));
                continue;
            }
            let mut source = None;
            if mask.contains(ReadFlags::MOVED_TO) && event.cookie != 0 {
                let policy = self.store.policy(key.dir)?;
                if let Some(sources) = self.moves.get_mut(&event.cookie)
                    && let Some(index) = sources
                        .iter()
                        .position(|(s, _)| self.store.policy(s.dir).is_ok_and(|p| p == policy))
                {
                    source = Some(sources.swap_remove(index).0);
                }
                if self.moves.get(&event.cookie).is_some_and(Vec::is_empty) {
                    self.moves.remove(&event.cookie);
                }
            }
            self.enqueue_edit(Edit { key, source })?;
        }
        Ok(())
    }
    fn expire_moves(&mut self) -> io::Result<()> {
        let now = Instant::now();
        let mut expired = Vec::new();
        self.moves.retain(|_, moves| {
            moves.retain(|(e, until)| {
                if *until <= now {
                    expired.push(e.clone());
                    false
                } else {
                    true
                }
            });
            !moves.is_empty()
        });
        for key in expired {
            self.enqueue_edit(Edit { key, source: None })?;
        }
        Ok(())
    }
    fn stat_entry(&self, key: EntryKey) -> io::Result<Option<StatEntry>> {
        let Some(path) = self.store.path(key.dir)? else {
            return Ok(None);
        };
        Ok(Some(StatEntry {
            identity: self.store.identity(key.dir)?,
            policy: self.store.policy(key.dir)?,
            path,
            key,
        }))
    }
    fn dispatch(&mut self, lane: usize) -> io::Result<()> {
        if self.lanes[lane].busy {
            return Ok(());
        }
        if let Some(id) = self.lanes[lane].closes.pop_front() {
            return self.lanes[lane].send(Task::Close(id));
        }
        let prefer_scan = self.lanes[lane].burst >= 4;
        if !prefer_scan {
            if let Some(key) = self.lanes[lane].probes.pop_front() {
                self.lanes[lane].burst += 1;
                let task = self.probe_task(key)?;
                return self.lanes[lane].send(task);
            }
            if self.dispatch_edit(lane)? {
                return Ok(());
            }
        }
        let allow_new = self.lanes[lane].active < self.lanes[lane].max_active;
        let allow_background = Instant::now() >= self.lanes[lane].next_background;
        while let Some(job) = self.lanes[lane]
            .jobs
            .pop_filtered(allow_new, allow_background)
        {
            if job.active {
                if self.cursors.get(&job.id).is_some_and(|c| !c.finished) {
                    self.lanes[lane].burst = 0;
                    if job.priority < Priority::Open {
                        self.lanes[lane].next_background = Instant::now()
                            + Duration::from_millis(if job.priority == Priority::Background {
                                20
                            } else {
                                8
                            });
                    }
                    return self.lanes[lane].send(Task::Slice(job.id));
                }
                continue;
            }
            if self.opening.contains_key(&job.id) || self.cursors.contains_key(&job.id) {
                continue;
            }
            let Some(path) = self.store.path(job.id)? else {
                continue;
            };
            if !self.store.directory_pending(job.id)? {
                continue;
            }
            let actual_lane = self.lane_for(&path);
            if actual_lane != lane {
                self.lanes[actual_lane]
                    .jobs
                    .push(job.id, job.priority, false);
                continue;
            }
            let expected = self.store.identity(job.id)?;
            let policy = self.store.policy(job.id)?;
            self.opening.insert(job.id, job.priority);
            self.lanes[lane].burst = 0;
            return self.lanes[lane].send(Task::Open {
                id: job.id,
                path,
                expected,
                policy,
                mounts: self.mounts.clone(),
            });
        }
        if let Some(key) = self.lanes[lane].probes.pop_front() {
            self.lanes[lane].burst = 0;
            let task = self.probe_task(key)?;
            return self.lanes[lane].send(task);
        }
        self.dispatch_edit(lane)?;
        Ok(())
    }
    fn dispatch_edit(&mut self, lane: usize) -> io::Result<bool> {
        let count = self.lanes[lane].edits.len();
        for _ in 0..count {
            let Some(key) = self.lanes[lane].edits.pop_front() else {
                break;
            };
            let Some(pending) = self.edits.get(&key) else {
                continue;
            };
            // Never apply an event before all older buffered entries in either
            // participant's directory scan have been observed. Otherwise a
            // later scan entry can resurrect an already deleted name.
            if pending.due > Instant::now()
                || self.cursors.get(&key.dir).is_some_and(|c| !c.finished)
                || pending
                    .edit
                    .source
                    .as_ref()
                    .is_some_and(|src| self.cursors.get(&src.dir).is_some_and(|c| !c.finished))
            {
                self.lanes[lane].edits.push_back(key);
                continue;
            }
            let edit = self.edits.remove(&key).expect("queued edit").edit;
            let Some(dest) = self.stat_entry(key.clone())? else {
                continue;
            };
            let source = match edit.source {
                Some(key) => self.stat_entry(key)?,
                None => None,
            };
            self.edit_flight.insert(key);
            if let Some(s) = &source {
                self.edit_flight.insert(s.key.clone());
            }
            self.lanes[lane].burst += 1;
            self.lanes[lane].send(Task::Edit {
                dest,
                source,
                mounts: self.mounts.clone(),
            })?;
            return Ok(true);
        }
        Ok(false)
    }
    fn process_results(&mut self) -> io::Result<()> {
        client::drain_wake(&self.waker);
        while let Ok((lane, done)) = self.results.try_recv() {
            self.lanes[lane].busy = false;
            match done {
                Done::Probe(key, result, epoch) => {
                    self.probes.remove(&key);
                    // A change during descriptor/watch transfer requires another
                    // secure absolute resolution. No stale descriptor is certified.
                    if epoch != self.edge_epoch {
                        self.probe(key)?;
                        continue;
                    }
                    let active = self
                        .peers
                        .values()
                        .flat_map(|p| p.subs.values())
                        .flat_map(|s| s.rows.values())
                        .any(|r| r.root.path == key.path && r.root.policy == key.policy);
                    let mut installed = false;
                    let mut bad = Vec::new();
                    let result = result.map(|probed| {
                        if active {
                            for ((path, expected), matched) in probed.checks {
                                if self.edge_pending.get(&path) == Some(&expected) {
                                    if matched {
                                        self.edge_pending.remove(&path);
                                    } else {
                                        bad.push(path);
                                    }
                                }
                            }
                            for (path, fd, stamp) in probed.edges {
                                if self
                                    .watch
                                    .as_mut()
                                    .is_some_and(|w| w.track_edge(&fd, path.clone()))
                                {
                                    self.edge_pending.insert(path, stamp);
                                    installed = true;
                                }
                            }
                        }
                        probed.meta
                    });
                    if !bad.is_empty() {
                        for path in bad {
                            self.invalidate_edge(client::raw_path(&path)?)?;
                        }
                        self.probe(key)?;
                        continue;
                    }
                    if installed
                        || active
                            && result.is_ok()
                            && Self::edge_parents(client::raw_path(&key.path)?)
                                .iter()
                                .any(|p| self.edge_pending.contains_key(p))
                    {
                        // The watch was installed from a pinned descriptor. A
                        // second asynchronous path-to-inode check is mandatory.
                        self.probe(key)?;
                        continue;
                    }
                    let edge_ok = self.covered(client::raw_path(&key.path)?);
                    let bound = result.and_then(|m| {
                        self.store
                            .resolve(client::raw_path(&key.path)?, m, key.policy)
                    });
                    match bound {
                        Ok(id) => {
                            let snapshot = self.store.lookup(id)?;
                            let mut priority = Priority::Background;
                            for row in self
                                .peers
                                .values_mut()
                                .flat_map(|p| p.subs.values_mut())
                                .flat_map(|s| s.rows.values_mut())
                                .filter(|r| r.root.path == key.path && r.root.policy == key.policy)
                            {
                                row.id = Some(id);
                                row.latest = snapshot;
                                row.edge_ok = edge_ok;
                                row.checking = false;
                                row.recheck = Instant::now() + ROOT_RECHECK;
                                priority = priority.max(row.root.priority);
                            }
                            self.publish_needed = true;
                            if snapshot.freshness != Freshness::Verified
                                && snapshot.work == WorkState::Idle
                            {
                                self.store.mark_stale(id, Reason::Changed)?;
                                self.touch(id);
                            }
                            self.schedule(id, priority)?;
                        }
                        Err(e) => {
                            let reason = if e.kind() == io::ErrorKind::Unsupported {
                                Reason::Virtual
                            } else {
                                scanner::reason(&e)
                            };
                            for row in self
                                .peers
                                .values_mut()
                                .flat_map(|p| p.subs.values_mut())
                                .flat_map(|s| s.rows.values_mut())
                                .filter(|r| r.root.path == key.path && r.root.policy == key.policy)
                            {
                                row.latest.freshness = Freshness::Stale;
                                row.latest.work = WorkState::Idle;
                                row.latest.reason = Some(reason);
                                row.latest.completeness = Completeness::Unknown;
                                row.id = None;
                                row.edge_ok = false;
                                row.checking = false;
                                row.recheck = Instant::now() + ROOT_RECHECK;
                            }
                            self.publish_needed = true;
                        }
                    }
                }
                Done::Open(id, result) => {
                    let priority = self.opening.remove(&id).unwrap_or(Priority::Background);
                    let invalidated = self.invalid_open.remove(&id);
                    match result {
                        Ok((meta, fd, local)) => {
                            self.lanes[lane].active += 1;
                            // The descriptor may finish opening after a subtree
                            // was detached. Close the worker cursor without
                            // starting an authoritative scan of an obsolete id.
                            if self.store.path(id)?.is_none() {
                                self.lanes[lane].closes.push_back(id);
                                continue;
                            }
                            let watched =
                                local && self.watch.as_mut().is_some_and(|w| w.track(&fd, id));
                            self.store.refresh_directory_meta(id, meta)?;
                            let scan_generation = self.store.begin_directory(id)?;
                            self.cursors.insert(
                                id,
                                Cursor {
                                    scan_generation,
                                    lane,
                                    priority,
                                    watched,
                                    finished: false,
                                    problem: None,
                                    unwatched_link: false,
                                    invalidated,
                                    barrier: None,
                                },
                            );
                            self.lanes[lane].jobs.push(id, priority, true);
                            self.touch(id);
                        }
                        Err(e) => {
                            if self.store.path(id)?.is_none() {
                                continue;
                            }
                            // Failed open is a finite partial observation, not an
                            // endlessly queued job. Parent repair can discover replacement.
                            let g = self.store.begin_directory(id)?;
                            self.store
                                .finish_directory(id, g, false, Some(scanner::reason(&e)))?;
                            self.touch(id);
                            if let Some(parent) = self.store.parent(id)?
                                && e.kind() == io::ErrorKind::NotFound
                            {
                                self.store.mark_stale(parent, Reason::Changed)?;
                                self.touch(parent);
                                self.schedule(parent, Priority::Recent)?;
                            }
                        }
                    }
                }
                Done::Slice(id, result) => {
                    let Some(c) = self.cursors.get_mut(&id) else {
                        continue;
                    };
                    match result {
                        Ok(batch) => {
                            let mut unwatched_link = batch.unwatched_link;
                            let mut linked_checks = Vec::new();
                            for (name, fd) in batch.links {
                                if self
                                    .watch
                                    .as_mut()
                                    .is_some_and(|w| w.track_link(&fd, id, name.clone()))
                                {
                                    linked_checks.push(EntryKey { dir: id, name });
                                } else {
                                    unwatched_link = true;
                                }
                            }
                            c.unwatched_link |= unwatched_link;
                            let scan_generation = c.scan_generation;
                            let pr = c.priority;
                            if !c.invalidated {
                                match self
                                    .store
                                    .observe_batch(id, scan_generation, &batch.entries)
                                {
                                    Ok(children) => {
                                        for (_, child) in children {
                                            if !self.cursors.contains_key(&child)
                                                && !self.opening.contains_key(&child)
                                            {
                                                self.schedule(child, pr.min(Priority::Open))?;
                                            }
                                        }
                                    }
                                    Err(_) => {
                                        if let Some(c) = self.cursors.get_mut(&id) {
                                            c.problem = Some(Reason::Limit);
                                            c.invalidated = true;
                                        }
                                    }
                                }
                            }
                            let c = self.cursors.get_mut(&id).expect("cursor");
                            if let Some(reason) = batch.reason {
                                c.problem = Some(reason);
                            }
                            if let Some(meta) = batch.final_meta
                                && self.store.refresh_directory_meta(id, meta).is_err()
                            {
                                c.problem = Some(Reason::Changed);
                            }
                            if batch.finished {
                                c.finished = true;
                                self.lanes[lane].active = self.lanes[lane].active.saturating_sub(1);
                            } else {
                                self.lanes[lane].jobs.push(id, c.priority, true);
                            }
                            self.touch(id);
                            for key in linked_checks {
                                self.enqueue_edit(Edit { key, source: None })?;
                            }
                        }
                        Err(_) => {
                            c.finished = true;
                            c.problem = Some(Reason::Other);
                            self.lanes[lane].active = self.lanes[lane].active.saturating_sub(1);
                        }
                    }
                }
                Done::Edit(dest, source) => self.apply_edit(dest, *source)?,
                Done::Close(_id) => {
                    self.lanes[lane].active = self.lanes[lane].active.saturating_sub(1);
                }
            }
        }
        Ok(())
    }
    fn rebind(&mut self, prefix: &Path) -> io::Result<()> {
        let mut probes = Vec::new();
        for row in self
            .peers
            .values_mut()
            .flat_map(|p| p.subs.values_mut())
            .flat_map(|s| s.rows.values_mut())
        {
            let path = client::raw_path(&row.root.path)?;
            if !path.starts_with(prefix) {
                continue;
            }
            match self.store.lookup_cached(path, row.root.policy)? {
                Some((id, snapshot)) => {
                    row.id = Some(id);
                    row.latest = snapshot;
                }
                None => {
                    row.id = None;
                    row.latest.freshness = Freshness::Stale;
                    row.latest.completeness = Completeness::Unknown;
                    row.latest.reason = Some(Reason::Changed);
                    row.latest.work = WorkState::Queued;
                    probes.push(ProbeKey {
                        path: row.root.path.clone(),
                        policy: row.root.policy,
                    });
                }
            }
            self.publish_needed = true;
        }
        for key in probes {
            self.probe(key)?;
        }
        Ok(())
    }
    fn apply_edit(&mut self, dest: StatResult, source: Option<StatResult>) -> io::Result<()> {
        let mut ids = vec![dest.key.dir];
        if let Some(s) = &source
            && s.key.dir != dest.key.dir
        {
            ids.push(s.key.dir);
        }
        match self.apply_edit_inner(dest, source) {
            Err(e) if store_full(&e) => {
                // The failing transaction was rolled back. Retain the previous
                // last-good values, discard scan witnesses and defer automatic
                // retries. An explicit Verify/Invalidate can rescan after space
                // is available. If even cleanup fails, propagate the error.
                let parents: Vec<_> = ids
                    .iter()
                    .map(|&id| (id, self.cursors.get(&id).map(|c| c.scan_generation)))
                    .collect();
                self.store.defer_live_limit(&parents)?;
                for id in ids {
                    if let Some(c) = self.cursors.get_mut(&id) {
                        c.problem = Some(Reason::Limit);
                        c.invalidated = true;
                    }
                    self.touch(id);
                }
                Ok(())
            }
            result => result,
        }
    }
    fn apply_edit_inner(&mut self, dest: StatResult, source: Option<StatResult>) -> io::Result<()> {
        self.edit_flight.remove(&dest.key);
        if let Some(s) = &source {
            self.edit_flight.remove(&s.key);
        }
        for c in self.cursors.values_mut() {
            if let Some(barrier) = &mut c.barrier {
                barrier.remove(&dest.key);
                if let Some(s) = &source {
                    barrier.remove(&s.key);
                }
            }
        }
        let dest_path = self
            .store
            .path(dest.key.dir)?
            .map(|p| p.join(std::ffi::OsStr::from_bytes(&dest.key.name)));
        let source_path = if let Some(src) = &source {
            self.store
                .path(src.key.dir)?
                .map(|p| p.join(std::ffi::OsStr::from_bytes(&src.key.name)))
        } else {
            None
        };
        let id = dest.key.dir;
        let d = match dest.value {
            Ok(v) => v,
            Err(e) => {
                self.store.mark_stale(id, scanner::reason(&e))?;
                self.touch(id);
                self.schedule(id, Priority::Recent)?;
                if let Some(s) = source {
                    self.store.mark_stale(s.key.dir, Reason::Changed)?;
                    self.touch(s.key.dir);
                    self.schedule(s.key.dir, Priority::Recent)?;
                }
                return Ok(());
            }
        };
        let source_observation = source.as_ref().map(|src| super::store::LiveObservation {
            id: src.key.dir,
            name: &src.key.name,
            parent: src.value.as_ref().ok().map(|s| s.parent),
            entry: src.value.as_ref().ok().and_then(|s| s.entry),
        });
        let result = self.store.apply_live_edit(
            super::store::LiveObservation {
                id,
                name: &dest.key.name,
                parent: Some(d.parent),
                entry: d.entry,
            },
            source_observation,
        )?;
        let child = result.dest_child;
        if let Some(src) = source {
            if result.source_recheck {
                self.schedule(src.key.dir, Priority::Recent)?;
            }
            if let Some(c) = result.source_child {
                self.schedule(c, Priority::Recent)?;
            }
            self.touch(src.key.dir);
        }
        if d.entry
            .is_some_and(|m| m.kind == EntryKind::Regular && m.nlink > 1)
            && !d.link.is_some_and(|fd| {
                self.watch
                    .as_mut()
                    .is_some_and(|w| w.track_link(&fd, id, dest.key.name.clone()))
            })
        {
            // Point-in-time measurement without a trustworthy linked-inode watch.
            // Mark stale and repair once; future completion remains stale idle.
            self.store.mark_stale(id, Reason::Unwatched)?;
            if let Some(c) = self.cursors.get_mut(&id) {
                c.unwatched_link = true;
            } else {
                self.schedule(id, Priority::Recent)?;
            }
        }
        self.touch(id);
        if let Some(c) = child {
            self.schedule(c, Priority::Recent)?;
        }
        if let Some(path) = dest_path {
            self.rebind(&path)?;
        }
        if let Some(path) = source_path {
            self.rebind(&path)?;
        }
        Ok(())
    }
    fn finish_ready(&mut self) -> io::Result<()> {
        let edits = &self.edits;
        let inflight = &self.edit_flight;
        let moves = &self.moves;
        for (&id, c) in &mut self.cursors {
            if !c.finished || c.barrier.is_some() {
                continue;
            }
            let mut keys = HashSet::new();
            for pending in edits.values() {
                let e = &pending.edit;
                if e.key.dir == id || e.source.as_ref().is_some_and(|s| s.dir == id) {
                    keys.insert(e.key.clone());
                    if let Some(s) = &e.source {
                        keys.insert(s.clone());
                    }
                }
            }
            keys.extend(inflight.iter().filter(|k| k.dir == id).cloned());
            keys.extend(
                moves
                    .values()
                    .flatten()
                    .filter(|(k, _)| k.dir == id)
                    .map(|(k, _)| k.clone()),
            );
            c.barrier = Some(keys);
        }
        let ids: Vec<_> = self
            .cursors
            .iter()
            .filter(|(_, c)| c.finished && c.barrier.as_ref().is_some_and(HashSet::is_empty))
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            let c = self.cursors.remove(&id).expect("finished cursor");
            let problem = c.problem.or(c.invalidated.then_some(Reason::Overflow));
            let trust = if !c.watched || c.unwatched_link {
                Some(Reason::Unwatched)
            } else {
                None
            };
            match self.store.finish_directory(
                id,
                c.scan_generation,
                problem.is_none(),
                problem.or(trust),
            ) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    // A detached/replaced generation, or absent scan witness,
                    // is never complete. Repair only the exact active state;
                    // do not restart repeatedly on a missing marker.
                    self.store
                        .abandon_directory(id, c.scan_generation, Reason::Limit)?;
                    self.touch(id);
                    continue;
                }
                Err(e) => return Err(e),
            }
            self.touch(id);
            if c.invalidated && problem == Some(Reason::Overflow) {
                self.store.mark_stale(id, Reason::Overflow)?;
                self.schedule(id, c.priority)?;
            }
        }
        Ok(())
    }
    fn fill_pending(&mut self) -> io::Result<()> {
        if !self.started || self.lanes.iter().all(|l| l.jobs.len() >= 256) {
            return Ok(());
        }
        let mut priorities = HashMap::<DirId, Priority>::new();
        for row in self
            .peers
            .values()
            .flat_map(|p| p.subs.values())
            .flat_map(|s| s.rows.values())
        {
            if let Some(id) = row.id {
                priorities
                    .entry(id)
                    .and_modify(|p| *p = (*p).max(row.root.priority))
                    .or_insert(row.root.priority);
            }
        }
        for id in self.store.pending(512)? {
            self.schedule(
                id,
                priorities.get(&id).copied().unwrap_or(Priority::Background),
            )?;
        }
        Ok(())
    }
    fn recheck_mounts(&mut self) -> io::Result<()> {
        if Instant::now() < self.next_mount {
            return Ok(());
        }
        self.next_mount = Instant::now() + RECHECK_MOUNTS;
        if let Ok(new) = MountTable::read()
            && &new != self.mounts.as_ref()
        {
            // Topology changes can hide/reveal path entries not represented by
            // inotify. Scope repairs to known roots and watched ancestors.
            let changed = self.mounts.changed_paths(&new);
            self.mounts = Arc::new(new);
            for path in &changed {
                self.invalidate_edge(path)?;
            }
            let mut candidates = self.watch.as_ref().map_or_else(Vec::new, Watches::dirs);
            candidates.extend(
                self.peers
                    .values()
                    .flat_map(|p| p.subs.values())
                    .flat_map(|s| s.rows.values())
                    .filter_map(|r| r.id),
            );
            candidates.sort_by_key(|id| id.0);
            candidates.dedup();
            for id in candidates {
                if self.store.path(id)?.is_some_and(|p| {
                    changed
                        .iter()
                        .any(|c| c.starts_with(&p) || p.starts_with(c))
                }) {
                    self.store.mark_stale(id, Reason::Changed)?;
                    if let Some(cursor) = self.cursors.get_mut(&id) {
                        cursor.invalidated = true;
                    }
                    self.touch(id);
                    self.schedule(id, Priority::Recent)?;
                }
            }
        }
        Ok(())
    }
    fn ready(&self) -> bool {
        self.lanes.iter().any(|l| {
            !l.busy
                && (!l.probes.is_empty()
                    || l.edits.iter().any(|k| {
                        self.edits.get(k).is_some_and(|e| {
                            e.due <= Instant::now()
                                && self.cursors.get(&k.dir).is_none_or(|c| c.finished)
                                && !e.edit.source.as_ref().is_some_and(|s| {
                                    self.cursors.get(&s.dir).is_some_and(|c| !c.finished)
                                })
                        })
                    })
                    || !l.closes.is_empty()
                    || l.jobs
                        .has_runnable(l.active < l.max_active, Instant::now() >= l.next_background))
        })
    }
    fn working(&self) -> bool {
        self.ready()
            || self.lanes.iter().any(|l| l.busy)
            || !self.cursors.is_empty()
            || !self.moves.is_empty()
            || !self.edits.is_empty()
    }
    fn poll(&self, listener: &UnixListener, idle: Option<Instant>) -> io::Result<()> {
        let mut fds = vec![
            PollFd::new(listener, PollFlags::IN),
            PollFd::new(&self.waker, PollFlags::IN),
        ];
        if let Some(w) = &self.watch {
            fds.push(PollFd::from_borrowed_fd(w.fd(), PollFlags::IN));
        }
        for p in self.peers.values() {
            fds.push(PollFd::new(
                &p.stream,
                PollFlags::IN
                    | if p.writer.is_empty() {
                        PollFlags::empty()
                    } else {
                        PollFlags::OUT
                    },
            ));
        }
        let now = Instant::now();
        let mut due = self.next_mount;
        if self.publish_needed {
            due = due.min(self.next_publish);
        }
        if let Some(t) = self.moves.values().flatten().map(|(_, t)| *t).min() {
            due = due.min(t);
        }
        if let Some(t) = self
            .edits
            .values()
            .filter(|e| {
                self.cursors.get(&e.edit.key.dir).is_none_or(|c| c.finished)
                    && e.edit
                        .source
                        .as_ref()
                        .is_none_or(|s| self.cursors.get(&s.dir).is_none_or(|c| c.finished))
            })
            .map(|e| e.due)
            .filter(|t| *t > now)
            .min()
        {
            due = due.min(t);
        }
        if self
            .peers
            .values()
            .flat_map(|p| p.subs.values())
            .flat_map(|s| s.rows.values())
            .any(|r| !r.edge_ok && !r.checking)
        {
            due = due.min(self.next_root_check);
        }
        if let Some(t) = idle {
            due = due.min(t);
        }
        for lane in &self.lanes {
            if !lane.busy && lane.jobs.len() > 0 && lane.next_background > now {
                due = due.min(lane.next_background);
            }
        }
        if self.ready() {
            due = now;
        }
        let delay = client::timeout(due.saturating_duration_since(now));
        match poll(&mut fds, Some(&delay)) {
            Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

struct SocketGuard(PathBuf);
impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn run_in(dir: &Path, db: &Path, idle_timeout: Duration) -> io::Result<()> {
    let uid = getuid().as_raw();
    let dir_meta = fs::symlink_metadata(dir)?;
    if !dir_meta.is_dir() || dir_meta.uid() != uid || dir_meta.mode() & 0o022 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe runtime directory",
        ));
    }
    let lockfd = rustix::fs::open(
        dir.join("service.lock"),
        OFlags::CREATE | OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?;
    let lock: File = lockfd.into();
    let m = lock.metadata()?;
    if !m.is_file() || m.uid() != uid || m.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe service lock",
        ));
    }
    if lock.try_lock().is_err() {
        return Ok(());
    }
    let path = dir.join("socket");
    match fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_socket() && m.uid() == uid => fs::remove_file(&path)?,
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "unsafe socket path",
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut actor = Actor::new(Store::open(db, Limits::default())?)?;
    let listener = UnixListener::bind(&path)?;
    let _guard = SocketGuard(path.clone());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    let mut idle = Some(Instant::now() + idle_timeout);
    loop {
        for _ in 0..MAX_PEERS {
            match listener.accept() {
                Ok((s, _)) => actor.add_peer(s)?,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        actor.collect_requests();
        actor.read_events()?;
        actor.expire_moves()?;
        actor.process_results()?;
        actor.read_events()?;
        actor.finish_ready()?;
        actor.recheck_mounts()?;
        actor.recheck_uncovered()?;
        actor.fill_pending()?;
        actor.dispatch(0)?;
        actor.dispatch(1)?;
        actor.publish();
        if actor.peers.is_empty() && !actor.working() {
            let until = idle.get_or_insert_with(|| Instant::now() + idle_timeout);
            if Instant::now() >= *until {
                actor.store.checkpoint()?;
                return Ok(());
            }
        } else {
            idle = None;
        }
        actor.poll(&listener, idle)?;
    }
}

/// Start the native per-session service. The singleton lock precedes any socket cleanup.
pub fn run() -> io::Result<()> {
    let runtime = client::socket_directory()?;
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "cache directory missing"))?;
    if !cache.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "absolute cache path required",
        ));
    }
    if !cache.exists() {
        fs::create_dir_all(&cache)?;
    }
    let cache = client::private_directory(&cache, "mosaic-folder-index")?;
    run_in(&runtime, &cache.join("index.db"), IDLE_TIMEOUT)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::Write,
        os::unix::net::UnixStream,
        time::{Duration, Instant},
    };
    fn recv_verified(
        s: &mut UnixStream,
        reader: &mut FrameReader,
        id: u64,
        path: &[u8],
    ) -> Snapshot {
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until {
            for Reply::Batch { id: i, rows, .. } in reader.read(s).unwrap() {
                if i == id {
                    for (p, snap) in rows {
                        if p == path
                            && snap.freshness == Freshness::Verified
                            && snap.completeness == Completeness::Complete
                        {
                            return snap;
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no verified result");
    }
    #[test]
    fn independent_clients_share_scan_and_live_file_delta() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("fixture");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("f"), b"abcd").unwrap();
        let sock = dir.path().join("sock");
        fs::create_dir(&sock).unwrap();
        let db = dir.path().join("index/index.db");
        let daemon_sock = sock.clone();
        let daemon_db = db.clone();
        let daemon = std::thread::spawn(move || {
            run_in(&daemon_sock, &daemon_db, Duration::from_millis(500))
        });
        let until = Instant::now() + Duration::from_secs(2);
        let mut a = loop {
            if let Ok(s) = UnixStream::connect(sock.join("socket")) {
                break s;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        };
        let mut b = UnixStream::connect(sock.join("socket")).unwrap();
        let p = root.as_os_str().as_bytes().to_vec();
        for (s, id) in [(&mut a, 1), (&mut b, 2)] {
            s.write_all(
                &client::encode(&Request::Subscribe {
                    id,
                    generation: 1,
                    roots: vec![Root::new(&root, Priority::Visible, MountPolicy::SameMount)],
                })
                .unwrap(),
            )
            .unwrap();
            s.set_nonblocking(true).unwrap();
        }
        let mut ra = FrameReader::default();
        let mut rb = FrameReader::default();
        let first = recv_verified(&mut a, &mut ra, 1, &p);
        let other = recv_verified(&mut b, &mut rb, 2, &p);
        assert_eq!(first, other);
        assert_eq!(first.last.unwrap().logical, 4);
        fs::write(root.join("f"), b"abcdefgh").unwrap();
        let changed = recv_verified(&mut a, &mut ra, 1, &p);
        assert_eq!(changed.last.unwrap().logical, 8);
        drop(a);
        drop(b);
        daemon.join().unwrap().unwrap();
    }
    #[test]
    fn warm_restart_preserves_last_good_and_marks_it_stale_before_revalidation() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("fixture");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("f"), b"abcd").unwrap();
        let sock = t.path().join("sock");
        fs::create_dir(&sock).unwrap();
        let db = t.path().join("index/index.db");
        let start = || {
            let (sock, db) = (sock.clone(), db.clone());
            std::thread::spawn(move || run_in(&sock, &db, Duration::from_millis(200)))
        };
        let connect = || {
            let until = Instant::now() + Duration::from_secs(3);
            loop {
                if let Ok(mut s) = UnixStream::connect(sock.join("socket")) {
                    s.write_all(
                        &client::encode(&Request::Subscribe {
                            id: 1,
                            generation: 1,
                            roots: vec![Root::new(
                                &root,
                                Priority::Visible,
                                MountPolicy::SameMount,
                            )],
                        })
                        .unwrap(),
                    )
                    .unwrap();
                    s.set_nonblocking(true).unwrap();
                    break s;
                }
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let task = start();
        let mut s = connect();
        let p = root.as_os_str().as_bytes();
        let mut reader = FrameReader::default();
        assert_eq!(
            recv_verified(&mut s, &mut reader, 1, p)
                .last
                .unwrap()
                .logical,
            4
        );
        drop(s);
        task.join().unwrap().unwrap();
        fs::write(root.join("f"), b"abcdef").unwrap();
        let task = start();
        let mut s = connect();
        let mut reader = FrameReader::default();
        let until = Instant::now() + Duration::from_secs(4);
        let mut stale = false;
        let mut fresh = false;
        while Instant::now() < until && !fresh {
            for Reply::Batch { rows, .. } in reader.read::<Reply>(&mut s).unwrap() {
                for (_, r) in rows {
                    if r.freshness == Freshness::Stale && r.last.is_some_and(|x| x.logical == 4) {
                        stale = true;
                    }
                    if r.freshness == Freshness::Verified && r.last.is_some_and(|x| x.logical == 6)
                    {
                        fresh = true;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            stale,
            "prior complete result must be published before refresh"
        );
        assert!(fresh, "revalidated result");
        drop(s);
        task.join().unwrap().unwrap();
    }
    #[test]
    fn move_rebinds_old_subscribed_path_and_keeps_parent_size() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("fixture");
        fs::create_dir_all(root.join("old")).unwrap();
        fs::write(root.join("old/f"), b"abcd").unwrap();
        let sock = t.path().join("sock");
        fs::create_dir(&sock).unwrap();
        let db = t.path().join("index/index.db");
        let (ds, dd) = (sock.clone(), db.clone());
        let daemon = std::thread::spawn(move || run_in(&ds, &dd, Duration::from_millis(200)));
        let until = Instant::now() + Duration::from_secs(3);
        let mut s = loop {
            if let Ok(s) = UnixStream::connect(sock.join("socket")) {
                break s;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        };
        let old = root.join("old");
        let new = root.join("new");
        s.write_all(
            &client::encode(&Request::Subscribe {
                id: 1,
                generation: 1,
                roots: vec![
                    Root::new(&root, Priority::Visible, MountPolicy::SameMount),
                    Root::new(&old, Priority::Visible, MountPolicy::SameMount),
                ],
            })
            .unwrap(),
        )
        .unwrap();
        s.set_nonblocking(true).unwrap();
        let mut reader = FrameReader::default();
        let _ = recv_verified(&mut s, &mut reader, 1, old.as_os_str().as_bytes());
        fs::rename(&old, &new).unwrap();
        let until = Instant::now() + Duration::from_secs(4);
        let mut stale = false;
        while Instant::now() < until && !stale {
            for Reply::Batch { rows, .. } in reader.read::<Reply>(&mut s).unwrap() {
                for (p, r) in rows {
                    if p == old.as_os_str().as_bytes()
                        && r.freshness == Freshness::Stale
                        && r.last.is_some_and(|x| x.logical == 4)
                    {
                        stale = true;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            stale,
            "old path must not display verified data of moved folder"
        );
        s.write_all(
            &client::encode(&Request::Subscribe {
                id: 2,
                generation: 1,
                roots: vec![Root::new(&new, Priority::Visible, MountPolicy::SameMount)],
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            recv_verified(&mut s, &mut reader, 2, new.as_os_str().as_bytes())
                .last
                .unwrap()
                .logical,
            4
        );
        drop(s);
        daemon.join().unwrap().unwrap();
    }
    #[test]
    fn external_hard_link_write_is_observed_by_inode_watch() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("fixture");
        fs::create_dir(&root).unwrap();
        let outside = t.path().join("outside");
        fs::write(&outside, b"abcd").unwrap();
        fs::hard_link(&outside, root.join("link")).unwrap();
        let sock = t.path().join("sock");
        fs::create_dir(&sock).unwrap();
        let db = t.path().join("index/index.db");
        let (ds, dd) = (sock.clone(), db.clone());
        let daemon = std::thread::spawn(move || run_in(&ds, &dd, Duration::from_millis(200)));
        let until = Instant::now() + Duration::from_secs(3);
        let mut s = loop {
            if let Ok(s) = UnixStream::connect(sock.join("socket")) {
                break s;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        };
        s.write_all(
            &client::encode(&Request::Subscribe {
                id: 1,
                generation: 1,
                roots: vec![Root::new(&root, Priority::Visible, MountPolicy::SameMount)],
            })
            .unwrap(),
        )
        .unwrap();
        s.set_nonblocking(true).unwrap();
        let mut reader = FrameReader::default();
        let p = root.as_os_str().as_bytes();
        assert_eq!(
            recv_verified(&mut s, &mut reader, 1, p)
                .last
                .unwrap()
                .logical,
            4
        );
        fs::write(outside, b"abcdefghij").unwrap();
        assert_eq!(
            recv_verified(&mut s, &mut reader, 1, p)
                .last
                .unwrap()
                .logical,
            10
        );
        drop(s);
        daemon.join().unwrap().unwrap();
    }

    fn await_result(actor: &Actor) {
        let mut fds = [PollFd::new(&actor.waker, PollFlags::IN)];
        assert_eq!(
            poll(&mut fds, Some(&client::timeout(Duration::from_secs(3)))).unwrap(),
            1
        );
    }
    #[test]
    fn buffered_scan_entry_cannot_resurrect_a_deleted_file() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("fixture");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("old"), b"abcd").unwrap();
        let mut actor =
            Actor::new(Store::open(&t.path().join("index/index.db"), Limits::default()).unwrap())
                .unwrap();
        let meta = DirectoryScan::open(&root, MountPolicy::SameMount, &actor.mounts)
            .unwrap()
            .meta;
        let id = actor
            .store
            .resolve(&root, meta, MountPolicy::SameMount)
            .unwrap();
        let lane = actor.lane_for(&root);
        actor.schedule(id, Priority::Visible).unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor); // worker result contains old file, actor has not observed it
        fs::remove_file(root.join("old")).unwrap();
        actor.read_events().unwrap();
        std::thread::sleep(Duration::from_millis(30));
        assert!(
            !actor.dispatch_edit(lane).unwrap(),
            "edit must wait for the buffered scan"
        );
        actor.process_results().unwrap();
        actor.read_events().unwrap();
        actor.finish_ready().unwrap();
        assert_ne!(
            actor.store.lookup(id).unwrap().freshness,
            Freshness::Verified
        );
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        actor.finish_ready().unwrap();
        let result = actor.store.lookup(id).unwrap();
        assert_eq!(result.freshness, Freshness::Verified);
        assert_eq!(result.last.unwrap().logical, 0);
    }
    #[test]
    fn actual_kernel_event_overflow_preserves_cache_then_repairs() {
        let cap: usize = fs::read_to_string("/proc/sys/fs/inotify/max_queued_events")
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        if cap > 32768 {
            return;
        } // avoid unbounded kernel-dependent fixture
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("fixture");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("f"), b"abcd").unwrap();
        let mut actor =
            Actor::new(Store::open(&t.path().join("index/index.db"), Limits::default()).unwrap())
                .unwrap();
        let meta = DirectoryScan::open(&root, MountPolicy::SameMount, &actor.mounts)
            .unwrap()
            .meta;
        let id = actor
            .store
            .resolve(&root, meta, MountPolicy::SameMount)
            .unwrap();
        let lane = actor.lane_for(&root);
        actor.schedule(id, Priority::Visible).unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        actor.finish_ready().unwrap();
        assert_eq!(actor.store.lookup(id).unwrap().last.unwrap().logical, 4);
        for n in 0..(cap / 2 + 100) {
            let p = root.join(format!("overflow-{n}"));
            fs::File::create(&p).unwrap();
            fs::remove_file(&p).unwrap();
        }
        fs::write(root.join("f"), b"abcdefgh").unwrap();
        actor.read_events().unwrap();
        assert_eq!(
            actor.kernel_losses, 1,
            "actual IN_Q_OVERFLOW must be observed"
        );
        let stale = actor.store.lookup(id).unwrap();
        assert_eq!(stale.freshness, Freshness::Stale);
        assert_eq!(stale.reason, Some(Reason::Overflow));
        assert_eq!(stale.last.unwrap().logical, 4);
        actor.started = true;
        actor.fill_pending().unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        actor.finish_ready().unwrap();
        assert_eq!(
            actor.store.lookup(id).unwrap().freshness,
            Freshness::Verified
        );
        assert_eq!(actor.store.lookup(id).unwrap().last.unwrap().logical, 8);
    }
    #[test]
    fn subscribed_nested_root_loses_verified_status_when_unindexed_ancestor_moves() {
        let t = tempfile::tempdir().unwrap();
        let ancestor = t.path().join("a");
        let root = ancestor.join("sub");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("f"), b"abcd").unwrap();
        let sock = t.path().join("sock");
        fs::create_dir(&sock).unwrap();
        let db = t.path().join("index/index.db");
        let (ds, dd) = (sock.clone(), db.clone());
        let daemon = std::thread::spawn(move || run_in(&ds, &dd, Duration::from_millis(200)));
        let until = Instant::now() + Duration::from_secs(3);
        let mut s = loop {
            if let Ok(s) = UnixStream::connect(sock.join("socket")) {
                break s;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        };
        let p = root.as_os_str().as_bytes();
        s.write_all(
            &client::encode(&Request::Subscribe {
                id: 1,
                generation: 1,
                roots: vec![Root::new(&root, Priority::Visible, MountPolicy::SameMount)],
            })
            .unwrap(),
        )
        .unwrap();
        s.set_nonblocking(true).unwrap();
        let mut reader = FrameReader::default();
        assert_eq!(
            recv_verified(&mut s, &mut reader, 1, p)
                .last
                .unwrap()
                .logical,
            4
        );
        fs::rename(&ancestor, t.path().join("renamed")).unwrap();
        let until = Instant::now() + Duration::from_secs(3);
        let mut stale = false;
        while Instant::now() < until && !stale {
            for Reply::Batch { rows, .. } in reader.read::<Reply>(&mut s).unwrap() {
                for (path, snap) in rows {
                    if path == p
                        && snap.freshness == Freshness::Stale
                        && snap.last.is_some_and(|x| x.logical == 4)
                    {
                        stale = true;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            stale,
            "ancestor rename must invalidate old absolute path before resubscribe"
        );
        s.write_all(
            &client::encode(&Request::Subscribe {
                id: 1,
                generation: 2,
                roots: vec![Root::new(&root, Priority::Visible, MountPolicy::SameMount)],
            })
            .unwrap(),
        )
        .unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        let mut checked = false;
        while Instant::now() < until && !checked {
            for Reply::Batch {
                generation, rows, ..
            } in reader.read::<Reply>(&mut s).unwrap()
            {
                if generation == 2 {
                    for (_, snap) in rows {
                        assert_ne!(snap.freshness, Freshness::Verified);
                        if snap.reason == Some(Reason::Disconnected) {
                            checked = true;
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(checked);
        drop(s);
        daemon.join().unwrap().unwrap();
    }
    #[test]
    fn warm_subscription_checks_identity_without_reenumerating_unchanged_tree() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("fixture");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("f"), b"abcd").unwrap();
        let sock = t.path().join("sock");
        fs::create_dir(&sock).unwrap();
        let db = t.path().join("index/index.db");
        let (ds, dd) = (sock.clone(), db.clone());
        let daemon = std::thread::spawn(move || run_in(&ds, &dd, Duration::from_millis(200)));
        let until = Instant::now() + Duration::from_secs(3);
        let mut s = loop {
            if let Ok(s) = UnixStream::connect(sock.join("socket")) {
                break s;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        };
        let root_req = Root::new(&root, Priority::Visible, MountPolicy::SameMount);
        s.write_all(
            &client::encode(&Request::Subscribe {
                id: 1,
                generation: 1,
                roots: vec![root_req.clone()],
            })
            .unwrap(),
        )
        .unwrap();
        s.set_nonblocking(true).unwrap();
        let mut reader = FrameReader::default();
        let p = root.as_os_str().as_bytes();
        let first = recv_verified(&mut s, &mut reader, 1, p);
        s.write_all(
            &client::encode(&Request::Subscribe {
                id: 2,
                generation: 1,
                roots: vec![root_req],
            })
            .unwrap(),
        )
        .unwrap();
        let second = recv_verified(&mut s, &mut reader, 2, p);
        assert_eq!(
            first, second,
            "warm identity probe must not start another scan generation"
        );
        drop(s);
        daemon.join().unwrap().unwrap();
    }
    #[test]
    fn incomplete_path_edge_budget_stays_stale_and_periodically_rechecks_identity() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        let root = a.join("sub");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("f"), b"abcd").unwrap();
        let mut actor =
            Actor::new(Store::open(&t.path().join("index/index.db"), Limits::default()).unwrap())
                .unwrap();
        actor.watch = Some(Watches::new(1).unwrap()); // only own inode watch fits
        let meta = DirectoryScan::open(&root, MountPolicy::SameMount, &actor.mounts)
            .unwrap()
            .meta;
        let id = actor
            .store
            .resolve(&root, meta, MountPolicy::SameMount)
            .unwrap();
        let lane = actor.lane_for(&root);
        actor.schedule(id, Priority::Visible).unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        actor.finish_ready().unwrap();
        assert_eq!(
            actor.store.lookup(id).unwrap().freshness,
            Freshness::Verified
        );
        let (server, _client) = UnixStream::pair().unwrap();
        actor.add_peer(server).unwrap();
        actor
            .request(
                1,
                Request::Subscribe {
                    id: 1,
                    generation: 1,
                    roots: vec![Root::new(&root, Priority::Visible, MountPolicy::SameMount)],
                },
            )
            .unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        actor.publish();
        let path = root.as_os_str().as_bytes();
        let row = &actor.peers[&1].subs[&1].rows[path];
        assert!(!row.edge_ok);
        assert_eq!(row.latest.freshness, Freshness::Stale);
        assert_eq!(row.latest.last.unwrap().logical, 4);
        fs::rename(&a, t.path().join("moved")).unwrap();
        actor
            .peers
            .get_mut(&1)
            .unwrap()
            .subs
            .get_mut(&1)
            .unwrap()
            .rows
            .get_mut(path)
            .unwrap()
            .recheck = Instant::now();
        actor.next_root_check = Instant::now();
        actor.recheck_uncovered().unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        let row = &actor.peers[&1].subs[&1].rows[path];
        assert!(row.id.is_none());
        assert_eq!(row.latest.reason, Some(Reason::Disconnected));
        assert_eq!(row.latest.last.unwrap().logical, 4);
    }
    #[test]
    fn detached_scan_cursor_cannot_restart_or_complete_after_overflow() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        let child = root.join("child");
        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("f"), b"x").unwrap();
        let mut actor =
            Actor::new(Store::open(&t.path().join("index/index.db"), Limits::default()).unwrap())
                .unwrap();
        let rmeta = DirectoryScan::open(&root, MountPolicy::SameMount, &actor.mounts)
            .unwrap()
            .meta;
        let cmeta = DirectoryScan::open(&child, MountPolicy::SameMount, &actor.mounts)
            .unwrap()
            .meta;
        let root_id = actor
            .store
            .resolve(&root, rmeta, MountPolicy::SameMount)
            .unwrap();
        let g = actor.store.begin_directory(root_id).unwrap();
        let id = actor
            .store
            .observe_batch(
                root_id,
                g,
                &[super::super::ScanEntry {
                    name: b"child".to_vec(),
                    meta: cmeta,
                }],
            )
            .unwrap()[0]
            .1;
        actor
            .store
            .finish_directory(root_id, g, true, None)
            .unwrap();
        let lane = actor.lane_for(&child);
        actor.schedule(id, Priority::Visible).unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        assert!(actor.cursors.contains_key(&id));
        actor.store.apply_entry(root_id, b"child", None).unwrap();
        assert!(actor.store.path(id).unwrap().is_none());
        actor.event_loss().unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        actor.finish_ready().unwrap();
        assert!(!actor.cursors.contains_key(&id));
        assert_ne!(
            actor.store.lookup(id).unwrap().freshness,
            Freshness::Verified
        );
        assert!(!actor.store.directory_pending(id).unwrap());
    }
    fn test_scan_actor(actor: &mut Actor, id: DirId, path: &Path, finish: bool) {
        let lane = actor.lane_for(path);
        actor.schedule(id, Priority::Visible).unwrap();
        for _ in 0..10 {
            actor.dispatch(lane).unwrap();
            await_result(actor);
            actor.process_results().unwrap();
            if actor.cursors.get(&id).is_some_and(|c| c.finished) {
                if finish {
                    actor.finish_ready().unwrap();
                }
                return;
            }
        }
        panic!("scan failed to finish");
    }
    fn test_resolve_actor(actor: &mut Actor, path: &Path) -> DirId {
        let m = DirectoryScan::open(path, MountPolicy::SameMount, &actor.mounts)
            .unwrap()
            .meta;
        let id = actor
            .store
            .resolve(path, m, MountPolicy::SameMount)
            .unwrap();
        test_scan_actor(actor, id, path, true);
        id
    }
    fn test_stat(actor: &Actor, id: DirId, name: &[u8]) -> StatResult {
        let key = EntryKey {
            dir: id,
            name: name.to_vec(),
        };
        let s = actor.stat_entry(key.clone()).unwrap().unwrap();
        StatResult {
            key,
            value: scanner::restat(&s.path, s.identity, &s.key.name, s.policy, &actor.mounts),
        }
    }
    #[test]
    fn full_temp_live_create_keeps_actor_and_last_good_then_explicit_repair() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("old"), b"abcd").unwrap();
        let mut actor =
            Actor::new(Store::open(&t.path().join("index/index.db"), Limits::default()).unwrap())
                .unwrap();
        let id = test_resolve_actor(&mut actor, &root);
        let last = actor.store.lookup(id).unwrap().last;
        actor.store.mark_stale(id, Reason::Changed).unwrap();
        test_scan_actor(&mut actor, id, &root, false);
        let name = "z".repeat(240);
        actor.store.test_saturate_seen(id, name.as_bytes());
        fs::write(root.join(&name), b"abcdefgh").unwrap();
        let result = actor.apply_edit(test_stat(&actor, id, name.as_bytes()), None);
        assert!(
            result.is_ok(),
            "live create FULL must not exit actor: {result:?}"
        );
        actor.finish_ready().unwrap();
        let snap = actor.store.lookup(id).unwrap();
        assert_eq!(snap.last, last);
        assert_eq!(snap.reason, Some(Reason::Limit));
        assert_ne!(snap.freshness, Freshness::Verified);
        assert!(!actor.store.directory_pending(id).unwrap());
        assert!(!actor.store.test_has_entry(id, name.as_bytes()));
        actor.store.test_restore_temp_limit();
        actor.invalidate_path(root.as_os_str().as_bytes()).unwrap();
        test_scan_actor(&mut actor, id, &root, true);
        let repaired = actor.store.lookup(id).unwrap();
        assert_eq!(repaired.freshness, Freshness::Verified);
        assert_eq!(repaired.last.unwrap().logical, 12);
    }
    #[test]
    fn full_temp_paired_move_rolls_back_both_parents_and_repairs() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("src");
        let dst = t.path().join("dst");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dst).unwrap();
        fs::write(src.join("old"), b"abcd").unwrap();
        fs::write(dst.join("existing"), b"xx").unwrap();
        let mut actor =
            Actor::new(Store::open(&t.path().join("index/index.db"), Limits::default()).unwrap())
                .unwrap();
        let a = test_resolve_actor(&mut actor, &src);
        let b = test_resolve_actor(&mut actor, &dst);
        let old_a = actor.store.lookup(a).unwrap().last;
        let old_b = actor.store.lookup(b).unwrap().last;
        actor.store.mark_stale(b, Reason::Changed).unwrap();
        test_scan_actor(&mut actor, b, &dst, false);
        let name = "z".repeat(240);
        actor.store.test_saturate_seen(b, name.as_bytes());
        fs::rename(src.join("old"), dst.join(&name)).unwrap();
        let result = actor.apply_edit(
            test_stat(&actor, b, name.as_bytes()),
            Some(test_stat(&actor, a, b"old")),
        );
        assert!(
            result.is_ok(),
            "paired move FULL must not exit actor: {result:?}"
        );
        actor.finish_ready().unwrap();
        for (id, last) in [(a, old_a), (b, old_b)] {
            let snap = actor.store.lookup(id).unwrap();
            assert_eq!(snap.last, last);
            assert_eq!(snap.reason, Some(Reason::Limit));
            assert_ne!(snap.freshness, Freshness::Verified);
            assert!(!actor.store.directory_pending(id).unwrap());
        }
        assert!(actor.store.test_has_entry(a, b"old"));
        assert!(!actor.store.test_has_entry(b, name.as_bytes()));
        actor.store.test_restore_temp_limit();
        actor.invalidate_path(src.as_os_str().as_bytes()).unwrap();
        actor.invalidate_path(dst.as_os_str().as_bytes()).unwrap();
        test_scan_actor(&mut actor, a, &src, true);
        test_scan_actor(&mut actor, b, &dst, true);
        assert_eq!(actor.store.lookup(a).unwrap().last.unwrap().logical, 0);
        assert_eq!(actor.store.lookup(b).unwrap().last.unwrap().logical, 6);
        assert_eq!(
            actor.store.lookup(b).unwrap().freshness,
            Freshness::Verified
        );
    }
    #[test]
    fn full_temp_mismatched_fallback_move_keeps_original_source() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("src");
        let dst = t.path().join("dst");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dst).unwrap();
        fs::write(src.join("old"), b"abcd").unwrap();
        fs::write(dst.join("existing"), b"xx").unwrap();
        let mut actor =
            Actor::new(Store::open(&t.path().join("index/index.db"), Limits::default()).unwrap())
                .unwrap();
        let a = test_resolve_actor(&mut actor, &src);
        let b = test_resolve_actor(&mut actor, &dst);
        let old_a = actor.store.lookup(a).unwrap().last;
        let old_b = actor.store.lookup(b).unwrap().last;
        actor.store.mark_stale(b, Reason::Changed).unwrap();
        test_scan_actor(&mut actor, b, &dst, false);
        let name = "z".repeat(240);
        actor.store.test_saturate_seen(b, name.as_bytes());
        fs::rename(src.join("old"), t.path().join("prior-inode")).unwrap();
        fs::write(src.join("old"), b"1234567").unwrap();
        fs::rename(src.join("old"), dst.join(&name)).unwrap();
        let result = actor.apply_edit(
            test_stat(&actor, b, name.as_bytes()),
            Some(test_stat(&actor, a, b"old")),
        );
        assert!(
            result.is_ok(),
            "fallback FULL must not exit actor: {result:?}"
        );
        actor.finish_ready().unwrap();
        for (id, last) in [(a, old_a), (b, old_b)] {
            let snap = actor.store.lookup(id).unwrap();
            assert_eq!(snap.last, last);
            assert_eq!(snap.reason, Some(Reason::Limit));
            assert_ne!(snap.freshness, Freshness::Verified);
            assert!(!actor.store.directory_pending(id).unwrap());
        }
        assert!(actor.store.test_has_entry(a, b"old"));
        assert!(!actor.store.test_has_entry(b, name.as_bytes()));
        actor.store.test_restore_temp_limit();
        actor.invalidate_path(src.as_os_str().as_bytes()).unwrap();
        actor.invalidate_path(dst.as_os_str().as_bytes()).unwrap();
        test_scan_actor(&mut actor, a, &src, true);
        test_scan_actor(&mut actor, b, &dst, true);
        assert_eq!(actor.store.lookup(a).unwrap().last.unwrap().logical, 0);
        assert_eq!(actor.store.lookup(b).unwrap().last.unwrap().logical, 9);
    }
    #[test]
    fn full_temp_recreated_source_rolls_back_paired_move_and_parent_refresh() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("src");
        let dst = t.path().join("dst");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dst).unwrap();
        let name = "z".repeat(240);
        fs::write(src.join(&name), b"abcd").unwrap();
        fs::write(dst.join("existing"), b"xx").unwrap();
        let mut actor =
            Actor::new(Store::open(&t.path().join("index/index.db"), Limits::default()).unwrap())
                .unwrap();
        let a = test_resolve_actor(&mut actor, &src);
        let b = test_resolve_actor(&mut actor, &dst);
        let old_a = actor.store.lookup(a).unwrap().last;
        let old_b = actor.store.lookup(b).unwrap().last;
        fs::rename(src.join(&name), dst.join("moved")).unwrap();
        actor.store.mark_stale(a, Reason::Changed).unwrap();
        test_scan_actor(&mut actor, a, &src, false);
        actor.store.test_saturate_seen(a, name.as_bytes());
        fs::write(src.join(&name), b"1234567").unwrap();
        let result = actor.apply_edit(
            test_stat(&actor, b, b"moved"),
            Some(test_stat(&actor, a, name.as_bytes())),
        );
        assert!(
            result.is_ok(),
            "recreated source FULL must not exit actor: {result:?}"
        );
        actor.finish_ready().unwrap();
        for (id, last) in [(a, old_a), (b, old_b)] {
            let snap = actor.store.lookup(id).unwrap();
            assert_eq!(snap.last, last);
            assert_eq!(snap.reason, Some(Reason::Limit));
            assert_ne!(snap.freshness, Freshness::Verified);
            assert!(!actor.store.directory_pending(id).unwrap());
        }
        assert!(actor.store.test_has_entry(a, name.as_bytes()));
        assert!(!actor.store.test_has_entry(b, b"moved"));
        actor.store.test_restore_temp_limit();
        actor.invalidate_path(src.as_os_str().as_bytes()).unwrap();
        actor.invalidate_path(dst.as_os_str().as_bytes()).unwrap();
        test_scan_actor(&mut actor, a, &src, true);
        test_scan_actor(&mut actor, b, &dst, true);
        assert_eq!(actor.store.lookup(a).unwrap().last.unwrap().logical, 7);
        assert_eq!(actor.store.lookup(b).unwrap().last.unwrap().logical, 6);
    }
    #[test]
    fn paired_move_with_recreated_source_and_no_temp_limit_commits_exactly_once() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("src");
        let dst = t.path().join("dst");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dst).unwrap();
        fs::write(src.join("old"), b"abcd").unwrap();
        fs::write(dst.join("existing"), b"xx").unwrap();
        let mut actor =
            Actor::new(Store::open(&t.path().join("index/index.db"), Limits::default()).unwrap())
                .unwrap();
        let a = test_resolve_actor(&mut actor, &src);
        let b = test_resolve_actor(&mut actor, &dst);
        fs::rename(src.join("old"), dst.join("moved")).unwrap();
        actor.store.mark_stale(a, Reason::Changed).unwrap();
        test_scan_actor(&mut actor, a, &src, false);
        fs::write(src.join("old"), b"1234567").unwrap();
        actor
            .apply_edit(
                test_stat(&actor, b, b"moved"),
                Some(test_stat(&actor, a, b"old")),
            )
            .unwrap();
        actor.finish_ready().unwrap();
        for (id, logical) in [(a, 7), (b, 6)] {
            let snap = actor.store.lookup(id).unwrap();
            assert_eq!(snap.last.unwrap().logical, logical);
            assert_eq!(snap.freshness, Freshness::Verified);
        }
        assert!(actor.store.test_has_entry(a, b"old"));
        assert!(actor.store.test_has_entry(b, b"moved"));
    }
    #[test]
    fn visible_small_scan_and_kernel_edit_progress_during_large_background_scan() {
        let t = tempfile::tempdir().unwrap();
        let big = t.path().join("big");
        let small = t.path().join("small");
        fs::create_dir(&big).unwrap();
        fs::create_dir(&small).unwrap();
        for i in 0..4500 {
            fs::File::create(big.join(format!("f{i}"))).unwrap();
        }
        fs::write(small.join("f"), b"abcd").unwrap();
        let mut actor =
            Actor::new(Store::open(&t.path().join("index/index.db"), Limits::default()).unwrap())
                .unwrap();
        let resolve = |actor: &mut Actor, path: &Path| {
            let m = DirectoryScan::open(path, MountPolicy::SameMount, &actor.mounts)
                .unwrap()
                .meta;
            actor
                .store
                .resolve(path, m, MountPolicy::SameMount)
                .unwrap()
        };
        let big_id = resolve(&mut actor, &big);
        let small_id = resolve(&mut actor, &small);
        let lane = actor.lane_for(&big);
        assert_eq!(lane, actor.lane_for(&small));
        actor.schedule(big_id, Priority::Background).unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        assert!(!actor.cursors[&big_id].finished);
        actor.schedule(small_id, Priority::Visible).unwrap();
        actor.dispatch(lane).unwrap();
        assert!(actor.opening.contains_key(&small_id));
        await_result(&actor);
        actor.process_results().unwrap();
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        actor.finish_ready().unwrap();
        assert_eq!(
            actor.store.lookup(small_id).unwrap().last.unwrap().logical,
            4
        );
        assert_eq!(
            actor.store.lookup(small_id).unwrap().freshness,
            Freshness::Verified
        );
        assert!(!actor.cursors[&big_id].finished);
        fs::write(small.join("f"), b"abcdefgh").unwrap();
        actor.read_events().unwrap();
        assert!(
            !actor.edits.is_empty(),
            "actual inotify edit must be queued"
        );
        std::thread::sleep(Duration::from_millis(30));
        actor.dispatch(lane).unwrap();
        await_result(&actor);
        actor.process_results().unwrap();
        actor.finish_ready().unwrap();
        assert_eq!(
            actor.store.lookup(small_id).unwrap().last.unwrap().logical,
            8
        );
        assert_eq!(
            actor.store.lookup(small_id).unwrap().freshness,
            Freshness::Verified
        );
        assert!(!actor.cursors[&big_id].finished);
        assert_ne!(
            actor.store.lookup(big_id).unwrap().freshness,
            Freshness::Verified
        );
    }
}
