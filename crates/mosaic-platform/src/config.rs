mod recovery;
use mosaic_core::settings::{Settings, decode, validate};
pub use recovery::recover;
use std::{io, path::Path};

pub fn load(path: &Path) -> io::Result<Settings> {
    use io::Read;
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(e) => return Err(e),
    };
    let mut text = String::new();
    file.take(65537).read_to_string(&mut text)?;
    if text.len() > 65536 {
        return Err(io::Error::other("config exceeds 64 KiB"));
    }
    decode(&text)
}
pub fn save(path: &Path, value: &Settings) -> io::Result<Settings> {
    use std::{
        fs::OpenOptions,
        io::Write,
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    validate(value)?;
    if path.is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "managed config is read-only",
        ));
    }
    let previous = load(path)?;
    if previous.revision != value.revision {
        return Err(io::Error::other("config revision conflict"));
    }
    // Preserve the original legacy file before the first schema-2 write.
    if path.exists() {
        use io::Read;
        let mut old = String::new();
        std::fs::File::open(path)?
            .take(65537)
            .read_to_string(&mut old)?;
        let raw: toml::Value = toml::from_str(&old).map_err(io::Error::other)?;
        if raw.get("schema_version").and_then(toml::Value::as_integer) == Some(1) {
            let backup = path.with_file_name(format!(
                "{}.v1.bak",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&backup)
            {
                Ok(mut file) => {
                    file.write_all(old.as_bytes())?;
                    file.sync_all()?;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if backup.is_symlink() {
                        return Err(io::Error::other("backup path is a symlink"));
                    }
                    let mut existing = String::new();
                    std::fs::File::open(&backup)?
                        .take(65537)
                        .read_to_string(&mut existing)?;
                    if existing != old {
                        return Err(io::Error::other("different legacy backup already exists"));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
    let mut next = value.clone();
    next.revision = next
        .revision
        .checked_add(1)
        .ok_or_else(|| io::Error::other("revision overflow"))?;
    let serialized = toml::to_string(&next).map_err(io::Error::other)?;
    if serialized.len() > 65536 {
        return Err(io::Error::other("config exceeds 64 KiB"));
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("config path requires parent"))?;
    if !parent.exists() {
        std::fs::create_dir_all(parent)?;
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
    }
    let tmp = parent.join(format!(
        ".mosaic-config-{}-{}.tmp",
        std::process::id(),
        next.revision
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = (|| {
        file.write_all(serialized.as_bytes())?;
        file.sync_all()?;
        recovery::backup(path, path.exists().then_some(&previous), &next)?;
        std::fs::rename(&tmp, path)?;
        std::fs::File::open(parent)?.sync_all()?;
        Ok(next)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}
