use super::*;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    sync::atomic::Ordering,
};
use tempfile::NamedTempFile;
pub(super) fn valid_entry(b: &[u8]) -> io::Result<Entry> {
    let e: Entry = serde_json::from_slice(b)?;
    if e.path.len() > 8192
        || e.path.is_empty()
        || !matches!(
            e.kind.as_str(),
            "file" | "directory" | "symlink" | "hardlink" | "special"
        )
    {
        return Err(error("Invalid archive member"));
    }
    Ok(e)
}
pub fn inspect(path: &Path, password: Option<&str>, cancel: &AtomicBool) -> io::Result<Catalog> {
    let paths = protocol::parts(path)?;
    let mut c = Catalog {
        archive_size: paths.iter().try_fold(0u64, |sum, p| {
            sum.checked_add(fs::metadata(p)?.len())
                .ok_or_else(|| error("Archive size overflow"))
        })?,
        ..Default::default()
    };
    let mut bytes = 0usize;
    let mut meta = false;
    let mut worker_editable = false;
    protocol::call(
        &paths,
        None,
        json!({"op":"list","inputs":paths.len(),"password":password}),
        cancel,
        None,
        |tag, b| {
            match tag {
                b'E' => {
                    bytes = bytes
                        .checked_add(b.len())
                        .ok_or_else(|| error("Archive index size overflow"))?;
                    if c.entries.len() >= 200_000 || bytes > 80 << 20 {
                        return Err(error("Archive index exceeds configured limit"));
                    }
                    let e = valid_entry(b)?;
                    if e.id != c.entries.len() as u64 {
                        return Err(error("Invalid archive entry index"));
                    }
                    c.entries.push(e);
                }
                b'F' => {}
                b'C' => {
                    c.comment_lossy = std::str::from_utf8(b).is_err();
                    c.comment = Some(String::from_utf8_lossy(b).into_owned());
                }
                b'A' => {
                    let x: Value = serde_json::from_slice(b)?;
                    c.format = x["format"]
                        .as_str()
                        .ok_or_else(|| error("No archive format"))?
                        .into();
                    c.filters = serde_json::from_value(x["filters"].clone())?;
                    worker_editable = x["editable"].as_bool() == Some(true);
                    meta = true;
                }
                _ => return Err(error("Unexpected archive response")),
            }
            Ok(())
        },
    )?;
    if !meta {
        return Err(error("Incomplete archive index"));
    }
    c.total_size = c
        .entries
        .iter()
        .filter(|e| e.kind == "file")
        .try_fold(0u64, |a, e| a.checked_add(e.size?));
    let zip = c.format.starts_with("ZIP");
    c.capabilities = Capabilities {
        read: true,
        update: worker_editable
            && writable_existing_archive(path)
            && zip
            && paths.len() == 1
            && c.entries.iter().all(|e| {
                e.encrypted != Some(true)
                    && matches!(e.kind.as_str(), "file" | "directory")
                    && matches!(
                        e.method.as_deref(),
                        Some("Store" | "Deflate" | "BZIP2" | "LZMA")
                    )
            }),
        ..Default::default()
    };
    Ok(c)
}
type Sink<'s> = dyn FnMut(Event<'_>) -> io::Result<()> + 's;
fn walk(
    path: &Path,
    select: Option<&[u64]>,
    pw: Option<&str>,
    cancel: &AtomicBool,
    limits: Option<&crate::security::Limits>,
    sink: &mut Sink<'_>,
) -> io::Result<()> {
    let paths = protocol::parts(path)?;
    let mut active: Option<Entry> = None;
    let mut size = 0u64;
    protocol::call(
        &paths,
        None,
        json!({"op":"visit","inputs":paths.len(),"password":pw,"selected":select}),
        cancel,
        limits,
        |tag, b| match tag {
            b'E' if active.is_none() => {
                let e = valid_entry(b)?;
                sink(Event::Entry(&e))?;
                active = Some(e);
                size = 0;
                Ok(())
            }
            b'D' if active.as_ref().is_some_and(|e| e.kind == "file") => {
                size = size
                    .checked_add(b.len() as u64)
                    .ok_or_else(|| error("Member size overflow"))?;
                if active
                    .as_ref()
                    .and_then(|e| e.size)
                    .is_some_and(|n| size > n)
                {
                    return Err(error("Member exceeds declared size"));
                }
                sink(Event::Data(b))
            }
            b'F' if active.is_some() => {
                let e = active.take().unwrap();
                if e.kind == "file" && e.size.is_some_and(|n| n != size) {
                    return Err(error("Incomplete member"));
                }
                sink(Event::End)
            }
            b'A' if active.is_none() => Ok(()),
            _ => Err(error("Malformed worker data stream")),
        },
    )?;
    if active.is_some() {
        Err(error("Incomplete member"))
    } else {
        Ok(())
    }
}
pub fn visit(
    path: &Path,
    selected: Option<&[u64]>,
    password: Option<&str>,
    cancel: &AtomicBool,
    sink: &mut Sink<'_>,
) -> io::Result<()> {
    walk(path, selected, password, cancel, None, sink)
}
pub fn visit_with_limits(
    path: &Path,
    selected: Option<&[u64]>,
    password: Option<&str>,
    cancel: &AtomicBool,
    limits: &crate::security::Limits,
    sink: &mut Sink<'_>,
) -> io::Result<()> {
    walk(path, selected, password, cancel, Some(limits), sink)
}
pub fn test(path: &Path, password: Option<&str>, cancel: &AtomicBool) -> io::Result<u64> {
    let mut n = 0;
    let paths = protocol::parts(path)?;
    protocol::call(
        &paths,
        None,
        json!({"op":"test","inputs":paths.len(),"password":password}),
        cancel,
        None,
        |tag, b| {
            if tag == b'E' && valid_entry(b)?.kind == "file" {
                n += 1;
            }
            Ok(())
        },
    )?;
    Ok(n)
}
fn basename(p: &Path) -> io::Result<&str> {
    p.file_name()
        .and_then(|x| x.to_str())
        .filter(|x| !x.is_empty())
        .ok_or_else(|| invalid("Source name must be Unicode"))
}
fn parent(p: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(
        p.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new(".")),
    )
}
fn overlap(sources: &[PathBuf], parent: &Path) -> io::Result<()> {
    for p in sources {
        let m = fs::symlink_metadata(p)?;
        if m.is_symlink()
            || !(m.is_dir() || m.is_file())
            || (m.is_dir() && parent.starts_with(p.canonicalize()?))
        {
            return Err(invalid("Output inside input or unsupported source type"));
        }
    }
    Ok(())
}
fn stage(path: &Path) -> io::Result<NamedTempFile> {
    tempfile::Builder::new()
        .prefix(".mosaic-archive-")
        .tempfile_in(path)
}
fn progress_tag(t: u8, b: &[u8], cb: &mut dyn FnMut(u64)) -> io::Result<()> {
    if t != b'P' {
        return Err(error("Unexpected writer response"));
    }
    let n = std::str::from_utf8(b)
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| error("Invalid progress"))?;
    cb(n);
    Ok(())
}
fn ensure_active(c: &AtomicBool) -> io::Result<()> {
    if c.load(Ordering::Relaxed) {
        Err(io::Error::from(io::ErrorKind::Interrupted))
    } else {
        Ok(())
    }
}
pub fn create(
    sources: &[PathBuf],
    target: &Path,
    options: &CreateOptions,
    password: Option<&str>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> io::Result<()> {
    create_checked(
        sources,
        target,
        options,
        password,
        cancel,
        false,
        &mut |event| {
            if let CreateEvent::Bytes(n) = event {
                progress(n);
            }
        },
    )
}
pub enum CreateEvent {
    Writing,
    Bytes(u64),
    Verifying,
    Publishing,
}
/// Verification (when requested) sees the complete private file *before* publication.
pub fn create_checked(
    sources: &[PathBuf],
    target: &Path,
    options: &CreateOptions,
    password: Option<&str>,
    cancel: &AtomicBool,
    verify: bool,
    event: &mut dyn FnMut(CreateEvent),
) -> io::Result<()> {
    if sources.is_empty() {
        return Err(invalid("No source files"));
    }
    if target.try_exists()? {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    let dir = parent(target)?;
    overlap(sources, &dir)?;
    let private = if verify {
        Some(
            tempfile::Builder::new()
                .prefix(".mosaic-check-")
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir_in(&dir)?,
        )
    } else {
        None
    };
    let mut tmp = stage(private.as_ref().map_or(dir.as_path(), |d| d.path()))?;
    let names = sources
        .iter()
        .map(|p| basename(p))
        .collect::<io::Result<Vec<_>>>()?;
    if let Some(volume) = options.volume_bytes
        && (options.format != Format::SevenZip
            || volume < 1024
            || !target
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("7z")))
    {
        return Err(invalid(
            "7z volumes require a .7z target and at least 1 KiB",
        ));
    }
    event(CreateEvent::Writing);
    protocol::call(
        sources,
        Some(tmp.path()),
        json!({"op":"create","inputs":sources.len(),"names":names,"options":options,"password":password}),
        cancel,
        None,
        |t, b| progress_tag(t, b, &mut |n| event(CreateEvent::Bytes(n))),
    )?;
    tmp.as_file().sync_all()?;
    ensure_active(cancel)?;
    if let Some(volume) = options.volume_bytes {
        return publish_volumes(&mut tmp, target, volume, cancel, |first| {
            if verify {
                event(CreateEvent::Verifying);
                test(first, password, cancel)?;
            }
            event(CreateEvent::Publishing);
            Ok(())
        });
    }
    if verify {
        event(CreateEvent::Verifying);
    }
    check_and_publish(
        tmp,
        target,
        cancel,
        |path| {
            if verify {
                test(path, password, cancel).map(drop)
            } else {
                Ok(())
            }
        },
        || event(CreateEvent::Publishing),
    )
}
fn check_and_publish(
    tmp: NamedTempFile,
    target: &Path,
    cancel: &AtomicBool,
    check: impl FnOnce(&Path) -> io::Result<()>,
    publishing: impl FnOnce(),
) -> io::Result<()> {
    ensure_active(cancel)?;
    check(tmp.path())?;
    ensure_active(cancel)?;
    publishing();
    tmp.persist_noclobber(target).map_err(|e| e.error)?;
    Ok(())
}
fn verify_visible_parts(dir: &Path, prefix: &str, ours: &[(PathBuf, u64, u64)]) -> io::Result<()> {
    let mut expected = ours
        .iter()
        .map(|(p, d, i)| (p.as_path(), (*d, *i)))
        .collect::<std::collections::BTreeMap<_, _>>();
    for row in fs::read_dir(dir)? {
        let row = row?;
        let name = row.file_name();
        let matches = name
            .to_str()
            .and_then(|n| n.strip_prefix(prefix))
            .is_some_and(|s| s.len() == 3 && s.bytes().all(|c| c.is_ascii_digit()));
        if matches {
            let path = row.path();
            // Reject unknown entries without following them. Existing foreign
            // parts must never enter or be cleaned up with this publication.
            let Some(wanted) = expected.remove(path.as_path()) else {
                return Err(io::Error::from(io::ErrorKind::AlreadyExists));
            };
            let m = fs::symlink_metadata(&path)?;
            if !m.is_file() || (m.dev(), m.ino()) != wanted {
                return Err(error("Volume set changed during publication"));
            }
        }
    }
    if !expected.is_empty() {
        return Err(error("A published volume is no longer present"));
    }
    Ok(())
}
fn publish_volumes(
    tmp: &mut NamedTempFile,
    target: &Path,
    volume: u64,
    cancel: &AtomicBool,
    before_publish: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let size = tmp.as_file().metadata()?.len();
    let count = size.div_ceil(volume);
    if !(1..=999).contains(&count) {
        return Err(invalid("7z volume count must be between 1 and 999"));
    }
    let dir = parent(target)?;
    let name = basename(target)?;
    // An orphaned extra .00N would otherwise be mistaken for part of the new set.
    let prefix = format!("{name}.");
    verify_visible_parts(&dir, &prefix, &[])?;
    let private = tempfile::Builder::new()
        .prefix(".mosaic-volumes-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(&dir)?;
    let mut staged = Vec::new();
    let mut src = tmp.reopen()?;
    for n in 1..=count {
        let dst = dir.join(format!("{name}.{n:03}"));
        if dst.try_exists()? {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        let part_path = private.path().join(format!("{name}.{n:03}"));
        let mut part = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&part_path)?;
        // The published link retains this file mode, independently of umask.
        part.set_permissions(fs::Permissions::from_mode(0o600))?;
        let mut left = volume.min(size - (n - 1) * volume);
        let mut buf = [0u8; 65536];
        while left > 0 {
            ensure_active(cancel)?;
            let take = (buf.len() as u64).min(left) as usize;
            src.read_exact(&mut buf[..take])?;
            part.write_all(&buf[..take])?;
            left -= take as u64;
        }
        part.sync_all()?;
        let m = part.metadata()?;
        staged.push((dst, part_path, m.dev(), m.ino()));
    }
    ensure_active(cancel)?;
    before_publish(&staged[0].1)?;
    ensure_active(cancel)?;
    // Publish entry volume .001 last. Never replace existing paths. Only remove verified own
    // hard links on a failed publication; the original single-file stage is never exposed.
    let mut linked: Vec<(PathBuf, u64, u64)> = Vec::new();
    let publication = (|| {
        for (index, (dst, file, dev, ino)) in staged.iter().enumerate().rev() {
            ensure_active(cancel)?;
            if index == 0 {
                verify_visible_parts(&dir, &prefix, &linked)?;
            }
            fs::hard_link(file, dst)?;
            linked.push((dst.clone(), *dev, *ino));
        }
        verify_visible_parts(&dir, &prefix, &linked)
    })();
    if let Err(failure) = publication {
        for (p, dev, ino) in linked.into_iter().rev() {
            // Remove .001 first if it was exposed; retain every unrecognised replacement.
            if fs::symlink_metadata(&p).is_ok_and(|m| (m.dev(), m.ino()) == (dev, ino)) {
                fs::remove_file(p)?;
            }
        }
        return Err(failure);
    }
    Ok(())
}
pub type Stamp = (u64, u64, u64, i64, i64, i64, i64);
pub(crate) fn stamp(p: &Path) -> io::Result<Stamp> {
    let m = fs::symlink_metadata(p)?;
    if !m.is_file() {
        return Err(invalid("Not a regular archive"));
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
pub fn update(
    path: &Path,
    change: &Change,
    password: Option<&str>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> io::Result<()> {
    update_if_unchanged(path, change, password, cancel, progress, None)
}
/// Apply member IDs only to the same file revision the caller actually inspected.
pub fn update_for_snapshot(
    path: &Path,
    change: &Change,
    password: Option<&str>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
    expected: Stamp,
) -> io::Result<()> {
    update_if_unchanged(path, change, password, cancel, progress, Some(expected))
}
pub(crate) fn update_if_unchanged(
    path: &Path,
    change: &Change,
    password: Option<&str>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
    expected: Option<Stamp>,
) -> io::Result<()> {
    update_detailed(
        path,
        change,
        password,
        cancel,
        &mut |n, _| progress(n),
        expected,
    )
}
/// A drag update reports actual current member and byte counts. Other editing
/// API users keep their original byte-only callback.
pub fn update_detailed(
    path: &Path,
    change: &Change,
    password: Option<&str>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, Option<&str>),
    expected: Option<Stamp>,
) -> io::Result<()> {
    let existing = super::edit_access::Existing::inspect(path)?;
    let before = existing.stamp;
    if expected.is_some_and(|s| s != before) {
        return Err(error("Archive changed before update"));
    }
    let dir = parent(path)?;
    let mut paths = vec![path.to_owned()];
    let action = match change {
        Change::SetComment { comment } => json!({"action":"set_comment","comment":comment}),
        Change::Synchronize { sources, confirmed } => {
            overlap(sources, &dir)?;
            paths.extend(sources.iter().cloned());
            json!({"action":"sync","confirmed":confirmed})
        }
        Change::NewFolder { path } => json!({"action":"new_folder","new_path":path}),
        Change::Add { sources, mode } => {
            overlap(sources, &dir)?;
            paths.extend(sources.iter().cloned());
            json!({"action":"add","mode":mode})
        }
        Change::AddAt {
            sources,
            prefix,
            decisions,
            manifest,
        } => {
            overlap(sources, &dir)?;
            paths.extend(sources.iter().cloned());
            json!({"action":"drop_add","decisions":decisions,"prefix":prefix,"manifest":manifest})
        }
        Change::Relocate {
            roots,
            prefix,
            move_entries,
        } => json!({"action":"relocate","roots":roots,"prefix":prefix,"move":move_entries}),
        Change::Replace { id, source } => {
            paths.push(source.clone());
            json!({"action":"replace","id":id})
        }
        Change::Remove { ids } => json!({"action":"remove","ids":ids}),
        Change::Rename { id, new_path } => json!({"action":"rename","id":id,"new_path":new_path}),
    };
    let names = paths[1..]
        .iter()
        .map(|p| basename(p))
        .collect::<io::Result<Vec<_>>>()?;
    let tmp = stage(&dir)?;
    let mut current = None;
    let mut completed = 0;
    protocol::call(
        &paths,
        Some(tmp.path()),
        json!({"op":"update","inputs":paths.len(),"names":names,"change":action,"password":password}),
        cancel,
        None,
        |t, b| {
            if t == b'M' {
                let name = std::str::from_utf8(b).map_err(|_| error("Invalid progress name"))?;
                current = Some(
                    name.chars()
                        .filter(|c| !c.is_control())
                        .take(256)
                        .collect::<String>(),
                );
                progress(completed, current.as_deref());
                Ok(())
            } else {
                progress_tag(t, b, &mut |n| {
                    completed = n;
                    progress(n, current.as_deref())
                })
            }
        },
    )?;
    tmp.as_file().sync_all()?;
    ensure_active(cancel)?;
    existing.publish(path, tmp)
}

/// RARLAB repairs into a new private copy; never overwrite a recovered copy or the source.
pub fn repair_rar(source: &Path, destination: &Path, cancel: &AtomicBool) -> io::Result<u64> {
    if !rar_writer_enabled() {
        return Err(error("Optional RARLAB backend is not configured"));
    }
    if source_parts(source)?.len() != 1 {
        return Err(error("Repair supports single-file RAR only"));
    }
    if destination.try_exists()? {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    let before = stamp(source)?;
    if test(source, None, cancel).is_ok() {
        return Err(error("Archive already passes its integrity test"));
    }
    ensure_active(cancel)?;
    let tmp = stage(&parent(destination)?)?;
    let mut files = 0;
    protocol::call(
        &[source.into()],
        Some(tmp.path()),
        json!({"op":"rar_repair","inputs":1}),
        cancel,
        None,
        |t, b| progress_tag(t, b, &mut |n| files = n),
    )?;
    if files == 0 || stamp(source)? != before {
        return Err(error("No verified files or source changed"));
    }
    tmp.as_file().sync_all()?;
    ensure_active(cancel)?;
    tmp.persist_noclobber(destination).map_err(|e| e.error)?;
    Ok(files)
}

/// No writes. The worker checks these exact conflict records again before replacement.
pub fn drop_plan(
    path: &Path,
    sources: &[PathBuf],
    prefix: &str,
    cancel: &AtomicBool,
) -> io::Result<(Vec<DropConflict>, String)> {
    let mut inputs = vec![path.to_owned()];
    inputs.extend_from_slice(sources);
    let names = sources
        .iter()
        .map(|p| basename(p))
        .collect::<io::Result<Vec<_>>>()?;
    let mut manifest = None;
    let mut records = Vec::new();
    let mut size = 0;
    protocol::call(
        &inputs,
        None,
        json!({"op":"plan_drop","inputs":inputs.len(),"names":names,"prefix":prefix}),
        cancel,
        None,
        |tag, b| {
            if tag == b'A' && manifest.is_none() {
                let m: String = serde_json::from_slice(b)?;
                if m.len() != 64 || !m.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err(error("Invalid drop manifest"));
                }
                manifest = Some(m);
                return Ok(());
            }
            size += b.len();
            if tag != b'E' || records.len() >= 2048 || size > 768 * 1024 {
                return Err(error("Drop review exceeds limit"));
            }
            records.push(serde_json::from_slice(b)?);
            Ok(())
        },
    )?;
    Ok((
        records,
        manifest.ok_or_else(|| error("Missing reviewed source manifest"))?,
    ))
}
/// A complete desired input set. This function does not modify either side.
pub fn sync_plan(path: &Path, sources: &[PathBuf], cancel: &AtomicBool) -> io::Result<SyncPlan> {
    let mut inputs = vec![path.to_owned()];
    inputs.extend(sources.iter().cloned());
    let names = sources
        .iter()
        .map(|p| basename(p))
        .collect::<io::Result<Vec<_>>>()?;
    let mut plan = SyncPlan::default();
    let mut total = 0usize;
    let mut bytes = 0usize;
    protocol::call(
        &inputs,
        None,
        json!({"op":"plan_sync","inputs":inputs.len(),"names":names}),
        cancel,
        None,
        |tag, b| {
            if tag != b'E' {
                return Err(error("Unexpected sync response"));
            }
            total += 1;
            bytes += b.len();
            if total > 200_000 || bytes > 32 << 20 {
                return Err(error("Sync preview exceeds limit"));
            }
            let row: Value = serde_json::from_slice(b)?;
            let target = match row["action"].as_str() {
                Some("added") => &mut plan.added,
                Some("replaced") => &mut plan.replaced,
                Some("removed") => &mut plan.removed,
                _ => return Err(error("Invalid sync action")),
            };
            target.push(
                row["path"]
                    .as_str()
                    .ok_or_else(|| error("Missing sync path"))?
                    .into(),
            );
            Ok(())
        },
    )?;
    Ok(plan)
}

#[cfg(test)]
mod staged_validation_tests {
    use super::*;
    #[test]
    fn rejected_or_cancelled_staged_verification_never_publishes() {
        let dir = tempfile::tempdir().unwrap();
        let dst = dir.path().join("archive.zip");
        for cancelled in [false, true] {
            let stop = AtomicBool::new(false);
            let mut tmp = stage(dir.path()).unwrap();
            tmp.write_all(b"staged").unwrap();
            let result = check_and_publish(
                tmp,
                &dst,
                &stop,
                |p| {
                    assert!(!dst.exists());
                    assert_eq!(fs::read(p)?, b"staged");
                    if cancelled {
                        stop.store(true, Ordering::Release);
                        Ok(())
                    } else {
                        Err(io::Error::other("verification failed"))
                    }
                },
                || {},
            );
            assert!(result.is_err());
            assert!(!dst.exists());
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        }
    }
    #[test]
    fn verified_output_does_not_replace_destination_created_during_check() {
        let dir = tempfile::tempdir().unwrap();
        let dst = dir.path().join("archive.zip");
        let mut tmp = stage(dir.path()).unwrap();
        tmp.write_all(b"staged").unwrap();
        let result = check_and_publish(
            tmp,
            &dst,
            &AtomicBool::new(false),
            |_| fs::write(&dst, b"user file"),
            || {},
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(dst).unwrap(), b"user file");
    }
}

#[cfg(test)]
mod checked_volume_tests {
    use super::*;
    #[test]
    fn an_unrelated_new_volume_during_verification_is_never_adopted_or_removed() {
        let outer = tempfile::tempdir().unwrap();
        let dst = outer.path().join("result.7z");
        let foreign = outer.path().join("result.7z.004");
        let mut input = stage(outer.path()).unwrap();
        input.write_all(b"abcdefghij").unwrap();
        let result = publish_volumes(&mut input, &dst, 4, &AtomicBool::new(false), |_| {
            fs::write(&foreign, b"other saved part")
        });
        assert!(
            result.is_err(),
            "verified 3 parts but published a set with 4"
        );
        assert_eq!(fs::read(&foreign).unwrap(), b"other saved part");
        for n in 1..=3 {
            assert!(!dst.with_extension(format!("7z.{n:03}")).exists());
        }
    }
    #[test]
    fn exact_private_volume_set_is_reviewed_before_publication() {
        for accept in [false, true] {
            let outer = tempfile::tempdir().unwrap();
            let dst = outer.path().join("result.7z");
            let mut input = stage(outer.path()).unwrap();
            input.write_all(b"abcdefghij").unwrap();
            let mut reviewed = false;
            let result = publish_volumes(&mut input, &dst, 4, &AtomicBool::new(false), |first| {
                reviewed = true;
                assert_eq!(first.file_name().unwrap(), "result.7z.001");
                assert_eq!(fs::metadata(first.parent().unwrap())?.mode() & 0o777, 0o700);
                assert!(!dst.with_extension("7z.001").exists());
                let parts = protocol::parts(first)?;
                assert_eq!(parts.len(), 3);
                let mut joined = Vec::new();
                for part in parts {
                    joined.extend(fs::read(part)?);
                }
                assert_eq!(joined, b"abcdefghij");
                if accept {
                    Ok(())
                } else {
                    Err(invalid("rejected staged set"))
                }
            });
            assert!(reviewed);
            assert_eq!(result.is_ok(), accept);
            for (n, expected) in [(1, b"abcd" as &[u8]), (2, b"efgh"), (3, b"ij")] {
                let out = dst.with_extension(format!("7z.{n:03}"));
                if accept {
                    assert_eq!(fs::read(out).unwrap(), expected);
                } else {
                    assert!(!out.exists());
                }
            }
        }
    }
}
