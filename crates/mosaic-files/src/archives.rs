//! A small client for the independent archive application; no decoding or extraction in Files.
use crate::locale::tr;
use gtk::{glib, prelude::*};
use std::path::{Path, PathBuf};

/// A desktop opening hint. The archive worker identifies the format from bytes.
pub fn suggested(path: &Path) -> bool {
    let n = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let ext = n.rsplit('.').next().unwrap_or("");
    matches!(
        ext,
        "zip"
            | "7z"
            | "rar"
            | "tar"
            | "tgz"
            | "tbz"
            | "tbz2"
            | "txz"
            | "tzst"
            | "gz"
            | "bz2"
            | "xz"
            | "lz4"
            | "zst"
            | "cab"
            | "cpio"
            | "ar"
            | "arj"
            | "lzh"
            | "lha"
            | "iso"
            | "wim"
            | "deb"
            | "rpm"
            | "jar"
            | "apk"
    ) && n.contains('.')
        || n.ends_with(".7z.001")
        || n.ends_with(".zip.001")
}

pub fn launch(parent: &gtk::Window, route: &'static str, paths: Vec<PathBuf>) {
    let parent = parent.downgrade();
    glib::spawn_future_local(async move {
        let launched = gtk::gio::spawn_blocking(move || {
            let bin = std::env::current_exe()?.with_file_name("mosaic-archive");
            let mut command = std::process::Command::new(bin);
            if !route.is_empty() {
                command.arg(route);
            }
            // The terminator preserves filenames that start with '-'. No shell.
            let mut child = command
                .arg("--")
                .args(paths)
                .stdin(std::process::Stdio::null())
                .spawn()?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok::<(), std::io::Error>(())
        })
        .await;
        if let Some(parent) = parent.upgrade()
            && let Ok(Err(e)) = launched
        {
            gtk::AlertDialog::builder()
                .message(tr("Не удалось открыть архиватор"))
                .detail(e.to_string())
                .modal(true)
                .build()
                .show(Some(&parent));
        }
    });
}

pub const CREATE: &[(&str, &str)] = &[
    ("Добавить в архив…", "--create"),
    ("Создать ZIP…", "--create-zip"),
    ("Создать 7z…", "--create-7z"),
    ("Создать RAR…", "--create-rar"),
    ("Сжать и отправить…", "--create-share"),
    ("Создать TAR.ZST…", "--create-tarzst"),
    ("Создать отдельные архивы…", "--create-batch"),
];
pub const EXISTING: &[(&str, &str)] = &[
    ("Открыть в архиваторе", ""),
    ("Извлечь здесь…", "--extract-here"),
    ("Извлечь в отдельную папку…", "--extract-folder"),
    ("Извлечь в выбранную папку…", "--extract"),
    ("Проверить архив", "--test"),
    ("Восстановить архив…", "--repair"),
    ("Конвертировать архив…", "--convert"),
    ("Сведения об архиве", "--info"),
];
