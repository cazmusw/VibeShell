//! Accept project directories, flake.nix, ~/… and pasted shell-quoted paths.
//! Parsing quotes does not expand variables, glob, invoke a shell or execute anything.
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
fn expand(input: &Path) -> Result<PathBuf, String> {
    let p = if let Ok(rest) = input.strip_prefix("~") {
        PathBuf::from(std::env::var_os("HOME").ok_or("HOME unavailable")?).join(rest)
    } else {
        input.to_owned()
    };
    let absolute = std::path::absolute(p).map_err(|e| e.to_string())?;
    if absolute.file_name().is_some_and(|s| s == "flake.nix") && absolute.is_file() {
        return Ok(absolute.parent().ok_or("Not a project")?.to_owned());
    }
    Ok(absolute)
}
fn accepted(path: &Path) -> bool {
    // Do not turn a symlink ancestor into an authorized writable project path.
    mosaic_updater_storage::open_directory(path).is_ok()
        && path
            .join("flake.nix")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
}
pub fn project(input: &Path) -> Result<PathBuf, String> {
    if input.as_os_str().is_empty() {
        return Err("Specify a Mosaic project directory".into());
    }
    let first = expand(input)?;
    if accepted(&first) {
        return Ok(first);
    }
    if first.try_exists().ok() != Some(false) {
        return Err("Project needs a regular flake.nix in an accessible directory".into());
    }
    let bytes = input.as_os_str().as_bytes();
    if bytes.contains(&0) {
        return Err("Invalid path".into());
    }
    if bytes.iter().any(|b| matches!(b, b'\\' | b'\'' | b'"')) {
        let words = gtk::glib::shell_parse_argv(input.as_os_str())
            .map_err(|_| "Invalid quoted project path")?;
        let mut p = OsString::new();
        for (i, w) in words.iter().enumerate() {
            if i > 0 {
                p.push(" ")
            }
            p.push(w);
        }
        let joined = expand(Path::new(&p))?;
        if accepted(&joined) {
            return Ok(joined);
        }
    }
    Err("Project directory or flake.nix not found".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literal_first_then_quoted_or_flake_file_without_execution() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("Живой проект");
        std::fs::create_dir(&d).unwrap();
        assert!(project(&d).is_err());
        std::fs::write(d.join("flake.nix"), "{}").unwrap();
        assert_eq!(project(&d).unwrap(), d);
        assert_eq!(project(&d.join("flake.nix")).unwrap(), d);
        assert_eq!(
            project(Path::new(&format!("'{}'", d.display()))).unwrap(),
            d
        );
        assert_eq!(
            project(Path::new(&d.to_string_lossy().replace(' ', "\\ "))).unwrap(),
            d
        );
        let link = t.path().join("alias");
        std::os::unix::fs::symlink(&d, &link).unwrap();
        assert!(project(&link).is_err());
    }
}
