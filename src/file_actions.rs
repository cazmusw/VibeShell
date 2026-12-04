use crate::files_locale::tr;
use gtk::{gio, glib, prelude::*};
use std::path::Path;

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && !matches!(name, "." | "..") && !name.contains(['/', '\0'])
}

#[derive(Clone, Copy)]
pub enum CreateKind {
    File,
    Folder,
}

pub fn named_child(directory: &gio::File, name: &str) -> Result<gio::File, glib::Error> {
    if !valid_name(name) {
        return Err(glib::Error::new(
            gio::IOErrorEnum::InvalidFilename,
            tr("Некорректное имя"),
        ));
    }
    directory.child_for_display_name(name)
}

pub async fn create_entry(
    directory: &gio::File,
    name: &str,
    kind: CreateKind,
) -> Result<gio::File, glib::Error> {
    let target = named_child(directory, name)?;
    match kind {
        CreateKind::File => {
            let stream = target
                .create_future(gio::FileCreateFlags::NONE, glib::Priority::DEFAULT)
                .await?;
            stream.close_future(glib::Priority::DEFAULT).await?;
        }
        CreateKind::Folder => {
            target
                .make_directory_future(glib::Priority::DEFAULT)
                .await?
        }
    }
    Ok(target)
}

pub fn open_terminal(directory: &Path) -> Result<(), glib::Error> {
    let executable = [
        "xdg-terminal-exec",
        "alacritty",
        "foot",
        "kitty",
        "konsole",
        "xterm",
    ]
    .into_iter()
    .find_map(glib::find_program_in_path)
    .ok_or_else(|| glib::Error::new(gio::IOErrorEnum::NotFound, tr("Терминал не найден.")))?;
    let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::NONE);
    launcher.set_cwd(directory);
    launcher.spawn(&[executable.as_os_str()])?;
    Ok(())
}

pub fn rename_selection_end(name: &str, is_directory: bool) -> i32 {
    let path = Path::new(name);
    if !is_directory
        && path
            .extension()
            .is_some_and(|extension| !extension.is_empty())
        && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
    {
        stem.chars().count() as i32
    } else {
        -1
    }
}

#[cfg(test)]
#[test]
fn rename_selection_uses_character_offsets_and_leaves_the_last_extension() {
    assert_eq!(rename_selection_end("отчёт.tar.gz", false), 9);
    assert_eq!(rename_selection_end(".gitignore", false), -1);
    assert_eq!(rename_selection_end("folder.with.dot", true), -1);
    assert_eq!(rename_selection_end("trailing.", false), -1);
}
