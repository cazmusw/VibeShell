use super::{Settings, decode, load};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
fn named(path: &Path, suffix: &str) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("configuration requires a file name"))?;
    let mut out = name.to_os_string();
    out.push(suffix);
    Ok(path.with_file_name(out))
}
fn regular(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if !m.file_type().is_file() => {
            Err(io::Error::other("not a regular configuration file"))
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    regular(path)?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing parent"))?;
    let tmp = parent.join(format!(
        ".mosaic-transfer-{}-{}.tmp",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let r = (|| {
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        fs::File::open(parent)?.sync_all()
    })();
    if r.is_err() {
        let _ = fs::remove_file(tmp);
    }
    r
}
pub(super) fn backup(path: &Path, previous: Option<&Settings>, first: &Settings) -> io::Result<()> {
    let bak = named(path, ".last-good")?;
    let text = toml::to_string(previous.unwrap_or(first)).map_err(io::Error::other)?;
    write_atomic(&bak, text.as_bytes())
}
/// Preserve corrupt input under a unique name. Never write through a declarative symlink.
pub fn recover(path: &Path) -> io::Result<Settings> {
    regular(path)?;
    if load(path).is_ok() {
        return Err(io::Error::other("configuration is not damaged"));
    }
    let backup = named(path, ".last-good")?;
    regular(&backup)?;
    let mut good = String::new();
    fs::File::open(&backup)?
        .take(65_537)
        .read_to_string(&mut good)?;
    if good.len() > 65_536 {
        return Err(io::Error::other("backup exceeds 64 KiB"));
    }
    let mut next = decode(&good)?;
    next.revision = next
        .revision
        .checked_add(1)
        .ok_or_else(|| io::Error::other("revision overflow"))?;
    let broken = named(
        path,
        &format!(
            ".damaged-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ),
    )?;
    // A hard link preserves even a large or non-UTF8 corrupt file without interpreting or copying it.
    fs::hard_link(path, &broken)?;
    let text = toml::to_string(&next).map_err(io::Error::other)?;
    write_atomic(path, text.as_bytes())?;
    Ok(next)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backup_recovery_preserves_input_and_private_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "mosaic-recovery-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("config.toml");
        let mut first = Settings::default();
        first.general.reduced_motion = true;
        let mut second = super::super::save(&path, &first).unwrap();
        second.dock.auto_hide = true;
        super::super::save(&path, &second).unwrap();
        assert!(recover(&path).is_err());
        fs::write(&path, b"broken\xff").unwrap();
        let recovered = recover(&path).unwrap();
        assert!(recovered.general.reduced_motion);
        assert!(!recovered.dock.auto_hide);
        assert_eq!(load(&path).unwrap(), recovered);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let broken = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .find(|f| f.file_name().to_string_lossy().contains(".damaged-"))
            .unwrap();
        assert_eq!(fs::read(broken.path()).unwrap(), b"broken\xff");
        fs::remove_dir_all(dir).unwrap();
    }
}
