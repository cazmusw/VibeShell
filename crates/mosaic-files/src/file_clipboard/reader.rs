use super::{COPIED_FILES, KDE_CUT_SELECTION, LocalBatch, Offer, URI_LIST, error};
use crate::{
    file_transfer::{Batch, Kind},
    files_locale::tr,
};
use gtk::{gdk, gio, glib, prelude::*};
use std::{path::PathBuf, time::Duration};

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
    // A real, lazily materialized archive selection may take longer than a
    // clipboard round-trip. This marker grants no authority: the same bounded
    // byte reader and local-URI parser remain mandatory.
    let budget = if drop
        .formats()
        .contain_mime_type("application/vnd.mosaic.archive-files-v1")
    {
        Duration::from_secs(3600)
    } else {
        Duration::from_secs(5)
    };
    futures_lite::future::or(
        async {
            let (stream, _) = drop
                .read_future(&[URI_LIST], glib::Priority::DEFAULT)
                .await?;
            local_clipboard_paths(&read_uri_stream(&stream).await?)
        },
        async {
            glib::timeout_future(budget).await;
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
