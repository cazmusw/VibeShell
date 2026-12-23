use super::{invalid, require_user, user_config};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
fn quote_exec(text: &str) -> io::Result<String> {
    if text.is_empty() || text.contains('=') || text.chars().any(char::is_control) {
        return Err(invalid(
            "Program path cannot be represented in a desktop entry",
        ));
    }
    // Desktop Entry has two parsing stages: general string escapes, then Exec quoting.
    let mut arg = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '$' | '\\' | '\u{60}' => {
                arg.push('\\');
                arg.push(c)
            }
            '%' => arg.push_str("%%"),
            _ => arg.push(c),
        }
    }
    arg.push('"');
    Ok(arg.replace('\\', "\\\\"))
}
fn add_at(path: &Path, dir: &Path) -> io::Result<String> {
    if !path.is_absolute() {
        return Err(invalid("Select an absolute program path"));
    }
    let path = path.canonicalize()?;
    let meta = fs::metadata(&path)?;
    let mode = meta.permissions().mode();
    if !meta.is_file()
        || mode & 0o111 == 0
        || mode & 0o6000 != 0
        || path.extension().is_some_and(|s| s == "desktop")
    {
        return Err(invalid(
            "Select an ordinary, non-privileged executable file",
        ));
    }
    let absolute = path
        .to_str()
        .ok_or_else(|| invalid("Program path is not UTF-8"))?;
    let exec = quote_exec(absolute)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| invalid("Missing program name"))?
        .replace('\\', "\\\\");
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nTerminal=false\nX-Mosaic-UserEntry=true\n"
    );
    fs::create_dir_all(dir)?;
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let stem = format!(
        "mosaic-user-{time:x}-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    );
    let id = format!("{stem}.desktop");
    let temp = dir.join(format!(".{stem}.tmp"));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = (|| {
        f.write_all(entry.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::hard_link(&temp, dir.join(&id))?;
        Ok(())
    })();
    let _ = fs::remove_file(temp);
    result.map(|()| id)
}
/// Requires explicit user choice and confirmation in the UI. Does not launch the file.
pub fn add_startup_program(path: &Path) -> io::Result<String> {
    require_user()?;
    add_at(path, &user_config()?.join("autostart"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn does_not_start_fixture_and_quotes_exactly_one_program() {
        let root =
            std::env::temp_dir().join(format!("mosaic-add-autostart-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let target = root.join("my %u $file");
        fs::write(&target, b"not run\n").unwrap();
        let dest = root.join("autostart");
        assert!(add_at(&target, &dest).is_err());
        fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).unwrap();
        let id = add_at(&target, &dest).unwrap();
        let file = dest.join(id);
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("%%u"));
        assert!(text.contains("\\\\$file\"\nTerminal=false"));
        assert!(text.contains("X-Mosaic-UserEntry=true"));
        assert!(quote_exec("bad=path").is_err());
        assert!(quote_exec("bad\npath").is_err());
        fs::remove_file(file).unwrap();
        fs::remove_file(target).unwrap();
        fs::remove_dir(dest).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
