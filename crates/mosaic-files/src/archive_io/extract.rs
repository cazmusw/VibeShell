use super::*;

pub fn unpack(path: &Path, directory: &Path, cancel: &AtomicBool) -> Result<PathBuf, Error> {
    check_cancel(cancel)?;
    let name = path
        .file_stem()
        .filter(|name| *name != "." && *name != "..")
        .ok_or(Error::UnsafePath)?;
    let directory = directory.canonicalize()?;
    let target = directory.join(name);
    if target.symlink_metadata().is_ok() {
        return Err(Error::Conflict);
    }
    let staged = tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .tempdir_in(directory)?;
    let mut zip = open_zip(path, cancel)?;
    let mut available = available_bytes(staged.path())?;
    for i in 0..zip.len() {
        check_cancel(cancel)?;
        let entry = member(i, zip.by_index_data(i)?)?;
        available = available.checked_sub(entry.size).ok_or(Error::NoSpace)?;
    }
    let result = zip.extract_with_options(
        staged.path(),
        ExtractOptions::default()
            .enforce_header_consistency(true)
            .symlink_action(SymlinkExtractAction::NoExtract),
    );
    check_cancel(cancel)?;
    result?;
    renameat_with(CWD, staged.path(), CWD, &target, RenameFlags::NOREPLACE)
        .map_err(io::Error::from)?;
    let _ = staged.keep();
    Ok(target)
}

pub fn stage_member(
    path: &Path,
    selected: &Member,
    cache: &Path,
    cancel: &AtomicBool,
) -> Result<(TempDir, PathBuf), Error> {
    if selected.directory {
        return Err(Error::UnsafePath);
    }
    fs::create_dir_all(cache)?;
    let temp = tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .tempdir_in(cache)?;
    if selected.size > available_bytes(temp.path())? {
        return Err(Error::NoSpace);
    }
    let target = temp
        .path()
        .join(selected.path.file_name().ok_or(Error::UnsafePath)?);
    let mut zip = open_zip(path, cancel)?;
    let index = selected.index;
    if index >= zip.len() || member(index, zip.by_index_data(index)?)? != *selected {
        return Err(Error::Changed);
    }
    let mut input = zip.by_index_with_options(
        index,
        ZipReadOptions::new().enforce_header_consistency(true),
    )?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&target)?;
    copy(&mut input, &mut output, selected.size, cancel)?;
    Ok((temp, target))
}
