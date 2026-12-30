use super::*;
use rustix::fs::{Mode, OFlags, open, statvfs};
use std::{
    collections::HashMap,
    fs::{File, FileTimes, OpenOptions},
    io::{Read, Seek, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink},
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

fn scan(source: &Path, exclude: Option<&Snapshot>, obs: &mut dyn Observer) -> Result<Manifest> {
    let mut list = Vec::new();
    let mut seen = HashSet::new();
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        obs.checkpoint()?;
        let path = at(source, &rel);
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
    let manifest = scan(source, None, obs)?;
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
}
impl Stage {
    fn new(dir: &Path) -> Result<Self> {
        let path = tempfile::Builder::new()
            .prefix(".mosaic-transfer-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(dir)?
            .keep();
        let id = Snapshot::read(&path)?;
        Ok(Self {
            path,
            id,
            preserve: false,
        })
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if self.preserve || self.id.verify_id(&self.path).is_err() {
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

/// Keep a raced-in object or the old file on disk if another writer makes a
/// rollback impossible. Never unlink the unexpected object to clear the path.
fn replace(
    stage: &mut Stage,
    tmp: &Path,
    target: &Path,
    old: &Snapshot,
    new: &Snapshot,
    parent: &File,
) -> Result<()> {
    let exchange = |a: &Path, b: &Path| {
        renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE).map_err(io::Error::from)
    };
    match exchange(tmp, target) {
        Ok(()) => {
            stage.preserve = true;
            let stored = Snapshot::read(tmp);
            let unchanged = stored.is_ok_and(|s| old.unchanged_after_rename(&s));
            let success = if unchanged {
                parent.sync_all()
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
                return Err(TransferError::Recovery(tmp.to_owned(), failure));
            }
        }
        // Some real removable filesystems implement no-replace but not exchange.
        // Leave the previous object in its private recovery directory until the
        // new entry has been both installed without clobber and synchronized.
        Err(err) if matches!(err.raw_os_error(), Some(22 | 38 | 95)) => {
            let previous = stage.path.join("previous");
            noreplace(target, &previous)?;
            stage.preserve = true;
            let result = (|| -> io::Result<()> {
                if !Snapshot::read(&previous).is_ok_and(|s| old.unchanged_after_rename(&s)) {
                    return Err(io::Error::other(tr("Объект изменился во время операции")));
                }
                noreplace(tmp, target)?;
                parent.sync_all()
            })();
            if let Err(failure) = result {
                // If publication already happened, retain BOTH versions until a user
                // can recover the old one; do not overwrite a third writer's entry.
                if noreplace(&previous, target).is_ok() {
                    stage.preserve = false;
                    return Err(failure.into());
                }
                return Err(TransferError::Recovery(previous, failure));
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
    kind: Kind,
    obs: &mut dyn Observer,
) -> Result<()> {
    let dir = target.parent().unwrap();
    let manifest = scan(source, Some(parent), obs)?;
    let mut unique = HashSet::new();
    let required = manifest
        .iter()
        .filter(|(_, s)| s.ty == ObjectType::File && unique.insert((s.dev, s.ino)))
        .fold(0u64, |sum, (_, s)| sum.saturating_add(s.size));
    let fs = statvfs(dir).map_err(io::Error::from)?;
    if required > fs.f_bavail.saturating_mul(fs.f_frsize) {
        return Err(io::Error::from(io::ErrorKind::StorageFull).into());
    }
    let mut stage = Stage::new(dir)?;
    let tmp = stage.path.join("payload");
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
        snap.verify(&at(source, rel))?;
    }
    let prepared = manifest
        .iter()
        .map(|(r, _)| Snapshot::read(&at(&tmp, r)))
        .collect::<Result<Vec<_>>>()?;
    let parent_handle = File::open(dir)?;
    obs.checkpoint()?;
    incoming.verify(source)?;
    parent.verify_id(dir)?;
    verify_target(target, expected)?;
    if let Some(old) = expected {
        replace(&mut stage, &tmp, target, old, &prepared[0], &parent_handle)?;
        obs.published(target);
    } else {
        noreplace(&tmp, target)?;
        obs.published(target);
        parent_handle.sync_all()?;
    }
    if kind == Kind::Copy {
        return Ok(());
    }
    // No directory-wide remove: remove only the exact copied entries. Cancellation,
    // a disconnected mount, a new sibling or a changed source leaves what remains.
    for ((rel, snap), copied) in manifest.iter().zip(&prepared).rev() {
        obs.checkpoint()?;
        parent.verify_id(dir)?;
        let src = at(source, rel);
        let dst = at(target, rel);
        let current = Snapshot::read(&dst)?;
        if !current.same_id(copied)
            || current.size != copied.size
            || current.modified != copied.modified
        {
            return Err(TransferError::Changed(dst));
        }
        if snap.ty == ObjectType::Directory {
            snap.verify_id(&src)?;
            fs::remove_dir(src)?;
        } else {
            // Removing another link to this inode can update its ctime. Revalidate
            // identity, size and mtime in addition to the pre-publication full stamp.
            let now = Snapshot::read(&src)?;
            if !snap.same_id(&now) || snap.size != now.size || snap.modified != now.modified {
                return Err(TransferError::Changed(src));
            }
            fs::remove_file(src)?;
        }
    }
    Ok(())
}
