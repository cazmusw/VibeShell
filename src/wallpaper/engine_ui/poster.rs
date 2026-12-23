use super::super::engine::workshop;
use super::super::{
    decode_preview,
    ui::{DECODER, texture},
};
use super::*;
use std::io::Write;
pub(super) struct Poster {
    pub root: gtk::Box,
    button: gtk::Button,
    picture: gtk::Picture,
    url: Rc<RefCell<Option<String>>>,
    generation: Rc<Cell<u64>>,
    status: gtk::Label,
}
impl Poster {
    pub fn new() -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let button = action(t("Загрузить эскиз из Steam", "Load Steam preview"));
        button.set_halign(gtk::Align::Start);
        let picture = gtk::Picture::builder()
            .can_shrink(true)
            .content_fit(gtk::ContentFit::Contain)
            .height_request(140)
            .build();
        picture.set_alternative_text(Some(t("Эскиз проекта Steam", "Steam project preview")));
        picture.set_visible(false);
        let status = note("");
        root.append(&button);
        root.append(&picture);
        root.append(&status);
        root.set_visible(false);
        let poster = Rc::new(Self {
            root,
            button,
            picture,
            url: Default::default(),
            generation: Default::default(),
            status,
        });
        let weak = Rc::downgrade(&poster);
        poster.button.connect_clicked(move |_| {
            let Some(p) = weak.upgrade() else { return };
            let Some(url) = p.url.borrow().clone() else {
                return;
            };
            let serial = p.generation.get();
            p.button.set_sensitive(false);
            p.status.set_text(t("Загрузка эскиза…", "Loading preview…"));
            let weak = Rc::downgrade(&p);
            glib::spawn_future_local(async move {
                let result = gio::spawn_blocking(move || {
                    let bytes = workshop::poster_bytes(&url)?;
                    let mut file = tempfile::NamedTempFile::new()?;
                    file.write_all(&bytes)?;
                    let _limit = DECODER.lock().unwrap_or_else(|e| e.into_inner());
                    decode_preview(file.path())
                })
                .await;
                let Some(p) = weak.upgrade() else { return };
                if p.generation.get() != serial {
                    return;
                }
                p.button.set_sensitive(true);
                match result {
                    Ok(Ok(frame)) => {
                        p.picture.set_paintable(Some(&texture(frame)));
                        p.picture.set_visible(true);
                        p.status.set_text("");
                    }
                    _ => p
                        .status
                        .set_text(t("Эскиз не удалось показать", "Preview unavailable")),
                }
            });
        });
        poster
    }
    pub fn set(&self, url: Option<String>) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.picture.set_paintable(gtk::gdk::Paintable::NONE);
        self.picture.set_visible(false);
        self.button.set_sensitive(true);
        self.status.set_text("");
        self.root.set_visible(url.is_some());
        self.url.replace(url);
    }
}
