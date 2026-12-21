use super::{
    MAX_CACHE_AGE, MAX_PATH_BYTES, Value,
    cache::{Record, affected, read_cache, save, timestamp},
    scan::{ScanError, directory_stamp, scan},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};


// A parent timestamp cannot detect writes deep inside an existing subtree.
pub(super) const RECHECK_AFTER: u64 = 180;

pub(super) fn work(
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
