use super::*;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

/// Plain-text editing is opt-in. The member's original filename/extension is never
/// passed to an external application: it only sees a non-executable document.txt.
pub struct EditSession {
    pub source: PathBuf,
    pub member: String,
    pub file: PathBuf,
    pub original_text: String,
    pub document: Option<DocumentType>,
    pub writable: bool,
    original_hash: Vec<u8>,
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
        Self::start_kind(source, e, pw, c, recovery, false)
    }
    pub fn start_document(
        source: &Path,
        e: &Entry,
        pw: Option<&str>,
        c: &AtomicBool,
        recovery: &Path,
    ) -> io::Result<Self> {
        Self::start_kind(source, e, pw, c, Some(recovery), true)
    }
    fn start_kind(
        source: &Path,
        e: &Entry,
        pw: Option<&str>,
        c: &AtomicBool,
        recovery: Option<&Path>,
        document: bool,
    ) -> io::Result<Self> {
        let cat = backend::inspect(source, pw, c)?;
        let writable =
            cat.capabilities.update && !cat.entries.iter().any(|e| e.encrypted == Some(true));
        if !document && !writable {
            return Err(err("Document update requires an unencrypted writable ZIP"));
        }
        let fingerprint = if writable {
            digest_file(source, c)?
        } else {
            String::new()
        };
        let limit = if document { 32 << 20 } else { TEXT_LIMIT };
        let (data, _) = member_bytes(source, e, pw, c, limit, false)?;
        let document = if document {
            Some(document_type(&e.path, &data)?)
        } else {
            None
        };
        let original_text = if document.is_some() {
            String::new()
        } else {
            if data.contains(&0) {
                return Err(err("Binary data is not editable as text"));
            }
            std::str::from_utf8(&data)
                .map_err(|_| err("Only UTF-8 plain text can be edited"))?
                .to_owned()
        };
        let original_hash = Sha256::digest(&data).to_vec();
        let mut builder = tempfile::Builder::new();
        builder.prefix("mosaic-edit-");
        let dir = if let Some(root) = recovery {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(root)?;
            let info = trusted_scratch(root)?;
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
        let file = dir.path().join(format!(
            "document.{}",
            document.map_or("txt", |d| d.extension)
        ));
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
            original_hash,
            writable,
            document,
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
        let data = self.edited()?;
        Ok(Sha256::digest(&data).as_slice() != self.original_hash.as_slice())
    }
    fn edited(&self) -> io::Result<Vec<u8>> {
        if let Some(expected) = self.document {
            let f = regular(&self.file)?;
            let info = f.metadata()?;
            const LIMIT: u64 = 32 << 20;
            if info.len() > LIMIT
                || info.nlink() != 1
                || info.uid() != rustix::process::getuid().as_raw()
            {
                return Err(err(
                    "Edited document exceeds 32 MiB or is not a private regular file",
                ));
            }
            let mut data = Vec::new();
            f.take(LIMIT + 1).read_to_end(&mut data)?;
            if data.len() as u64 > LIMIT || document_type(&self.member, &data)? != expected {
                return Err(err("Edited document type changed or exceeds limit"));
            }
            Ok(data)
        } else {
            Ok(self.read_text()?.into_bytes())
        }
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
        if !self.writable {
            return Err(err("This archive can only be read"));
        }
        if !self.changed()? {
            return Err(err("No changes to save"));
        }
        // Verify a complete fingerprint, not just the filename or one member’s timestamp.
        let lock = regular(&self.source)?;
        lock.try_lock().map_err(|_| err("Archive is busy"))?;
        let before = backend::stamp(&self.source)?;
        if digest_file(&self.source, c)? != self.fingerprint
            || backend::stamp(&self.source)? != before
        {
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
        let bytes = self.edited()?;
        copy.as_file().write_all(&bytes)?;
        copy.as_file().sync_all()?;
        backend::update_if_unchanged(
            &self.source,
            &backend::Change::Replace {
                id: self.id,
                source: copy.path().into(),
            },
            None,
            c,
            &mut |_| {},
            Some(before),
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
