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

/// A dropped URI list may be produced *after* a lengthy extraction. Keep the
/// selected directory's inode alive throughout negotiation, and match the job's
/// actual destination against it. Paths with symlink components are not targets.
pub struct DropDirectory {
    path: PathBuf,
    handle: fs::File,
}

impl DropDirectory {
    pub fn capture(path: &Path) -> Result<Self> {
        use rustix::fs::{Mode, OFlags, ResolveFlags, openat2};
        if !path.is_absolute()
            || path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        {
            return Err(TransferError::Changed(path.to_owned()));
        }
        let fd = openat2(
            CWD,
            path,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )
        .map_err(io::Error::from)?;
        Ok(Self {
            path: path.to_owned(),
            handle: fd.into(),
        })
    }
    pub fn validate(&self) -> Result<()> {
        let now = Self::capture(&self.path)?;
        self.match_snapshot(&Snapshot::new(&now.handle.metadata()?))
    }
    /// Open the exact selected/merge child directory relative to the still
    /// held root. Path revalidation is a UX check; all writes use this fd.
    fn open_parent(&self, path: &Path, expected: &Snapshot) -> Result<fs::File> {
        use rustix::fs::{Mode, OFlags, ResolveFlags, openat2};
        self.validate()?;
        let relative = path
            .strip_prefix(&self.path)
            .map_err(|_| TransferError::Changed(path.to_owned()))?;
        if relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(TransferError::Changed(path.to_owned()));
        }
        let relative = if relative.as_os_str().is_empty() {
            Path::new(".")
        } else {
            relative
        };
        let open = |base: &fs::File| -> Result<fs::File> {
            Ok(openat2(
                base,
                relative,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
                ResolveFlags::NO_SYMLINKS | ResolveFlags::BENEATH,
            )
            .map_err(io::Error::from)?
            .into())
        };
        let fd = open(&self.handle)?;
        if !expected.same_id(&Snapshot::new(&fd.metadata()?)) {
            return Err(TransferError::Changed(path.to_owned()));
        }
        Ok(fd)
    }
    fn validate_parent(&self, path: &Path, expected: &Snapshot) -> Result<()> {
        let displayed = Self::capture(path)?;
        if !expected.same_id(&Snapshot::new(&displayed.handle.metadata()?)) {
            return Err(TransferError::Changed(path.to_owned()));
        }
        self.validate()
    }
    fn match_snapshot(&self, now: &Snapshot) -> Result<()> {
        if Snapshot::new(&self.handle.metadata()?).same_id(now) {
            Ok(())
        } else {
            Err(TransferError::Changed(self.path.clone()))
        }
    }
}

pub fn transfer_with(
    source: &Path,
    directory: &Path,
    kind: Kind,
    obs: &mut dyn Observer,
) -> Result<Outcome> {
    transfer_checked(source, directory, kind, obs, None)
}

fn transfer_checked(
    source: &Path,
    directory: &Path,
    kind: Kind,
    obs: &mut dyn Observer,
    guard: Option<&DropDirectory>,
) -> Result<Outcome> {
    let name = source
        .file_name()
        .ok_or_else(|| io::Error::other(tr("Нужен файл или папка")))?;
    let dir = if let Some(guard) = guard {
        if kind != Kind::Copy || directory != guard.path {
            return Err(TransferError::Changed(directory.to_owned()));
        }
        guard.validate()?;
        directory.to_owned()
    } else {
        directory.canonicalize()?
    };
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
    if let Some(guard) = guard {
        guard.validate()?;
        guard.match_snapshot(&base.target)?;
    }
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
                if guard.is_some() && depth > 0 {
                    // A merge child can be renamed while the worker is paused.
                    obs.checkpoint()?;
                }
                if depth > 256 {
                    return Err(io::Error::other(tr("Слишком большая глубина каталогов")).into());
                }
                let incoming = Snapshot::read(&src)?;
                let dest_parent = dst.parent().unwrap().to_owned();
                let dest_dir = Snapshot::read(&dest_parent)?;
                // Do not rebind a merge to a substitute directory between
                // the previous identity check and this fresh metadata read.
                if dest_dir.ty != ObjectType::Directory || !parents.target.same_id(&dest_dir) {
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
                    (kind, &parents.source, guard),
                    obs,
                )
                .map_err(|e| match e {
                    TransferError::Changed(p)
                        if guard.is_some() && p.starts_with("/proc/self/fd") =>
                    {
                        TransferError::Changed(dst.clone())
                    }
                    other => other,
                })? {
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

#[cfg(test)]
mod guarded_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    enum Phase {
        Scan,
        Copying,
        BeforePublish,
        BetweenChecks,
    }
    struct ReplaceDirectory {
        dest: PathBuf,
        held: PathBuf,
        phase: Phase,
        stages: usize,
        begun: bool,
        fired: bool,
        touched_replacement: bool,
        symlink_target: bool,
    }
    impl ReplaceDirectory {
        fn replace_dir(&mut self) {
            fs::rename(&self.dest, &self.held).unwrap();
            if self.symlink_target {
                let unrelated = self.held.with_file_name("unrelated");
                fs::create_dir(&unrelated).unwrap();
                std::os::unix::fs::symlink(&unrelated, &self.dest).unwrap();
            } else {
                fs::create_dir(&self.dest).unwrap();
            }
            fs::write(self.dest.join("sentinel"), b"unrelated").unwrap();
            // The substitute may contain the same staging names. Do not remove
            // or set attributes on unrelated copies just because names match.
            for e in fs::read_dir(&self.held).unwrap().flatten() {
                if e.file_name()
                    .to_string_lossy()
                    .starts_with(".mosaic-transfer-")
                {
                    let shadow = self.dest.join(e.file_name());
                    fs::create_dir(&shadow).unwrap();
                    fs::create_dir(shadow.join("payload")).unwrap();
                    fs::set_permissions(shadow.join("payload"), fs::Permissions::from_mode(0o711))
                        .unwrap();
                    fs::write(shadow.join("payload/sentinel"), b"duplicate name").unwrap();
                }
            }
            self.stages = Self::stages_in(&self.dest);
            self.fired = true;
        }
        fn stages_in(path: &Path) -> usize {
            fs::read_dir(path)
                .unwrap()
                .flatten()
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with(".mosaic-transfer-")
                })
                .count()
        }
    }
    impl Observer for ReplaceDirectory {
        fn decide(&mut self, conflict: &Conflict) -> ConflictPolicy {
            if conflict.incoming.ty == ObjectType::Directory
                && conflict.existing.ty == ObjectType::Directory
            {
                if matches!(self.phase, Phase::BetweenChecks) {
                    self.begun = true;
                }
                ConflictPolicy::MergeDirectories
            } else {
                ConflictPolicy::Replace
            }
        }
        fn begin_entry(&mut self, _: &Path) {
            self.begun = true;
        }
        fn bytes(&mut self, _: u64) {
            if matches!(self.phase, Phase::Copying) && !self.fired {
                self.replace_dir();
            }
            if self.fired {
                self.touched_replacement |= Self::stages_in(&self.dest) > self.stages;
            }
        }
        fn checkpoint(&mut self) -> Result<()> {
            if self.fired {
                self.touched_replacement |= Self::stages_in(&self.dest) > self.stages;
            } else if self.begun {
                if matches!(self.phase, Phase::BetweenChecks) {
                    // After choosing Merge: decision checkpoint, first child
                    // work-loop checkpoint, then gap between parent checks.
                    self.stages += 1;
                    if self.stages == 3 {
                        self.replace_dir();
                    }
                } else if matches!(self.phase, Phase::Scan) {
                    // One checkpoint immediately after begin_entry, another
                    // during scan, both before stage allocation.
                    self.stages += 1;
                    if self.stages == 2 {
                        self.stages = 0;
                        self.replace_dir();
                    }
                } else if matches!(self.phase, Phase::BeforePublish)
                    && Self::stages_in(&self.dest) > 0
                {
                    self.stages += 1;
                    // File of one block: materialization, reading, comparing,
                    // applying metadata, then pre-publication checkpoint.
                    if self.stages == 5 {
                        self.replace_dir();
                    }
                }
            }
            Ok(())
        }
    }
    fn race(phase: Phase, nested: bool, symlink_target: bool) {
        let root = tempfile::tempdir().unwrap();
        let source_root = root.path().join("source");
        fs::create_dir(&source_root).unwrap();
        let target_root = root.path().join("destination");
        fs::create_dir(&target_root).unwrap();
        let (source, target_dir) = if nested {
            let from = source_root.join("nested");
            let to = target_root.join("nested");
            fs::create_dir(&from).unwrap();
            fs::create_dir(&to).unwrap();
            (from, to)
        } else {
            (source_root.clone(), target_root.clone())
        };
        let payload = source.join("file");
        let bytes = b"new bytes";
        fs::write(&payload, bytes).unwrap();
        fs::write(target_dir.join("file"), b"existing").unwrap();
        let guard = DropDirectory::capture(&target_root).unwrap();
        let held = root.path().join("renamed");
        let mut observer = ReplaceDirectory {
            dest: target_dir.clone(),
            held: held.clone(),
            phase,
            stages: 0,
            begun: false,
            fired: false,
            touched_replacement: false,
            symlink_target,
        };
        let incoming = if nested {
            source.as_path()
        } else {
            payload.as_path()
        };
        assert!(
            transfer_checked(
                incoming,
                &target_root,
                Kind::Copy,
                &mut observer,
                Some(&guard)
            )
            .is_err()
        );
        assert!(observer.fired, "injection hook not reached");
        assert_eq!(fs::read(payload).unwrap(), bytes);
        assert_eq!(fs::read(held.join("file")).unwrap(), b"existing");
        assert_eq!(fs::read(target_dir.join("sentinel")).unwrap(), b"unrelated");
        assert!(!target_dir.join("file").exists());
        assert_eq!(
            ReplaceDirectory::stages_in(&held),
            0,
            "private staged data left behind after destination rename"
        );
        assert!(
            !observer.touched_replacement,
            "stage allocated inside substitute"
        );
        for e in fs::read_dir(&target_dir).unwrap().flatten() {
            if e.file_name()
                .to_string_lossy()
                .starts_with(".mosaic-transfer-")
            {
                assert_eq!(
                    fs::read(e.path().join("payload/sentinel")).unwrap(),
                    b"duplicate name"
                );
                assert_eq!(
                    fs::metadata(e.path().join("payload")).unwrap().mode() & 0o777,
                    0o711
                );
            }
        }
    }
    #[test]
    fn guarded_copy_never_allocates_stage_in_substituted_folder() {
        race(Phase::Scan, false, false);
    }
    #[test]
    fn guarded_copy_cleanup_remains_anchored_during_copy() {
        race(Phase::Copying, false, false);
    }
    #[test]
    fn guarded_copy_cleanup_remains_anchored_before_publish_in_merged_child() {
        race(Phase::BeforePublish, true, false);
    }
    #[test]
    fn guarded_copy_never_rebinds_merge_child_between_parent_checks() {
        race(Phase::BetweenChecks, true, false);
    }
    #[test]
    fn guarded_copy_never_redirects_into_symlink_substitution() {
        race(Phase::Copying, false, true);
    }
    #[test]
    fn guarded_copy_does_not_report_published_path_after_destination_rename() {
        struct MoveOnPublish {
            original: PathBuf,
            moved: PathBuf,
        }
        impl Observer for MoveOnPublish {
            fn decide(&mut self, _: &Conflict) -> ConflictPolicy {
                ConflictPolicy::Replace
            }
            fn published(&mut self, _: &Path) {
                fs::rename(&self.original, &self.moved).unwrap();
                fs::create_dir(&self.original).unwrap();
                fs::write(self.original.join("sentinel"), b"unrelated").unwrap();
            }
        }
        let root = tempfile::tempdir().unwrap();
        let input = root.path().join("input");
        fs::write(&input, b"new source").unwrap();
        for index in 0..2 {
            let original = root.path().join(format!("target-{index}"));
            let moved = root.path().join(format!("moved-{index}"));
            fs::create_dir(&original).unwrap();
            if index == 1 {
                fs::write(original.join("input"), b"prior").unwrap();
            }
            let guard = DropDirectory::capture(&original).unwrap();
            let mut observer = MoveOnPublish {
                original: original.clone(),
                moved: moved.clone(),
            };
            // Publication really completed in the held directory, but its
            // displayed path is no longer accurate; retain both copies and
            // report a failure rather than a misleading successful URI.
            assert!(
                matches!(transfer_checked(&input,&original,Kind::Copy,&mut observer,Some(&guard)),
                Err(TransferError::Changed(p)) if p==original)
            );
            assert_eq!(fs::read(&input).unwrap(), b"new source");
            assert_eq!(fs::read(moved.join("input")).unwrap(), b"new source");
            assert_eq!(fs::read(original.join("sentinel")).unwrap(), b"unrelated");
            assert!(!original.join("input").exists());
            assert_eq!(ReplaceDirectory::stages_in(&moved), 0);
        }
    }
    #[test]
    fn guarded_exchange_and_noreplace_preserve_source_and_real_display_path() {
        let root = tempfile::tempdir().unwrap();
        let source_root = root.path().join("source");
        fs::create_dir(&source_root).unwrap();
        let dest = root.path().join("destination");
        fs::create_dir(&dest).unwrap();
        let input = source_root.join("данные");
        let output = dest.join("данные");
        fs::write(&input, b"new source").unwrap();
        let guard = DropDirectory::capture(&dest).unwrap();
        for old in [None, Some(b"previous contents")] {
            if let Some(old) = old {
                fs::write(&output, old).unwrap();
            }
            let result = transfer_checked(
                &input,
                &dest,
                Kind::Copy,
                &mut Fixed(ConflictPolicy::Replace),
                Some(&guard),
            )
            .unwrap();
            assert_eq!(result, Outcome::Published(output.clone()));
            assert_eq!(fs::read(&output).unwrap(), b"new source");
            assert_eq!(fs::read(&input).unwrap(), b"new source");
            assert_eq!(ReplaceDirectory::stages_in(&dest), 0);
        }
    }
}
