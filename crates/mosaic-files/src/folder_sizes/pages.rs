//! Direct-directory allocation pages. A write invalidates the directory it
//! happened in; aggregation visits in-memory pages for untouched siblings.
use super::{
    scan::{DIRECTORY_FLAGS, ScanError},
    watch::{Id, Watches},
    *,
};
use rustix::{
    fd::{BorrowedFd, OwnedFd},
    fs::{ResolveFlags, openat2},
    io::Errno,
};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

#[derive(Default)]
pub(super) struct Page {
    pub blocks: u64,
    pub children: Vec<(OsString, Id)>,
    pub linked: Vec<(Id, u64)>,
    pub covered: bool,
    pub partial: bool,
    pub weight: usize,
}

const LIMIT_PAGE_BYTES: usize = 2 * 1024 * 1024;

pub(super) fn open_directory(root: &OwnedFd, relative: &Path) -> rustix::io::Result<OwnedFd> {
    if relative.as_os_str().is_empty() {
        return rustix::io::dup(root);
    }
    match openat2(
        root,
        relative,
        DIRECTORY_FLAGS,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS | ResolveFlags::BENEATH,
    ) {
        Err(Errno::NOSYS | Errno::NAMETOOLONG) => {
            let mut fd = rustix::io::dup(root)?;
            for name in relative.components() {
                fd = openat(&fd, name.as_os_str(), DIRECTORY_FLAGS, Mode::empty())?;
            }
            Ok(fd)
        }
        other => other,
    }
}

pub(super) fn read(
    dir: OwnedFd,
    expected: Id,
    watch: &mut Watches,
    cancel: &AtomicBool,
    virtual_devs: &HashSet<u64>,
    work: &mut scan::Work,
) -> Result<Page, ScanError> {
    let before = fstat(&dir)?;
    if (before.st_dev, before.st_ino) != expected {
        return Err(ScanError::Unstable);
    }
    let covered = watch.track(&dir, expected);
    let mut page = Page {
        blocks: u64::try_from(before.st_blocks).map_err(|_| ScanError::Unavailable)?,
        covered,
        weight: 96,
        ..Page::default()
    };
    let mut entries = Dir::new(dir)?;
    let mut count = 0usize;
    while let Some(entry) = entries.read() {
        if cancel.load(Ordering::Relaxed) {
            return Err(ScanError::Cancelled);
        }
        let entry = entry?;
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        work.charge(page.blocks)?;
        count += 1;
        if count.is_multiple_of(256) {
            work.report(work.base.saturating_add(page.blocks));
        }
        if count.is_multiple_of(1024) {
            std::thread::yield_now();
        }
        let parent = entries.fd()?;
        let stat = match statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => stat,
            Err(Errno::NOENT) => return Err(ScanError::Unstable),
            Err(Errno::ACCESS | Errno::PERM) => {
                page.partial = true;
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        if virtual_devs.contains(&stat.st_dev) {
            continue;
        }
        let key = (stat.st_dev, stat.st_ino);
        if FileType::from_raw_mode(stat.st_mode) == FileType::Directory {
            page.children
                .push((OsStr::from_bytes(name.to_bytes()).to_owned(), key));
            page.weight += name.to_bytes().len() + 64;
        } else {
            let blocks = u64::try_from(stat.st_blocks).map_err(|_| ScanError::Unavailable)?;
            if stat.st_nlink > 1 {
                // A write via another hard link need not notify this directory.
                page.covered &= watch_link(parent, name, key, watch);
                page.linked.push((key, blocks));
                page.weight += 32;
            } else {
                page.blocks = page
                    .blocks
                    .checked_add(blocks)
                    .ok_or(ScanError::Unavailable)?;
            }
        }
        if page.weight > LIMIT_PAGE_BYTES {
            return Err(ScanError::Unindexed);
        }
    }
    if scan::Stamp::from(fstat(entries.fd()?)?) != before.into() {
        return Err(ScanError::Unstable);
    }
    Ok(page)
}

fn watch_link(dir: BorrowedFd<'_>, name: &std::ffi::CStr, key: Id, watch: &mut Watches) -> bool {
    openat(
        dir,
        name,
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .is_ok_and(|fd| fstat(&fd).is_ok_and(|s| (s.st_dev, s.st_ino) == key) && watch.track(&fd, key))
}
