//! Original artwork used only by Files. Keep the platform
//! GIcon for applications, links with emblems, and file types without a local mapping.
use gtk::{gio, glib, prelude::*};
use std::{cell::RefCell, collections::HashMap};

// SVG masters are editable. Bundle 4× PNGs: some GTK sessions have no SVG pixbuf
// loader, including a clean NixOS environment. No external runtime assets or process.
// A stable GIcon per design lets GTK cache its paintables at the scale of each monitor.
macro_rules! artwork {
    ($($kind:ident => $stem:literal),+ $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        enum Art { $($kind),+ }
        impl Art {
            fn bytes(self) -> &'static [u8] {
                match self { $(Self::$kind => include_bytes!(concat!("explorer_icons/", $stem, ".png"))),+ }
            }
        }
    };
}
artwork! {
    Home => "home", Folder => "folder", Gallery => "gallery", Drive => "drive", Monitor => "monitor",
    Trash => "trash", Search => "search", Shared => "shared", Desktop => "desktop", Downloads => "downloads",
    Documents => "documents", Pictures => "pictures", Music => "music", Videos => "videos",
    NavDownloads => "nav-downloads", NavDocuments => "nav-documents", NavMusic => "nav-music", NavVideos => "nav-videos",
    File => "file", Text => "text", Document => "document", Pdf => "pdf", Sheet => "sheet", Slides => "slides",
    Archive => "archive", Code => "code", Pin => "pin",
}
impl Art {
    fn icon(self) -> gio::Icon {
        thread_local! { static ICONS: RefCell<HashMap<Art, gio::Icon>> = RefCell::default(); }
        ICONS.with_borrow_mut(|icons| {
            icons
                .entry(self)
                .or_insert_with(|| {
                    gio::BytesIcon::new(&glib::Bytes::from_static(self.bytes())).upcast()
                })
                .clone()
        })
    }
}

fn place(name: &str) -> Option<Art> {
    use Art::*;
    Some(match name.strip_suffix("-symbolic").unwrap_or(name) {
        "go-home" => Home,
        "view-pin" => Pin,
        "folder" | "folder-open" | "user-home" | "inode-directory" => Folder,
        "image-x-generic" => Gallery,
        "drive-harddisk" | "drive-removable-media" | "drive-harddisk-system" | "drive-optical" => {
            Drive
        }
        "computer" => Monitor,
        "user-trash" | "user-trash-full" => Trash,
        "system-search" | "edit-find" | "folder-saved-search" => Search,
        "folder-publicshare" | "folder-remote" | "folder-share" => Shared,
        "user-desktop" | "folder-desktop" => Desktop,
        "folder-download" => Downloads,
        "folder-documents" => Documents,
        "folder-pictures" => Pictures,
        "folder-music" => Music,
        "folder-videos" => Videos,
        "text-x-generic" => Text,
        "application-pdf" => Pdf,
        _ => return None,
    })
}

pub(crate) fn gicon(name: &str) -> gio::Icon {
    place(name).map_or_else(|| gio::ThemedIcon::new(name).upcast(), Art::icon)
}
pub(crate) fn named(name: &str) -> gtk::Image {
    gtk::Image::from_gicon(&gicon(name))
}

// At 16 px a standalone mark is clearer than an emblem inside a tiny folder.
pub(crate) fn navigation(name: &str) -> gtk::Image {
    let small = match place(name) {
        Some(Art::Desktop) => Art::Monitor,
        Some(Art::Downloads) => Art::NavDownloads,
        Some(Art::Documents) => Art::NavDocuments,
        Some(Art::Pictures) => Art::Gallery,
        Some(Art::Music) => Art::NavMusic,
        Some(Art::Videos) => Art::NavVideos,
        _ => return named(name),
    };
    gtk::Image::from_gicon(&small.icon())
}

fn file_family(mime: &str) -> Option<Art> {
    use Art::*;
    Some(match mime {
        "application/pdf" => Pdf,
        "application/msword"
        | "application/rtf"
        | "text/rtf"
        | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        | "application/vnd.oasis.opendocument.text" => Document,
        "application/vnd.ms-excel"
        | "text/csv"
        | "application/vnd.oasis.opendocument.spreadsheet"
        | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Sheet,
        "application/vnd.ms-powerpoint"
        | "application/vnd.oasis.opendocument.presentation"
        | "application/vnd.openxmlformats-officedocument.presentationml.presentation" => Slides,
        "application/zip"
        | "application/x-7z-compressed"
        | "application/vnd.rar"
        | "application/x-rar"
        | "application/x-rar-compressed"
        | "application/x-tar"
        | "application/gzip"
        | "application/x-xz"
        | "application/x-bzip2"
        | "application/zstd"
        | "application/x-compressed-tar" => Archive,
        "application/json"
        | "application/xml"
        | "application/javascript"
        | "text/css"
        | "text/html" => Code,
        m if m.starts_with("text/x-") => Code,
        m if m.starts_with("text/") => Text,
        m if m.starts_with("image/") => Gallery,
        m if m.starts_with("video/") => NavVideos,
        m if m.starts_with("audio/") => NavMusic,
        _ => return None,
    })
}

pub(crate) fn file_gicon(
    is_directory: bool,
    mime: Option<&str>,
    original: Option<gio::Icon>,
) -> gio::Icon {
    if let Some(icon) = &original
        && icon.is::<gio::EmblemedIcon>()
    {
        // A filesystem-supplied emblem conveys information about this exact item.
        return icon.clone();
    }
    if is_directory {
        return Art::Folder.icon();
    }
    mime.and_then(file_family)
        .map(Art::icon)
        .or(original)
        .unwrap_or_else(|| Art::File.icon())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_mime_family_and_opaque_gio_icon_are_distinct() {
        assert_eq!(file_family("application/pdf"), Some(Art::Pdf));
        assert_eq!(file_family("text/csv"), Some(Art::Sheet));
        assert_eq!(file_family("application/x-desktop"), None);
        let original: gio::Icon = gio::ThemedIcon::new("application-x-desktop").upcast();
        assert_eq!(
            file_gicon(false, Some("application/x-desktop"), Some(original.clone())),
            original
        );
        assert_eq!(file_gicon(true, None, None), gicon("folder-symbolic"));
    }
}
