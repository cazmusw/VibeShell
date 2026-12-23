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
        Self {
            roots: HashMap::new(),
            pages: HashMap::new(),
            watches: Watches::new(watch_limit),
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
    pub fn measure(&mut self, path: &Path, cancel: &AtomicBool) -> Option<(Value, Option<Stamp>)> {
        self.measure_then(path, cancel, || {})
    }

    pub(super) fn measure_then(
        &mut self,
        path: &Path,
        cancel: &AtomicBool,
        before_commit: impl FnOnce(),
    ) -> Option<(Value, Option<Stamp>)> {
        let mut deps = HashSet::new();
        let mut complete = true;
        let result = self.walk(path, cancel, &mut deps, &mut complete);
        let (value, stamp) = match result {
            Ok((n, s)) => (
                if complete {
                    Value::Measured(n)
                } else {
                    Value::Cached(n)
                },
                Some(s),
            ),
            Err(ScanError::Unstable | ScanError::Cancelled) => return None,
            Err(_) => {
                // Incomplete permissions or a graph too large for the index:
                // bounded persistent memory, still report available allocation.
                match scan::scan(path, cancel) {
                    Ok((n, s)) => (Value::Cached(n), Some(s)),
                    Err(ScanError::Partial(n)) => (Value::Partial(n), directory_stamp(path).ok()),
                    Err(ScanError::Cancelled | ScanError::Unstable) => return None,
                    Err(_) => (Value::Unavailable, None),
                }
            }
        };
        before_commit();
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
    ) -> Result<(u64, Stamp), ScanError> {
        let root = open(path, DIRECTORY_FLAGS, Mode::empty())?;
        let stamp = Stamp::from(fstat(&root)?);
        let mut stack = vec![(PathBuf::new(), stamp.id())];
        let mut blocks = 0u64;
        let mut pending_path_bytes = 0usize;
        while let Some((relative, id)) = stack.pop() {
            pending_path_bytes -= relative.as_os_str().len();
            if cancel.load(Ordering::Relaxed) {
                return Err(ScanError::Cancelled);
            }
            if !deps.insert(id) {
                continue;
            }
            if deps.len() + stack.len() > MAX_TREE_KEYS {
                return Err(ScanError::Unindexed);
            }
            let page = if let Some(page) = self.pages.get(&id) {
                page.clone()
            } else {
                let fd = pages::open_directory(&root, &relative)?;
                #[cfg(test)]
                {
                    self.page_reads += 1;
                }
                let page = Arc::new(pages::read(fd, id, &mut self.watches, cancel)?);
                if page.covered && self.weight + page.weight <= MAX_PAGE_BYTES {
                    self.weight += page.weight;
                    self.pages.insert(id, page.clone());
                } else {
                    *covered = false;
                }
                page
            };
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
        Ok((
            blocks.checked_mul(512).ok_or(ScanError::Unavailable)?,
            stamp,
        ))
    }
}
