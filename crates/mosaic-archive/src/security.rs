//! Host-side sink for untrusted archive workers. The decoder never sees the destination.
use crate::backend;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, FileTimes},
    io::{self, Write},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, UNIX_EPOCH},
};
use tempfile::TempDir;
#[path = "security/dirs.rs"]
mod dirs;
mod received;
pub use received::own_drop_inputs;
#[path = "security/publish.rs"]
mod publish;
use dirs::{Child, Dir};
#[cfg(test)]
#[path = "security/tests.rs"]
mod tests;

#[path = "security/limits.rs"]
mod limits;
pub use limits::{Conflict, EntryMeta, ExtractOptions, Limits, UpdateMode};
#[path = "security/stream.rs"]
mod stream;
fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn clash(p: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("destination already contains {}", p.display()),
    )
}
fn check_cancel(c: &AtomicBool) -> io::Result<()> {
    if c.load(Ordering::Acquire) {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "operation cancelled",
        ))
    } else {
        Ok(())
    }
}
pub fn worker_path() -> io::Result<&'static Path> {
    option_env!("MOSAIC_ARCHIVE_WORKER")
        .map(Path::new)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "archive sandbox is not packaged",
            )
        })
}
pub fn validate_name(name: &str, depth: usize) -> io::Result<&Path> {
    if name.is_empty()
        || name.len() > 4095
        || name.contains('\\')
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        || name.as_bytes().get(1) == Some(&b':')
        || name.split('/').count() > depth
        || name
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == ".." || p.len() > 255)
    {
        return Err(invalid("unsafe or excessive archive path"));
    }
    Ok(Path::new(name))
}
/// Explicit user-created destination. No implicit ancestors, no reuse of an
/// existing name and no traversal through links.
pub fn create_destination_folder(parent: &Path, name: &str) -> io::Result<PathBuf> {
    let leaf = validate_name(name, 1)?;
    let parent = std::path::absolute(parent)?;
    Dir::host(&parent)?.new_dir(leaf.as_os_str())?;
    Ok(parent.join(leaf))
}
fn timestamp(t: i64) -> io::Result<std::time::SystemTime> {
    let d = Duration::from_secs(t.unsigned_abs());
    (if t < 0 {
        UNIX_EPOCH.checked_sub(d)
    } else {
        UNIX_EPOCH.checked_add(d)
    })
    .ok_or_else(|| invalid("invalid modification time"))
}
fn apply_metadata(f: &File, meta: &EntryMeta, times: bool, mode: bool) -> io::Result<()> {
    if mode && let Some(m) = meta.mode {
        // Never restore elevated/sticky bits, group/world writes, ACLs or xattrs.
        let bits = if meta.directory {
            (m & 0o055) | 0o700
        } else {
            m & 0o755
        };
        f.set_permissions(fs::Permissions::from_mode(bits))?;
    }
    if times && let Some(t) = meta.modified {
        f.set_times(FileTimes::new().set_modified(timestamp(t)?))?
    }
    Ok(())
}
struct Pending {
    file: Option<File>,
    meta: EntryMeta,
    bytes: u64,
}
/// These fields describe the exact staged member and destination file examined by
/// the publisher. They are for local review only (not logs or public job data).
pub struct ConflictInfo<'a> {
    pub member: &'a Path,
    pub relative: &'a Path,
    pub incoming_size: u64,
    pub incoming_modified: Option<i64>,
    pub existing_size: u64,
    pub existing_modified: i64,
}
/// Counts refer to files, not folders. Renamed is a subset of written; counts
/// are returned only after the complete publication succeeds.
#[derive(Debug, PartialEq, Eq)]
pub struct ExtractOutcome {
    pub destination: PathBuf,
    pub written: usize,
    pub skipped: usize,
    pub renamed: usize,
}
pub struct Staging {
    storage: TempDir,
    staged: Dir,
    parent: Dir,
    directory: PathBuf,
    folder: Option<String>,
    require_new_folder: bool,
    conflict: Conflict,
    update: UpdateMode,
    flatten: bool,
    limits: Limits,
    started: Instant,
    paths: BTreeMap<PathBuf, EntryMeta>,
    pending: Option<Pending>,
    bytes: u64,
    entries: u64,
    name_budget: u64,
    disk_mark: u64,
    free_budget: u64,
    failed: bool,
    preserve_times: bool,
    preserve_permissions: bool,
    sources: BTreeSet<(u64, u64)>,
    nodes: u64,
}
impl Staging {
    pub fn new(
        directory: &Path,
        folder: Option<&str>,
        conflict: Conflict,
        flatten: bool,
        limits: Limits,
    ) -> io::Result<Self> {
        limits.validate()?;
        if let Some(name) = folder {
            validate_name(name, 1)?;
        }
        let parent = Dir::host(directory)?;
        let storage = tempfile::Builder::new()
            .prefix(".mosaic-archive-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(parent.proc_path())?;
        let root = Dir::from_private(storage.path())?;
        let staged = root.mkdir("payload")?;
        let mut s = Self {
            storage,
            staged,
            parent,
            directory: directory.to_owned(),
            folder: folder.map(str::to_owned),
            require_new_folder: false,
            conflict,
            update: UpdateMode::Replace,
            flatten,
            limits,
            started: Instant::now(),
            paths: BTreeMap::new(),
            pending: None,
            bytes: 0,
            entries: 0,
            name_budget: 0,
            disk_mark: 0,
            free_budget: 0,
            failed: false,
            preserve_times: true,
            preserve_permissions: false,
            sources: BTreeSet::new(),
            nodes: 0,
        };
        s.space()?;
        Ok(s)
    }
    pub fn protect_source(&mut self, path: &Path) -> io::Result<()> {
        let m = fs::symlink_metadata(path)?;
        if !m.is_file() {
            return Err(invalid("source is not a regular file"));
        }
        self.sources.insert((m.dev(), m.ino()));
        Ok(())
    }
    pub fn counters(&self) -> (u64, u64) {
        (self.bytes, self.entries)
    }
    fn clock(&self) -> io::Result<()> {
        if self.failed {
            return Err(invalid("discarded archive transaction"));
        }
        if self.started.elapsed() >= Duration::from_secs(self.limits.timeout_seconds) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "archive time budget exhausted",
            ));
        }
        Ok(())
    }
    fn space(&mut self) -> io::Result<()> {
        let free = self.parent.available()?;
        self.free_budget = free.checked_sub(self.limits.reserve_bytes).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::StorageFull,
                "free disk space below archive reserve",
            )
        })?;
        self.disk_mark = self.bytes;
        Ok(())
    }
    fn publish_broken(&mut self, cancel: &AtomicBool) -> io::Result<Option<PathBuf>> {
        self.clock()?;
        check_cancel(cancel)?;
        let Some(pending) = self.pending.take() else {
            return Ok(None);
        };
        if pending.meta.directory || pending.bytes == 0 {
            return Ok(None);
        }
        let Some(file) = pending.file else {
            return Ok(None);
        };
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.sync_all()?;
        drop(file);
        let relative = validate_name(&pending.meta.path, self.limits.max_depth)?;
        let parent = self.staged.descend(relative.parent().unwrap(), false)?;
        let root = Dir::from_private(self.storage.path())?;
        let recovery = root.mkdir("broken")?;
        parent.put(
            relative.file_name().unwrap(),
            &recovery,
            "unverified-data.partial",
            false,
        )?;
        let mut report = recovery.new_file(std::ffi::OsStr::new("README.txt"))?;
        writeln!(
            report,
            "UNVERIFIED PARTIAL ZIP DATA. CRC mismatch. Original archive unchanged. Do not execute or treat as verified.\nMember: {}\nBytes recovered: {}",
            pending.meta.path, pending.bytes
        )?;
        report.sync_all()?;
        check_cancel(cancel)?;
        let suffix = self
            .storage
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("partial");
        let name = format!(
            "mosaic-broken-{}",
            suffix.trim_start_matches(".mosaic-archive-")
        );
        root.put("broken", &self.parent, &name, false)?;
        Ok(Some(self.directory.join(name)))
    }
    pub fn commit(self) -> io::Result<PathBuf> {
        self.commit_with(&AtomicBool::new(false))
    }
    fn commit_with(self, cancel: &AtomicBool) -> io::Result<PathBuf> {
        self.commit_resolving(cancel, &mut |p| Err(clash(p.relative)))
            .map(|out| out.destination)
    }
    fn commit_resolving(
        mut self,
        cancel: &AtomicBool,
        resolve: &mut dyn FnMut(&ConflictInfo<'_>) -> io::Result<Conflict>,
    ) -> io::Result<ExtractOutcome> {
        self.clock()?;
        check_cancel(cancel)?;
        if self.pending.is_some() {
            return Err(invalid("incomplete archive entry"));
        }
        if self.require_new_folder && (self.folder.is_none() || self.update == UpdateMode::Fresh) {
            return Err(invalid("a separate folder requires a new directory"));
        }
        let count = self.paths.values().filter(|m| !m.directory).count();
        let fresh = if self.update != UpdateMode::Fresh
            && let Some(name) = self.folder.as_deref()
        {
            for (p, m) in self.paths.iter().rev().filter(|(_, m)| m.directory) {
                self.clock()?;
                check_cancel(cancel)?;
                apply_metadata(
                    &self.staged.descend(p, false)?.0,
                    m,
                    self.preserve_times,
                    self.preserve_permissions,
                )?;
            }
            // Publishing a new folder uses exactly one non-overwriting namespace operation.
            let stage_root = Dir::from_private(self.storage.path())?;
            check_cancel(cancel)?;
            match stage_root.put("payload", &self.parent, name, false) {
                Ok(()) => Some(self.directory.join(name)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && !self.require_new_folder => {
                    None
                }
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        if let Some(out) = fresh {
            return Ok(ExtractOutcome {
                destination: out,
                written: count,
                skipped: 0,
                renamed: 0,
            });
        }
        let target = match &self.folder {
            Some(n) => self.parent.sub(n)?,
            None => self.parent.dup()?,
        };
        let (written, renamed) = self.publish_into(&target, cancel, resolve)?;
        Ok(ExtractOutcome {
            destination: self
                .folder
                .map_or(self.directory.clone(), |n| self.directory.join(n)),
            written,
            skipped: count - written,
            renamed,
        })
    }
}
#[derive(Clone, Debug)]
pub struct ExtractProgress {
    pub publishing: bool,
    pub bytes: u64,
    pub processed: u64,
    pub current: Option<String>,
    pub current_bytes: Option<u64>,
    pub current_total: Option<u64>,
}
pub fn extract(
    path: &Path,
    destination: &Path,
    options: &ExtractOptions,
    password: Option<&str>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> io::Result<PathBuf> {
    extract_detailed(path, destination, options, password, cancel, &mut |p| {
        progress(p.bytes, p.processed)
    })
}
pub fn extract_detailed(
    path: &Path,
    destination: &Path,
    options: &ExtractOptions,
    password: Option<&str>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&ExtractProgress),
) -> io::Result<PathBuf> {
    extract_with_conflicts(
        path,
        destination,
        options,
        password,
        cancel,
        progress,
        &mut |p| Err(clash(p)),
    )
}
pub fn extract_with_conflicts(
    path: &Path,
    destination: &Path,
    options: &ExtractOptions,
    password: Option<&str>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&ExtractProgress),
    resolve: &mut dyn FnMut(&Path) -> io::Result<Conflict>,
) -> io::Result<PathBuf> {
    extract_reviewing_conflicts(
        path,
        destination,
        options,
        password,
        cancel,
        progress,
        &mut |info| resolve(info.relative),
    )
    .map(|out| out.destination)
}
pub fn extract_reviewing_conflicts(
    path: &Path,
    destination: &Path,
    options: &ExtractOptions,
    password: Option<&str>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&ExtractProgress),
    resolve: &mut dyn FnMut(&ConflictInfo<'_>) -> io::Result<Conflict>,
) -> io::Result<ExtractOutcome> {
    check_cancel(cancel)?;
    let mut stage = Staging::new(
        destination,
        options.folder.as_deref(),
        options.conflict,
        options.flatten,
        options.limits.clone(),
    )?;
    stage.update = options.update;
    stage.require_new_folder = options.require_new_folder;
    stage.preserve_times = options.preserve_times;
    stage.preserve_permissions = options.preserve_permissions;
    let inputs = backend::source_parts(path)?;
    fn stamp(path: &Path) -> io::Result<(u64, u64, u64, i64, i64, i64, i64)> {
        let m = fs::symlink_metadata(path)?;
        if !m.is_file() {
            return Err(invalid("source is not a regular file"));
        }
        Ok((
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
        ))
    }
    let before = inputs
        .iter()
        .map(|p| stamp(p))
        .collect::<io::Result<Vec<_>>>()?;
    for input in &inputs {
        stage.protect_source(input)?;
    }
    let result = backend::visit_with_limits(
        path,
        options.selected.as_deref(),
        password,
        cancel,
        &options.limits,
        &mut |event| {
            check_cancel(cancel)?;
            match event {
                backend::Event::Entry(e) => {
                    let directory = match e.kind.as_str() {
                        "directory" => true,
                        "file" => false,
                        _ => return Err(invalid("links and special entries cannot be extracted")),
                    };
                    if let Some(m) = e.mode
                        && !matches!(
                            (m & 0o170000, directory),
                            (0, _) | (0o040000, true) | (0o100000, false)
                        )
                    {
                        return Err(invalid("entry mode conflicts with type"));
                    }
                    let name = if directory {
                        e.path.strip_suffix('/').unwrap_or(&e.path)
                    } else {
                        &e.path
                    };
                    stage.begin(EntryMeta {
                        path: name.to_owned(),
                        directory,
                        size: e.size,
                        mode: e.mode,
                        modified: e.modified,
                    })?;
                }
                backend::Event::Data(d) => stage.write_chunk(d)?,
                backend::Event::End => stage.end()?,
            }
            let (b, n) = stage.counters();
            let active = stage.pending.as_ref();
            progress(&ExtractProgress {
                publishing: false,
                bytes: b,
                processed: n.saturating_sub(u64::from(active.is_some())),
                current: active.map(|p| p.meta.path.clone()),
                current_bytes: active.map(|p| p.bytes),
                current_total: active.and_then(|p| p.meta.size),
            });
            Ok(())
        },
    );
    check_cancel(cancel)?;
    let after = inputs
        .iter()
        .map(|p| stamp(p))
        .collect::<io::Result<Vec<_>>>()?;
    if before != after {
        return Err(invalid("source archive changed during extraction"));
    }
    match result {
        Err(e)
            if options.keep_broken
                && password.is_none()
                && inputs.len() == 1
                && e.kind() == io::ErrorKind::InvalidData
                && e.to_string() == "ZIP CRC mismatch" =>
        {
            match stage.publish_broken(cancel)? {
                Some(path) => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "ZIP CRC mismatch; unverified partial data saved separately: {}",
                        path.display()
                    ),
                )),
                None => Err(e),
            }
        }
        Err(e) => Err(e),
        Ok(()) => {
            let (bytes, processed) = stage.counters();
            progress(&ExtractProgress {
                publishing: true,
                bytes,
                processed,
                current: None,
                current_bytes: None,
                current_total: None,
            });
            stage.commit_resolving(cancel, resolve)
        }
    }
}
