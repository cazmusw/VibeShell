use super::*;
use rustix::fs::{Mode, OFlags, ResolveFlags, fstatvfs, open, openat2, statvfs};
use std::{
    collections::HashMap,
    fs::{File, FileTimes, OpenOptions},
    io::{Read, Seek, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{OpenOptionsExt, PermissionsExt, symlink},
    },
};

const BUFFER: usize = 128 * 1024;
type Manifest = Vec<(PathBuf, Snapshot)>;

fn at(root: &Path, rel: &Path) -> PathBuf {
    if rel.as_os_str().is_empty() {
        root.to_owned()
    } else {
        root.join(rel)
    }
}

fn mount_id(path: &Path) -> Result<u64> {
    use rustix::fs::{AtFlags, StatxFlags, statx};
    let flags = StatxFlags::MNT_ID;
    let stat = statx(
        CWD,
        path,
        AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT,
        flags,
    )
    .map_err(io::Error::from)?;
    if stat.stx_mask & flags.bits() == 0 {
        return Err(io::Error::from(io::ErrorKind::Unsupported).into());
    }
    Ok(stat.stx_mnt_id)
}

fn scan(
    source: &Path,
    exclude: Option<&Snapshot>,
    boundary: Option<u64>,
    obs: &mut dyn Observer,
) -> Result<Manifest> {
    let mut list = Vec::new();
    let mut seen = HashSet::new();
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        obs.checkpoint()?;
        let path = at(source, &rel);
        if let Some(mnt) = boundary
            && mount_id(&path)? != mnt
        {
            return Err(io::Error::other(tr(
                "Перемещение вложенной точки монтирования не поддерживается",
            ))
            .into());
        }
        let snap = Snapshot::read(&path)?;
        if snap.ty == ObjectType::Directory {
            if exclude.is_some_and(|x| x.same_id(&snap)) || !seen.insert((snap.dev, snap.ino)) {
                return Err(io::Error::other(tr("Папку нельзя поместить внутрь неё самой")).into());
            }
            for entry in fs::read_dir(&path)? {
                obs.checkpoint()?;
                todo.push(rel.join(entry?.file_name()));
            }
        } else if snap.ty == ObjectType::Other {
            return Err(io::Error::other(tr("Этот тип объекта нельзя скопировать")).into());
        }
        list.push((rel, snap));
    }
    Ok(list)
}

#[cfg(feature = "file-ui")]
pub(super) fn measure(source: &Path, obs: &mut dyn Observer) -> Result<(u64, u64)> {
    let manifest = scan(source, None, None, obs)?;
    let bytes = manifest
        .iter()
        .filter(|(_, s)| s.ty == ObjectType::File)
        .fold(0u64, |sum, (_, s)| sum.saturating_add(s.size));
    Ok((manifest.len() as u64, bytes))
}

fn read_file(path: &Path) -> io::Result<File> {
    Ok(File::from(open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?))
}

fn materialize(source: &Path, dest: &Path, snap: &Snapshot, obs: &mut dyn Observer) -> Result<()> {
    snap.verify(source)?;
    if snap.ty == ObjectType::Directory {
        fs::create_dir(dest)?;
        return Ok(());
    }
    if snap.ty == ObjectType::Link {
        symlink(fs::read_link(source)?, dest)?;
        snap.verify(source)?;
        return Ok(());
    }
    let mut input = read_file(source)?;
    if Snapshot::new(&input.metadata()?) != *snap {
        return Err(TransferError::Changed(source.to_owned()));
    }
    let mut output = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dest)?;
    let mut a = vec![0u8; BUFFER];
    let mut b = vec![0u8; BUFFER];
    let mut bytes = 0;
    while bytes < snap.size {
        obs.checkpoint()?;
        let count = (snap.size - bytes).min(BUFFER as u64) as usize;
        input.read_exact(&mut a[..count])?;
        output.write_all(&a[..count])?;
        bytes += count as u64;
        obs.bytes(count as u64);
    }
    if input.read(&mut a[..1])? != 0 {
        return Err(TransferError::Changed(source.to_owned()));
    }
    output.sync_all()?;
    input.rewind()?;
    output.rewind()?;
    let mut remaining = snap.size;
    while remaining > 0 {
        obs.checkpoint()?;
        let n = remaining.min(BUFFER as u64) as usize;
        input.read_exact(&mut a[..n])?;
        output.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            return Err(io::Error::other(tr("Копия не прошла проверку")).into());
        }
        remaining -= n as u64;
    }
    set_attributes(&output, snap)?;
    snap.verify(source)?;
    Ok(())
}
fn set_attributes(file: &File, snap: &Snapshot) -> io::Result<()> {
    file.set_permissions(fs::Permissions::from_mode(snap.mode & 0o777))?;
    if let Some(t) = snap.modified {
        file.set_times(FileTimes::new().set_modified(t))?;
    }
    file.sync_all()
}

struct Stage {
    path: PathBuf,
    id: Snapshot,
    preserve: bool,
    pinned: Option<File>,
}
impl Stage {
    fn new(dir: &Path, parent: Option<&File>) -> Result<Self> {
        let path = tempfile::Builder::new()
            .prefix(".mosaic-transfer-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(dir)?
            .keep();
        let id = Snapshot::read(&path)?;
        let mut stage = Self {
            path,
            id,
            preserve: false,
            pinned: None,
        };
        if let Some(fd) = parent {
            let child = File::from(
                openat2(
                    fd,
                    stage.path.file_name().unwrap(),
                    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                    Mode::empty(),
                    ResolveFlags::NO_SYMLINKS | ResolveFlags::BENEATH,
                )
                .map_err(io::Error::from)?,
            );
            if !stage.id.same_id(&Snapshot::new(&child.metadata()?)) {
                return Err(TransferError::Changed(stage.path.clone()));
            }
            stage.pinned = Some(child);
        }
        Ok(stage)
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if self.preserve || self.id.verify_id(&self.path).is_err() {
            return;
        }
        if let Some(fd) = &self.pinned {
            // The named parent may have moved during copying. Clean only our
            // own pinned private staging inode, using descriptor-rooted child
            // removal; the final rmdir is empty-only and identity-checked.
            let root = fd_path(fd);
            let mut visit = vec![root.clone()];
            while let Some(path) = visit.pop() {
                let part = path.strip_prefix(&root).expect("private subtree");
                let relative = if part.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    part
                };
                if let Ok(child) = openat2(
                    fd,
                    relative,
                    OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
                    Mode::empty(),
                    ResolveFlags::NO_SYMLINKS | ResolveFlags::BENEATH,
                ) {
                    let child = File::from(child);
                    // Restore owner write permission before recursive cleanup.
                    let _ = fs::set_permissions(fd_path(&child), fs::Permissions::from_mode(0o700));
                    if let Ok(entries) = fs::read_dir(fd_path(&child)) {
                        visit.extend(
                            entries
                                .flatten()
                                .map(|e| root.join(part).join(e.file_name())),
                        );
                    }
                }
            }
            if let Ok(entries) = fs::read_dir(&root) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if entry.file_type().is_ok_and(|t| t.is_dir()) {
                        let _ = fs::remove_dir_all(p);
                    } else {
                        let _ = fs::remove_file(p);
                    }
                }
            }
            if self.id.verify_id(&self.path).is_ok() {
                let _ = fs::remove_dir(&self.path);
            }
            return;
        }
        if fs::remove_dir_all(&self.path).is_ok() {
            return;
        }
        // Permissions may already be restored inside our private staging directory.
        let mut todo = vec![self.path.clone()];
        while let Some(path) = todo.pop() {
            if path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o700));
                if let Ok(entries) = fs::read_dir(&path) {
                    todo.extend(entries.flatten().map(|e| e.path()));
                }
            }
        }
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn fd_path(fd: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", fd.as_raw_fd()))
}

// External transfers always rename via the pinned descriptors, including
// exchange rollback and the no-exchange fallback. Ordinary cut/copy otherwise
// retains its existing engine contract.
struct InstallHandles<'a> {
    parent: &'a File,
    stage: Option<&'a File>,
    displayed_parent: &'a Path,
}
impl InstallHandles<'_> {
    fn install(&self, from: &Path, to: &Path, flags: RenameFlags) -> io::Result<()> {
        if let Some(stage) = self.stage {
            renameat_with(
                stage,
                from.file_name().unwrap(),
                self.parent,
                to.file_name().unwrap(),
                flags,
            )
            .map_err(Into::into)
        } else {
            renameat_with(CWD, from, CWD, to, flags).map_err(Into::into)
        }
    }
    fn backup(&self, from: &Path, to: &Path) -> io::Result<()> {
        if let Some(stage) = self.stage {
            renameat_with(
                self.parent,
                from.file_name().unwrap(),
                stage,
                to.file_name().unwrap(),
                RenameFlags::NOREPLACE,
            )
            .map_err(Into::into)
        } else {
            noreplace(from, to)
        }
    }
    fn recovery_path(&self, stage: &Stage, item: &Path) -> PathBuf {
        if let Some(fd) = self.stage {
            // The intended display path may have been renamed. Show where the
            // actual recovery directory lives, never a transient proc-fd path.
            let real = fs::read_link(fd_path(fd))
                .unwrap_or_else(|_| self.displayed_parent.join(stage.path.file_name().unwrap()));
            real.join(item.file_name().unwrap())
        } else {
            item.to_owned()
        }
    }
}

/// Keep a raced-in object or the old file on disk if another writer makes a
/// rollback impossible. Never unlink the unexpected object to clear the path.
fn replace(
    stage: &mut Stage,
    tmp: &Path,
    target: &Path,
    old: &Snapshot,
    new: &Snapshot,
    handles: &InstallHandles<'_>,
) -> Result<()> {
    let exchange = |a: &Path, b: &Path| handles.install(a, b, RenameFlags::EXCHANGE);
    match exchange(tmp, target) {
        Ok(()) => {
            stage.preserve = true;
            let stored = Snapshot::read(tmp);
            let unchanged = stored.is_ok_and(|s| old.unchanged_after_rename(&s));
            let success = if unchanged {
                handles.parent.sync_all()
            } else {
                Err(io::Error::other(tr("Объект изменился во время операции")))
            };
            if let Err(failure) = success {
                if Snapshot::read(target).is_ok_and(|s| new.unchanged_after_rename(&s))
                    && exchange(tmp, target).is_ok()
                {
                    stage.preserve = false;
                    return Err(failure.into());
                }
                return Err(TransferError::Recovery(
                    handles.recovery_path(stage, tmp),
                    failure,
                ));
            }
        }
        // Some real removable filesystems implement no-replace but not exchange.
        // Leave the previous object in its private recovery directory until the
        // new entry has been both installed without clobber and synchronized.
        Err(err) if matches!(err.raw_os_error(), Some(22 | 38 | 95)) => {
            let previous = tmp.with_file_name("previous");
            handles.backup(target, &previous)?;
            stage.preserve = true;
            let result = (|| -> io::Result<()> {
                if !Snapshot::read(&previous).is_ok_and(|s| old.unchanged_after_rename(&s)) {
                    return Err(io::Error::other(tr("Объект изменился во время операции")));
                }
                handles.install(tmp, target, RenameFlags::NOREPLACE)?;
                handles.parent.sync_all()
            })();
            if let Err(failure) = result {
                // If publication already happened, retain BOTH versions until a user
                // can recover the old one; do not overwrite a third writer's entry.
                if handles
                    .install(&previous, target, RenameFlags::NOREPLACE)
                    .is_ok()
                {
                    stage.preserve = false;
                    return Err(failure.into());
                }
                return Err(TransferError::Recovery(
                    handles.recovery_path(stage, &previous),
                    failure,
                ));
            }
        }
        Err(err) => return Err(err.into()),
    }
    stage.preserve = false;
    Ok(())
}

pub(super) fn install(
    source: &Path,
    target: &Path,
    incoming: &Snapshot,
    parent: &Snapshot,
    expected: Option<&Snapshot>,
    retire_mode: (Kind, &Snapshot, Option<&DropDirectory>),
    obs: &mut dyn Observer,
) -> Result<bool> {
    let (kind, source_parent, guard) = retire_mode;
    let mut warnings = false;
    let dir = target.parent().unwrap();
    // Pin before enumeration or any asynchronous checkpoint. If a merge
    // child changed, never allocate, mutate or delete anything in its substitute.
    let pinned = guard
        .map(|guard| guard.open_parent(dir, parent))
        .transpose()?;
    let anchored_parent = pinned.as_ref().map(fd_path);
    let work_dir = anchored_parent.as_deref().unwrap_or(dir);
    let anchored_target = work_dir.join(target.file_name().unwrap());
    let displayed_target = target;
    let boundary = if kind == Kind::Move && incoming.ty == ObjectType::Directory {
        Some(mount_id(source.parent().unwrap())?)
    } else {
        None
    };
    let manifest = scan(source, Some(parent), boundary, obs)?;
    let mut unique = HashSet::new();
    let required = manifest
        .iter()
        .filter(|(_, s)| s.ty == ObjectType::File && unique.insert((s.dev, s.ino)))
        .fold(0u64, |sum, (_, s)| sum.saturating_add(s.size));
    if let Some(guard) = guard {
        guard.validate_parent(dir, parent)?;
    }
    let fs = if let Some(fd) = &pinned {
        fstatvfs(fd)
    } else {
        statvfs(dir)
    }
    .map_err(io::Error::from)?;
    if required > fs.f_bavail.saturating_mul(fs.f_frsize) {
        return Err(io::Error::from(io::ErrorKind::StorageFull).into());
    }
    let mut stage = Stage::new(work_dir, pinned.as_ref()).map_err(|e| match e {
        TransferError::Changed(_) => TransferError::Changed(dir.to_owned()),
        other => other,
    })?;
    let private = stage.pinned.as_ref().map(fd_path);
    // Keep an independent handle for the rename route (which also needs a
    // mutable Stage to preserve recovery data on a failed exchange).
    let stage_fd = stage.pinned.as_ref().map(File::try_clone).transpose()?;
    let tmp = private.as_deref().unwrap_or(&stage.path).join("payload");
    let mut links = HashMap::<(u64, u64), PathBuf>::new();
    for (rel, snap) in &manifest {
        obs.checkpoint()?;
        let src = at(source, rel);
        let dst = at(&tmp, rel);
        obs.begin_entry(&src);
        if snap.ty == ObjectType::File
            && let Some(previous) = links.get(&(snap.dev, snap.ino))
        {
            snap.verify(&src)?;
            if fs::hard_link(previous, &dst).is_ok() {
                obs.bytes(snap.size);
                continue;
            }
            // FAT-like destinations may not support hard links. Copy independently.
        }
        materialize(&src, &dst, snap, obs)?;
        if snap.ty == ObjectType::File {
            links.insert((snap.dev, snap.ino), dst);
        }
    }
    for (rel, snap) in manifest.iter().rev() {
        obs.checkpoint()?;
        if snap.ty == ObjectType::Directory {
            set_attributes(&File::open(at(&tmp, rel))?, snap)?;
        }
        let staged = at(&tmp, rel);
        warnings |= metadata::check(&at(source, rel), &staged, kind, true)?;
        // Persist changes made after the initial content/data fsync.
        if snap.ty != ObjectType::Link {
            File::open(&staged)?.sync_all()?;
        }
        snap.verify(&at(source, rel))?;
    }
    let prepared = manifest
        .iter()
        .map(|(r, _)| Snapshot::read(&at(&tmp, r)))
        .collect::<Result<Vec<_>>>()?;
    let parent_handle = if let Some(fd) = &pinned {
        fd.try_clone()?
    } else {
        File::open(dir)?
    };
    let handles = InstallHandles {
        parent: &parent_handle,
        stage: stage_fd.as_ref(),
        displayed_parent: dir,
    };
    obs.checkpoint()?;
    incoming.verify(source)?;
    if let Some(guard) = guard {
        guard.validate_parent(dir, parent)?;
        stage
            .id
            .verify_id(&stage.path)
            .map_err(|_| TransferError::Changed(dir.to_owned()))?;
    } else {
        parent.verify_id(dir)?;
    }
    verify_target(&anchored_target, expected).map_err(|e| match e {
        TransferError::Changed(_) => TransferError::Changed(displayed_target.to_owned()),
        other => other,
    })?;
    if let Some(old) = expected {
        replace(
            &mut stage,
            &tmp,
            &anchored_target,
            old,
            &prepared[0],
            &handles,
        )?;
        obs.published(displayed_target);
    } else {
        handles.install(&tmp, &anchored_target, RenameFlags::NOREPLACE)?;
        obs.published(displayed_target);
        parent_handle.sync_all()?;
    }
    if kind == Kind::Copy {
        if let Some(guard) = guard {
            // A rename after the pre-commit identity check cannot redirect
            // the fd-relative write. It can invalidate the display path,
            // however. Keep the safely published data and source, but reject
            // the old URI rather than acknowledge success in a substitute.
            guard.validate_parent(dir, parent)?;
        }
        return Ok(warnings);
    }
    retire(
        source,
        target,
        source_parent,
        parent,
        &manifest,
        &prepared,
        obs,
    )?;
    Ok(false)
}

// Hold an O_PATH parent descriptor throughout retirement. Moving the public name
// into an exclusively owned, same-filesystem directory captures the object actually
// present at the syscall, not the one a prior stat happened to observe.
fn retire(
    source: &Path,
    target: &Path,
    source_parent: &Snapshot,
    target_parent: &Snapshot,
    manifest: &Manifest,
    prepared: &[Snapshot],
    obs: &mut dyn Observer,
) -> Result<()> {
    use std::os::fd::AsRawFd;
    obs.checkpoint()?;
    let parent = source.parent().unwrap();
    let fd = File::from(
        open(
            parent,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(io::Error::from)?,
    );
    let pinned = Snapshot::new(&fd.metadata()?);
    if !source_parent.same_id(&pinned) {
        return Err(TransferError::Changed(parent.to_owned()));
    }
    let anchored = PathBuf::from(format!("/proc/self/fd/{}", fd.as_raw_fd()));
    let name = anchored.join(source.file_name().unwrap());
    let mut holding = Stage::new(&anchored, None)?;
    let held = holding.path.join("original");
    source_parent.verify_id(parent)?;
    target_parent.verify_id(target.parent().unwrap())?;
    noreplace(&name, &held)?;
    holding.preserve = true;
    let result = verify_and_retire(&held, source, target, manifest, prepared, obs);
    if let Err(failure) = result {
        if noreplace(&held, &name).is_err() {
            // The public name is occupied; never replace the new occupant. Report
            // the actual directory the held descriptor points to, even after rename.
            let real_parent = fs::read_link(&anchored).unwrap_or_else(|_| parent.to_owned());
            return Err(TransferError::Recovery(
                real_parent
                    .join(holding.path.file_name().unwrap())
                    .join("original"),
                io::Error::other(failure.to_string()),
            ));
        }
        holding.preserve = false;
        return Err(failure);
    }
    holding.preserve = false;
    Ok(())
}

fn equal_payload(a: &Path, b: &Path, expected: u64, obs: &mut dyn Observer) -> Result<bool> {
    let mut left = read_file(a)?;
    let mut right = read_file(b)?;
    let before = Snapshot::new(&left.metadata()?);
    let other = Snapshot::new(&right.metadata()?);
    if before.ty != ObjectType::File
        || other.ty != ObjectType::File
        || before.size != expected
        || other.size != expected
    {
        return Ok(false);
    }
    let mut l = vec![0u8; BUFFER];
    let mut r = vec![0u8; BUFFER];
    let mut remaining = expected;
    while remaining > 0 {
        obs.checkpoint()?;
        let n = remaining.min(BUFFER as u64) as usize;
        left.read_exact(&mut l[..n])?;
        right.read_exact(&mut r[..n])?;
        if l[..n] != r[..n] {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    Ok(before == Snapshot::new(&left.metadata()?) && other == Snapshot::new(&right.metadata()?))
}

fn verify_and_retire(
    held: &Path,
    source: &Path,
    target: &Path,
    manifest: &Manifest,
    prepared: &[Snapshot],
    obs: &mut dyn Observer,
) -> Result<()> {
    let boundary = if manifest[0].1.ty == ObjectType::Directory {
        Some(mount_id(held.parent().unwrap())?)
    } else {
        None
    };
    let captured = scan(held, None, boundary, obs)?
        .into_iter()
        .collect::<HashMap<_, _>>();
    if captured.len() != manifest.len() {
        return Err(TransferError::Changed(source.to_owned()));
    }
    // Never use inode/length/mtime as a content proof. A writer can legitimately
    // preserve mtime. Compare the captured bytes and link targets before retirement.
    let mut verified_dest = Vec::with_capacity(manifest.len());
    for ((rel, wanted), published) in manifest.iter().zip(prepared) {
        obs.checkpoint()?;
        let src = at(held, rel);
        let dst = at(target, rel);
        let Some(now) = captured.get(rel) else {
            return Err(TransferError::Changed(at(source, rel)));
        };
        let destination_stamp = Snapshot::read(&dst)?;
        if !wanted.unchanged_after_rename(now)
            || !published.unchanged_after_rename(&destination_stamp)
        {
            return Err(TransferError::Changed(at(source, rel)));
        }
        metadata::check(&src, &dst, Kind::Move, false).map_err(|err| match err {
            TransferError::Metadata(_) => TransferError::Metadata(at(source, rel)),
            other => other,
        })?;
        let same = match now.ty {
            ObjectType::File => equal_payload(&src, &dst, now.size, obs)?,
            ObjectType::Link => fs::read_link(&src)? == fs::read_link(&dst)?,
            ObjectType::Directory => true,
            ObjectType::Other => false,
        };
        if !same {
            return Err(TransferError::Changed(at(source, rel)));
        }
        if *now != Snapshot::read(&src)? || destination_stamp != Snapshot::read(&dst)? {
            return Err(TransferError::Changed(at(source, rel)));
        }
        verified_dest.push(destination_stamp);
    }
    let mut link_ctimes = HashMap::new();
    for ((rel, _), published) in manifest.iter().zip(&verified_dest).rev() {
        obs.checkpoint()?;
        let src = at(held, rel);
        let dst = at(target, rel);
        let snap = &captured[rel];
        if *published != Snapshot::read(&dst)? {
            return Err(TransferError::Changed(dst));
        }
        if snap.ty == ObjectType::Directory {
            snap.verify_id(&src)?;
            fs::remove_dir(&src)?; // refuses newly created children, never recursive
        } else {
            let file = File::from(
                open(
                    &src,
                    OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                    Mode::empty(),
                )
                .map_err(io::Error::from)?,
            );
            let current = Snapshot::new(&file.metadata()?);
            if !snap.unchanged_after_rename(&current)
                || current.ctime
                    != *link_ctimes
                        .get(&(snap.dev, snap.ino))
                        .unwrap_or(&snap.ctime)
            {
                return Err(TransferError::Changed(at(source, rel)));
            }
            fs::remove_file(&src)?; // private name, never a later occupant of the public one
            if file.metadata()?.nlink() > 0 {
                link_ctimes.insert((snap.dev, snap.ino), Snapshot::new(&file.metadata()?).ctime);
            }
        }
    }
    Ok(())
}
