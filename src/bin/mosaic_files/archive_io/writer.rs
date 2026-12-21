use super::*;

pub fn pack(sources: &[PathBuf], destination: &Path, cancel: &AtomicBool) -> Result<(), Error> {
    check_cancel(cancel)?;
    let parent = destination
        .parent()
        .ok_or(Error::UnsafePath)?
        .canonicalize()?;
    if destination.symlink_metadata().is_ok() {
        return Err(Error::Conflict);
    }
    for source in sources {
        if source.symlink_metadata()?.is_dir() && parent.starts_with(source.canonicalize()?) {
            return Err(Error::UnsafePath);
        }
    }
    let staged = NamedTempFile::with_prefix_in(STAGING_PREFIX, &parent)?;
    let mut zip = ZipWriter::new(staged.reopen()?);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true);
    for source in sources {
        let base = source.parent().ok_or(Error::UnsafePath)?;
        for item in walkdir::WalkDir::new(source).follow_root_links(false) {
            check_cancel(cancel)?;
            let item = item.map_err(io::Error::from)?;
            let relative = item
                .path()
                .strip_prefix(base)
                .map_err(|_| Error::UnsafePath)?;
            let name = relative.to_str().ok_or(Error::Unsupported)?;
            if name.contains('\\') || name.as_bytes().get(1) == Some(&b':') {
                return Err(Error::UnsafePath);
            }
            if item.file_type().is_dir() {
                zip.add_directory(name, SimpleFileOptions::default())?;
            } else if item.file_type().is_file() {
                let mut file = regular_file(item.path())?;
                let size = file.metadata()?.len();
                zip.start_file(name, options)?;
                copy(&mut file, &mut zip, size, cancel)?;
            } else {
                return Err(Error::UnsafePath);
            }
        }
    }
    zip.finish()?;
    check_cancel(cancel)?;
    staged
        .persist_noclobber(destination)
        .map_err(|error| Error::from(error.error))?;
    Ok(())
}
