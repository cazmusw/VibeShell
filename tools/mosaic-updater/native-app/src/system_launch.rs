//! A launch target comes from a verified active output, not a desktop ID,
//! PATH search, a preview, or a cache. Client never runs a shell command.
use crate::system_model::output_name;
use gtk::prelude::*;
use std::path::{Path, PathBuf};
#[derive(Clone, Default)]
pub(crate) struct Entry {
    pub apps: Vec<(String, PathBuf)>,
    pub commands: Vec<String>,
}
pub(crate) fn inspect(output: &str) -> Entry {
    if output_name(output).is_none() {
        return Entry::default();
    }
    inspect_at(Path::new(output))
}
fn children(dir: &Path) -> Vec<PathBuf> {
    let Ok(iter) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut v = vec![];
    for e in iter.take(129) {
        let Ok(e) = e else { return vec![] };
        v.push(e.path())
    }
    if v.len() > 128 {
        return vec![];
    }
    v.sort();
    v
}
fn inspect_at(out: &Path) -> Entry {
    let dir = out.join("share/applications");
    let mut entry = Entry::default();
    for path in children(&dir) {
        let Ok(path) = path.canonicalize() else {
            continue;
        };
        if path.parent() != Some(&dir)
            || path.extension().is_none_or(|e| e != "desktop")
            || !path.is_file()
        {
            continue;
        }
        if let Some(app) =
            gio_unix::DesktopAppInfo::from_filename(&path).filter(|a| a.should_show())
        {
            entry.apps.push((app.display_name().to_string(), path));
        }
    }
    if entry.apps.is_empty() {
        for file in children(&out.join("bin")) {
            use std::os::unix::fs::PermissionsExt;
            if !file
                .metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            {
                continue;
            }
            if let Some(k) = file.file_name().and_then(|n| n.to_str()).filter(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
            }) {
                entry.commands.push(k.to_owned());
                if entry.commands.len() == 4 {
                    break;
                }
            }
        }
    }
    entry
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn foreign_desktop_link_is_never_an_owned_launcher() {
        let root = tempfile::tempdir().unwrap();
        let outside = root.path().join("unrelated.desktop");
        std::fs::write(
            &outside,
            "[Desktop Entry]\nType=Application\nName=Unknown\nExec=example\n",
        )
        .unwrap();
        let output = root.path().join("out");
        let apps = output.join("share/applications");
        std::fs::create_dir_all(&apps).unwrap();
        std::os::unix::fs::symlink(outside, apps.join("link.desktop")).unwrap();
        assert!(inspect_at(&output).apps.is_empty());
    }
}
