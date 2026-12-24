//! Original artwork used only by Files. Keep the platform
//! GIcon for applications, links with emblems, and file types without a local mapping.
use gtk::{gio, glib, prelude::*};
use std::{cell::RefCell, collections::HashMap};

// GTK selects the closest physical rendition for each widget/monitor. Rasterize
// directly from SVG per size, rather than asking GTK to scale one 192px bitmap
// for every 16px row and HiDPI tile. This also works without an SVG loader.
pub(crate) fn install(display: &gtk::gdk::Display) {
    let bundle = glib::Bytes::from_static(include_bytes!("explorer_icons/artwork.gresource"));
    let resource = gio::Resource::from_data(&bundle).expect("invalid bundled Files artwork");
    gio::resources_register(&resource);
    gtk::IconTheme::for_display(display).add_resource_path("/org/mosaic/Files/artwork");
}

macro_rules! artwork {
    ($($kind:ident => $stem:literal),+ $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        enum Art { $($kind),+ }
        impl Art {
            #[cfg(test)]
            const ALL: &[Art] = &[$(Self::$kind),+];
            fn name(self) -> &'static str {
                match self { $(Self::$kind => concat!("mosaic-files-", $stem)),+ }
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
    Projects => "projects", Fonts => "fonts", Games => "games", Books => "books",
    Compressed => "compressed", Settings => "settings", Temporary => "temporary", Git => "git",
    Cache => "cache", Binaries => "binaries", Build => "build", Tests => "tests",
    Packages => "packages", Logs => "logs",
}
impl Art {
    fn icon(self) -> gio::Icon {
        thread_local! { static ICONS: RefCell<HashMap<Art, gio::Icon>> = RefCell::default(); }
        ICONS.with_borrow_mut(|icons| {
            icons
                .entry(self)
                .or_insert_with(|| gio::ThemedIcon::new(self.name()).upcast())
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

// Exact case-independent basenames only. In particular, "music.txt" and
// "not-a-project" are never reclassified because of a substring.
fn folder_by_name(name: &str) -> Option<Art> {
    use Art::*;
    Some(match glib::casefold(name).as_str() {
        "desktop" | "рабочий стол" => Desktop,
        "documents" | "документы" => Documents,
        "downloads" | "загрузки" => Downloads,
        "pictures" | "photos" | "screenshots" | "изображения" | "фото" | "снимки экрана" => {
            Pictures
        }
        "music" | "audio" | "музыка" => Music,
        "videos" | "movies" | "видео" | "видеозаписи" => Videos,
        "public" | "shared" | "общедоступные" => Shared,
        "projects"
        | "проекты"
        | "src"
        | "source"
        | "sources"
        | "исходники"
        | "ideaprojects"
        | "rustroverprojects"
        | "pycharmprojects"
        | "androidstudioprojects"
        | "clionprojects"
        | "webstormprojects" => Projects,
        "fonts" | ".fonts" | "шрифты" => Fonts,
        "games" | "игры" | "steamapps" => Games,
        "books" | "ebooks" | "книги" => Books,
        "archives" | "архивы" | "backups" | "резервные копии" => Compressed,
        "tmp" | "temp" | ".tmp" => Temporary,
        ".git" | "git" => Git,
        ".cache" | "cache" | "caches" | "__pycache__" => Cache,
        "bin" | "sbin" => Binaries,
        "build" | "dist" | "target" => Build,
        "test" | "tests" | "spec" | "specs" | "__tests__" => Tests,
        "vendor" | "node_modules" | "packages" | "deps" => Packages,
        "log" | "logs" => Logs,
        ".config" | "config" | "configs" | "настройки" => Settings,
        _ => return None,
    })
}

pub(crate) fn named_folder(file: &gio::File) -> gtk::Image {
    let art = file
        .basename()
        .as_deref()
        .and_then(|n| n.to_str())
        .and_then(folder_by_name);
    gtk::Image::from_gicon(&art.unwrap_or(Art::Folder).icon())
}

pub(crate) fn gicon(name: &str) -> gio::Icon {
    place(name).map_or_else(|| gio::ThemedIcon::new(name).upcast(), Art::icon)
}
pub(crate) fn named(name: &str) -> gtk::Image {
    gtk::Image::from_gicon(&gicon(name))
}

// At 16 px a standalone mark is clearer than an emblem inside a tiny folder.
pub(crate) fn navigation(name: &str, file: &gio::File) -> gtk::Image {
    let art = if name == "folder-symbolic" {
        file.basename()
            .as_deref()
            .and_then(|n| n.to_str())
            .and_then(folder_by_name)
            .or(Some(Art::Folder))
    } else {
        place(name)
    };
    let small = match art {
        Some(Art::Desktop) => Art::Monitor,
        Some(Art::Downloads) => Art::NavDownloads,
        Some(Art::Documents) => Art::NavDocuments,
        Some(Art::Pictures) => Art::Gallery,
        Some(Art::Music) => Art::NavMusic,
        Some(Art::Videos) => Art::NavVideos,
        Some(art) => art,
        None => return named(name),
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
    name: &str,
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
        // Prefer genuinely special locations provided by GIO (including localized
        // XDG folders). Keep custom file/provider icons intact; only classify
        // conventional directory icons by the native basename.
        if let Some(icon) = &original {
            let Some(themed) = icon.downcast_ref::<gio::ThemedIcon>() else {
                return icon.clone();
            };
            if let Some(primary) = themed.names().first() {
                match place(primary) {
                    Some(Art::Folder) => {}
                    Some(kind) => return kind.icon(),
                    None => return icon.clone(),
                }
            }
        }
        return folder_by_name(name).unwrap_or(Art::Folder).icon();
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
    fn embedded_artwork_has_exact_physical_rasters_for_both_monitor_scales() {
        let bytes = glib::Bytes::from_static(include_bytes!("explorer_icons/artwork.gresource"));
        let resource = gio::Resource::from_data(&bytes).unwrap();
        for art in Art::ALL {
            for side in [16u32, 22, 24, 32, 48, 64, 96, 128] {
                for (scale, suffix) in [(1, ""), (2, "@2")] {
                    let path = format!(
                        "/org/mosaic/Files/artwork/{side}x{side}{suffix}/places/{}.png",
                        art.name()
                    );
                    let raster = resource
                        .lookup_data(&path, gio::ResourceLookupFlags::NONE)
                        .unwrap();
                    assert_eq!(&raster[..8], b"\x89PNG\r\n\x1a\n");
                    assert_eq!(&raster[12..16], b"IHDR");
                    for d in [&raster[16..20], &raster[20..24]] {
                        assert_eq!(u32::from_be_bytes(d.try_into().unwrap()), side * scale);
                    }
                }
            }
        }
    }

    #[test]
    fn named_folders_do_not_erase_provider_icons_or_emblems() {
        let custom: gio::Icon = gio::ThemedIcon::new("remote-provider-project").upcast();
        assert_eq!(
            file_gicon("Projects", true, None, Some(custom.clone())),
            custom
        );
        let emblem = gio::Emblem::new(&gio::ThemedIcon::new("emblem-readonly"));
        let decorated: gio::Icon = gio::EmblemedIcon::new(&custom, Some(&emblem)).upcast();
        assert_eq!(
            file_gicon("fonts", true, None, Some(decorated.clone())),
            decorated
        );
        let xdg: gio::Icon = gio::ThemedIcon::new("folder-download").upcast();
        assert_eq!(
            file_gicon("tmp", true, None, Some(xdg)),
            Art::Downloads.icon()
        );
        assert_eq!(file_gicon(".git", true, None, Some(custom.clone())), custom);
        assert_eq!(
            file_gicon("bin", true, None, Some(decorated.clone())),
            decorated
        );
        assert!(folder_by_name("not-a-project").is_none());
    }

    #[test]
    fn real_mime_family_and_opaque_gio_icon_are_distinct() {
        assert_eq!(file_family("application/pdf"), Some(Art::Pdf));
        assert_eq!(file_family("text/csv"), Some(Art::Sheet));
        assert_eq!(file_family("application/x-desktop"), None);
        let original: gio::Icon = gio::ThemedIcon::new("application-x-desktop").upcast();
        assert_eq!(
            file_gicon(
                "launcher.desktop",
                false,
                Some("application/x-desktop"),
                Some(original.clone())
            ),
            original
        );
        assert_eq!(
            file_gicon("ordinary-folder", true, None, None),
            gicon("folder-symbolic")
        );
    }
}
