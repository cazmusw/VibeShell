#[path = "folder_sizes/scan.rs"]
mod scan;
#[path = "folder_sizes/cache.rs"]
mod cache;

use cache::{Record, affected, read_cache, save, timestamp};
use scan::{ScanError, directory_stamp, scan};
#[cfg(test)]
use cache::write_cache;

use gtk::{gio, glib};
use mosaic_shell_tools::diagnostics;
use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, Stat, fstat, open, openat, statat};
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs::{DirBuilder, File},
    io::{self, Read, Write},
    os::unix::{ffi::OsStringExt, fs::DirBuilderExt},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const REFRESH_INTERVAL: Duration = Duration::from_secs(45);
const MAX_CACHE_AGE: u64 = 7 * 24 * 60 * 60;
const MAX_RECORDS: usize = 512;
const MAX_PATH_BYTES: usize = 4096;
const MAX_CACHE_BYTES: usize = 12 * 1024 * 1024;
// A parent timestamp cannot detect writes deep inside an existing subtree.
const RECHECK_AFTER: u64 = 180;
const CACHE_VERSION: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Cached(u64),
    Measured(u64),
    Unavailable,
    Partial(u64),
}

type Publish = Box<dyn Fn(&Path, Value)>;

struct Job {
    folders: Vec<PathBuf>,
    force: bool,
    publish: Publish,
}

pub struct Queue {
    cache_file: PathBuf,
    running: Cell<bool>,
    cancel: RefCell<Option<Arc<AtomicBool>>>,
    next: RefCell<Option<Job>>,
    invalidations: RefCell<HashSet<PathBuf>>,
}

impl Queue {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            cache_file: glib::user_cache_dir().join("mosaic-files/folder-sizes.json"),
            running: Cell::new(false),
            cancel: RefCell::new(None),
            next: RefCell::new(None),
            invalidations: RefCell::default(),
        })
    }

    pub fn busy(&self) -> bool {
        self.running.get()
    }

    pub fn cancel(&self) {
        self.next.take();
        if let Some(cancel) = self.cancel.borrow().as_ref() {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    pub fn submit(
        self: &Rc<Self>,
        folders: Vec<PathBuf>,
        force: bool,
        publish: impl Fn(&Path, Value) + 'static,
    ) {
        self.cancel();
        if !folders.is_empty() {
            self.next.replace(Some(Job {
                folders,
                force,
                publish: Box::new(publish),
            }));
        }
        self.start();
    }

    pub fn invalidate(self: &Rc<Self>, paths: impl IntoIterator<Item = PathBuf>) {
        self.invalidations.borrow_mut().extend(paths);
        self.cancel();
        self.start();
    }

    fn start(self: &Rc<Self>) {
        if self.running.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            loop {
                let Some(queue) = weak.upgrade() else { return };
                let invalidations = queue.invalidations.take();
                let job = queue.next.take();
                if job.is_none() && invalidations.is_empty() {
                    queue.cancel.take();
                    queue.running.set(false);
                    return;
                }
                let cancel = Arc::new(AtomicBool::new(false));
                queue.cancel.replace(Some(cancel.clone()));
                let path = queue.cache_file.clone();
                drop(queue);

                let (folders, force, publish) = job.map_or_else(
                    || (Vec::new(), false, None),
                    |job| (job.folders, job.force, Some(job.publish)),
                );
                let (send, recv) = async_channel::bounded(16);
                let token = cancel.clone();
                let worker = gio::spawn_blocking(move || {
                    work(
                        &path,
                        folders,
                        force,
                        invalidations,
                        &token,
                        |path, value| {
                            let _ = send.send_blocking((path, value));
                        },
                    );
                });
                while let Ok((path, value)) = recv.recv().await {
                    if !cancel.load(Ordering::Relaxed)
                        && let Some(publish) = publish.as_ref()
                        && weak.strong_count() > 0
                    {
                        publish(&path, value);
                    }
                }
                if worker.await.is_err() {
                    diagnostics::event("files", "folder_size_worker_failed", 0);
                }
            }
        });
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn work(
    path: &Path,
    folders: Vec<PathBuf>,
    force: bool,
    mut invalidations: HashSet<PathBuf>,
    cancel: &AtomicBool,
    mut publish: impl FnMut(PathBuf, Value),
) {
    let records = read_cache(path);
    let now = timestamp();
    let mut pending = Vec::new();
    let mut stale = Vec::new();
    for folder in &folders {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if let Some(record) = records.get(folder)
            && !affected(folder, &invalidations)
            && now.saturating_sub(record.measured_at) <= MAX_CACHE_AGE
            && directory_stamp(folder) == Ok(record.stamp)
        {
            let age = now.saturating_sub(record.measured_at);
            if !force && record.measured_at <= now && age < RECHECK_AFTER {
                publish(folder.clone(), Value::Measured(record.bytes));
            } else {
                publish(folder.clone(), Value::Cached(record.bytes));
                stale.push(folder.clone());
            }
        } else {
            pending.push(folder.clone());
        }
    }

    let mut updates = HashMap::new();
    let mut saved = Instant::now();
    for folder in pending.into_iter().chain(stale) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let (value, record) = match scan(&folder, cancel) {
            Ok((bytes, stamp)) => (
                Value::Measured(bytes),
                Some(Record {
                    path: folder.as_os_str().as_encoded_bytes().to_vec(),
                    stamp,
                    bytes,
                    measured_at: timestamp(),
                }),
            ),
            Err(ScanError::Cancelled) => break,
            Err(ScanError::Unavailable) => (Value::Unavailable, None),
            Err(ScanError::Partial(bytes)) => (Value::Partial(bytes), None),
        };
        publish(folder.clone(), value);
        if folder.as_os_str().as_encoded_bytes().len() <= MAX_PATH_BYTES {
            updates.insert(folder, record);
            if saved.elapsed() >= Duration::from_secs(2) {
                save(path, &invalidations, std::mem::take(&mut updates));
                invalidations.clear();
                saved = Instant::now();
            }
        }
    }
    save(path, &invalidations, updates);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    fn allocated(path: &Path) -> u64 {
        fs::symlink_metadata(path).unwrap().blocks() * 512
    }

    #[test]
    fn counts_sparse_files_and_hard_links_by_disk_allocation() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        let data = root.join(".hidden");
        fs::write(&data, [1; 8192]).unwrap();
        File::options()
            .write(true)
            .open(&data)
            .unwrap()
            .set_len(1 << 30)
            .unwrap();
        fs::hard_link(&data, root.join("alias")).unwrap();
        assert_eq!(
            scan(root, &AtomicBool::new(false)).unwrap().0,
            allocated(root) + allocated(&data)
        );
    }

    #[test]
    fn measures_deep_tree_without_following_links() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("tree");
        let outside = scratch.path().join("outside");
        let deep = (0..212).fold(root.clone(), |path, _| path.join("d"));
        fs::create_dir_all(&deep).unwrap();
        fs::write(&outside, [0; 24]).unwrap();
        fs::write(deep.join("nested"), [0; 3]).unwrap();
        symlink(&outside, deep.join("file-link")).unwrap();
        symlink(&root, deep.join("loop")).unwrap();
        let cancel = AtomicBool::new(false);
        let expected = deep
            .ancestors()
            .take_while(|p| p.starts_with(&root))
            .map(allocated)
            .sum::<u64>()
            + allocated(&deep.join("nested"))
            + allocated(&deep.join("loop"))
            + allocated(&deep.join("file-link"));
        assert_eq!(scan(&root, &cancel).unwrap().0, expected);
        assert_eq!(
            scan(&deep.join("loop"), &cancel),
            Err(ScanError::Unavailable)
        );
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(scan(&root, &cancel), Err(ScanError::Cancelled));
    }

    #[test]
    fn inaccessible_child_is_marked_incomplete() {
        let scratch = tempfile::tempdir().unwrap();
        let blocked = scratch.path().join("blocked");
        fs::create_dir(&blocked).unwrap();
        fs::write(blocked.join("file"), [0; 11]).unwrap();
        fs::set_permissions(&blocked, Permissions::from_mode(0o000)).unwrap();
        let result = scan(scratch.path(), &AtomicBool::new(false));
        let accessible = open(&blocked, DIRECTORY_FLAGS, Mode::empty()).is_ok();
        fs::set_permissions(&blocked, Permissions::from_mode(0o700)).unwrap();
        if accessible {
            assert_eq!(
                result.unwrap().0,
                allocated(scratch.path()) + allocated(&blocked) + allocated(&blocked.join("file"))
            );
        } else {
            assert!(matches!(result, Err(ScanError::Partial(_))));
        }
    }

    #[test]
    fn replaces_corrupt_cache_and_revalidates_nested_changes() {
        let scratch = tempfile::tempdir().unwrap();
        let cache = scratch.path().join("cache.json");
        let folder = scratch.path().join("folder");
        let nested = folder.join("nested");
        fs::create_dir_all(&nested).unwrap();
        let file = nested.join("file");
        fs::write(&cache, b"{").unwrap();
        fs::write(&file, [0; 7]).unwrap();
        assert!(read_cache(&cache).is_empty());
        let measure = |force, invalidations| {
            let mut values = Vec::new();
            work(
                &cache,
                vec![folder.clone()],
                force,
                invalidations,
                &AtomicBool::new(false),
                |_, value| values.push(value),
            );
            values
        };
        let total = || allocated(&folder) + allocated(&nested) + allocated(&file);
        let before = total();
        assert_eq!(measure(false, HashSet::new()), [Value::Measured(before)]);
        let stamp = directory_stamp(&folder).unwrap();
        fs::write(&file, [1; 32768]).unwrap();
        assert_eq!(directory_stamp(&folder).unwrap(), stamp);
        let after = total();
        assert_eq!(measure(false, HashSet::new()), [Value::Measured(before)]);
        assert_eq!(
            measure(true, HashSet::new()),
            [Value::Cached(before), Value::Measured(after)]
        );
        assert_eq!(read_cache(&cache)[&folder].bytes, after);
        let mut stale = read_cache(&cache).remove(&folder).unwrap();
        stale.measured_at -= RECHECK_AFTER;
        write_cache(
            &cache,
            &HashSet::new(),
            HashMap::from([(folder.clone(), Some(stale))]),
        )
        .unwrap();
        assert_eq!(
            measure(false, HashSet::new()),
            [Value::Cached(after), Value::Measured(after)]
        );
        assert_eq!(
            measure(false, HashSet::from([nested])),
            [Value::Measured(after)]
        );
    }
}
