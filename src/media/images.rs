use gtk::{gio, prelude::*};
use std::{
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

const ART_BYTES: u64 = 4 * 1024 * 1024;
const ART_SIDE: u32 = 2048;

pub(super) fn art_path(uri: &str) -> Option<PathBuf> {
    if uri.len() > 4096 || !uri.starts_with("file:///") {
        return None;
    }
    gio::File::for_uri(uri)
        .path()
        .filter(|path| path.is_absolute())
}

pub(crate) fn artwork(path: &Path) -> Option<image::RgbaImage> {
    let formats = [
        image::ImageFormat::Jpeg,
        image::ImageFormat::Png,
        image::ImageFormat::WebP,
    ];
    Some(
        decode_local_image(path, &formats)?
            .thumbnail(144, 144)
            .into_rgba8(),
    )
}

pub(crate) fn decode_local_image(
    path: &Path,
    formats: &[image::ImageFormat],
) -> Option<image::DynamicImage> {
    use rustix::fs::{Mode, OFlags};
    use std::os::fd::AsRawFd;

    let fd = rustix::fs::open(
        path,
        OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .ok()?;
    let handle = std::fs::File::from(fd);
    let info = handle.metadata().ok()?;
    if !info.is_file() || info.len() == 0 || info.len() > ART_BYTES {
        return None;
    }
    // Reopen the checked inode so a path replacement cannot open a FIFO or device.
    let file = std::fs::File::from(
        rustix::fs::open(
            format!("/proc/self/fd/{}", handle.as_raw_fd()),
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .ok()?,
    );
    let mut bytes = Vec::new();
    file.take(ART_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > ART_BYTES {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !formats.contains(&reader.format()?) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(ART_SIDE);
    limits.max_image_height = Some(ART_SIDE);
    limits.max_alloc = Some(24 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artwork_only_reads_bounded_regular_local_images() {
        assert!(art_path("https://example.com/cover.jpg").is_none());
        assert!(art_path("file://server/share/cover.png").is_none());
        let dir = tempfile::tempdir().unwrap();
        let cover = dir.path().join("cover image.png");
        image::RgbaImage::new(180, 90).save(&cover).unwrap();
        let uri = gio::File::for_path(&cover).uri();
        assert_eq!(art_path(&uri).unwrap(), cover);
        assert_eq!(artwork(&cover).unwrap().dimensions(), (144, 72));
        let link = dir.path().join("link.png");
        std::os::unix::fs::symlink(&cover, &link).unwrap();
        assert!(artwork(&link).is_none());
        std::fs::File::options()
            .write(true)
            .open(&cover)
            .unwrap()
            .set_len(ART_BYTES + 1)
            .unwrap();
        assert!(artwork(&cover).is_none());
    }
}
