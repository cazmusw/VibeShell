mod reader;

pub use reader::read;
pub(crate) use reader::read_drop;

use crate::file_transfer::{Batch, Kind};
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::PathBuf,
    rc::Rc,
};

#[doc(hidden)]
pub const URI_LIST: &str = "text/uri-list";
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

fn error(message: &str) -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::Failed, message)
}
