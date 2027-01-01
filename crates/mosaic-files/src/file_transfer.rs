//! Shared local transfer engine. No GTK calls or clipboard access on the worker.
#[cfg(feature = "file-ui")]
pub mod dialog;
mod metadata;
mod staged;

use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    fmt, fs, io,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[cfg(feature = "file-ui")]
use crate::files_locale::tr;
#[cfg(not(feature = "file-ui"))]
fn tr(s: &str) -> &str {
    s
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Copy,
    Move,
}

#[derive(Clone)]
pub struct Batch {
    pub sources: Vec<PathBuf>,
    pub kind: Kind,
}

impl Batch {
    pub fn after_paste(mut self, completed: &HashSet<PathBuf>) -> Option<Self> {
        if self.kind == Kind::Move {
            self.sources.retain(|p| !completed.contains(p));
        }
        (!self.sources.is_empty()).then_some(self)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConflictPolicy {
    Ask,
    Replace,
    KeepBoth,
    Skip,
    ReplaceIfNewer,
    ReplaceIfSizeDiffers,
    Rename(OsString),
    MergeDirectories,
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Published(PathBuf),
    PublishedWithMetadataWarning(PathBuf),
    Skipped,
}

#[derive(Debug)]
pub enum TransferError {
    Metadata(PathBuf),
    Conflict,
    Changed(PathBuf),
    Cancelled,
    Recovery(PathBuf, io::Error),
    Io(io::Error),
}
impl From<io::Error> for TransferError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl fmt::Display for TransferError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Metadata(p) => write!(
                out,
                "{}: {}",
                tr("Не удалось сохранить права, владельца или атрибуты. Источник не удалён"),
                p.display()
            ),
            Self::Conflict => out.write_str(tr("Имя уже используется")),
            Self::Changed(p) => write!(
                out,
                "{}: {}",
                tr("Объект изменился во время операции"),
                p.display()
            ),
            Self::Cancelled => out.write_str(tr("Операция отменена")),
            Self::Recovery(p, e) => write!(
                out,
                "{}: {} ({e})",
                tr("Предыдущий объект сохранён для восстановления"),
                p.display()
            ),
            Self::Io(e) => e.fmt(out),
        }
    }
}
impl std::error::Error for TransferError {}
type Result<T> = std::result::Result<T, TransferError>;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum ObjectType {
    File,
    Directory,
    Link,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub ty: ObjectType,
    pub size: u64,
    pub modified: Option<SystemTime>,
    dev: u64,
    ino: u64,
    ctime: (i64, i64),
    mode: u32,
}
impl Snapshot {
    fn new(m: &fs::Metadata) -> Self {
        Self {
            ty: if m.is_symlink() {
                ObjectType::Link
            } else if m.is_file() {
                ObjectType::File
            } else if m.is_dir() {
                ObjectType::Directory
            } else {
                ObjectType::Other
            },
            size: m.len(),
            modified: m.modified().ok(),
            dev: m.dev(),
            ino: m.ino(),
            ctime: (m.ctime(), m.ctime_nsec()),
            mode: m.mode(),
        }
    }
    fn read(path: &Path) -> Result<Self> {
        Ok(Self::new(&fs::symlink_metadata(path)?))
    }
    fn optional(path: &Path) -> Result<Option<Self>> {
        match fs::symlink_metadata(path) {
            Ok(m) => Ok(Some(Self::new(&m))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn same_id(&self, other: &Self) -> bool {
        (self.dev, self.ino, self.ty) == (other.dev, other.ino, other.ty)
    }
    fn unchanged_after_rename(&self, other: &Self) -> bool {
        self.same_id(other)
            && self.modified == other.modified
            && self.mode == other.mode
            && self.size == other.size
    }
    fn verify(&self, path: &Path) -> Result<()> {
        if Self::read(path)? != *self {
            return Err(TransferError::Changed(path.to_owned()));
        }
        Ok(())
    }
    fn verify_id(&self, path: &Path) -> Result<()> {
        if !self.same_id(&Self::read(path)?) {
            return Err(TransferError::Changed(path.to_owned()));
        }
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct Conflict {
    pub source: PathBuf,
    pub target: PathBuf,
    pub incoming: Snapshot,
    pub existing: Snapshot,
}
pub trait Observer {
    fn decide(&mut self, conflict: &Conflict) -> ConflictPolicy;
    fn checkpoint(&mut self) -> Result<()> {
        Ok(())
    }
    fn begin_entry(&mut self, _path: &Path) {}
    fn bytes(&mut self, _count: u64) {}
    fn published(&mut self, _path: &Path) {}
    fn metadata_warning(&mut self) {}
}
struct Fixed(ConflictPolicy);
impl Observer for Fixed {
    fn decide(&mut self, _: &Conflict) -> ConflictPolicy {
        self.0.clone()
    }
}

pub fn transfer(
    source: &Path,
    directory: &Path,
    kind: Kind,
    policy: ConflictPolicy,
) -> Result<Outcome> {
    if policy == ConflictPolicy::Cancel {
        return Err(TransferError::Cancelled);
    }
    transfer_with(source, directory, kind, &mut Fixed(policy))
}

fn checked_name(name: &OsStr) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.as_bytes().iter().any(|b| matches!(b, b'/' | 0))
}
fn next_name(target: &Path, is_dir: bool) -> Result<PathBuf> {
    let name = Path::new(
        target
            .file_name()
            .ok_or_else(|| io::Error::other(tr("Нужен файл или папка")))?,
    );
    let ext = (!is_dir).then(|| name.extension()).flatten();
    let stem = ext
        .and_then(|_| name.file_stem())
        .unwrap_or(name.as_os_str());
    for idx in 1..10_000 {
        let mut candidate = stem.to_owned();
        candidate.push(" — копия");
        if idx > 1 {
            candidate.push(format!(" ({idx})"));
        }
        if let Some(ext) = ext {
            candidate.push(".");
            candidate.push(ext);
        }
        let p = target.with_file_name(candidate);
        if Snapshot::optional(&p)?.is_none() {
            return Ok(p);
        }
    }
    Err(TransferError::Conflict)
}
fn noreplace(from: &Path, to: &Path) -> io::Result<()> {
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(Into::into)
}
fn verify_target(target: &Path, expected: Option<&Snapshot>) -> Result<()> {
    if Snapshot::optional(target)?.as_ref() != expected {
        return Err(TransferError::Changed(target.to_owned()));
    }
    Ok(())
}

pub fn transfer_with(
    source: &Path,
    directory: &Path,
    kind: Kind,
    obs: &mut dyn Observer,
) -> Result<Outcome> {
    let name = source
        .file_name()
        .ok_or_else(|| io::Error::other(tr("Нужен файл или папка")))?;
    let dir = directory.canonicalize()?;
    let parent = source
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let source = parent.join(name);
    let snapshot = Snapshot::read(&source)?;
    if snapshot.ty == ObjectType::Directory && dir.starts_with(&source) {
        return Err(io::Error::other(tr("Папку нельзя поместить внутрь неё самой")).into());
    }
    let raw = dir.join(name);
    if parent == dir && kind == Kind::Move {
        return Ok(Outcome::Published(raw));
    }
    let mut target = if parent == dir {
        next_name(&raw, snapshot.ty == ObjectType::Directory)?
    } else {
        raw
    };
    let base = ParentIds {
        source: Snapshot::read(&parent)?,
        target: Snapshot::read(&dir)?,
    };
    let mut pending = vec![Work::Entry(source.clone(), target.clone(), 0, base)];
    let mut skipped = false;
    let mut warnings = false;
    while let Some(work) = pending.pop() {
        obs.checkpoint()?;
        match work {
            Work::Finish(src, identity, parents) => {
                parents.source.verify_id(src.parent().unwrap())?;
                if kind == Kind::Move {
                    identity.verify_id(&src)?;
                    match fs::remove_dir(&src) {
                        Ok(()) => obs.published(&src),
                        Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => skipped = true,
                        Err(e) => return Err(e.into()),
                    }
                }
            }
            Work::Entry(src, mut dst, depth, parents) => {
                parents.source.verify_id(src.parent().unwrap())?;
                parents.target.verify_id(dst.parent().unwrap())?;
                if depth > 256 {
                    return Err(io::Error::other(tr("Слишком большая глубина каталогов")).into());
                }
                let incoming = Snapshot::read(&src)?;
                let dest_parent = dst.parent().unwrap().to_owned();
                let dest_dir = Snapshot::read(&dest_parent)?;
                if dest_dir.ty != ObjectType::Directory {
                    return Err(TransferError::Changed(dest_parent));
                }
                let mut existing = Snapshot::optional(&dst)?;
                if let Some(old) = existing.clone() {
                    let info = Conflict {
                        source: src.clone(),
                        target: dst.clone(),
                        incoming: incoming.clone(),
                        existing: old.clone(),
                    };
                    let choice = obs.decide(&info);
                    obs.checkpoint()?;
                    incoming.verify(&src)?;
                    parents.source.verify_id(src.parent().unwrap())?;
                    dest_dir.verify_id(&dest_parent)?;
                    verify_target(&dst, Some(&old))?;
                    match choice {
                        ConflictPolicy::Ask => return Err(TransferError::Conflict),
                        ConflictPolicy::Cancel => return Err(TransferError::Cancelled),
                        ConflictPolicy::Skip => {
                            skipped = true;
                            continue;
                        }
                        ConflictPolicy::KeepBoth => {
                            dst = next_name(&dst, incoming.ty == ObjectType::Directory)?;
                            existing = None;
                        }
                        ConflictPolicy::Rename(name) => {
                            if !checked_name(&name) {
                                return Err(io::Error::other(tr("Недопустимое имя файла")).into());
                            }
                            dst = dst.with_file_name(name);
                            if Snapshot::optional(&dst)?.is_some() {
                                return Err(TransferError::Conflict);
                            }
                            existing = None;
                        }
                        ConflictPolicy::MergeDirectories
                            if incoming.ty == ObjectType::Directory
                                && old.ty == ObjectType::Directory =>
                        {
                            if incoming.same_id(&old)
                                || dst.canonicalize()?.starts_with(src.canonicalize()?)
                            {
                                return Err(TransferError::Conflict);
                            }
                            let children = fs::read_dir(&src)?.collect::<io::Result<Vec<_>>>()?;
                            let children_parents = ParentIds {
                                source: incoming.clone(),
                                target: old,
                            };
                            pending.push(Work::Finish(src, incoming, parents));
                            for child in children.into_iter().rev() {
                                pending.push(Work::Entry(
                                    child.path(),
                                    dst.join(child.file_name()),
                                    depth + 1,
                                    children_parents.clone(),
                                ));
                            }
                            continue;
                        }
                        ConflictPolicy::MergeDirectories => return Err(TransferError::Conflict),
                        policy => {
                            if incoming.ty == ObjectType::Directory
                                || old.ty == ObjectType::Directory
                                || matches!(incoming.ty, ObjectType::Other)
                                || matches!(old.ty, ObjectType::Other)
                                || incoming.same_id(&old)
                            {
                                return Err(TransferError::Conflict);
                            }
                            let eligible = match policy {
                                ConflictPolicy::Replace => true,
                                ConflictPolicy::ReplaceIfSizeDiffers => incoming.size != old.size,
                                ConflictPolicy::ReplaceIfNewer => {
                                    matches!((incoming.modified,old.modified),(Some(a),Some(b)) if a>b)
                                }
                                _ => unreachable!(),
                            };
                            if !eligible {
                                skipped = true;
                                continue;
                            }
                        }
                    }
                }
                if depth == 0 {
                    target = dst.clone();
                }
                obs.begin_entry(&src);
                obs.checkpoint()?;
                incoming.verify(&src)?;
                parents.source.verify_id(src.parent().unwrap())?;
                dest_dir.verify_id(&dest_parent)?;
                verify_target(&dst, existing.as_ref())?;
                if kind == Kind::Move && existing.is_none() {
                    match noreplace(&src, &dst) {
                        Ok(()) => {
                            obs.published(&dst);
                            continue;
                        }
                        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
                        Err(e) => return Err(e.into()),
                    }
                }
                if staged::install(
                    &src,
                    &dst,
                    &incoming,
                    &dest_dir,
                    existing.as_ref(),
                    (kind, &parents.source),
                    obs,
                )? {
                    warnings = true;
                    obs.metadata_warning();
                }
            }
        }
    }
    Ok(if skipped {
        Outcome::Skipped
    } else if warnings {
        Outcome::PublishedWithMetadataWarning(target)
    } else {
        Outcome::Published(target)
    })
}
#[derive(Clone)]
struct ParentIds {
    source: Snapshot,
    target: Snapshot,
}
enum Work {
    Entry(PathBuf, PathBuf, usize, ParentIds),
    Finish(PathBuf, Snapshot, ParentIds),
}
