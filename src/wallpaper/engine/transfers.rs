//! Byte-accounted copies of files selected by the user. No Workshop download endpoints.
use super::{is_preview, is_video, library::Index};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU8, AtomicU64, Ordering},
    time::Duration,
};
#[derive(Default)]
pub struct Progress {
    pub bytes: AtomicU64,
    pub total: AtomicU64,
    pub control: AtomicU8,
}
impl Progress {
    pub fn pause(&self) {
        self.control.store(1, Ordering::Relaxed)
    }
    pub fn resume(&self) {
        self.control.store(0, Ordering::Relaxed)
    }
    pub fn cancel(&self) {
        self.control.store(2, Ordering::Relaxed)
    }
    fn ready(&self) -> io::Result<()> {
        loop {
            match self.control.load(Ordering::Relaxed) {
                0 => return Ok(()),
                1 => std::thread::sleep(Duration::from_millis(50)),
                _ => return Err(io::Error::new(io::ErrorKind::Interrupted, "Copy cancelled")),
            }
        }
    }
}
pub fn managed_root() -> PathBuf {
    gtk::glib::user_data_dir().join("mosaic-shell/wallpapers/imports")
}
pub fn copy_local(input: &Path, root: &Path, index: &Path, p: &Progress) -> io::Result<PathBuf> {
    if !input.is_absolute() || (!is_preview(input) && !is_video(input)) {
        return Err(io::Error::other("Choose a supported local media file"));
    }
    use rustix::fs::{Mode, OFlags, open};
    let mut source = fs::File::from(open(
        input,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOFOLLOW,
        Mode::empty(),
    )?);
    let meta = source.metadata()?;
    let total = meta.len();
    if !meta.is_file() || total == 0 || total > 16 * 1024 * 1024 * 1024 {
        return Err(io::Error::other(
            "Not a regular media file of 1 byte to 16 GiB",
        ));
    }
    p.total.store(total, Ordering::Relaxed);
    p.bytes.store(0, Ordering::Relaxed);
    p.ready()?;
    fs::create_dir_all(root)?;
    if root.is_symlink() {
        return Err(io::Error::other("Managed library is a symlink"));
    }
    let root = root.canonicalize()?;
    let dir = tempfile::Builder::new()
        .prefix("media-")
        .tempdir_in(&root)?;
    let path = dir.path().join(
        input
            .file_name()
            .ok_or_else(|| io::Error::other("Missing file name"))?,
    );
    let mut dest = fs::File::create_new(&path)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut bytes = 0u64;
    loop {
        p.ready()?;
        let n = source.read(&mut buf)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > total {
            return Err(io::Error::other("Source changed during copy"));
        }
        dest.write_all(&buf[..n])?;
        p.bytes.store(bytes, Ordering::Relaxed);
    }
    if bytes != total || source.metadata()?.modified().ok() != meta.modified().ok() {
        return Err(io::Error::other("Source changed during copy"));
    }
    dest.sync_all()?;
    p.ready()?;
    Index::update(index, |idx| {
        idx.imports.insert(path.clone());
        idx.managed.insert(path.clone());
        Ok(())
    })?;
    let _ = dir.keep();
    Ok(path)
}
pub fn remove_copy(root: &Path, index: &Path, path: &Path) -> io::Result<()> {
    let root = root.canonicalize()?;
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("No managed directory"))?;
    if dir.parent() != Some(root.as_path())
        || !dir
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("media-"))
        || dir.is_symlink()
        || path.is_symlink()
        || (!is_preview(path) && !is_video(path))
    {
        return Err(io::Error::other("Not a managed copy"));
    }
    Index::update(index, |idx| {
        if !idx.managed.remove(path) {
            return Err(io::Error::other("Not registered as a managed copy"));
        }
        // Never recursively delete a folder with unexpected contents.
        if path.exists() {
            fs::remove_file(path)?;
        }
        let _ = fs::remove_dir(dir);
        idx.imports.remove(path);
        idx.favorites.remove(path);
        idx.recent.retain(|p| p != path);
        for list in idx.collections.values_mut() {
            list.remove(path);
        }
        Ok(())
    })
    .map(|_| ())
}
