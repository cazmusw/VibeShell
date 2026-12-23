mod cache;
mod index;
mod mounts;
mod pages;
mod scan;
mod watch;
mod worker;
use gtk::glib;
use mosaic_platform::diagnostics;
use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, Stat, fstat, open, openat, statat};
#[cfg(test)]
use scan::{DIRECTORY_FLAGS, ScanError, scan};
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
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_CACHE_AGE: u64 = 7 * 24 * 60 * 60;
const MAX_RECORDS: usize = 512;
const MAX_PATH_BYTES: usize = 4096;
const MAX_CACHE_BYTES: usize = 12 * 1024 * 1024;
const CACHE_VERSION: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Cached(u64),
    Measured(u64),
    Unavailable,
    Virtual,
    Changing,
    /// Lower bound from the first, budgeted pass; never a cached or exact total.
    Deferred(u64),
    Partial(u64),
}

struct Driver(std::sync::mpsc::Sender<worker::Command>);

thread_local! {
    static DRIVER: RefCell<std::rc::Weak<Driver>> = RefCell::default();
    static NEXT_ID: Cell<u64> = const { Cell::new(1) };
}

pub struct Queue {
    driver: Rc<Driver>,
    client: u64,
    active: RefCell<Option<(Arc<AtomicBool>, glib::JoinHandle<()>)>>,
}

impl Queue {
    pub fn new() -> Rc<Self> {
        let driver = DRIVER.with(|slot| {
            if let Some(driver) = slot.borrow().upgrade() {
                return driver;
            }
            let path = glib::user_cache_dir().join("mosaic-files/folder-sizes.json");
            let (send, recv) = std::sync::mpsc::channel();
            let driver = Rc::new(Driver(send));
            let started = std::thread::Builder::new()
                .name("mosaic-folder-index".into())
                .spawn(move || worker::serve(&path, recv));
            if started.is_err() {
                diagnostics::event("files", "folder_size_worker_failed", 0);
            }
            *slot.borrow_mut() = Rc::downgrade(&driver);
            driver
        });
        Self::with_driver(driver)
    }

    fn with_driver(driver: Rc<Driver>) -> Rc<Self> {
        let client = NEXT_ID.with(|id| {
            let n = id.get();
            id.set(n + 1);
            n
        });
        Rc::new(Self {
            driver,
            client,
            active: RefCell::default(),
        })
    }

    pub fn cancel(&self) {
        if let Some((token, listener)) = self.active.take() {
            token.store(true, Ordering::Relaxed);
            listener.abort();
            let _ = self.driver.0.send(worker::Command::Hide(self.client));
        }
    }

    pub fn submit(
        &self,
        folders: Vec<PathBuf>,
        force: bool,
        publish: impl Fn(&Path, Value) + 'static,
    ) {
        self.cancel();
        if folders.is_empty() {
            return;
        }
        let (send, recv) = async_channel::bounded(64);
        let token = Arc::new(AtomicBool::new(false));
        if let Err(std::sync::mpsc::SendError(worker::Command::Show(_, folders, _, _, _))) =
            self.driver.0.send(worker::Command::Show(
                self.client,
                folders,
                force,
                token.clone(),
                send,
            ))
        {
            for p in &folders {
                publish(p, Value::Unavailable);
            }
            return;
        }
        let listener = glib::spawn_future_local(async move {
            while let Ok((path, value)) = recv.recv().await {
                publish(&path, value);
            }
        });
        self.active.replace(Some((token, listener)));
    }

    pub fn verify_children(&self, parent: Option<PathBuf>) {
        if let Some(parent) = parent {
            let _ = self.driver.0.send(worker::Command::Verify(parent));
        }
    }

    pub fn invalidate(&self, paths: impl IntoIterator<Item = PathBuf>) {
        let _ = self
            .driver
            .0
            .send(worker::Command::Invalidate(paths.into_iter().collect()));
    }
}
impl Drop for Queue {
    fn drop(&mut self) {
        self.cancel();
    }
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
}
#[cfg(test)]
mod index_tests;
