use super::*;
use std::process::Command;
use std::time::Duration;
pub fn repair_archive(path: &Path, target: &Path, c: &AtomicBool) -> io::Result<String> {
    let mut src = regular(path)?;
    let mut magic = [0u8; 7];
    src.read_exact(&mut magic)?;
    if magic.starts_with(b"Rar!\x1a\x07") {
        let n = backend::repair_rar(path, target, c)?;
        return Ok(format!(
            "RARLAB recovery: {n} regular members checked in new copy. Completeness relative to the original archive is unknown."
        ));
    }
    repair_zip(path, target, c)
}
pub fn repair_zip(path: &Path, target: &Path, c: &AtomicBool) -> io::Result<String> {
    let parent = new_dest(target)?;
    let stamp = backend::stamp(path)?;
    let mut src = regular(path)?;
    let mut magic = [0u8; 4];
    src.read_exact(&mut magic)?;
    if !matches!(&magic, b"PK\x03\x04" | b"PK\x05\x06" | b"PK\x07\x08") {
        return Err(err(
            "Recovery supports ZIP structure only; RAR recovery records require an authorized compatible tool",
        ));
    }
    if src.metadata()?.len() > WORK_LIMIT {
        return Err(err("ZIP repair exceeds 4 GiB limit"));
    }
    let original = digest_file(path, c)?;
    if backend::stamp(path)? != stamp {
        return Err(err("Source changed during initial verification"));
    }
    if backend::test(path, None, c).is_ok() {
        return Err(err(
            "Archive already passes a complete check; no repair performed",
        ));
    }
    check(c)?;
    let stage = NamedTempFile::new_in(parent)?;
    let mut cmd = Command::new(crate::security::worker_path()?);
    cmd.args(["--action", "zip-repair", "--input"])
        .arg(path)
        .arg("--output")
        .arg(stage.path());
    let attempt = super::service::invoke(cmd, 128 * 1024, Duration::from_secs(90), c)
        .and_then(|d| Ok((d, integrity(stage.path(), None, c)?)));
    let (diagnostic, result) = match attempt {
        Ok(v) => v,
        Err(e) => {
            check(c)?;
            same_repair_source(path, stamp, &original, c)?;
            return salvage_members(path, target, stamp, &original, c).map_err(|other| {
                err(&format!(
                    "Structural repair failed: {e}; partial recovery unavailable: {other}"
                ))
            });
        }
    };
    if result.checked == 0 {
        return Err(err("No verified regular files were recovered"));
    }
    if original == digest_file(stage.path(), c)? {
        return Err(err(
            "Backend made no structural change; no recovered copy published",
        ));
    }
    publish_zip_repair(stage, target, path, stamp, &original, c)?;
    Ok(format!(
        "{} verified files; original unchanged. {}",
        result.checked,
        String::from_utf8_lossy(&diagnostic).trim()
    ))
}
fn same_repair_source(
    path: &Path,
    stamp: backend::Stamp,
    hash: &str,
    c: &AtomicBool,
) -> io::Result<()> {
    if backend::stamp(path)? != stamp
        || digest_file(path, c)? != hash
        || backend::stamp(path)? != stamp
    {
        return Err(err(
            "Source archive changed during recovery; no result published",
        ));
    }
    check(c)
}

fn publish_zip_repair(
    stage: NamedTempFile,
    target: &Path,
    source: &Path,
    stamp: backend::Stamp,
    hash: &str,
    c: &AtomicBool,
) -> io::Result<()> {
    stage.as_file().sync_all()?;
    same_repair_source(source, stamp, hash, c)?;
    stage.persist_noclobber(target)?;
    Ok(())
}

pub fn convert(
    path: &Path,
    target: &Path,
    options: &backend::CreateOptions,
    pw: Option<&str>,
    new_pw: Option<&str>,
    c: &AtomicBool,
) -> io::Result<usize> {
    let parent = new_dest(target)?;
    if options.volume_bytes.is_some() {
        return Err(err(
            "Verified conversion currently writes one output volume",
        ));
    }
    let original = manifest(path, pw, c, true)?;
    let staging = tempfile::Builder::new()
        .prefix("mosaic-convert-")
        .tempdir()?;
    let mut opts = crate::security::ExtractOptions::default();
    opts.limits.max_bytes = WORK_LIMIT;
    opts.limits.max_file_bytes = WORK_LIMIT;
    let dir = crate::security::extract(path, staging.path(), &opts, pw, c, &mut |_, _| {})?;
    let mut sources = fs::read_dir(&dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()?;
    sources.sort();
    if sources.is_empty() {
        return Err(err("No entries to convert"));
    }
    let result = tempfile::Builder::new()
        .prefix(".mosaic-convert-")
        .tempdir_in(parent)?;
    let archive = result.path().join(
        target
            .file_name()
            .ok_or_else(|| err("Missing output filename"))?,
    );
    backend::create(&sources, &archive, options, new_pw, c, &mut |_| {})?;
    let rebuilt = manifest(&archive, new_pw, c, true)?;
    // Some formats omit explicit parent directory records; compare implied directories
    // too, but never silently lose an empty directory or a regular file.
    fn normalized(mut m: BTreeMap<String, String>) -> BTreeMap<String, String> {
        let mut dirs = BTreeSet::new();
        for n in m.keys() {
            for p in Path::new(n).ancestors().skip(1) {
                if !p.as_os_str().is_empty() {
                    dirs.insert(p.to_string_lossy().into_owned());
                }
            }
        }
        for d in dirs {
            m.entry(d).or_insert_with(|| "directory".into());
        }
        m
    }
    let files = original.values().filter(|v| v.starts_with("file:")).count();
    if normalized(original) != normalized(rebuilt) {
        return Err(err("Conversion failed name/size/SHA-256 verification"));
    }
    check(c)?;
    regular(&archive)?.sync_all()?;
    fs::hard_link(&archive, target)?;
    Ok(files)
}
#[derive(Clone, Copy)]
pub enum BatchMode {
    Combined,
    PerItem,
}
pub fn batch_pack(
    paths: &[PathBuf],
    folder: &Path,
    template: &str,
    ext: &str,
    options: &backend::CreateOptions,
    mode: BatchMode,
    c: &AtomicBool,
) -> io::Result<Vec<PathBuf>> {
    if paths.is_empty() || paths.len() > 512 || !folder.is_dir() {
        return Err(err(
            "Select 1–512 inputs and an existing destination directory",
        ));
    }
    if !template.contains("{name}")
        && !template.contains("{n}")
        && paths.len() > 1
        && matches!(mode, BatchMode::PerItem)
    {
        return Err(err("Name template needs {name} or {n}"));
    }
    if ![
        "zip", "7z", "tar", "tar.gz", "tar.zst", "tar.xz", "tar.bz2", "tar.lz4",
    ]
    .contains(&ext)
        || options.volume_bytes.is_some()
    {
        return Err(err("Batch writes single-volume archives only"));
    }
    let groups: Vec<&[PathBuf]> = match mode {
        BatchMode::Combined => vec![paths],
        BatchMode::PerItem => paths.chunks(1).collect(),
    };
    let mut plans = Vec::new();
    let mut unique = BTreeSet::new();
    for (i, g) in groups.into_iter().enumerate() {
        let name = if matches!(mode, BatchMode::Combined) {
            "archive"
        } else {
            g[0].file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| err("Unsupported input name"))?
        };
        let label = format!(
            "{}.{}",
            template
                .replace("{name}", name)
                .replace("{n}", &(i + 1).to_string()),
            ext
        );
        if label.len() > 255
            || label.contains(['/', '\\', '\0', '\n'])
            || label.starts_with('.')
            || !unique.insert(label.clone())
        {
            return Err(err("Unsafe or duplicate output name"));
        }
        let target = folder.join(label);
        new_dest(&target)?;
        plans.push((g, target));
    }
    let stage = tempfile::Builder::new()
        .prefix(".mosaic-batch-")
        .tempdir_in(folder)?;
    let mut ready = Vec::new();
    for (g, target) in plans {
        check(c)?;
        let output = stage.path().join(target.file_name().unwrap_or_default());
        backend::create(g, &output, options, None, c, &mut |_| {})?;
        integrity(&output, None, c)?;
        ready.push((output, target));
    }
    check(c)?;
    let mut done = Vec::new();
    for (from, to) in ready {
        fs::hard_link(from, &to).map_err(|e| {
            err(&format!(
                "Batch publication stopped after {} verified outputs: {e}",
                done.len()
            ))
        })?;
        done.push(to);
    }
    Ok(done)
}

/// Copies one regular member into the root of a *different* writable ZIP. Verify the
/// staged rewrite before publication. A pre-existing name is a conflict, never a replace.
pub fn copy_member(
    src: &Path,
    member: &Entry,
    dst: &Path,
    password: Option<&str>,
    c: &AtomicBool,
) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let source = regular(src)?;
    let target = regular(dst)?;
    target
        .try_lock()
        .map_err(|_| err("Destination archive is busy"))?;
    let sm = source.metadata()?;
    let dm = target.metadata()?;
    if (sm.dev(), sm.ino()) == (dm.dev(), dm.ino()) {
        return Err(err("Select a different destination archive"));
    }
    let name = Path::new(&member.path)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| err("No regular member name"))?;
    crate::security::validate_name(name, 1)?;
    let catalog = backend::inspect(dst, None, c)?;
    if !catalog.capabilities.update
        || catalog
            .entries
            .iter()
            .any(|e| e.path.trim_end_matches('/') == name || e.encrypted == Some(true))
    {
        return Err(err(
            "Destination is not a writable ZIP, is encrypted or already has this name",
        ));
    }
    if dm.len() > WORK_LIMIT || member.size.is_some_and(|s| s > NESTED_LIMIT as u64) {
        return Err(err("Copy exceeds 4 GiB archive or 64 MiB member budget"));
    }
    let before = digest_file(dst, c)?;
    let dir = tempfile::Builder::new()
        .prefix("mosaic-member-")
        .tempdir()?;
    let file = dir.path().join(name);
    let mut data = File::create_new(&file)?;
    stream_one(
        src,
        member,
        password,
        c,
        &mut data,
        NESTED_LIMIT as u64,
        false,
    )?;
    drop(data);
    let expected = digest_file(&file, c)?;
    let mut copy = NamedTempFile::new_in(
        dst.parent()
            .ok_or_else(|| err("Missing destination folder"))?,
    )?;
    copy_cancel(target.try_clone()?, &mut copy, c)?;
    copy.flush()?;
    backend::update(
        copy.path(),
        &backend::Change::Add {
            sources: vec![file],
            mode: backend::AddMode::OnlyNew,
        },
        None,
        c,
        &mut |_| {},
    )?;
    // backend atomically replaced the working pathname, so reopen it instead of relying
    // on NamedTempFile’s original file descriptor (which now refers to the previous inode).
    let added = selected(copy.path(), Path::new(name), None, c)?;
    let observed = checksum(copy.path(), Some(&added), DigestKind::Sha256, None, c)?;
    if observed != expected || digest_file(dst, c)? != before {
        return Err(err(
            "Destination changed or copied member failed verification",
        ));
    }
    let keep = regular(copy.path())?;
    keep.set_permissions(fs::Permissions::from_mode(dm.mode() & 0o777))?;
    keep.sync_all()?;
    check(c)?;
    fs::rename(copy.path(), dst)?;
    Ok(())
}

/// Libarchive selectively reads each member and verifies its recorded CRC. Only
/// independently readable items are ever committed to the new recovery archive.
fn salvage_members(
    path: &Path,
    target: &Path,
    stamp: backend::Stamp,
    original: &str,
    c: &AtomicBool,
) -> io::Result<String> {
    let parent = new_dest(target)?;
    let cat = backend::inspect(path, None, c)?;
    if cat.archive_size > 32 << 20
        || cat.entries.len() > 64
        || cat.entries.iter().any(|e| e.encrypted == Some(true))
    {
        return Err(err(
            "Partial recovery supports at most 64 items / 32 MiB of non-encrypted ZIP",
        ));
    }
    let root = tempfile::Builder::new()
        .prefix("mosaic-salvage-")
        .tempdir()?;
    let start = Instant::now();
    let mut hashes = BTreeMap::new();
    let mut skipped = Vec::new();
    let mut total = 0u64;
    for e in cat.entries {
        check(c)?;
        if e.kind == "directory" {
            continue;
        }
        if start.elapsed() > Duration::from_secs(75) {
            return Err(err("Recovery time limit reached"));
        }
        if e.kind != "file"
            || e.crc32.is_none()
            || e.size
                .is_none_or(|n| n > 16 << 20 || n > (128 << 20) - total)
            || crate::security::validate_name(&e.path, 64).is_err()
        {
            skipped.push(e.path);
            continue;
        }
        let opts = crate::security::ExtractOptions {
            selected: Some(vec![e.id]),
            limits: crate::security::Limits {
                max_bytes: 16 << 20,
                max_file_bytes: 16 << 20,
                timeout_seconds: 12,
                ..Default::default()
            },
            ..Default::default()
        };
        if crate::security::extract(path, root.path(), &opts, None, c, &mut |_, _| {}).is_err() {
            check(c)?;
            skipped.push(e.path);
            continue;
        }
        let p = root.path().join(&e.path);
        let digest = digest_file(&p, c)?;
        let size = fs::metadata(&p)?.len();
        total += size;
        if hashes
            .insert(e.path.clone(), format!("file:{size}:{digest}"))
            .is_some()
        {
            return Err(err("Ambiguous recovery entry"));
        }
    }
    if hashes.is_empty() {
        return Err(err(
            "No independently verified regular files could be salvaged",
        ));
    }
    let stage = tempfile::Builder::new()
        .prefix(".mosaic-salvage-")
        .tempdir_in(parent)?;
    let archive = stage.path().join("recover.zip");
    let mut src = fs::read_dir(root.path())?
        .map(|e| e.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()?;
    src.sort();
    backend::create(&src, &archive, &Default::default(), None, c, &mut |_| {})?;
    let mut verified = manifest(&archive, None, c, true)?;
    verified.retain(|_, v| v.starts_with("file:"));
    if verified != hashes {
        return Err(err("Recovered copy did not pass complete verification"));
    }
    check(c)?;
    regular(&archive)?.sync_all()?;
    same_repair_source(path, stamp, original, c)?;
    fs::hard_link(&archive, target)?;
    Ok(format!(
        "PARTIAL SALVAGE: {} files independently read with CRC checks and SHA-256 verified in a new ZIP; {} unreadable or excluded. Original unchanged. Metadata and empty directories not restored.\n{}",
        hashes.len(),
        skipped.len(),
        skipped.join("\n")
    ))
}

/// Shared settings, fresh names and complete verification before any batch result is
/// published. Each output is committed independently; a late destination collision
/// cannot overwrite an unrelated file.
pub fn batch_convert(
    sources: &[PathBuf],
    folder: &Path,
    options: &backend::CreateOptions,
    pw: Option<&str>,
    new_pw: Option<&str>,
    c: &AtomicBool,
) -> io::Result<Vec<PathBuf>> {
    if sources.is_empty() || sources.len() > 64 || !folder.is_dir() {
        return Err(err(
            "Select 1–64 source archives and an existing destination directory",
        ));
    }
    let ext = match options.format {
        backend::Format::Zip => "zip",
        backend::Format::SevenZip => "7z",
        backend::Format::Tar => "tar",
        backend::Format::TarZst => "tar.zst",
        backend::Format::TarGz => "tar.gz",
        backend::Format::TarXz => "tar.xz",
        backend::Format::TarBz2 => "tar.bz2",
        backend::Format::TarLz4 => "tar.lz4",
        backend::Format::Rar => "rar",
    };
    let mut plans = Vec::new();
    let mut unique = BTreeSet::new();
    let mut total = 0u64;
    for source in sources {
        check(c)?;
        let n = source
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| err("Invalid input basename"))?;
        let low = n.to_lowercase();
        let stem = [
            ".tar.zst", ".tar.bz2", ".tar.xz", ".tar.gz", ".tar.lz4", ".zip", ".7z", ".rar", ".tar",
        ]
        .iter()
        .find_map(|s| low.ends_with(s).then(|| &n[..n.len() - s.len()]))
        .unwrap_or(n);
        let name = format!("{stem}.converted.{ext}");
        crate::security::validate_name(&name, 1)?;
        if !unique.insert(name.clone()) {
            return Err(err(
                "Duplicate destination names; process these archives separately",
            ));
        }
        let target = folder.join(&name);
        new_dest(&target)?;
        let catalog = backend::inspect(source, pw, c)?;
        total = total
            .checked_add(
                catalog
                    .total_size
                    .ok_or_else(|| err("Batch requires archives with known content size"))?,
            )
            .ok_or_else(|| err("Size overflow"))?;
        if total > WORK_LIMIT {
            return Err(err("Batch input exceeds the 4 GiB verification budget"));
        }
        plans.push((source, name, target));
    }
    let stage = tempfile::Builder::new()
        .prefix(".mosaic-convert-batch-")
        .tempdir_in(folder)?;
    let mut staged = Vec::new();
    for (src, name, target) in plans {
        let p = stage.path().join(name);
        convert(src, &p, options, pw, new_pw, c)?;
        staged.push((p, target));
    }
    let mut output = Vec::new();
    check(c)?;
    for (p, dst) in staged {
        fs::hard_link(p, &dst).map_err(|e| {
            err(&format!(
                "Batch publication stopped after {} verified outputs: {e}",
                output.len()
            ))
        })?;
        output.push(dst)
    }
    Ok(output)
}

#[cfg(test)]
mod repair_publication_tests {
    use super::*;
    #[test]
    fn rejects_changed_source_and_same_bytes_replacement_before_publication() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("source.zip");
        let target = dir.path().join("recovered.zip");
        let c = AtomicBool::new(false);
        for replace in [false, true] {
            fs::write(&original, b"old bytes").unwrap();
            let stamp = backend::stamp(&original).unwrap();
            let hash = digest_file(&original, &c).unwrap();
            let mut stage = NamedTempFile::new_in(&dir).unwrap();
            stage.write_all(b"verified output").unwrap();
            if replace {
                let other = dir.path().join("replacement.zip");
                fs::write(&other, b"old bytes").unwrap();
                fs::rename(&other, &original).unwrap();
            } else {
                fs::write(&original, b"new bytes").unwrap();
            }
            assert!(publish_zip_repair(stage, &target, &original, stamp, &hash, &c).is_err());
            assert!(!target.exists());
            let expected = if replace { b"old bytes" } else { b"new bytes" };
            assert_eq!(fs::read(&original).unwrap(), expected);
        }
    }
}
