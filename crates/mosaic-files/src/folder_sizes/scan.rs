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
    Partial(u64),
    Unstable,
    Unindexed,
}

impl From<rustix::io::Errno> for ScanError {
    fn from(_: rustix::io::Errno) -> Self {
        Self::Unavailable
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

pub(super) fn scan(path: &Path, cancel: &AtomicBool) -> Result<(u64, Stamp), ScanError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(ScanError::Cancelled);
    }
    let root = open(path, DIRECTORY_FLAGS, Mode::empty())?;
    let info = fstat(&root)?;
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
