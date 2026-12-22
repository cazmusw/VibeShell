use super::*;
use crate::filesystem::FileEntry;
use std::collections::VecDeque;

type Row = glib::BoxedAnyObject;
type Valid = Box<dyn Fn(&Row) -> bool>;

struct Request {
    icon: glib::WeakRef<gtk::Image>,
    row: glib::WeakRef<Row>,
    valid: Valid,
}
impl Request {
    fn current(&self) -> Option<(gtk::Image, Row)> {
        let icon = self.icon.upgrade().filter(|icon| icon.is_mapped())?;
        let row = self.row.upgrade()?;
        (self.valid)(&row).then_some((icon, row))
    }
}

// Weak row identities are invalidated by directory reloads and never retain file listings.
// The bounded cache also remembers failures so scrolling does not retry bad media.
type Cached = (glib::WeakRef<Row>, Option<gdk::MemoryTexture>);
thread_local! {
    static CACHE: RefCell<VecDeque<Cached>> = const { RefCell::new(VecDeque::new()) };
    static PENDING: RefCell<VecDeque<Request>> = const { RefCell::new(VecDeque::new()) };
    static RUNNING: Cell<bool> = const { Cell::new(false) };
}
const CACHE_LIMIT: usize = 96;
const PREVIEW_SIZE: u32 = 192;

fn cached(row: &Row) -> Option<Option<gdk::MemoryTexture>> {
    CACHE.with_borrow_mut(|cache| {
        let index = cache
            .iter()
            .position(|(weak, _)| weak.upgrade().as_ref() == Some(row))?;
        let hit = cache.remove(index)?;
        let result = hit.1.clone();
        cache.push_back(hit);
        Some(result)
    })
}

pub fn thumbnail(item: &gtk::ListItem, icon: &gtk::Image) {
    let Some(row) = item.item().and_downcast::<Row>() else {
        return;
    };
    let weak = item.downgrade();
    preview(&row, icon, move |row| {
        weak.upgrade()
            .and_then(|i| i.item())
            .and_downcast::<Row>()
            .as_ref()
            == Some(row)
    });
}

pub fn preview(row: &Row, icon: &gtk::Image, current: impl Fn(&Row) -> bool + 'static) {
    if !icon.is_mapped() || !row.borrow::<FileEntry>().thumbnail_candidate {
        return;
    }
    if let Some(texture) = cached(row) {
        if let Some(texture) = texture {
            icon.set_paintable(Some(&texture));
        }
        return;
    }
    PENDING.with_borrow_mut(|q| {
        q.retain(|job| job.icon.upgrade().is_some_and(|other| other != *icon));
        q.push_back(Request {
            icon: icon.downgrade(),
            row: row.downgrade(),
            valid: Box::new(current),
        });
    });
    if RUNNING.replace(true) {
        return;
    }
    glib::spawn_future_local(async {
        while let Some(job) = PENDING.with_borrow_mut(VecDeque::pop_front) {
            let Some((icon, row)) = job.current() else {
                continue;
            };
            if let Some(hit) = cached(&row) {
                if let Some(hit) = hit {
                    icon.set_paintable(Some(&hit));
                }
                continue;
            }
            let file = row.borrow::<FileEntry>().file.clone();
            // Prefer a validated desktop thumbnail, including videos when a system
            // thumbnailer produced one. Never start a player or codec subprocess.
            let fallback = Photo::from_file(&file);
            let sys_thumbnail = file
                .query_info_future(
                    "thumbnail::path,thumbnail::is-valid",
                    gio::FileQueryInfoFlags::NONE,
                    glib::Priority::LOW,
                )
                .await
                .ok()
                .and_then(|i| {
                    i.boolean("thumbnail::is-valid")
                        .then(|| i.attribute_byte_string("thumbnail::path"))
                        .flatten()
                })
                .map(|path| Photo {
                    path: PathBuf::from(path.as_str()),
                    format: ImageFormat::Png,
                });
            if job.current().is_none() {
                continue;
            }
            let pixels = if sys_thumbnail.is_some() || fallback.is_some() {
                gio::spawn_blocking(move || {
                    let pixels = sys_thumbnail
                        .as_ref()
                        .and_then(|p| decode(p).ok())
                        .or_else(|| fallback.as_ref().and_then(|p| decode(p).ok()))?;
                    Some(
                        image::DynamicImage::ImageRgba8(pixels)
                            .thumbnail(PREVIEW_SIZE, PREVIEW_SIZE)
                            .into_rgba8(),
                    )
                })
                .await
                .ok()
                .flatten()
            } else {
                None
            };
            let texture = pixels.map(|pixels| {
                let (w, h) = pixels.dimensions();
                gdk::MemoryTexture::new(
                    w as i32,
                    h as i32,
                    gdk::MemoryFormat::R8g8b8a8,
                    &glib::Bytes::from_owned(pixels.into_raw()),
                    w as usize * 4,
                )
            });
            if let (Some((icon, _)), Some(texture)) = (job.current(), texture.as_ref()) {
                icon.set_paintable(Some(texture));
            }
            CACHE.with_borrow_mut(|cache| {
                cache.retain(|(row, _)| row.upgrade().is_some());
                if cache.len() >= CACHE_LIMIT {
                    cache.pop_front();
                }
                cache.push_back((row.downgrade(), texture));
            });
        }
        RUNNING.set(false);
    });
}
