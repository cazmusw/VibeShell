use super::*;

// One decoder for all grids. Recycled cells and inactive tabs must not receive stale images.
struct Thumbnail {
    item: glib::WeakRef<gtk::ListItem>,
    row: glib::WeakRef<glib::BoxedAnyObject>,
    icon: glib::WeakRef<gtk::Image>,
}

impl Thumbnail {
    fn current(&self) -> Option<(gtk::Image, glib::BoxedAnyObject)> {
        let icon = self.icon.upgrade().filter(|icon| icon.is_mapped())?;
        let row = self.row.upgrade()?;
        let bound = self
            .item
            .upgrade()?
            .item()
            .and_downcast::<glib::BoxedAnyObject>()?;
        (bound == row).then_some((icon, row))
    }
}

pub fn thumbnail(item: &gtk::ListItem, icon: &gtk::Image) {
    use crate::filesystem::FileEntry;
    use std::collections::VecDeque;
    thread_local! {
        static PENDING: RefCell<VecDeque<Thumbnail>> = const { RefCell::new(VecDeque::new()) };
        static RUNNING: Cell<bool> = const { Cell::new(false) };
    }
    let Some(row) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
        return;
    };
    let entry = row.borrow::<FileEntry>();
    if entry.is_directory || Photo::from_file(&entry.file).is_none() {
        return;
    }
    PENDING.with_borrow_mut(|queue| {
        queue.retain(|job| job.item.upgrade().is_some_and(|other| other != *item));
        queue.push_back(Thumbnail {
            item: item.downgrade(),
            row: row.downgrade(),
            icon: icon.downgrade(),
        });
    });
    if RUNNING.replace(true) {
        return;
    }
    glib::spawn_future_local(async {
        while let Some(job) = PENDING.with_borrow_mut(VecDeque::pop_front) {
            let Some((_, row)) = job.current() else {
                continue;
            };
            let Some(photo) = Photo::from_file(&row.borrow::<FileEntry>().file) else {
                continue;
            };
            let result = gio::spawn_blocking(move || {
                let pixels = decode(&photo).ok()?;
                Some(
                    image::DynamicImage::ImageRgba8(pixels)
                        .thumbnail(76, 76)
                        .into_rgba8(),
                )
            })
            .await;
            if let Ok(Some(pixels)) = result
                && let Some((icon, _)) = job.current()
            {
                let (w, h) = pixels.dimensions();
                let texture = gdk::MemoryTexture::new(
                    w as i32,
                    h as i32,
                    gdk::MemoryFormat::R8g8b8a8,
                    &glib::Bytes::from_owned(pixels.into_raw()),
                    w as usize * 4,
                );
                icon.set_paintable(Some(&texture));
            }
        }
        RUNNING.set(false);
    });
}
