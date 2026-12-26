//! Only unambiguous desktop entries are used; a shared launcher such as python is not an app identity.
use crate::processes::Process;
use gtk::{gio, prelude::*};
use std::collections::HashMap;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Desktop {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
}
#[derive(Clone, Default)]
pub struct Icons {
    ids: HashMap<String, Desktop>,
    commands: HashMap<String, Option<Desktop>>,
}
impl Icons {
    pub(super) fn insert(&mut self, command: &str, app: Desktop) {
        let key = app.id.strip_suffix(".desktop").unwrap_or(&app.id);
        self.ids.insert(key.to_owned(), app.clone());
        // Linux comm is limited to 15 bytes; never guess across an ambiguous prefix.
        // Generic runners frequently launch programs other than their sole installed .desktop.
        if command.is_empty()
            || matches!(
                command,
                "env"
                    | "sh"
                    | "bash"
                    | "java"
                    | "flatpak"
                    | "snap"
                    | "wine"
                    | "python"
                    | "python3"
                    | "node"
                    | "electron"
            )
        {
            return;
        }
        let prefix: String = command
            .chars()
            .scan(0usize, |n, c| {
                *n += c.len_utf8();
                (*n <= 15).then_some(c)
            })
            .collect();
        for key in [command, prefix.as_str()] {
            self.commands
                .entry(key.to_string())
                .and_modify(|previous| {
                    if previous.as_ref().is_some_and(|p| p.id != app.id) {
                        *previous = None;
                    }
                })
                .or_insert_with(|| Some(app.clone()));
        }
    }
    pub fn resolve(&self, p: &Process) -> Option<&Desktop> {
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
        self.commands.get(&p.name)?.as_ref()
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
        index.insert(
            command,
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
    fn ambiguous_command_does_not_assign_the_wrong_name() {
        let mut i = Icons::default();
        i.insert("example-executable-long", app("a.desktop"));
        i.insert("example-executable-2", app("b.desktop"));
        assert!(i.commands["example-executa"].is_none());
        assert_eq!(
            i.commands["example-executable-long"].as_ref().unwrap().id,
            "a.desktop"
        );
        i.insert("python3", app("c.desktop"));
        assert!(!i.commands.contains_key("python3"));
    }
}
