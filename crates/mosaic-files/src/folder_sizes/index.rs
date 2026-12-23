use super::{
    pages::Page,
    scan::{DIRECTORY_FLAGS, ScanError, Stamp, directory_stamp},
    watch::{Events, Id, MAX_WATCHES, Watches},
    *,
};
use std::time::Instant;

const MAX_PAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_TREE_KEYS: usize = 131072;
const MAX_ROOT_KEYS: usize = 131072;
const RETRY_AFTER: Duration = Duration::from_secs(180);
const ROOT_PROBE: Duration = Duration::from_secs(15);

struct Root {
    pub value: Value,
    pub stamp: Option<Stamp>,
    deps: HashSet<Id>,
    checked: Instant,
    probed: Instant,
    last_used: u64,
}

pub(super) struct Index {
    roots: HashMap<PathBuf, Root>,
    pages: HashMap<Id, Arc<Page>>,
    watches: Watches,
    mountinfo: Vec<u8>,
    virtual_devs: HashSet<u64>,
    dirty: HashSet<PathBuf>,
    evicted: HashSet<PathBuf>,
    clock: u64,
    weight: usize,
    root_keys: usize,
    root_limit: usize,
    watch_limit: usize,
    #[cfg(test)]
    pub page_reads: usize,
}

impl Default for Index {
    fn default() -> Self {
        Self::new(MAX_RECORDS, MAX_WATCHES)
    }
}

impl Index {
    pub fn new(root_limit: usize, watch_limit: usize) -> Self {
        let mountinfo = mounts::read().unwrap_or_default();
        Self {
            roots: HashMap::new(),
            pages: HashMap::new(),
            watches: Watches::new(watch_limit),
            virtual_devs: mounts::parse(mountinfo.as_slice()),
            mountinfo,
            dirty: HashSet::new(),
            evicted: HashSet::new(),
            clock: 0,
            weight: 0,
            root_keys: 0,
            root_limit,
            watch_limit,
            #[cfg(test)]
            page_reads: 0,
        }
    }

    pub fn refresh_mounts(&mut self) -> bool {
        mounts::read().is_ok_and(|current| self.update_mounts(current))
    }

    fn update_mounts(&mut self, current: Vec<u8>) -> bool {
        if self.mountinfo == current {
            return false;
        }
        // Mounting a volume onto a directory need not change its parent's
        // stamp or produce a watch event. Compare the entire topology, not
        // only the set of devices belonging to kernel filesystems.
        self.virtual_devs = mounts::parse(current.as_slice());
        self.mountinfo = current;
        self.reset();
        true
    }

    fn remove(&mut self, path: &Path) {
        if let Some(row) = self.roots.remove(path) {
            self.root_keys -= row.deps.len();
        }
    }

    pub fn changes(&mut self) -> HashSet<PathBuf> {
        std::mem::take(&mut self.dirty)
    }

    pub fn evictions(&mut self) -> HashSet<PathBuf> {
        std::mem::take(&mut self.evicted)
    }

    pub fn verify_children(&mut self, parent: &Path) {
        let keys = self
            .roots
            .iter()
            .filter(|(p, _)| p.parent() == Some(parent))
            .flat_map(|(_, r)| r.deps.iter().copied())
            .collect();
        self.invalidate(&keys);
    }

    fn invalidate(&mut self, changed: &HashSet<Id>) {
        if changed.is_empty() {
            return;
        }
        self.roots.retain(|p, r| {
            let keep = r.deps.is_disjoint(changed);
            if !keep {
                self.dirty.insert(p.clone());
                self.root_keys -= r.deps.len();
            }
            keep
        });
        self.pages.retain(|id, p| {
            let keep =
                !changed.contains(id) && !p.linked.iter().any(|(link, _)| changed.contains(link));
            if !keep {
                self.weight -= p.weight;
            }
            keep
        });
    }

    pub fn events(&mut self) {
        match self.watches.poll() {
            Events::Changed(ids) => {
                self.invalidate(&ids);
            }
            Events::Lost => {
                self.reset();
            }
        }
    }

    pub(super) fn reset(&mut self) {
        self.dirty.extend(self.roots.keys().cloned());
        self.roots.clear();
        self.pages.clear();
        self.root_keys = 0;
        self.weight = 0;
        self.watches = Watches::new(self.watch_limit);
    }

    pub fn invalidate_paths(&mut self, changed: &HashSet<PathBuf>) {
        let ids = changed
            .iter()
            .filter_map(|p| directory_stamp(p).ok().map(Stamp::id))
            .collect();
        self.invalidate(&ids);
        // A missing path and an unmonitored filesystem have no meaningful wd.
        let paths = self
            .roots
            .iter()
            .filter(|(p, row)| {
                cache::affected(p, changed)
                    && (!matches!(row.value, Value::Measured(_)) || changed.contains(*p))
            })
            .map(|(p, _)| p.clone())
            .collect::<Vec<_>>();
        for path in paths {
            self.remove(&path);
            self.dirty.insert(path);
        }
    }

    pub fn hint(&self, path: &Path) -> Option<Value> {
        self.roots.get(path).map(|r| r.value)
    }

    pub fn fresh(&mut self, path: &Path, probe: bool) -> Option<Value> {
        let row = self.roots.get_mut(path)?;
        if !matches!(row.value, Value::Measured(_))
            && (probe || row.checked.elapsed() >= RETRY_AFTER)
        {
            self.remove(path);
            return None;
        }
        if probe || row.probed.elapsed() >= ROOT_PROBE {
            row.probed = Instant::now();
            let current = directory_stamp(path).ok();
            if current != row.stamp {
                let key = current.map(Stamp::id);
                self.remove(path);
                self.dirty.insert(path.to_owned());
                if let Some(key) = key {
                    self.invalidate(&HashSet::from([key]));
                }
                return None;
            }
        }
        self.clock += 1;
        row.last_used = self.clock;
        Some(row.value)
    }

    /// Reconcile one root. None means a concurrent mutation/cancellation won:
    /// do not install an exact answer from a mixed generation.
    #[cfg(test)]
    pub fn measure(&mut self, path: &Path, cancel: &AtomicBool) -> Option<(Value, Option<Stamp>)> {
        self.measure_then(path, cancel, || {})
    }

    #[cfg(test)]
    pub(super) fn measure_then(
        &mut self,
        path: &Path,
        cancel: &AtomicBool,
        before_commit: impl FnOnce(),
    ) -> Option<(Value, Option<Stamp>)> {
        self.attempt(path, cancel, false, before_commit, &mut |_| {})
    }

    pub fn attempt(
        &mut self,
        path: &Path,
        cancel: &AtomicBool,
        quick: bool,
        before_commit: impl FnOnce(),
        progress: &mut dyn FnMut(u64),
    ) -> Option<(Value, Option<Stamp>)> {
        // Cheap roots finish before a large sibling monopolizes the disk. Pages
        // certified during the quick pass remain reusable for the full pass.
        let mut work = scan::Work::new(quick, progress);
        let mut deps = HashSet::new();
        let mut complete = true;
        let result = self.walk(path, cancel, &mut deps, &mut complete, &mut work);
        let (value, stamp) = match result {
            Ok((n, s)) => (
                if complete {
                    Value::Measured(n)
                } else {
                    Value::Cached(n)
                },
                Some(s),
            ),
            Err(ScanError::RootUnavailable) => (Value::Unavailable, None),
            Err(ScanError::Partial(n)) => (Value::Partial(n), directory_stamp(path).ok()),
            Err(ScanError::Virtual) => (Value::Virtual, directory_stamp(path).ok()),
            Err(ScanError::Deferred(blocks)) => {
                return Some((Value::Deferred(blocks.saturating_mul(512)), None));
            }
            Err(ScanError::Unstable | ScanError::Cancelled) => return None,
            Err(_) if quick => return Some((Value::Deferred(0), None)),
            Err(_) => {
                // Incomplete permissions or a graph too large for the index:
                // bounded persistent memory, still report available allocation.
                match scan::scan_on(path, cancel, &self.virtual_devs, &mut work) {
                    Ok((n, s)) => (Value::Cached(n), Some(s)),
                    Err(ScanError::Partial(n)) => (Value::Partial(n), directory_stamp(path).ok()),
                    Err(ScanError::Cancelled | ScanError::Unstable) => return None,
                    Err(_) => (Value::Unavailable, None),
                }
            }
        };
        before_commit();
        if self.refresh_mounts() {
            // No certification across a change in mount topology.
            return None;
        }
        match self.watches.poll() {
            Events::Lost => {
                self.reset();
                return None;
            }
            Events::Changed(ids) => {
                self.invalidate(&ids);
                if !deps.is_disjoint(&ids) {
                    return None;
                }
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        self.remove(path);
        if deps.len() > MAX_ROOT_KEYS {
            deps.clear();
        }
        let mut evicted = false;
        while self.roots.len() >= self.root_limit || self.root_keys + deps.len() > MAX_ROOT_KEYS {
            let Some(victim) = self
                .roots
                .iter()
                .min_by_key(|(_, r)| r.last_used)
                .map(|(p, _)| p.clone())
            else {
                break;
            };
            self.remove(&victim);
            self.evicted.insert(victim);
            evicted = true;
        }
        self.clock += 1;
        self.root_keys += deps.len();
        self.roots.insert(
            path.to_owned(),
            Root {
                value,
                stamp,
                deps,
                checked: Instant::now(),
                probed: Instant::now(),
                last_used: self.clock,
            },
        );
        // The freshly reconciled root must not be queued as stale again
        // just because an older generation was invalidated during the pass.
        self.dirty.remove(path);
        if evicted || !complete || self.clock.is_multiple_of(256) {
            self.collect();
        }
        Some((value, stamp))
    }

    pub fn collect(&mut self) {
        let used: HashSet<_> = self
            .roots
            .values()
            .flat_map(|r| r.deps.iter().copied())
            .collect();
        self.pages.retain(|key, p| {
            if used.contains(key) {
                true
            } else {
                self.weight -= p.weight;
                false
            }
        });
        self.watches.retain(&used);
    }

    fn walk(
        &mut self,
        path: &Path,
        cancel: &AtomicBool,
        deps: &mut HashSet<Id>,
        covered: &mut bool,
        work: &mut scan::Work,
    ) -> Result<(u64, Stamp), ScanError> {
        let root =
            open(path, DIRECTORY_FLAGS, Mode::empty()).map_err(|_| ScanError::RootUnavailable)?;
        let stamp = Stamp::from(fstat(&root)?);
        if self.virtual_devs.contains(&stamp.id().0) {
            return Err(ScanError::Virtual);
        }
        let mut stack = vec![(PathBuf::new(), stamp.id())];
        let mut blocks = 0u64;
        let mut partial = false;
        let mut pending_path_bytes = 0usize;
        while let Some((relative, id)) = stack.pop() {
            pending_path_bytes -= relative.as_os_str().len();
            if cancel.load(Ordering::Relaxed) {
                return Err(ScanError::Cancelled);
            }
            work.charge(blocks)?;
            work.base = blocks;
            work.report(blocks);
            if !deps.insert(id) {
                continue;
            }
            if deps.len() + stack.len() > MAX_TREE_KEYS {
                return Err(ScanError::Unindexed);
            }
            let page = if let Some(page) = self.pages.get(&id) {
                page.clone()
            } else {
                let fd = match pages::open_directory(&root, &relative) {
                    Ok(fd) => fd,
                    Err(rustix::io::Errno::ACCESS | rustix::io::Errno::PERM) => {
                        partial = true;
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                };
                #[cfg(test)]
                {
                    self.page_reads += 1;
                }
                let page = match pages::read(
                    fd,
                    id,
                    &mut self.watches,
                    cancel,
                    &self.virtual_devs,
                    work,
                ) {
                    Ok(page) => Arc::new(page),
                    Err(ScanError::Deferred(part)) => {
                        return Err(ScanError::Deferred(blocks.saturating_add(part)));
                    }
                    Err(error) => return Err(error),
                };
                if page.covered && !page.partial && self.weight + page.weight <= MAX_PAGE_BYTES {
                    self.weight += page.weight;
                    self.pages.insert(id, page.clone());
                } else {
                    *covered = false;
                }
                page
            };
            partial |= page.partial;
            blocks = blocks
                .checked_add(page.blocks)
                .ok_or(ScanError::Unavailable)?;
            for &(id, b) in &page.linked {
                if deps.insert(id) {
                    blocks = blocks.checked_add(b).ok_or(ScanError::Unavailable)?;
                }
            }
            if deps.len() + stack.len() + page.children.len() > MAX_TREE_KEYS {
                return Err(ScanError::Unindexed);
            }
            for (name, k) in &page.children {
                let next = relative.join(name);
                pending_path_bytes += next.as_os_str().len();
                if pending_path_bytes > MAX_PAGE_BYTES {
                    return Err(ScanError::Unindexed);
                }
                stack.push((next, *k));
            }
        }
        if directory_stamp(path)? != stamp {
            return Err(ScanError::Unstable);
        }
        let bytes = blocks.checked_mul(512).ok_or(ScanError::Unavailable)?;
        if partial {
            Err(ScanError::Partial(bytes))
        } else {
            Ok((bytes, stamp))
        }
    }
}

#[cfg(test)]
mod virtual_tests {
    use super::*;
    #[test]
    fn virtual_roots_return_no_disk_size_without_enumerating() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path();
        let dev = directory_stamp(path).unwrap().id().0;
        let mut index = Index::default();
        index.virtual_devs.insert(dev); // deterministic synthetic kernel mount
        let live = AtomicBool::new(false);
        assert_eq!(index.measure(path, &live).unwrap().0, Value::Virtual);
        assert_eq!(index.page_reads, 0);
        let mut publish = |_| {};
        assert_eq!(
            scan::scan_on(
                path,
                &live,
                &index.virtual_devs,
                &mut scan::Work::new(false, &mut publish)
            ),
            Err(ScanError::Virtual)
        );
    }

    #[test]
    fn changed_real_mount_invalidates_index_without_changing_virtual_devices() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path();
        let mut index = Index::default();
        let live = AtomicBool::new(false);
        assert!(matches!(
            index.measure(path, &live).unwrap().0,
            Value::Measured(_)
        ));
        let original = index.mountinfo.clone();
        let devices = index.virtual_devs.clone();
        let reads = index.page_reads;
        assert!(!index.update_mounts(original.clone()));
        assert!(index.hint(path).is_some());
        assert!(index.changes().is_empty());
        let mut changed = original.clone();
        changed
            .extend_from_slice(b"\n90000 1 8:77 / /synthetic-mount rw - ext4 /dev/synthetic rw\n");
        assert!(index.update_mounts(changed.clone()));
        assert_eq!(index.virtual_devs, devices);
        assert_eq!(index.changes(), HashSet::from([path.to_owned()]));
        assert!(index.hint(path).is_none());
        assert!(index.pages.is_empty());
        assert!(!index.update_mounts(changed));
        assert!(index.changes().is_empty());
        assert!(index.update_mounts(original));
        assert!(matches!(
            index.measure(path, &live).unwrap().0,
            Value::Measured(_)
        ));
        assert_eq!(index.page_reads, 2 * reads);
    }
}
