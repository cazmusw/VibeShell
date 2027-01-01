//! Only unambiguous desktop entries are used; a shared launcher such as python is not an app identity.
use crate::processes::{Process, shared_runner};
use gtk::{gio, glib, prelude::*};
use std::{collections::HashMap, os::unix::fs::MetadataExt};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Desktop {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
}
#[derive(Clone, Default)]
pub struct Icons {
    ids: HashMap<String, Desktop>,
    commands: HashMap<(u64, u64), Option<Desktop>>,
}
impl Icons {
    pub(crate) fn by_id(&self, id: &str) -> Option<&Desktop> {
        self.ids.get(id.strip_suffix(".desktop")?)
    }
    pub(super) fn insert(&mut self, command: &str, file: Option<(u64, u64)>, app: Desktop) {
        let key = app.id.strip_suffix(".desktop").unwrap_or(&app.id);
        self.ids.insert(key.to_owned(), app.clone());
        let Some(file) = file.filter(|_| !command.is_empty() && !shared_runner(command)) else {
            return;
        };
        self.commands
            .entry(file)
            .and_modify(|previous| {
                if previous.as_ref().is_some_and(|p| p.id != app.id) {
                    *previous = None;
                }
            })
            .or_insert(Some(app));
    }
    pub fn resolve(&self, p: &Process) -> Option<&Desktop> {
        if let Some(app) = p
            .exe_identity
            .and_then(|k| self.commands.get(&k))
            .and_then(Option::as_ref)
        {
            return Some(app);
        }
        if let Some(scope) = &p.app_scope {
            let tail = scope.rsplit('/').next().unwrap_or(scope);
            if let Some(s) = tail.strip_prefix("app-").and_then(|s| {
                s.strip_suffix(".scope")
                    .or_else(|| s.strip_suffix(".service"))
            }) {
                let s = s.replace("\\x2d", "-");
                let s = s
                    .strip_prefix("flatpak-")
                    .or_else(|| s.strip_prefix("gnome-"))
                    .or_else(|| s.strip_prefix("KDE-"))
                    .unwrap_or(&s);
                if let Some(app) = self
                    .ids
                    .get(s)
                    .or_else(|| s.rsplit_once('-').and_then(|(id, _)| self.ids.get(id)))
                {
                    return Some(app);
                }
            }
        }
        None
    }
}
pub fn icons() -> Icons {
    let mut index = Icons::default();
    for a in gio::AppInfo::all().into_iter().filter(|a| a.should_show()) {
        let (Some(id), Some(exe)) = (a.id(), a.executable()) else {
            continue;
        };
        let Some(command) = exe.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        // Desktop Exec may be a bare program or an absolute path. Only an
        // actual executable file identity is comparable to /proc/PID/exe.
        // Do not infer identity from a truncated comm or stripped Nix wrapper name.
        let file = glib::find_program_in_path(&exe)
            .and_then(|path| std::fs::canonicalize(path).ok())
            .filter(|path| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| !shared_runner(n))
            })
            .and_then(|path| std::fs::metadata(path).ok())
            .filter(|m| m.is_file())
            .map(|m| (m.dev(), m.ino()));
        index.insert(
            command,
            file,
            Desktop {
                id: id.into(),
                name: a.display_name().into(),
                icon: a.icon().and_then(|i| i.to_string()).map(Into::into),
            },
        );
    }
    index
}
#[cfg(test)]
mod tests {
    use super::*;
    fn app(id: &str) -> Desktop {
        Desktop {
            id: id.into(),
            name: id.into(),
            icon: None,
        }
    }
    #[test]
    fn exact_executable_or_known_scope_required_never_comm_or_unwrapped_guess() {
        let mut i = Icons::default();
        i.insert("viewer", Some((1, 2)), app("org.Viewer.desktop"));
        let mut p = crate::table::stress::fixture(8);
        p.app_scope = None;
        p.name = "viewer".into();
        p.exe_identity = None;
        assert!(i.resolve(&p).is_none());
        p.exe_identity = Some((1, 3));
        assert!(i.resolve(&p).is_none());
        p.name = ".viewer-wrapped".into();
        assert!(i.resolve(&p).is_none());
        p.exe_identity = Some((1, 2));
        assert_eq!(i.resolve(&p).unwrap().id, "org.Viewer.desktop");
        i.insert("viewer2", Some((1, 2)), app("org.Another.desktop"));
        assert!(i.resolve(&p).is_none());
        p.app_scope = Some("app-org.Viewer-23.scope".into());
        assert_eq!(i.resolve(&p).unwrap().id, "org.Viewer.desktop");
    }
    #[test]
    fn generic_runtimes_cannot_claim_every_program_using_one_binary() {
        let mut i = Icons::default();
        let mut p = crate::table::stress::fixture(9);
        p.app_scope = None;
        p.exe_identity = Some((1, 5));
        for n in [
            "python3.13",
            "python3",
            "electron-35",
            "electron",
            ".node-wrapped",
            "bash",
        ] {
            i.insert(n, Some((1, 5)), app("generic.desktop"));
            assert!(i.resolve(&p).is_none(), "{n}");
        }
    }
}
