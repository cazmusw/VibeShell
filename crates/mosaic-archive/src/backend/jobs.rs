use super::*;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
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
        update: zip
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
    if sources.is_empty() {
        return Err(invalid("No source files"));
    }
    if target.try_exists()? {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    let dir = parent(target)?;
    overlap(sources, &dir)?;
    let mut tmp = stage(&dir)?;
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
    protocol::call(
        sources,
        Some(tmp.path()),
        json!({"op":"create","inputs":sources.len(),"names":names,"options":options,"password":password}),
        cancel,
        None,
        |t, b| progress_tag(t, b, progress),
    )?;
    tmp.as_file().sync_all()?;
    ensure_active(cancel)?;
    if let Some(volume) = options.volume_bytes {
        return publish_volumes(&mut tmp, target, volume, cancel);
    }
    tmp.persist_noclobber(target).map_err(|e| e.error)?;
    Ok(())
}
fn publish_volumes(
    tmp: &mut NamedTempFile,
    target: &Path,
    volume: u64,
    cancel: &AtomicBool,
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
    for row in fs::read_dir(&dir)? {
        let row = row?;
        let file = row.file_name();
        if file
            .to_str()
            .and_then(|n| n.strip_prefix(&prefix))
            .is_some_and(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
    }
    let mut staged = Vec::new();
    let mut src = tmp.reopen()?;
    for n in 1..=count {
        let dst = dir.join(format!("{name}.{n:03}"));
        if dst.try_exists()? {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        let mut part = stage(&dir)?;
        let mut left = volume.min(size - (n - 1) * volume);
        let mut buf = [0u8; 65536];
        while left > 0 {
            ensure_active(cancel)?;
            let take = (buf.len() as u64).min(left) as usize;
            src.read_exact(&mut buf[..take])?;
            part.write_all(&buf[..take])?;
            left -= take as u64;
        }
        part.as_file().sync_all()?;
        staged.push((dst, part));
    }
    // Publish entry volume .001 last. Never replace existing paths. Only remove verified own
    // hard links on a failed publication; the original single-file stage is never exposed.
    let mut linked: Vec<(PathBuf, u64, u64)> = Vec::new();
    for (dst, file) in staged.iter().rev() {
        let m = file.as_file().metadata()?;
        if let Err(e) = ensure_active(cancel).and_then(|()| fs::hard_link(file.path(), dst)) {
            for (p, d, i) in linked {
                if fs::symlink_metadata(&p).is_ok_and(|m| m.dev() == d && m.ino() == i) {
                    let _ = fs::remove_file(p);
                }
            }
            return Err(e);
        }
        linked.push((dst.clone(), m.dev(), m.ino()));
    }
    Ok(())
}
pub(crate) type Stamp = (u64, u64, u64, i64, i64, i64, i64);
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
pub(crate) fn update_if_unchanged(
    path: &Path,
    change: &Change,
    password: Option<&str>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
    expected: Option<Stamp>,
) -> io::Result<()> {
    let before = stamp(path)?;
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
    protocol::call(
        &paths,
        Some(tmp.path()),
        json!({"op":"update","inputs":paths.len(),"names":names,"change":action,"password":password}),
        cancel,
        None,
        |t, b| progress_tag(t, b, progress),
    )?;
    tmp.as_file().sync_all()?;
    ensure_active(cancel)?;
    if stamp(path)? != before {
        return Err(error("Archive changed during update"));
    }
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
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
