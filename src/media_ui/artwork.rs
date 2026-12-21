use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Artwork {
    pub(super) path: PathBuf,
    pub(super) owner: String,
    pub(super) title: String,
}

impl MediaPane {
    pub(super) fn set_artwork(self: &Rc<Self>, artwork: Option<Artwork>) {
        if *self.artwork.borrow() != artwork {
            *self.artwork.borrow_mut() = artwork;
            self.cover.set_icon_name(Some(COVER_ICON));
            self.load_artwork();
        }
    }

    pub(super) fn load_artwork(self: &Rc<Self>) {
        if self.artwork_busy.get() {
            return;
        }
        let Some(artwork) = self.artwork.borrow().clone() else {
            return;
        };
        self.artwork_busy.set(true);
        let path = artwork.path.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let image = gio::spawn_blocking(move || media::artwork(&path))
                .await
                .ok()
                .flatten();
            let Some(pane) = weak.upgrade() else { return };
            pane.artwork_busy.set(false);
            if pane.artwork.borrow().as_ref() != Some(&artwork) {
                pane.load_artwork();
                return;
            }
            if let Some(image) = image {
                let (width, height) = image.dimensions();
                let bytes = glib::Bytes::from_owned(image.into_raw());
                let texture = gdk::MemoryTexture::new(
                    width as i32,
                    height as i32,
                    gdk::MemoryFormat::R8g8b8a8,
                    &bytes,
                    width as usize * 4,
                );
                pane.cover.set_paintable(Some(&texture));
            }
        });
    }
}
