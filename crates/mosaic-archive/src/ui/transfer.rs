use super::{
    actions,
    data::{Index, Item, clean},
    shell::Window,
    tr,
};
use gtk::{gdk, gio, glib, prelude::*};
use mosaic_archive::security::{self, ExtractOptions};
use std::{
    io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, atomic::AtomicBool},
};

struct Transfer {
    files: Vec<PathBuf>,
    temp: Option<tempfile::TempDir>,
}

fn prepare(
    source: &Path,
    index: &Index,
    rows: &[Arc<Item>],
    ids: Vec<u64>,
    runtime: &Path,
    cancel: &AtomicBool,
) -> io::Result<Transfer> {
    let names = rows
        .iter()
        .map(|r| {
            security::validate_name(&clean(&r.path), 64)?;
            Ok(PathBuf::from(clean(&r.path)))
        })
        .collect::<io::Result<Vec<_>>>()?;
    if names.is_empty() || names.iter().any(|p| p.as_os_str().is_empty()) {
        return Err(io::Error::other("Empty selection"));
    }
    if index.directory {
        return Ok(Transfer {
            files: names.iter().map(|n| source.join(n)).collect(),
            temp: None,
        });
    }
    if ids.is_empty() || !index.matches(source) {
        return Err(io::Error::other(
            "Refresh the archive and select files again",
        ));
    }
    let temp = tempfile::Builder::new()
        .prefix("mosaic-selection-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in(runtime)?;
    let opts = ExtractOptions {
        selected: Some(ids),
        ..Default::default()
    };
    security::extract(source, temp.path(), &opts, None, cancel, &mut |_, _| {})?;
    if !index.matches(source) {
        return Err(io::Error::other("Archive changed"));
    }
    let mut files = Vec::new();
    for (name, row) in names.iter().zip(rows) {
        let file = temp.path().join(name);
        let meta = file.symlink_metadata()?;
        if !(if row.folder {
            meta.is_dir()
        } else {
            meta.is_file()
        }) {
            return Err(io::Error::other("Unsupported archive member"));
        }
        files.push(file);
    }
    Ok(Transfer {
        files,
        temp: Some(temp),
    })
}

pub(super) fn transfer(w: &Rc<Window>, open: Option<Arc<Item>>) {
    let Some(source) = w.file() else { return };
    let Some(index) = w.document.index.borrow().clone() else {
        return;
    };
    let external = open.is_some();
    let rows = open.map_or_else(|| w.table.selected(), |item| vec![item]);
    if rows.is_empty() {
        return;
    }
    let ids = actions::ids_for(w, &rows);
    let cancel = w.document.cancel.borrow().clone();
    let runtime = glib::user_runtime_dir();
    let weak = Rc::downgrade(w);
    let clipboard = w.win.clipboard();
    let previous = clipboard.content();
    w.notice(tr("Подготовка файлов…", "Preparing files…"));
    glib::spawn_future_local(async move {
        let result =
            gio::spawn_blocking(move || prepare(&source, &index, &rows, ids, &runtime, &cancel))
                .await;
        let Some(w) = weak.upgrade() else { return };
        let batch = match result {
            Ok(Ok(batch)) => batch,
            Ok(Err(e)) => return w.notice(&e.to_string()),
            Err(_) => {
                return w.notice(tr(
                    "Не удалось подготовить файлы",
                    "Could not prepare files",
                ));
            }
        };
        let files = batch
            .files
            .iter()
            .map(gio::File::for_path)
            .collect::<Vec<_>>();
        if external {
            match gio::AppInfo::launch_default_for_uri_future(
                &files[0].uri(),
                None::<&gio::AppLaunchContext>,
            )
            .await
            {
                Ok(()) => {
                    // External editors can outlive the window. XDG_RUNTIME_DIR is session-scoped.
                    if let Some(temp) = batch.temp {
                        let _ = temp.keep();
                    }
                    w.notice(tr(
                        "Открыта временная копия. Сохраните изменения в отдельный файл.",
                        "Opened a temporary copy. Save changes to a separate file.",
                    ));
                }
                Err(e) => w.notice(&e.to_string()),
            }
            return;
        }
        if clipboard.content() != previous {
            return w.notice(tr("Буфер обмена изменился", "Clipboard changed"));
        }
        let uris = files
            .iter()
            .map(|f| f.uri().to_string())
            .collect::<Vec<_>>();
        let provider = gdk::ContentProvider::new_union(&[
            gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value()),
            gdk::ContentProvider::for_bytes(
                "text/uri-list",
                &glib::Bytes::from_owned(format!("{}\r\n", uris.join("\r\n"))),
            ),
            gdk::ContentProvider::for_bytes(
                "x-special/gnome-copied-files",
                &glib::Bytes::from_owned(format!("copy\n{}", uris.join("\n"))),
            ),
        ]);
        // Keep extracted paths valid while this clipboard provider is owned.
        let temp = batch.temp;
        provider.connect_content_changed(move |_| {
            let _ = &temp;
        });
        match clipboard.set_content(Some(&provider)) {
            Ok(()) => w.notice(&format!(
                "{} {}",
                tr("Скопировано:", "Copied:"),
                files.len()
            )),
            Err(e) => w.notice(&e.to_string()),
        }
    });
}
