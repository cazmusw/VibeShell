//! A document or create dialog must never depend on an expiring external URI.
use super::*;
use rustix::fs::{Mode, OFlags, openat};
use std::{ffi::OsStr, io::Read};

struct Budget<'a> {
    count: u64,
    bytes: u64,
    limits: Limits,
    cancel: &'a AtomicBool,
}
impl Budget<'_> {
    fn copy(&mut self, source: &Dir, target: &Dir, name: &OsStr, depth: usize) -> io::Result<()> {
        check_cancel(self.cancel)?;
        validate_name(
            name.to_str()
                .ok_or_else(|| invalid("Expected Unicode filename"))?,
            1,
        )?;
        self.count += 1;
        if depth > self.limits.max_depth || self.count > self.limits.max_entries {
            return Err(invalid("Incoming transfer limit exceeded"));
        }
        let meta = source
            .child(name)?
            .ok_or_else(|| invalid("Source changed"))?;
        if meta.directory {
            let src = source.sub(name)?;
            target.new_dir(name)?;
            let dst = target.sub(name)?;
            for child in fs::read_dir(src.proc_path())? {
                self.copy(&src, &dst, &child?.file_name(), depth + 1)?;
            }
        } else {
            let mut f = File::from(openat(
                &source.0,
                name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )?);
            let initial = f.metadata()?;
            if !initial.is_file()
                || (initial.dev(), initial.ino()) != meta.id
                || initial.len() != meta.size
            {
                return Err(invalid("Source changed"));
            }
            self.bytes = self
                .bytes
                .checked_add(meta.size)
                .ok_or_else(|| invalid("Input size overflow"))?;
            if meta.size > self.limits.max_file_bytes || self.bytes > self.limits.max_bytes {
                return Err(invalid("Incoming size limit exceeded"));
            }
            if target.available()? < meta.size.saturating_add(self.limits.reserve_bytes) {
                return Err(io::ErrorKind::StorageFull.into());
            }
            let mut out = target.new_file(name)?;
            let mut left = meta.size;
            let mut buf = [0; 65536];
            while left > 0 {
                check_cancel(self.cancel)?;
                let need = left.min(buf.len() as u64) as usize;
                f.read_exact(&mut buf[..need])?;
                out.write_all(&buf[..need])?;
                left -= need as u64;
            }
            out.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        if source.child(name)? != Some(meta) {
            return Err(invalid("Source changed during copy"));
        }
        Ok(())
    }
}
/// Copy regular files/directories from a temporary provider. Do not follow links,
/// copy special nodes, preserve executable bits, or open a program implicitly.
pub fn own_drop_inputs(
    paths: &[PathBuf],
    runtime: &Path,
    stop: &AtomicBool,
) -> io::Result<(TempDir, Vec<PathBuf>)> {
    if !(1..=2047).contains(&paths.len()) {
        return Err(invalid("Invalid source count"));
    }
    let rt = Dir::host(runtime)?;
    let m = rt.0.metadata()?;
    if m.uid() != rustix::process::getuid().as_raw() || m.mode() & 0o077 != 0 {
        return Err(invalid("Need private runtime directory"));
    }
    let tmp = tempfile::Builder::new()
        .prefix("mosaic-received-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(runtime)?;
    let dst = Dir::from_private(tmp.path())?;
    let mut owned = Vec::new();
    let mut budget = Budget {
        count: 0,
        bytes: 0,
        limits: Limits::default(),
        cancel: stop,
    };
    for input in paths {
        if !input.is_absolute() || tmp.path().starts_with(input) {
            return Err(invalid("Invalid source or output within input"));
        }
        let name = input
            .file_name()
            .ok_or_else(|| invalid("Missing basename"))?;
        let parent = Dir::host(
            input
                .parent()
                .ok_or_else(|| invalid("Missing source parent"))?,
        )?;
        budget.copy(&parent, &dst, name, 1)?;
        owned.push(tmp.path().join(name));
    }
    Ok((tmp, owned))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_snapshot_survives_sender_cleanup_and_preserves_empty_folder() {
        let rr = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let root = src.path().join("Данные");
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("пусто")).unwrap();
        fs::write(root.join("a"), b"nested").unwrap();
        fs::set_permissions(rr.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let (lease, paths) = own_drop_inputs(&[root], rr.path(), &AtomicBool::new(false)).unwrap();
        drop(src);
        assert_eq!(fs::read(paths[0].join("a")).unwrap(), b"nested");
        assert!(paths[0].join("пусто").is_dir());
        drop(lease);
        assert!(!paths[0].exists());
    }
    #[test]
    fn cancellation_or_link_leaves_no_received_files() {
        let rr = tempfile::tempdir().unwrap();
        fs::set_permissions(rr.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let src = tempfile::tempdir().unwrap();
        let dir = src.path().join("dir");
        fs::create_dir(&dir).unwrap();
        std::os::unix::fs::symlink(src.path(), dir.join("link")).unwrap();
        for stop in [true, false] {
            assert!(
                own_drop_inputs(
                    std::slice::from_ref(&dir),
                    rr.path(),
                    &AtomicBool::new(stop)
                )
                .is_err()
            );
            assert_eq!(fs::read_dir(rr.path()).unwrap().count(), 0);
        }
    }
}
