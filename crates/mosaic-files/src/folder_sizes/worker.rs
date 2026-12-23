//! One worker for the process. Windows subscribe to roots, never to a timer
//! that walks the whole view. Only this thread touches the index or disk cache.
use super::{
    cache::{Record, timestamp},
    index::Index,
    *,
};
use std::{collections::VecDeque, sync::mpsc, time::Instant};

type Sink = async_channel::Sender<(PathBuf, Value)>;
pub(super) enum Command {
    Show(u64, Vec<PathBuf>, bool, Arc<AtomicBool>, Sink),
    Hide(u64),
    Verify(PathBuf),
    Invalidate(HashSet<PathBuf>),
}

struct Subscriber {
    folders: HashSet<PathBuf>,
    seen: HashMap<PathBuf, Value>,
    cancel: Arc<AtomicBool>,
    send: Sink,
}
impl Subscriber {
    fn progress(&mut self, path: &Path, bytes: u64) {
        // Do not replace a certified/cached total with a preview or rewind it
        // while a deferred full pass catches up with its cheap first pass.
        match self.seen.get(path) {
            Some(Value::Measured(_) | Value::Cached(_)) => (),
            Some(Value::Deferred(previous)) if bytes <= *previous => (),
            _ => self.emit(path, Value::Deferred(bytes)),
        }
    }

    fn stale(&mut self, path: &Path) {
        if let Some(Value::Measured(n)) = self.seen.get(path).copied() {
            self.emit(path, Value::Cached(n));
        }
    }

    fn emit(&mut self, path: &Path, value: Value) {
        if self.seen.get(path) != Some(&value) && !self.cancel.load(Ordering::Relaxed) {
            self.seen.insert(path.to_owned(), value);
            let _ = self.send.send_blocking((path.to_owned(), value));
        }
    }
}

#[derive(Default)]
struct Pending {
    queue: VecDeque<PathBuf>,
    known: HashSet<PathBuf>,
}
impl Pending {
    fn push(&mut self, p: PathBuf) {
        if self.known.insert(p.clone()) {
            self.queue.push_back(p);
        }
    }
    fn pop(&mut self) -> Option<PathBuf> {
        let p = self.queue.pop_front()?;
        self.known.remove(&p);
        Some(p)
    }
}

pub(super) fn serve(cache_file: &Path, commands: mpsc::Receiver<Command>) {
    let mut index = Index::default();
    let mut disk = cache::read_cache(cache_file);
    let mut updates = HashMap::new();
    let mut subscribers: HashMap<u64, Subscriber> = HashMap::new();
    let mut pending = Pending::default();
    let mut deferred = Pending::default();
    let mut retry = HashMap::new();
    let mut last_probe = Instant::now();
    let mut last_fallback = Instant::now();
    let mut last_save = Instant::now();
    loop {
        let delay = if pending.queue.is_empty() && deferred.queue.is_empty() {
            Duration::from_millis(250)
        } else {
            Duration::ZERO
        };
        let received = if subscribers.is_empty() && updates.is_empty() {
            commands
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } else {
            commands.recv_timeout(delay)
        };
        if matches!(received, Err(mpsc::RecvTimeoutError::Disconnected)) {
            break;
        }
        index.events();
        for command in received.into_iter().chain(commands.try_iter()) {
            match command {
                Command::Show(id, folders, force, cancel, send) => {
                    if cancel.load(Ordering::Relaxed) {
                        continue;
                    }
                    index.refresh_mounts();
                    let mut sub = Subscriber {
                        folders: folders.iter().cloned().collect(),
                        seen: HashMap::new(),
                        cancel,
                        send,
                    };
                    for p in folders {
                        if let Some(value) = index.fresh(&p, force) {
                            sub.emit(&p, value);
                            continue;
                        }
                        if let Some(row) = disk.get(&p)
                            && timestamp().saturating_sub(row.measured_at) <= MAX_CACHE_AGE
                            && directory_matches(&p, row)
                        {
                            sub.emit(&p, Value::Cached(row.bytes));
                        }
                        pending.push(p);
                    }
                    subscribers.insert(id, sub);
                }
                Command::Verify(parent) => index.verify_children(&parent),
                Command::Hide(id) => {
                    subscribers.remove(&id);
                    if subscribers.is_empty() {
                        // Drop provisional pages/watches from cancelled work, not the live LRU.
                        index.collect();
                    }
                }
                Command::Invalidate(paths) => {
                    index.invalidate_paths(&paths);
                }
            }
        }
        // A visible row outside the LRU/watch budget no longer has a live
        // guarantee: retain its last value, but show it as approximate.
        for p in index.evictions() {
            if index.hint(&p).is_none() {
                for sub in subscribers.values_mut() {
                    sub.stale(&p);
                }
            }
        }
        if last_probe.elapsed() >= Duration::from_secs(15) {
            index.refresh_mounts();
            let fallback = last_fallback.elapsed() >= Duration::from_secs(180);
            let mut active = HashSet::new();
            for s in subscribers.values() {
                active.extend(s.folders.iter());
            }
            for p in active {
                if index.hint(p).is_some() {
                    if index.fresh(p, false).is_none() {
                        pending.push(p.clone());
                    }
                } else if fallback {
                    pending.push(p.clone());
                }
            }
            if fallback {
                last_fallback = Instant::now();
            }
            last_probe = Instant::now();
        }
        for p in index.changes() {
            let mut visible = false;
            for sub in subscribers.values_mut().filter(|s| s.folders.contains(&p)) {
                sub.stale(&p);
                visible = true;
            }
            if visible {
                pending.push(p);
            }
        }
        let now = Instant::now();
        retry.retain(|p: &PathBuf, until: &mut Instant| {
            if *until > now {
                true
            } else {
                pending.push(p.clone());
                false
            }
        });
        let job = pending
            .pop()
            .map(|p| (p, true))
            .or_else(|| deferred.pop().map(|p| (p, false)));
        if let Some((p, quick)) = job
            && let Some(s) = subscribers
                .values()
                .find(|s| s.folders.contains(&p) && !s.cancel.load(Ordering::Relaxed))
        {
            let measured = if let Some(value) = index.fresh(&p, false) {
                Some((value, None))
            } else {
                let cancel = s.cancel.clone();
                // The path can also change between the periodic probe and
                // this job. Mark the known stale exact value before scanning.
                for sub in subscribers.values_mut().filter(|s| s.folders.contains(&p)) {
                    sub.stale(&p);
                }
                index.attempt(&p, &cancel, quick, || {}, &mut |bytes| {
                    for sub in subscribers.values_mut().filter(|s| s.folders.contains(&p)) {
                        sub.progress(&p, bytes);
                    }
                })
            };
            if let Some((value, stamp)) = measured {
                if matches!(value, Value::Deferred(_)) {
                    deferred.push(p.clone());
                }
                for sub in subscribers.values_mut().filter(|s| s.folders.contains(&p)) {
                    if let Value::Deferred(bytes) = value {
                        sub.progress(&p, bytes);
                    } else {
                        sub.emit(&p, value);
                    }
                }
                if !cache_file.starts_with(&p)
                    && p.as_os_str().as_encoded_bytes().len() <= MAX_PATH_BYTES
                {
                    match (value, stamp) {
                        (Value::Measured(bytes) | Value::Cached(bytes), Some(stamp))
                            if disk.get(&p).is_none_or(|r| {
                                r.stamp != stamp
                                    || r.bytes != bytes
                                    || timestamp().saturating_sub(r.measured_at) >= MAX_CACHE_AGE
                            }) =>
                        {
                            let record = Record {
                                path: p.as_os_str().as_encoded_bytes().to_vec(),
                                bytes,
                                stamp,
                                measured_at: timestamp(),
                            };
                            disk.insert(p.clone(), record.clone());
                            updates.insert(p, Some(record));
                        }
                        (Value::Partial(_) | Value::Unavailable | Value::Virtual, _)
                            if disk.remove(&p).is_some() =>
                        {
                            updates.insert(p, None);
                        }
                        _ => {}
                    }
                }
            } else if subscribers
                .values()
                .any(|other| other.folders.contains(&p) && !other.cancel.load(Ordering::Relaxed))
            {
                for sub in subscribers.values_mut().filter(|s| s.folders.contains(&p)) {
                    sub.emit(&p, Value::Changing);
                }
                // /tmp and other hot roots may never deliver an atomic snapshot.
                // Report that explicitly and do not spin retrying without delay.
                retry.insert(p, Instant::now() + Duration::from_secs(3));
            }
        }
        // Do not repeatedly rewrite the cache file just because rows are visible.
        if !updates.is_empty()
            && (pending.queue.is_empty() || last_save.elapsed() >= Duration::from_secs(2))
        {
            cache::save(cache_file, &HashSet::new(), std::mem::take(&mut updates));
            if disk.len() > MAX_RECORDS {
                disk = cache::read_cache(cache_file);
            }
            last_save = Instant::now();
        }
    }
    cache::save(cache_file, &HashSet::new(), updates);
}

fn directory_matches(p: &Path, r: &Record) -> bool {
    // A restart missed events. The root inode is enough for a *provisional*
    // display only; even unchanged parent mtimes cannot certify descendants.
    scan::directory_stamp(p).is_ok_and(|s| s.id() == r.stamp.id())
}
