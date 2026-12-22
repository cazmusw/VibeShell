#[path = "archives/dialog.rs"]
mod dialog;
#[path = "archives/viewer.rs"]
mod viewer;

use dialog::{dialog, error_dialog, job, prompt};
use viewer::viewer;

use crate::archive_io::{self, Error, Member};
use crate::locale::tr;
use gtk::{gdk, gio, glib, pango, prelude::*};
use mosaic_files::windows_launch;
use mosaic_platform::diagnostics;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub type OpenCopies = Rc<RefCell<Vec<tempfile::TempDir>>>;

pub fn is_zip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
}

pub fn create(
    parent: &gtk::Window,
    directory: &Path,
    sources: Vec<PathBuf>,
    refresh: impl Fn(&Path) + Clone + 'static,
) {
    let initial = match sources.as_slice() {
        [source] => {
            let mut basename = source.file_name().unwrap_or_default().to_owned();
            basename.push(".zip");
            directory.join(basename)
        }
        _ => directory.join("Архив.zip"),
    };
    prompt(
        parent,
        tr("Запаковать в ZIP"),
        tr("Путь к новому архиву"),
        &initial,
        false,
        move |parent, mut destination| {
            if !is_zip(&destination) {
                let mut path = destination.into_os_string();
                path.push(".zip");
                destination = path.into();
            }
            let sources = sources.clone();
            let refresh = refresh.clone();
            let written = destination.clone();
            job(
                parent,
                tr("Создание архива…"),
                move |cancel| archive_io::pack(&sources, &destination, cancel),
                move |parent, result| match result {
                    Ok(()) => refresh(&written),
                    Err(error) => error_dialog(parent, error),
                },
            );
        },
    );
}

pub fn unpack_to_folder(
    parent: &gtk::Window,
    archive: PathBuf,
    ready: impl Fn(&Path) + Clone + 'static,
) {
    let initial = archive
        .parent()
        .unwrap_or_else(|| Path::new("/"))
        .to_owned();
    prompt(
        parent,
        tr("Распаковать ZIP"),
        tr("Папка назначения"),
        &initial,
        true,
        move |parent, directory| {
            let archive = archive.clone();
            let ready = ready.clone();
            job(
                parent,
                tr("Распаковка архива…"),
                move |cancel| archive_io::unpack(&archive, &directory, cancel),
                move |parent, result| match result {
                    Ok(path) => ready(&path),
                    Err(error) => error_dialog(parent, error),
                },
            );
        },
    );
}

type ArchiveRefresh = Rc<dyn Fn(&Path)>;

pub fn show(
    parent: &gtk::Window,
    path: PathBuf,
    copies: OpenCopies,
    refresh: impl Fn(&Path) + 'static,
) {
    let source = path.clone();
    job(
        parent,
        tr("Чтение ZIP…"),
        move |cancel| archive_io::list(&source, cancel),
        move |parent, result| match result {
            Ok(entries) => viewer(parent, path, entries, copies, Rc::new(refresh)),
            Err(error) => error_dialog(parent, error),
        },
    );
}
