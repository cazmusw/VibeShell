use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Stamp {
    dev: u64,
    ino: u64,
    modified: (i64, u64),
    changed: (i64, u64),
}

impl Stamp {
    pub(super) fn id(self) -> (u64, u64) {
        (self.dev, self.ino)
    }
}

impl From<Stat> for Stamp {
    fn from(stat: Stat) -> Self {
        Self {
            dev: stat.st_dev,
            ino: stat.st_ino,
            modified: (stat.st_mtime, stat.st_mtime_nsec),
            changed: (stat.st_ctime, stat.st_ctime_nsec),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ScanError {
    Cancelled,
    Unavailable,
    RootUnavailable,
    Partial(u64),
    Unstable,
    Unindexed,
    Deferred(u64),
    Virtual,
}

impl From<rustix::io::Errno> for ScanError {
    fn from(_: rustix::io::Errno) -> Self {
        Self::Unavailable
    }
}

/// Bounded preview and rate-limited live progress for large cold trees.
/// Blocks from unfinished pages are provisional; only the final measurement
/// goes through the generation check and into the persistent cache.
pub(super) struct Work<'a> {
    remaining: usize,
    pub base: u64,
    last: u64,
    next: std::time::Instant,
    publish: &'a mut dyn FnMut(u64),
}
impl<'a> Work<'a> {
    pub fn new(quick: bool, publish: &'a mut dyn FnMut(u64)) -> Self {
        Self {
            remaining: if quick { 256 } else { usize::MAX },
            base: 0,
            last: 0,
            next: std::time::Instant::now() + Duration::from_millis(500),
            publish,
        }
    }
    pub fn charge(&mut self, blocks: u64) -> Result<(), ScanError> {
        if self.remaining == 0 {
            return Err(ScanError::Deferred(blocks));
        }
        self.remaining -= 1;
        Ok(())
    }
    pub fn report(&mut self, blocks: u64) {
        let bytes = blocks.saturating_mul(512);
        let now = std::time::Instant::now();
        if bytes > self.last && now >= self.next {
            (self.publish)(bytes);
            self.last = bytes;
            self.next = now + Duration::from_millis(500);
        }
    }
}
pub(super) const DIRECTORY_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK);

pub(super) fn directory_stamp(path: &Path) -> Result<Stamp, ScanError> {
    let stat = statat(CWD, path, AtFlags::SYMLINK_NOFOLLOW)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
        return Err(ScanError::Unavailable);
    }
    Ok(stat.into())
}

#[cfg(test)]
pub(super) fn scan(path: &Path, cancel: &AtomicBool) -> Result<(u64, Stamp), ScanError> {
    scan_on(
        path,
        cancel,
        &mounts::virtual_devices(),
        &mut Work::new(false, &mut |_| {}),
    )
}

pub(super) fn scan_on(
    path: &Path,
    cancel: &AtomicBool,
    virtual_devs: &HashSet<u64>,
    work: &mut Work,
) -> Result<(u64, Stamp), ScanError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(ScanError::Cancelled);
    }
    let root = open(path, DIRECTORY_FLAGS, Mode::empty())?;
    let info = fstat(&root)?;
    if virtual_devs.contains(&info.st_dev) {
        return Err(ScanError::Virtual);
    }
    let stamp = Stamp::from(info);
    let mut stack = vec![Dir::new(root)?];
    let mut seen = HashSet::from([(info.st_dev, info.st_ino)]);
    let mut blocks = info.st_blocks;
    let mut incomplete = false;
    let mut visited = 0usize;

    while let Some(dir) = stack.last_mut() {
        if cancel.load(Ordering::Relaxed) {
            return Err(ScanError::Cancelled);
        }
        let Some(child) = dir.read() else {
            stack.pop();
            continue;
        };
        let Ok(child) = child else {
            incomplete = true;
            stack.pop();
            continue;
        };
        let name = child.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        visited += 1;
        if visited.is_multiple_of(256) {
            work.report(blocks as u64);
        }
        if visited.is_multiple_of(1024) {
            // Yield between batches, even on a hot filesystem cache.
            std::thread::sleep(Duration::from_millis(2));
        }
        let parent = dir.fd()?;
        let info = match statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(info) => info,
            Err(rustix::io::Errno::NOENT) => continue,
            Err(_) => {
                incomplete = true;
                continue;
            }
        };
        if virtual_devs.contains(&info.st_dev) {
            continue;
        }
        let directory = FileType::from_raw_mode(info.st_mode) == FileType::Directory;
        // Count hard links once per measured tree and break bind-mount cycles.
        if (directory || info.st_nlink > 1) && !seen.insert((info.st_dev, info.st_ino)) {
            continue;
        }
        blocks = blocks
            .checked_add(info.st_blocks)
            .ok_or(ScanError::Unavailable)?;
        if directory {
            match openat(parent, name, DIRECTORY_FLAGS, Mode::empty()).and_then(Dir::new) {
                Ok(child) => stack.push(child),
                Err(_) => incomplete = true,
            }
        }
    }
    // st_blocks is expressed in 512-byte units, also for sparse files.
    let bytes = u64::try_from(blocks)
        .map_err(|_| ScanError::Unavailable)?
        .checked_mul(512)
        .ok_or(ScanError::Unavailable)?;
    if incomplete {
        return Err(ScanError::Partial(bytes));
    }
    if directory_stamp(path)? != stamp {
        return Err(ScanError::Unavailable);
    }
    Ok((bytes, stamp))
}

#[cfg(test)]
mod progress_tests {
    use super::*;
    #[test]
    fn live_progress_is_throttled_and_does_not_repeat_or_rewind() {
        let mut observed = vec![];
        {
            let mut sink = |bytes| observed.push(bytes);
            let mut work = Work::new(false, &mut sink);
            work.next = std::time::Instant::now();
            work.report(2);
            work.report(8); // within cooldown
            work.next = std::time::Instant::now();
            work.report(1); // restarted slow path has not caught up yet
            work.report(2);
            work.report(10);
        }
        assert_eq!(observed, [2 * 512, 10 * 512]);
    }
}
