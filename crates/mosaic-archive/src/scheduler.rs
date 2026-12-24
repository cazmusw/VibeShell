//! Bounded archive job queue. A job owns its input, never a GTK object.
use serde::Serialize;
use std::{
    collections::VecDeque,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Create,
    Extract,
    Test,
    Repair,
    Convert,
    Checksum,
    Benchmark,
    Update,
    Search,
}
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Queued,
    Running,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
}
impl Status {
    pub fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::Cancelling)
    }
}
#[derive(Clone, Debug)]
pub struct Job {
    pub id: u64,
    pub kind: Kind,
    pub name: String,
    pub status: Status,
    pub bytes: u64,
    pub total: Option<u64>,
    pub processed: u64,
    pub current: Option<String>,
    pub archive_path: Option<std::path::PathBuf>,
    pub current_bytes: Option<u64>,
    pub current_total: Option<u64>,
    pub packed_bytes: Option<u64>,
    pub unpacked_bytes: Option<u64>,
    pub can_pause: bool,
    pub pause_requested: bool,
    pub paused: bool,
    pub message: Option<String>,
    pub elapsed: Duration,
    pub priority: i8,
    pub can_retry: bool,
}
pub struct Context {
    pub cancel: Arc<AtomicBool>,
    id: u64,
    queue: Scheduler,
}
impl Context {
    /// Optional private human-readable operation report. Not present in D-Bus job summaries.
    pub fn report(&self, message: &str) {
        let mut g = self.queue.lock();
        if let Some(row) = g.items.iter_mut().find(|r| r.job.id == self.id) {
            row.job.message = Some(
                message
                    .chars()
                    .filter(|c| !c.is_control() || *c == '\n')
                    .take(2048)
                    .collect(),
            );
        }
    }
    pub fn archive_path(&self, path: &std::path::Path) {
        if let Some(row) = self
            .queue
            .lock()
            .items
            .iter_mut()
            .find(|r| r.job.id == self.id)
        {
            row.job.archive_path = Some(path.to_owned());
        }
    }
    pub fn compression_sizes(&self, packed: Option<u64>, unpacked: Option<u64>) {
        if let Some(row) = self
            .queue
            .lock()
            .items
            .iter_mut()
            .find(|r| r.job.id == self.id)
        {
            row.job.packed_bytes = packed;
            row.job.unpacked_bytes = unpacked;
        }
    }
    pub fn progress_detail(
        &self,
        bytes: u64,
        total: Option<u64>,
        processed: u64,
        current: Option<&str>,
        current_bytes: Option<u64>,
        current_total: Option<u64>,
    ) {
        self.progress(bytes, total, processed, current);
        loop {
            let wait = {
                let mut g = self.queue.lock();
                let Some(row) = g.items.iter_mut().find(|r| r.job.id == self.id) else {
                    return;
                };
                row.job.current = current
                    .map(|name| name.chars().filter(|c| !c.is_control()).take(256).collect());
                row.job.current_bytes = current_bytes;
                row.job.current_total =
                    current_total.filter(|n| current_bytes.is_none_or(|b| b <= *n));
                row.job.paused = row.job.can_pause
                    && row.job.pause_requested
                    && !self.cancel.load(Ordering::Acquire);
                row.job.paused
            };
            if !wait {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    pub fn progress(&self, bytes: u64, total: Option<u64>, processed: u64, current: Option<&str>) {
        let mut g = self.queue.lock();
        if let Some(row) = g.items.iter_mut().find(|r| r.job.id == self.id) {
            row.job.bytes = bytes;
            row.job.total = total.filter(|n| *n >= bytes && *n > 0);
            row.job.processed = processed;
            if let Some(name) = current {
                row.job.current =
                    Some(name.chars().filter(|c| !c.is_control()).take(256).collect());
            }
        }
    }
}
pub type Task = Arc<dyn Fn(&Context) -> io::Result<()> + Send + Sync + 'static>;
struct Row {
    job: Job,
    destination: Option<std::path::PathBuf>,
    started: Option<Instant>,
    cancel: Arc<AtomicBool>,
    work: Option<Task>,
    retry: Option<Task>,
}
struct State {
    next: u64,
    capacity: usize,
    items: VecDeque<Row>,
}
#[derive(Clone)]
pub struct Scheduler(Arc<Mutex<State>>);
impl Default for Scheduler {
    fn default() -> Self {
        Self::new(1)
    }
}
impl Scheduler {
    pub fn new(parallel: usize) -> Self {
        Self(Arc::new(Mutex::new(State {
            next: 1,
            capacity: parallel.clamp(1, 8),
            items: VecDeque::new(),
        })))
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    pub fn available_slots(&self) -> usize {
        128usize.saturating_sub(
            self.lock()
                .items
                .iter()
                .filter(|r| r.job.status.active())
                .count(),
        )
    }
    pub fn capacity(&self) -> usize {
        self.lock().capacity
    }
    pub fn set_capacity(&self, parallel: usize) {
        self.lock().capacity = parallel.clamp(1, 8);
        self.pump();
    }
    pub fn submit(&self, kind: Kind, name: &str, work: Task, retryable: bool) -> io::Result<u64> {
        self.submit_serial(kind, name, work, retryable, None)
    }
    /// Serialize jobs that publish into the same already-canonicalized directory.
    /// The local grouping key is intentionally absent from Job and from public_json.
    pub fn submit_serial(
        &self,
        kind: Kind,
        name: &str,
        work: Task,
        retryable: bool,
        destination: Option<std::path::PathBuf>,
    ) -> io::Result<u64> {
        let id = {
            let mut g = self.lock();
            if g.items.iter().filter(|r| r.job.status.active()).count() >= 128 {
                return Err(io::Error::other("Queue is full"));
            }
            while g.items.len() >= 256 {
                if let Some(i) = g.items.iter().position(|r| !r.job.status.active()) {
                    g.items.remove(i);
                } else {
                    break;
                }
            }
            let id = g.next;
            g.next = g
                .next
                .checked_add(1)
                .ok_or_else(|| io::Error::other("Job limit reached"))?;
            g.items.push_back(Row {
                job: Job {
                    id,
                    kind,
                    name: name.chars().filter(|c| !c.is_control()).take(256).collect(),
                    status: Status::Queued,
                    bytes: 0,
                    total: None,
                    processed: 0,
                    current: None,
                    archive_path: None,
                    current_bytes: None,
                    current_total: None,
                    packed_bytes: None,
                    unpacked_bytes: None,
                    can_pause: kind == Kind::Extract,
                    pause_requested: false,
                    paused: false,
                    message: None,
                    elapsed: Duration::ZERO,
                    priority: 0,
                    can_retry: retryable,
                },
                destination,
                cancel: Arc::new(AtomicBool::new(false)),
                started: None,
                retry: retryable.then(|| work.clone()),
                work: Some(work),
            });
            id
        };
        self.pump();
        Ok(id)
    }
    fn pump(&self) {
        loop {
            let next = {
                let mut g = self.lock();
                if g.items
                    .iter()
                    .filter(|r| matches!(r.job.status, Status::Running | Status::Cancelling))
                    .count()
                    >= g.capacity
                {
                    return;
                }
                let Some(i) = g
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| {
                        row.job.status == Status::Queued
                            && !row.destination.as_ref().is_some_and(|target| {
                                g.items.iter().any(|other| {
                                    other.destination.as_ref().is_some_and(|p| {
                                        p.starts_with(target) || target.starts_with(p)
                                    }) && matches!(
                                        other.job.status,
                                        Status::Running | Status::Cancelling
                                    )
                                })
                            })
                    })
                    .min_by_key(|(_, r)| (-r.job.priority, r.job.id))
                    .map(|(i, _)| i)
                else {
                    return;
                };
                let r = &mut g.items[i];
                let Some(work) = r.work.take() else { return };
                r.started = Some(Instant::now());
                r.job.status = Status::Running;
                (r.job.id, r.cancel.clone(), work)
            };
            let (id, cancel, work) = next;
            let s = self.clone();
            if let Err(e) = std::thread::Builder::new()
                .name("mosaic-archive-job".into())
                .spawn(move || {
                    let c = Context {
                        id,
                        cancel,
                        queue: s.clone(),
                    };
                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&c)))
                        .unwrap_or_else(|_| Err(io::Error::other("Worker stopped unexpectedly")));
                    s.finish(id, res);
                    s.pump();
                })
            {
                self.finish(id, Err(e));
            }
        }
    }
    fn finish(&self, id: u64, res: io::Result<()>) {
        let mut g = self.lock();
        if let Some(r) = g.items.iter_mut().find(|r| r.job.id == id) {
            // Success wins a late cancellation if publication already completed.
            r.job.status = match res {
                Ok(()) => Status::Completed,
                Err(e)
                    if r.cancel.load(Ordering::Acquire)
                        || e.kind() == io::ErrorKind::Interrupted =>
                {
                    Status::Cancelled
                }
                Err(e) => {
                    r.job.message = Some(e.to_string().chars().take(900).collect());
                    Status::Failed
                }
            };
            r.job.elapsed = r.started.take().map_or(Duration::ZERO, |t| t.elapsed());
            r.job.current = None;
            r.job.paused = false;
            r.job.pause_requested = false;
            r.job.can_pause = false;
            if r.job.status == Status::Completed {
                r.retry = None;
            }
            r.job.can_retry = r.retry.is_some();
        }
    }
    pub fn cancel(&self, id: u64) {
        let mut g = self.lock();
        if let Some(r) = g.items.iter_mut().find(|r| r.job.id == id) {
            match r.job.status {
                Status::Queued => {
                    r.job.status = Status::Cancelled;
                    r.work = None;
                }
                Status::Running => {
                    r.cancel.store(true, Ordering::Release);
                    r.job.status = Status::Cancelling;
                }
                _ => {}
            }
        }
    }
    pub fn set_paused(&self, id: u64, pause: bool) -> bool {
        let mut g = self.lock();
        if let Some(row) = g
            .items
            .iter_mut()
            .find(|r| r.job.id == id && r.job.can_pause && r.job.status == Status::Running)
        {
            row.job.pause_requested = pause;
            if !pause {
                row.job.paused = false;
            }
            true
        } else {
            false
        }
    }
    pub fn priority(&self, id: u64, value: i8) {
        let mut g = self.lock();
        if let Some(r) = g
            .items
            .iter_mut()
            .find(|r| r.job.id == id && r.job.status == Status::Queued)
        {
            r.job.priority = value.clamp(-2, 2);
        }
    }
    pub fn retry(&self, id: u64) -> io::Result<u64> {
        let (kind, name, work, dest) = {
            let g = self.lock();
            let r = g
                .items
                .iter()
                .find(|r| {
                    r.job.id == id && matches!(r.job.status, Status::Failed | Status::Cancelled)
                })
                .ok_or_else(|| io::Error::other("Job cannot be retried"))?;
            (
                r.job.kind,
                r.job.name.clone(),
                r.retry.clone().ok_or_else(|| {
                    io::Error::other("Reopen the operation to provide a new password")
                })?,
                r.destination.clone(),
            )
        };
        self.submit_serial(kind, &name, work, true, dest)
    }
    pub fn list(&self) -> Vec<Job> {
        self.lock()
            .items
            .iter()
            .map(|r| {
                let mut job = r.job.clone();
                if let Some(start) = r.started {
                    job.elapsed = start.elapsed();
                }
                job
            })
            .collect()
    }
    pub fn public_json(&self) -> String {
        #[derive(Serialize)]
        struct Item {
            id: u64,
            kind: Kind,
            state: Status,
            bytes: u64,
            total: Option<u64>,
            processed: u64,
        }
        #[derive(Serialize)]
        struct Snapshot {
            version: u8,
            jobs: Vec<Item>,
        }
        let g = self.lock();
        let jobs = g
            .items
            .iter()
            .map(|r| Item {
                id: r.job.id,
                kind: r.job.kind,
                state: r.job.status,
                bytes: r.job.bytes,
                total: r.job.total,
                processed: r.job.processed,
            })
            .collect();
        serde_json::to_string(&Snapshot { version: 1, jobs }).unwrap_or_default()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};
    #[test]
    fn merge_jobs_on_same_directory_serialize_and_another_can_run() {
        let q = Scheduler::new(2);
        let (ready, rx) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let key = Some(std::path::PathBuf::from("private/a"));
        q.submit_serial(
            Kind::Extract,
            "a",
            Arc::new(move |_| {
                ready.send(1).unwrap();
                wait.lock().unwrap().recv().unwrap();
                Ok(())
            }),
            false,
            key.clone(),
        )
        .unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        let (start, started) = mpsc::channel();
        let other = start.clone();
        q.submit_serial(
            Kind::Extract,
            "b",
            Arc::new(move |_| {
                start.send(2).unwrap();
                Ok(())
            }),
            false,
            Some("private".into()),
        )
        .unwrap();
        q.submit_serial(
            Kind::Extract,
            "c",
            Arc::new(move |_| {
                other.send(3).unwrap();
                Ok(())
            }),
            false,
            Some("private/b".into()),
        )
        .unwrap();
        assert_eq!(started.recv_timeout(Duration::from_secs(2)).unwrap(), 3);
        release.send(()).unwrap();
        assert_eq!(started.recv_timeout(Duration::from_secs(2)).unwrap(), 2);
        assert!(!q.public_json().contains("private"));
    }
    #[test]
    fn queue_cancel_keeps_other_work_private() {
        let q = Scheduler::new(1);
        let (tx, rx) = mpsc::channel();
        let rx = Mutex::new(rx);
        let a = q
            .submit(
                Kind::Test,
                "private name",
                Arc::new(move |c| {
                    rx.lock().unwrap().recv().unwrap();
                    c.progress(5, Some(12), 1, Some("private member"));
                    Ok(())
                }),
                false,
            )
            .unwrap();
        let b = q
            .submit(
                Kind::Test,
                "another",
                Arc::new(|_| panic!("Cancelled queued job ran")),
                false,
            )
            .unwrap();
        q.cancel(b);
        tx.send(()).unwrap();
        for _ in 0..100 {
            if q.list()
                .iter()
                .any(|r| r.id == a && r.status == Status::Completed)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let data = q.list();
        assert_eq!(data[0].status, Status::Completed);
        assert_eq!(data[1].status, Status::Cancelled);
        assert!(!q.public_json().contains("private"));
    }
}

#[cfg(test)]
mod pause_tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};
    #[test]
    fn extraction_pause_acknowledges_boundary_and_cancel_unblocks() {
        let q = Scheduler::new(1);
        let (ready, rx) = mpsc::channel();
        let (go, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let id = q
            .submit(
                Kind::Extract,
                "fixture",
                Arc::new(move |c| {
                    ready.send(()).unwrap();
                    wait.lock().unwrap().recv().unwrap();
                    c.progress_detail(3, Some(8), 0, Some("entry"), Some(3), Some(8));
                    if c.cancel.load(Ordering::Acquire) {
                        return Err(io::Error::from(io::ErrorKind::Interrupted));
                    }
                    panic!("paused extraction ran past boundary")
                }),
                false,
            )
            .unwrap();
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(q.set_paused(id, true));
        assert!(!q.list()[0].paused);
        go.send(()).unwrap();
        for _ in 0..100 {
            if q.list()[0].paused {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(q.list()[0].paused);
        assert_eq!(q.list()[0].current_bytes, Some(3));
        q.cancel(id);
        for _ in 0..100 {
            if q.list()[0].status == Status::Cancelled {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(q.list()[0].status, Status::Cancelled);
        assert!(!q.list()[0].paused);
    }
}
