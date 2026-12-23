//! Resolve XDG shortcuts for both the sidebar and Home. Provision only the six
//! requested personal folders, once per Files instance, off the GTK thread.
use gtk::{
    gio,
    glib::{self, UserDirectory as Dir},
};
use rustix::fs::{Mode, OFlags, mkdirat, open, openat};
use std::{
    cell::OnceCell,
    path::{Component, Path, PathBuf},
};

const DEFAULTS: [(Dir, &str); 6] = [
    (Dir::Desktop, "Desktop"),
    (Dir::Documents, "Documents"),
    (Dir::Downloads, "Downloads"),
    (Dir::Pictures, "Pictures"),
    (Dir::Music, "Music"),
    (Dir::Videos, "Videos"),
];

fn resolve(home: &Path, kind: Dir, configured: Option<PathBuf>) -> Option<PathBuf> {
    // An explicit HOME disables the XDG directory. Never substitute a
    // conventional name for that opt-out. Don't invent unrequested shortcuts.
    configured
        .or_else(|| {
            DEFAULTS
                .iter()
                .find(|(k, _)| *k == kind)
                .map(|(_, name)| home.join(name))
        })
        .filter(|p| p.is_absolute() && p != home)
}

pub(crate) fn location(kind: Dir) -> Option<PathBuf> {
    resolve(&glib::home_dir(), kind, glib::user_special_dir(kind))
}

// Pin each parent and never follow a child symlink: a redirected shortcut
// can still open an existing directory, but is not a fallback creation target.
fn ensure_under(home: &Path, target: &Path) -> rustix::io::Result<()> {
    let relative = target
        .strip_prefix(home)
        .map_err(|_| rustix::io::Errno::INVAL)?;
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(rustix::io::Errno::INVAL);
    }
    let dir = OFlags::PATH | OFlags::CLOEXEC | OFlags::DIRECTORY;
    let mut parent = open(home, dir, Mode::empty())?;
    for part in relative.components() {
        let name = part.as_os_str();
        let flags = dir | OFlags::NOFOLLOW;
        parent = match openat(&parent, name, flags, Mode::empty()) {
            Ok(existing) => existing,
            Err(rustix::io::Errno::NOENT) => {
                match mkdirat(&parent, name, Mode::RWXU) {
                    Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                    Err(e) => return Err(e),
                }
                openat(&parent, name, flags, Mode::empty())?
            }
            Err(e) => return Err(e),
        };
    }
    Ok(())
}

thread_local! {
    static READY: OnceCell<async_channel::Receiver<()>> = const { OnceCell::new() };
}

pub(crate) fn prepare() {
    READY.with(|ready| {
        ready.get_or_init(|| {
            // Closing the only sender wakes all current and future dashboard
            // queries. Don't check existence in the UI before provisioning ends.
            let (done, ready) = async_channel::bounded(1);
            glib::spawn_future_local(async move {
                let _ = gio::spawn_blocking(|| {
                    let home = glib::home_dir();
                    for (kind, _) in DEFAULTS {
                        if let Some(target) = location(kind) {
                            // Existing external/disabled paths remain untouched. A missing
                            // or obstructed folder is reported by the normal availability UI.
                            let _ = ensure_under(&home, &target);
                        }
                    }
                })
                .await;
                drop(done);
            });
            ready
        });
    });
}

pub(crate) async fn when_ready() {
    prepare();
    let ready = READY.with(|r| r.get().cloned());
    if let Some(ready) = ready {
        let _ = ready.recv().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn disabled_custom_and_unconfigured_locations_are_distinct() {
        let home = Path::new("/test-home");
        assert_eq!(resolve(home, Dir::Videos, None), Some(home.join("Videos")));
        assert_eq!(resolve(home, Dir::Pictures, Some(home.into())), None);
        assert_eq!(
            resolve(home, Dir::Pictures, Some("/custom/photos".into())),
            Some("/custom/photos".into())
        );
        assert_eq!(
            resolve(home, Dir::Documents, None),
            Some(home.join("Documents"))
        );
        assert_eq!(resolve(home, Dir::Documents, Some(home.into())), None);
        assert_eq!(
            resolve(home, Dir::Documents, Some(home.join("Документы"))),
            Some(home.join("Документы"))
        );
        assert_eq!(resolve(home, Dir::Templates, None), None);
    }

    #[test]
    fn fresh_home_creates_exactly_six_conventional_folders() {
        let home = tempfile::tempdir().unwrap();
        for (kind, _) in DEFAULTS {
            let path = resolve(home.path(), kind, None).unwrap();
            ensure_under(home.path(), &path).unwrap();
        }
        let mut names: Vec<_> = fs::read_dir(home.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "Desktop",
                "Documents",
                "Downloads",
                "Music",
                "Pictures",
                "Videos"
            ]
        );
    }

    #[test]
    fn only_create_beneath_home_without_following_children_or_overwriting_files() {
        let fixture = tempfile::tempdir().unwrap();
        let home = fixture.path().join("home");
        let external = fixture.path().join("external");
        fs::create_dir(&home).unwrap();
        fs::create_dir(&external).unwrap();
        let chosen = home.join("Media/Моя музыка");
        ensure_under(&home, &chosen).unwrap();
        ensure_under(&home, &chosen).unwrap();
        assert!(chosen.is_dir());
        fs::write(home.join("Pictures"), b"keep").unwrap();
        assert!(ensure_under(&home, &home.join("Pictures")).is_err());
        assert_eq!(fs::read(home.join("Pictures")).unwrap(), b"keep");
        symlink(&external, home.join("elsewhere")).unwrap();
        for unsafe_path in [
            &external.join("absent"),
            &home.join("../external/absent"),
            &home.join("elsewhere/absent"),
            &home,
        ] {
            assert!(ensure_under(&home, unsafe_path).is_err());
        }
        assert!(!external.join("absent").exists());
    }
}
