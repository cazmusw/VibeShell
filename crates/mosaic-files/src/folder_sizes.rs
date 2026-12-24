//! GTK adapter only. Indexing and persistence live in the independent service.
use gtk::{glib, prelude::*};
use mosaic_files::folder_index::{
    Completeness, Freshness, MountPolicy, Priority, Reason, Snapshot, WorkState,
    client::{Client, Reply, Request, Root},
};
use mosaic_platform::diagnostics;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsString,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    rc::Rc,
    sync::OnceLock,
    time::{Duration, Instant},
};

// Match the bounded service protocol. A giant flat directory uses a background
// parent root and a rotating window of child subscriptions, not a 100k IPC frame.
pub(crate) const WINDOW: usize = 4096;
const CHUNK: usize = 128;
// Invalidate is not further packetized by the transport. A raw 4 KiB path
// can expand to ~16 KiB in JSON, so 32 paths stay below the one-MiB frame cap.
const CONTROL_CHUNK: usize = 32;
const SUBSCRIPTION: u64 = 1;
const UPDATE_CHUNK: usize = 256;
const MAX_CONTROL_PATHS: usize = 4096;
type Publish = Rc<dyn Fn(Vec<(PathBuf, Snapshot)>)>;

struct Active {
    generation: u64,
    folders: Vec<PathBuf>,
    overflow: bool,
    parent: Option<PathBuf>,
    window: HashMap<PathBuf, Priority>,
    publish: Publish,
}

fn active_window(
    folders: &[PathBuf],
    parent: Option<&Path>,
    overflow: bool,
    priorities: &[(PathBuf, Priority)],
) -> HashMap<PathBuf, Priority> {
    let mut roots = HashMap::new();
    if overflow && let Some(parent) = parent {
        roots.insert(parent.to_owned(), Priority::Background);
    }
    for (path, priority) in priorities.iter().take(WINDOW - roots.len()) {
        roots
            .entry(path.clone())
            .and_modify(|p| *p = (*p).max(*priority))
            .or_insert(*priority);
    }
    for folder in folders.iter() {
        if roots.len() >= WINDOW {
            break;
        }
        roots.entry(folder.clone()).or_insert(Priority::Open);
    }
    roots
}

fn raw(path: &Path) -> Vec<u8> {
    path.as_os_str().as_bytes().to_vec()
}
fn valid(path: &Path) -> bool {
    let bytes = path.as_os_str().as_bytes();
    path.is_absolute()
        && bytes.len() <= 4096
        && !bytes.contains(&0)
        && !path.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
}
fn root(path: &Path, priority: Priority) -> Root {
    Root::new(path, priority, MountPolicy::SameMount)
}

fn insert_control(pending: &mut HashSet<Vec<u8>>, path: Vec<u8>, overflow: &mut bool) {
    // Reserve one slot for the current-directory fallback.
    if pending.len() < MAX_CONTROL_PATHS - 1 || pending.contains(&path) {
        pending.insert(path);
    } else {
        *overflow = true;
    }
}

fn control_frames(paths: &[Vec<u8>]) -> impl Iterator<Item = Request> + '_ {
    paths
        .chunks(CONTROL_CHUNK)
        .map(|paths| Request::Invalidate {
            paths: paths.to_vec(),
        })
}

pub struct Queue {
    client: Option<Client>,
    generation: Cell<u64>,
    active: RefCell<Option<Active>>,
    requests: RefCell<VecDeque<Request>>,
    pumping: Cell<bool>,
    updates: RefCell<HashMap<PathBuf, Snapshot>>,
    publishing: Cell<bool>,
    listener: RefCell<Option<glib::JoinHandle<()>>>,
}

impl Queue {
    pub fn new() -> Rc<Self> {
        let client = Client::new()
            .map_err(|_| diagnostics::event("files", "folder_size_client_failed", 0))
            .ok();
        let queue = Rc::new(Self {
            client,
            generation: Cell::new(0),
            active: RefCell::default(),
            requests: RefCell::default(),
            pumping: Cell::new(false),
            updates: RefCell::default(),
            publishing: Cell::new(false),
            listener: RefCell::default(),
        });
        if let Some(client) = &queue.client {
            let rx = client.updates();
            let weak = Rc::downgrade(&queue);
            let listener = glib::spawn_future_local(async move {
                let mut count = 0;
                while let Ok(Reply::Batch {
                    id,
                    generation,
                    rows,
                }) = rx.recv().await
                {
                    let Some(queue) = weak.upgrade() else { break };
                    if id == SUBSCRIPTION {
                        queue.receive(generation, rows);
                    }
                    count += 1;
                    if count >= 8 {
                        count = 0;
                        drop(queue);
                        glib::timeout_future(Duration::from_millis(1)).await;
                    }
                }
                if let Some(queue) = weak.upgrade() {
                    queue.unavailable();
                }
            });
            queue.listener.replace(Some(listener));
        }
        queue
    }

    fn next_generation(&self) -> u64 {
        let generation = self
            .generation
            .get()
            .checked_add(1)
            .expect("folder subscription generation");
        self.generation.set(generation);
        generation
    }

    pub fn cancel(self: &Rc<Self>) {
        if let Some(active) = self.active.take() {
            self.drop_subscription_requests();
            self.requests.borrow_mut().push_back(Request::Unsubscribe {
                id: SUBSCRIPTION,
                generation: active.generation,
            });
            self.updates.borrow_mut().clear();
            self.pump();
        }
    }
    fn drop_subscription_requests(&self) {
        self.requests.borrow_mut().retain(|request| {
            !matches!(
                request,
                Request::Subscribe { .. } | Request::Promote { .. } | Request::Unsubscribe { .. }
            )
        });
    }

    pub fn submit(
        self: &Rc<Self>,
        mut folders: Vec<PathBuf>,
        parent: Option<PathBuf>,
        overflow: bool,
        priorities: Vec<(PathBuf, Priority)>,
        publish: impl Fn(Vec<(PathBuf, Snapshot)>) + 'static,
    ) {
        self.cancel();
        folders.retain(|p| valid(p));
        let mut unique = HashSet::with_capacity(WINDOW);
        folders.retain(|p| unique.insert(p.clone()));
        folders.truncate(WINDOW);
        if folders.is_empty() {
            return;
        }
        let parent = parent.filter(|p| valid(p));
        let priorities: Vec<_> = priorities
            .into_iter()
            .filter(|(p, _)| {
                valid(p)
                    && parent
                        .as_deref()
                        .is_some_and(|parent| p.parent() == Some(parent))
            })
            .collect();
        let window = active_window(&folders, parent.as_deref(), overflow, &priorities);
        let generation = self.next_generation();
        self.active.replace(Some(Active {
            generation,
            folders,
            overflow,
            parent,
            window,
            publish: Rc::new(publish),
        }));
        self.subscribe();
    }

    fn subscribe(self: &Rc<Self>) {
        self.drop_subscription_requests();
        {
            let active = self.active.borrow();
            let Some(active) = active.as_ref() else {
                return;
            };
            let mut roots: Vec<_> = active
                .window
                .iter()
                .map(|(p, priority)| root(p, *priority))
                .collect();
            roots.sort_unstable_by(|a, b| {
                b.priority
                    .cmp(&a.priority)
                    .then_with(|| a.path.cmp(&b.path))
            });
            for group in roots.chunks(CHUNK) {
                self.requests.borrow_mut().push_back(Request::Subscribe {
                    id: SUBSCRIPTION,
                    generation: active.generation,
                    roots: group.to_vec(),
                });
            }
        }
        self.pump();
    }

    pub fn reprioritize(self: &Rc<Self>, priorities: Vec<(PathBuf, Priority)>) {
        let mut new_generation = false;
        let mut promotes = Vec::new();
        let generation;
        {
            let mut active = self.active.borrow_mut();
            let Some(active) = active.as_mut() else {
                return;
            };
            let priorities: Vec<_> = priorities
                .into_iter()
                .filter(|(p, _)| {
                    valid(p)
                        && active
                            .parent
                            .as_deref()
                            .is_some_and(|parent| p.parent() == Some(parent))
                })
                .collect();
            let window = active_window(
                &active.folders,
                active.parent.as_deref(),
                active.overflow,
                &priorities,
            );
            if window.len() != active.window.len()
                || window.keys().any(|p| !active.window.contains_key(p))
            {
                active.generation = self.next_generation();
                new_generation = true;
                self.updates.borrow_mut().clear();
            } else {
                promotes.extend(
                    window
                        .iter()
                        .filter(|(p, priority)| active.window.get(*p) != Some(*priority))
                        .map(|(p, priority)| root(p, *priority)),
                );
            }
            active.window = window;
            generation = active.generation;
        }
        if new_generation {
            self.subscribe();
            return;
        }
        if promotes.is_empty() {
            return;
        }
        // Bounded pending set: supersede older promotion messages for the same
        // subscription. The latest full priorities reconcile demotions too.
        let mut requests = self.requests.borrow_mut();
        if requests
            .iter()
            .any(|r| matches!(r, Request::Promote { .. }))
        {
            requests.retain(|r| !matches!(r, Request::Promote { .. }));
            if let Some(active) = self.active.borrow().as_ref() {
                promotes = active
                    .window
                    .iter()
                    .map(|(path, p)| root(path, *p))
                    .collect();
            }
        }
        for roots in promotes.chunks(CHUNK) {
            requests.push_back(Request::Promote {
                id: SUBSCRIPTION,
                generation,
                roots: roots.to_vec(),
            });
        }
        drop(requests);
        self.pump();
    }

    pub fn verify_children(self: &Rc<Self>, parent: Option<PathBuf>) {
        if let Some(parent) = parent.filter(|p| valid(p)) {
            self.queue_controls(std::iter::once(parent), true);
        }
    }

    pub fn invalidate(self: &Rc<Self>, paths: impl IntoIterator<Item = PathBuf>) {
        self.queue_controls(paths, false);
    }

    fn queue_controls(self: &Rc<Self>, paths: impl IntoIterator<Item = PathBuf>, verify: bool) {
        // UI transfers/reloads supplement real inotify changes. A stalled
        // transport cannot accumulate a request for every selected path. Keep
        // a bounded deduplicated batch plus the current parent if anything was
        // omitted: off-view changes still arrive via the independent watcher
        // (unwatched roots are stale), not by starting a whole-system scan.
        let mut pending = HashSet::with_capacity(MAX_CONTROL_PATHS);
        let mut overflow = false;
        let mut requests = self.requests.borrow_mut();
        requests.retain(|request| match request {
            Request::Invalidate { paths } => {
                for path in paths {
                    insert_control(&mut pending, path.clone(), &mut overflow);
                }
                false
            }
            Request::Verify { parent } => {
                insert_control(&mut pending, parent.clone(), &mut overflow);
                false
            }
            _ => true,
        });
        for path in paths.into_iter().filter(|p| valid(p)) {
            insert_control(&mut pending, raw(&path), &mut overflow);
        }
        if overflow {
            if let Some(parent) = self
                .active
                .borrow()
                .as_ref()
                .and_then(|active| active.parent.as_ref())
            {
                let parent = raw(parent);
                pending.remove(&parent);
                requests.push_back(Request::Verify { parent });
            }
            diagnostics::event("files", "folder_index_control_backpressure", 0);
        }
        let mut pending: Vec<_> = pending.into_iter().collect();
        pending.sort_unstable();
        if verify && pending.len() == 1 {
            requests.push_back(Request::Verify {
                parent: pending.pop().expect("one path"),
            });
        } else {
            requests.extend(control_frames(&pending));
        }
        drop(requests);
        self.pump();
    }

    fn pump(self: &Rc<Self>) {
        if self.pumping.get() {
            return;
        }
        let Some(client) = &self.client else {
            self.requests.borrow_mut().clear();
            self.unavailable();
            return;
        };
        for _ in 0..8 {
            let Some(request) = self.requests.borrow_mut().pop_front() else {
                return;
            };
            match client.try_send(request) {
                Ok(()) => {}
                Err(async_channel::TrySendError::Full(request)) => {
                    self.requests.borrow_mut().push_front(request);
                    break;
                }
                Err(async_channel::TrySendError::Closed(_)) => {
                    self.requests.borrow_mut().clear();
                    self.unavailable();
                    return;
                }
            }
        }
        if self.requests.borrow().is_empty() {
            return;
        }
        self.pumping.set(true);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(12), move || {
            if let Some(queue) = weak.upgrade() {
                queue.pumping.set(false);
                queue.pump();
            }
        });
    }

    fn unavailable(self: &Rc<Self>) {
        let current = self.active.borrow();
        let Some(active) = current.as_ref() else {
            return;
        };
        let snapshot = Snapshot {
            last: None,
            partial: None,
            freshness: Freshness::Stale,
            completeness: Completeness::Unknown,
            work: WorkState::Idle,
            reason: Some(Reason::Disconnected),
            generation: 0,
        };
        let rows = active
            .window
            .keys()
            .filter(|p| active.parent.as_ref() != Some(*p))
            .map(|p| (raw(p), snapshot))
            .collect();
        let generation = active.generation;
        drop(current);
        self.receive(generation, rows);
    }

    fn receive(self: &Rc<Self>, generation: u64, rows: Vec<(Vec<u8>, Snapshot)>) {
        let current = self.active.borrow();
        let Some(active) = current
            .as_ref()
            .filter(|active| active.generation == generation)
        else {
            return;
        };
        let mut updates = self.updates.borrow_mut();
        for (raw, snapshot) in rows {
            let path = PathBuf::from(OsString::from_vec(raw));
            if active.window.contains_key(&path) && active.parent.as_ref() != Some(&path) {
                // The latest message supersedes prior status, but never drop the
                // coherent cached total from an earlier packet in this batch.
                let mut snapshot = snapshot;
                if snapshot.last.is_none() {
                    snapshot.last = updates.get(&path).and_then(|previous| previous.last);
                    if snapshot.last.is_some() {
                        snapshot.freshness = Freshness::Stale;
                    }
                }
                updates.insert(path, snapshot);
            }
        }
        let pending = !updates.is_empty();
        drop(updates);
        drop(current);
        if pending {
            self.schedule_publish(Duration::from_millis(100));
        }
    }

    fn schedule_publish(self: &Rc<Self>, delay: Duration) {
        if self.publishing.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(delay, move || {
            let Some(queue) = weak.upgrade() else { return };
            queue.publishing.set(false);
            let (callback, rows) = {
                let active = queue.active.borrow();
                let Some(active) = active.as_ref() else {
                    return;
                };
                let mut updates = queue.updates.borrow_mut();
                let mut paths: Vec<_> = updates.keys().cloned().collect();
                paths.sort_unstable_by_key(|path| {
                    std::cmp::Reverse(
                        active
                            .window
                            .get(path)
                            .copied()
                            .unwrap_or(Priority::Background),
                    )
                });
                let rows: Vec<_> = paths
                    .into_iter()
                    .take(UPDATE_CHUNK)
                    .filter_map(|path| updates.remove(&path).map(|value| (path, value)))
                    .collect();
                (active.publish.clone(), rows)
            };
            let start = profile_hz().map(|_| Instant::now());
            let count = rows.len();
            callback(rows);
            if let Some(start) = start {
                profile_event("update_batch", count, start.elapsed());
            }
            if !queue.updates.borrow().is_empty() {
                queue.schedule_publish(Duration::from_millis(16));
            }
        });
    }
}
impl Drop for Queue {
    fn drop(&mut self) {
        if let Some(task) = self.listener.get_mut().take() {
            task.abort();
        }
        // Closing the connection removes its subscriptions. The service keeps
        // the index and its scan progress independently of this GTK window.
    }
}

// Opt-in diagnostics for the actual private GTK fixture. Off by default; no
// names, paths, contents or per-file output. Tick gaps are GDK clock callbacks,
// not evidence of compositor presentation drops.
pub(crate) fn profile_hz() -> Option<u32> {
    static HZ: OnceLock<Option<u32>> = OnceLock::new();
    *HZ.get_or_init(|| {
        std::env::var("MOSAIC_FILES_INDEX_PROFILE_HZ")
            .ok()
            .and_then(|value| value.parse().ok())
            .filter(|hz| matches!(*hz, 60 | 120))
    })
}

pub(crate) fn profile_event(kind: &str, count: usize, elapsed: Duration) {
    if let Some(hz) = profile_hz() {
        eprintln!(
            "index_profile {kind} hz={hz} count={count} elapsed_us={}",
            elapsed.as_micros()
        );
    }
}

fn report_samples(kind: &str, hz: u32, samples: &mut Vec<u64>, expected: u64) {
    if samples.len() < 120 {
        return;
    }
    samples.sort_unstable();
    let p95 = samples[(samples.len() * 95).div_ceil(100) - 1];
    let max = samples.last().copied().unwrap_or_default();
    let delayed = samples
        .iter()
        .filter(|&delta| *delta > expected * 3 / 2)
        .count();
    eprintln!(
        "index_profile {kind} hz={hz} count={} expected_us={expected} p95_us={p95} max_us={max} delayed={delayed}",
        samples.len()
    );
    samples.clear();
}

pub(crate) fn attach_profile(widget: &impl IsA<gtk::Widget>, active: impl Fn() -> bool + 'static) {
    let Some(hz) = profile_hz() else { return };
    let period = 1_000_000 / u64::from(hz);
    let active = Rc::new(active);
    let tick_active = active.clone();
    let ticks = RefCell::new(Vec::with_capacity(120));
    let previous = Cell::new(None::<i64>);
    widget.add_tick_callback(move |widget, clock| {
        if !widget.is_mapped() || !tick_active() {
            previous.set(None);
            ticks.borrow_mut().clear();
            return glib::ControlFlow::Continue;
        }
        let now = clock.frame_time();
        if let Some(last) = previous.replace(Some(now))
            && let Ok(delta) = u64::try_from(now - last)
        {
            let mut ticks = ticks.borrow_mut();
            ticks.push(delta);
            report_samples("gdk_tick_interval", hz, &mut ticks, period);
        }
        glib::ControlFlow::Continue
    });
    let widget = widget.as_ref().downgrade();
    let interval = Duration::from_millis(period / 1000);
    let expected = interval.as_micros() as u64;
    let mut previous = Instant::now();
    let mut times = Vec::with_capacity(120);
    glib::timeout_add_local(interval, move || {
        let Some(widget) = widget.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let now = Instant::now();
        if widget.is_mapped() && active() {
            times.push(
                now.duration_since(previous)
                    .as_micros()
                    .min(u128::from(u64::MAX)) as u64,
            );
            report_samples("glib_timer_interval", hz, &mut times, expected);
        } else {
            times.clear();
        }
        previous = now;
        glib::ControlFlow::Continue
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maximum_raw_path_controls_fit_service_frame() {
        // Protocol-valid 4,095 and 4,096 byte paths: legal absolute components
        // and unique suffixes. Non-UTF-8 high bytes use four JSON bytes each.
        for length in [4095, 4096] {
            let paths: Vec<_> = (0..128)
                .map(|n| {
                    let mut path = vec![255; length];
                    for i in (0..path.len()).step_by(256) {
                        path[i] = b'/';
                    }
                    path[length - 2] = 128 + (n >> 4) as u8;
                    path[length - 1] = 128 + (n & 15) as u8;
                    path
                })
                .collect();
            let mut retained = Vec::new();
            let mut max_frame = 0;
            for request in control_frames(&paths) {
                request.validate().unwrap();
                let size = serde_json::to_vec(&request).unwrap().len();
                assert!(
                    size <= 1024 * 1024,
                    "Invalidate JSON body exceeds one MiB: {size}"
                );
                max_frame = max_frame.max(size);
                if let Request::Invalidate { paths } = request {
                    retained.extend(paths);
                }
            }
            assert_eq!(retained, paths);
            eprintln!("{length}-byte raw paths: max frame JSON body {max_frame} bytes");
        }
    }

    #[test]
    fn stalled_mutation_requests_reserve_one_bounded_fallback_slot() {
        let mut pending = HashSet::new();
        let mut overflow = false;
        for n in 0..10_000 {
            insert_control(
                &mut pending,
                format!("/root/{n}").into_bytes(),
                &mut overflow,
            );
        }
        assert!(overflow);
        assert_eq!(pending.len(), MAX_CONTROL_PATHS - 1);
        pending.insert(b"/root".to_vec());
        assert_eq!(pending.len(), MAX_CONTROL_PATHS);
    }

    #[test]
    fn window_keeps_visible_and_selected_beyond_initial_cap() {
        let folders: Vec<_> = (0..10000)
            .map(|n| PathBuf::from(format!("/root/f{n:05}")))
            .collect();
        let last = folders[9999].clone();
        let selected = folders[8888].clone();
        let window = active_window(
            &folders[..WINDOW],
            Some(Path::new("/root")),
            true,
            &[
                (last.clone(), Priority::Visible),
                (selected.clone(), Priority::Selected),
            ],
        );
        assert_eq!(window.len(), WINDOW);
        assert_eq!(window.get(&last), Some(&Priority::Visible));
        assert_eq!(window.get(&selected), Some(&Priority::Selected));
        assert_eq!(window.get(Path::new("/root")), Some(&Priority::Background));
        assert_eq!(window.get(&folders[0]), Some(&Priority::Open));
    }
}
