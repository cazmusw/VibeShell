use super::*;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

/// Plain-text editing is opt-in. The member's original filename/extension is never
/// passed to an external application: it only sees a non-executable document.txt.
pub struct EditSession {
    pub source: PathBuf,
    pub member: String,
    pub file: PathBuf,
    pub original_text: String,
    fingerprint: String,
    id: u64,
    work: Option<TempDir>,
    pub external: AtomicBool,
    saved: AtomicBool,
}
impl EditSession {
    pub fn start(source: &Path, e: &Entry, pw: Option<&str>, c: &AtomicBool) -> io::Result<Self> {
        Self::start_at(source, e, pw, c, None)
    }
    /// In the GUI recoverable working copies live under the user's private XDG
    /// state, not a system temp cleaner. A caller may use ephemeral storage in tests.
    pub fn start_at(
        source: &Path,
        e: &Entry,
        pw: Option<&str>,
        c: &AtomicBool,
        recovery: Option<&Path>,
    ) -> io::Result<Self> {
        let cat = backend::inspect(source, pw, c)?;
        if !cat.capabilities.update || cat.entries.iter().any(|e| e.encrypted == Some(true)) {
            return Err(err("Text update requires an unencrypted writable ZIP"));
        }
        let fingerprint = digest_file(source, c)?;
        let (data, _) = member_bytes(source, e, pw, c, TEXT_LIMIT, false)?;
        let original_text = std::str::from_utf8(&data)
            .map_err(|_| err("Only UTF-8 plain text can be edited"))?
            .to_owned();
        if data.contains(&0) {
            return Err(err("Binary data is not editable as text"));
        }
        let mut builder = tempfile::Builder::new();
        builder.prefix("mosaic-edit-");
        let dir = if let Some(root) = recovery {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(root)?;
            let info = fs::symlink_metadata(root)?;
            if !info.is_dir()
                || info.uid() != rustix::process::getuid().as_raw()
                || info.mode() & 0o077 != 0
            {
                return Err(err("Recovery folder must be an owner-only directory"));
            }
            builder.tempdir_in(root)?
        } else {
            builder.tempdir()?
        };
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
        let file = dir.path().join("document.txt");
        let mut f = File::create_new(&file)?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
        f.write_all(&data)?;
        f.sync_all()?;
        Ok(Self {
            source: source.into(),
            member: e.path.clone(),
            id: e.id,
            file,
            original_text,
            fingerprint,
            work: Some(dir),
            external: AtomicBool::new(false),
            saved: AtomicBool::new(false),
        })
    }
    pub fn read_text(&self) -> io::Result<String> {
        let f = regular(&self.file)?;
        if f.metadata()?.nlink() != 1 {
            return Err(err("Linked working file rejected"));
        }
        let mut bytes = Vec::new();
        f.take(TEXT_LIMIT as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > TEXT_LIMIT || bytes.contains(&0) {
            return Err(err("Edited text exceeds limit or contains binary data"));
        }
        String::from_utf8(bytes).map_err(io::Error::other)
    }
    pub fn changed(&self) -> io::Result<bool> {
        Ok(self.read_text()? != self.original_text)
    }
    pub fn write_text(&self, s: &str) -> io::Result<()> {
        if s.len() > TEXT_LIMIT || s.as_bytes().contains(&0) {
            return Err(err("Text exceeds 256 KiB or contains binary data"));
        }
        let mut f = NamedTempFile::new_in(
            self.file
                .parent()
                .ok_or_else(|| err("Working folder missing"))?,
        )?;
        f.write_all(s.as_bytes())?;
        f.as_file().sync_all()?;
        f.persist(&self.file)?;
        Ok(())
    }
    pub fn save(&self, c: &AtomicBool) -> io::Result<()> {
        if !self.changed()? {
            return Err(err("No changes to save"));
        }
        // Verify a complete fingerprint, not just the filename or one member’s timestamp.
        let lock = regular(&self.source)?;
        lock.try_lock().map_err(|_| err("Archive is busy"))?;
        if digest_file(&self.source, c)? != self.fingerprint {
            return Err(err("Archive changed since opening; working file retained"));
        }
        let e = selected(&self.source, Path::new(&self.member), None, c)?;
        if e.id != self.id {
            return Err(err("Member changed; working file retained"));
        }
        let copy = NamedTempFile::new_in(
            self.file
                .parent()
                .ok_or_else(|| err("Working folder missing"))?,
        )?;
        copy.as_file().write_all(self.read_text()?.as_bytes())?;
        backend::update(
            &self.source,
            &backend::Change::Replace {
                id: self.id,
                source: copy.path().into(),
            },
            None,
            c,
            &mut |_| {},
        )?;
        self.saved.store(true, Ordering::Relaxed);
        Ok(())
    }
    /// On failed commit or closing after an external editor was started, preserve the
    /// working file even if the editor saves *after* our dialog disappears.
    pub fn retain(mut self) -> PathBuf {
        if let Some(dir) = self.work.take() {
            let _ = dir.keep();
        }
        self.file.clone()
    }
}

impl Drop for EditSession {
    fn drop(&mut self) {
        if (self.external.load(Ordering::Relaxed)
            || (!self.saved.load(Ordering::Relaxed) && self.changed().unwrap_or(true)))
            && let Some(dir) = self.work.take()
        {
            let _ = dir.keep();
        }
    }
}
