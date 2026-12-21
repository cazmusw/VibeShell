use super::*;

pub(super) fn member(index: usize, entry: ZipFileEntry<'_>) -> Result<Member, Error> {
    let directory = entry.is_dir();
    let kind = entry.unix_mode().unwrap_or(0) & 0o170000;
    if entry.is_symlink()
        || !matches!(
            (directory, kind),
            (_, 0) | (true, 0o040000) | (false, 0o100000)
        )
    {
        return Err(Error::UnsafePath);
    }
    let path = entry.enclosed_name().ok_or(Error::UnsafePath)?;
    // Reject aliases instead of silently unpacking different names to the same file.
    let name = entry.name()?;
    let original = if directory {
        name.strip_suffix('/').unwrap_or(&name)
    } else {
        &name
    };
    if path.file_name().is_none() || path.as_os_str() != std::ffi::OsStr::new(original) {
        return Err(Error::UnsafePath);
    }
    Ok(Member {
        path,
        directory,
        size: entry.size(),
        compressed: entry.compressed_size(),
        index,
        crc32: entry.crc32(),
    })
}

pub fn list(path: &Path, cancel: &AtomicBool) -> Result<Vec<Member>, Error> {
    let zip = open_zip(path, cancel)?;
    (0..zip.len())
        .map(|i| {
            check_cancel(cancel)?;
            member(i, zip.by_index_data(i)?)
        })
        .collect()
}
