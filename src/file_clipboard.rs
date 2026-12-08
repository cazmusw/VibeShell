use crate::{
    file_transfer::{Batch, Kind},
    files_locale::tr,
};
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

pub(crate) const URI_LIST: &str = "text/uri-list";
const COPIED_FILES: &str = "x-special/gnome-copied-files";
const KDE_CUT_SELECTION: &str = "application/x-kde-cutselection";

#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "MosaicFileClipboardBatch")]
struct LocalBatch(Rc<RefCell<Option<Batch>>>);

pub fn available(formats: &gdk::ContentFormats) -> bool {
    formats.contain_mime_type(URI_LIST)
        || formats.contain_mime_type(COPIED_FILES)
        || formats.contains_type(gdk::FileList::static_type())
}

pub fn has_files(clipboard: &gdk::Clipboard) -> bool {
    if let Some(local) = clipboard.content().as_ref().and_then(local_batch) {
        local.0.borrow().is_some()
    } else {
        available(&clipboard.formats())
    }
}

fn local_batch(provider: &gdk::ContentProvider) -> Option<LocalBatch> {
    provider.value(LocalBatch::static_type()).ok()?.get().ok()
}

pub(crate) fn file_offer(files: &[gio::File]) -> gdk::ContentProvider {
    let list = files
        .iter()
        .map(|file| file.uri())
        .collect::<Vec<_>>()
        .join("\r\n")
        + "\r\n";
    gdk::ContentProvider::new_union(&[
        gdk::ContentProvider::for_value(&gdk::FileList::from_array(files).to_value()),
        gdk::ContentProvider::for_bytes(URI_LIST, &glib::Bytes::from_owned(list)),
    ])
}

pub fn write(clipboard: &gdk::Clipboard, batch: Option<&Batch>) -> Result<(), glib::Error> {
    let provider = batch.map(|batch| {
        let files: Vec<_> = batch.sources.iter().map(gio::File::for_path).collect();
        let uris: Vec<_> = files.iter().map(|file| file.uri()).collect();
        let (mode, kde_cut) = if batch.kind == Kind::Move {
            ("cut", b"1")
        } else {
            ("copy", b"0")
        };
        let transfer = format!("{mode}\n{}", uris.join("\n"));
        gdk::ContentProvider::new_union(&[
            file_offer(&files),
            gdk::ContentProvider::for_value(
                &LocalBatch(Rc::new(RefCell::new(Some(batch.clone())))).to_value(),
            ),
            gdk::ContentProvider::for_bytes(COPIED_FILES, &glib::Bytes::from_owned(transfer)),
            gdk::ContentProvider::for_bytes(KDE_CUT_SELECTION, &glib::Bytes::from_static(kde_cut)),
        ])
    });
    clipboard
        .set_content(provider.as_ref())
        .map_err(|failure| error(&failure.to_string()))
}

pub struct Offer {
    clipboard: gdk::Clipboard,
    provider: Option<gdk::ContentProvider>,
    changed: Rc<Cell<bool>>,
    handler: Option<glib::SignalHandlerId>,
    window: Option<(gtk::Window, glib::SignalHandlerId)>,
    stayed_active: Rc<Cell<bool>>,
}

impl Offer {
    pub fn watch(clipboard: &gdk::Clipboard, window: Option<&gtk::Window>) -> Self {
        let changed = Rc::new(Cell::new(false));
        let flag = changed.clone();
        let handler = clipboard.connect_changed(move |_| flag.set(true));
        let stayed_active = Rc::new(Cell::new(
            window.is_some_and(gtk::prelude::GtkWindowExt::is_active),
        ));
        let window = window.map(|window| {
            let active = stayed_active.clone();
            let handler = window.connect_is_active_notify(move |window| {
                if !window.is_active() {
                    active.set(false);
                }
            });
            (window.clone(), handler)
        });
        Self {
            clipboard: clipboard.clone(),
            provider: clipboard.content(),
            changed,
            handler: Some(handler),
            window,
            stayed_active,
        }
    }

    pub fn finish(&self, batch: Batch, completed: &HashSet<PathBuf>) -> Result<(), glib::Error> {
        if batch.kind != Kind::Move || completed.is_empty() {
            return Ok(());
        }
        let remaining = batch.after_paste(completed);
        match &self.provider {
            Some(provider) if self.clipboard.content().as_ref() == Some(provider) => {
                if let Some(local) = local_batch(provider) {
                    local.0.replace(remaining.clone());
                }
            }
            Some(_) => return Ok(()),
            None if self.changed.get() => return Ok(()),
            None => {}
        }
        // Avoid claiming the Wayland selection using a serial from before focus changed.
        if self.stayed_active.get() {
            write(&self.clipboard, remaining.as_ref())?;
        }
        Ok(())
    }
}

impl Drop for Offer {
    fn drop(&mut self) {
        if let Some(handler) = self.handler.take() {
            self.clipboard.disconnect(handler);
        }
        if let Some((window, handler)) = self.window.take() {
            window.disconnect(handler);
        }
    }
}

pub async fn read(clipboard: &gdk::Clipboard) -> Result<Batch, glib::Error> {
    futures_lite::future::or(
        async {
            // A program pasting its own offer can use the typed batch without decoding a URI stream.
            if clipboard.is_local() && clipboard.formats().contains_type(LocalBatch::static_type())
            {
                let value = clipboard
                    .read_value_future(LocalBatch::static_type(), glib::Priority::DEFAULT)
                    .await?;
                let local = value.get::<LocalBatch>().map_err(|_| invalid_list())?;
                return local
                    .0
                    .borrow()
                    .clone()
                    .ok_or_else(|| error(tr("В буфере обмена нет файлов")));
            }
            let formats = clipboard.formats();
            let batch =
                if formats.contain_mime_type(COPIED_FILES) || formats.contain_mime_type(URI_LIST) {
                    read_uri_batch(clipboard, &formats).await?
                } else if formats.contains_type(gdk::FileList::static_type()) {
                    let value = clipboard
                        .read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT)
                        .await?;
                    let files = value.get::<gdk::FileList>().map_err(|_| invalid_list())?;
                    let uris = files.files().iter().map(gio::File::uri).collect::<Vec<_>>();
                    Batch {
                        sources: local_clipboard_paths(&uris.join("\r\n"))?,
                        kind: Kind::Copy,
                    }
                } else {
                    return Err(error(tr("В буфере обмена нет файлов")));
                };
            if batch.sources.is_empty() {
                return Err(error(tr("В буфере обмена нет файлов")));
            }
            Ok(batch)
        },
        async {
            glib::timeout_future(Duration::from_secs(5)).await;
            Err(error(tr("Буфер обмена не ответил")))
        },
    )
    .await
}

async fn read_uri_batch(
    clipboard: &gdk::Clipboard,
    formats: &gdk::ContentFormats,
) -> Result<Batch, glib::Error> {
    let kde_offer = formats
        .contain_mime_type(KDE_CUT_SELECTION)
        .then(|| Offer::watch(clipboard, None));
    let (stream, mime) = clipboard
        .read_future(&[COPIED_FILES, URI_LIST], glib::Priority::DEFAULT)
        .await?;
    let text = read_uri_stream(&stream).await?;
    let (kind, uris) = if mime == COPIED_FILES {
        let (action, uris) = text.split_once('\n').ok_or_else(invalid_list)?;
        let kind = match action.trim_end_matches('\r') {
            "cut" => Kind::Move,
            "copy" => Kind::Copy,
            _ => return Err(invalid_list()),
        };
        (kind, uris)
    } else {
        // The separate KDE flag must still belong to the offer that supplied the paths.
        let cut = if let Some(offer) = kde_offer.filter(|offer| !offer.changed.get())
            && let Ok((flag, _)) = clipboard
                .read_future(&[KDE_CUT_SELECTION], glib::Priority::DEFAULT)
                .await
        {
            read_uri_stream(&flag).await.is_ok_and(|value| value == "1") && !offer.changed.get()
        } else {
            false
        };
        (if cut { Kind::Move } else { Kind::Copy }, text.as_str())
    };
    Ok(Batch {
        sources: local_clipboard_paths(uris)?,
        kind,
    })
}

pub(crate) async fn read_drop(drop: &gdk::Drop) -> Result<Vec<PathBuf>, glib::Error> {
    futures_lite::future::or(
        async {
            let (stream, _) = drop
                .read_future(&[URI_LIST], glib::Priority::DEFAULT)
                .await?;
            local_clipboard_paths(&read_uri_stream(&stream).await?)
        },
        async {
            glib::timeout_future(Duration::from_secs(5)).await;
            Err(invalid_list())
        },
    )
    .await
}

async fn read_uri_stream(stream: &gio::InputStream) -> Result<String, glib::Error> {
    const LIMIT: usize = 1024 * 1024;
    let mut buffer = Vec::new();
    loop {
        let bytes = stream
            .read_bytes_future(16384, glib::Priority::DEFAULT)
            .await?;
        if bytes.is_empty() {
            break;
        }
        if buffer.len() + bytes.len() > LIMIT || bytes.contains(&0) {
            return Err(invalid_list());
        }
        buffer.extend_from_slice(&bytes);
    }
    String::from_utf8(buffer).map_err(|_| invalid_list())
}

fn invalid_list() -> glib::Error {
    error(tr("Некорректный список файлов в буфере обмена"))
}

fn local_clipboard_paths(text: &str) -> Result<Vec<std::path::PathBuf>, glib::Error> {
    glib::Uri::list_extract_uris(text)
        .iter()
        .map(|uri| {
            let (path, host) = glib::filename_from_uri(uri)?;
            if host.is_some_and(|host| !host.is_empty() && !host.eq_ignore_ascii_case("localhost"))
            {
                return Err(error(tr("Для вставки нужны локальные файлы")));
            }
            Ok(path)
        })
        .collect()
}

#[cfg(test)]
#[test]
fn clipboard_file_uris_keep_local_paths_and_reject_remote_hosts() {
    use std::path::PathBuf;
    assert_eq!(
        local_clipboard_paths(
            "# copied files\r\nfile:///tmp/one%20file\r\nfile://localhost/tmp/two\r\n"
        )
        .unwrap(),
        [PathBuf::from("/tmp/one file"), PathBuf::from("/tmp/two")]
    );
    assert!(local_clipboard_paths("file://remote.invalid/tmp/one\r\n").is_err());
    assert!(local_clipboard_paths("https://example.invalid/one\r\n").is_err());
}

fn error(message: &str) -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::Failed, message)
}
