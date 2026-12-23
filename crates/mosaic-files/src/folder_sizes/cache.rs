use super::{scan::Stamp, *};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Record {
    pub(super) path: Vec<u8>,
    pub(super) stamp: Stamp,
    pub(super) bytes: u64,
    pub(super) measured_at: u64,
}

#[derive(Serialize, Deserialize)]
struct CacheFile {
    version: u8,
    entries: Vec<Record>,
}

type Records = HashMap<PathBuf, Record>;

pub(super) fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn affected(path: &Path, invalidations: &HashSet<PathBuf>) -> bool {
    invalidations
        .iter()
        .any(|changed| path.starts_with(changed) || changed.starts_with(path))
}

pub(super) fn save(
    path: &Path,
    invalidations: &HashSet<PathBuf>,
    updates: HashMap<PathBuf, Option<Record>>,
) {
    if (!updates.is_empty() || !invalidations.is_empty())
        && let Err(error) = write_cache(path, invalidations, updates)
    {
        diagnostics::event(
            "files",
            "folder_sizes_cache_failed",
            error.raw_os_error().unwrap_or(0),
        );
    }
}

pub(super) fn read_cache(path: &Path) -> Records {
    let Ok(fd) = open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return Records::new();
    };
    let file = File::from(fd);
    if !file
        .metadata()
        .is_ok_and(|data| data.is_file() && data.len() <= MAX_CACHE_BYTES as u64)
    {
        return Records::new();
    }
    let mut bytes = Vec::new();
    if file
        .take(MAX_CACHE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_CACHE_BYTES
    {
        return Records::new();
    }
    let Ok(cache) = serde_json::from_slice::<CacheFile>(&bytes) else {
        return Records::new();
    };
    if cache.version != CACHE_VERSION || cache.entries.len() > MAX_RECORDS {
        return Records::new();
    }
    cache
        .entries
        .into_iter()
        .filter_map(|record| {
            if record.path.len() > MAX_PATH_BYTES || record.path.contains(&0) {
                return None;
            }
            let path = PathBuf::from(OsString::from_vec(record.path.clone()));
            path.is_absolute().then_some((path, record))
        })
        .collect()
}

pub(super) fn write_cache(
    path: &Path,
    invalidations: &HashSet<PathBuf>,
    updates: HashMap<PathBuf, Option<Record>>,
) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    let lock = File::from(open(
        parent.join("folder-sizes.lock"),
        OFlags::CREATE | OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::RUSR | Mode::WUSR,
    )?);
    // Merge with another session's changes without blocking a foreground scan.
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
        Err(std::fs::TryLockError::Error(error)) => return Err(error),
    }

    let mut records = read_cache(path);
    records.retain(|path, _| !affected(path, invalidations));
    let now = timestamp();
    for (folder, record) in updates {
        if let Some(record) = record {
            records.insert(folder, record);
        } else {
            records.remove(&folder);
        }
    }
    let mut entries: Vec<_> = records
        .into_values()
        .filter(|record| now.saturating_sub(record.measured_at) <= MAX_CACHE_AGE)
        .collect();
    entries.sort_unstable_by(|a, b| b.measured_at.cmp(&a.measured_at).then(a.path.cmp(&b.path)));
    entries.truncate(MAX_RECORDS);
    let cache = CacheFile {
        version: CACHE_VERSION,
        entries,
    };
    let mut file = tempfile::NamedTempFile::with_prefix_in(".folder-sizes-", parent)?;
    {
        let mut writer = io::BufWriter::new(file.as_file_mut());
        serde_json::to_writer(&mut writer, &cache)?;
        writer.flush()?;
    }
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}
