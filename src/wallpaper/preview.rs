use super::{
    decode_preview,
    ui::{DECODER, content_fit, dimmer, texture},
    video::{Clip, Quality, is_video},
};
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

pub(super) struct Preview {
    pub widget: gtk::AspectFrame,
    pub picture: gtk::Picture,
    pub shade: gtk::DrawingArea,
    background: gtk::DrawingArea,
    color: Rc<Cell<[u8; 3]>>,
    message: gtk::Label,
    generation: Arc<AtomicU64>,
}

impl Preview {
    pub fn new() -> Rc<Self> {
        let picture = gtk::Picture::builder()
            .can_shrink(true)
            .content_fit(content_fit(super::Fit::Cover))
            .build();
        let background = gtk::DrawingArea::new();
        let color = Rc::new(Cell::new(super::Preference::default().color));
        background.set_draw_func({
            let color = color.clone();
            move |_, context, _, _| {
                let [r, g, b] = color.get().map(|value| f64::from(value) / 255.);
                context.set_source_rgb(r, g, b);
                let _ = context.paint();
            }
        });
        let shade = dimmer(0);
        let message = gtk::Label::new(None);
        message.add_css_class("wallpaper-preview-message");
        message.set_halign(gtk::Align::Center);
        message.set_valign(gtk::Align::Center);
        message.set_visible(false);
        let overlay = gtk::Overlay::new();
        overlay.add_css_class("wallpaper-preview");
        overlay.set_overflow(gtk::Overflow::Hidden);
        overlay.set_child(Some(&background));
        overlay.add_overlay(&picture);
        overlay.add_overlay(&shade);
        overlay.add_overlay(&message);
        let widget = gtk::AspectFrame::builder()
            .ratio(16. / 9.)
            .obey_child(false)
            .height_request(114)
            .child(&overlay)
            .build();
        Rc::new(Self {
            widget,
            picture,
            shade,
            background,
            color,
            message,
            generation: Arc::default(),
        })
    }

    pub fn set_color(&self, color: [u8; 3]) {
        self.color.set(color);
        self.background.queue_draw();
    }

    pub fn set_source(self: &Rc<Self>, path: Option<&Path>) {
        let current = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.picture.set_paintable(gdk::Paintable::NONE);
        self.message.set_visible(path.is_some());
        let Some(path) = path.map(PathBuf::from) else {
            return;
        };
        self.message.set_text("Загрузка превью…");
        let weak = Rc::downgrade(self);
        let generation = self.generation.clone();
        glib::spawn_future_local(async move {
            let frame = gio::spawn_blocking(move || {
                let _decoder = DECODER.lock().unwrap_or_else(|error| error.into_inner());
                if generation.load(Ordering::Relaxed) != current {
                    return None;
                }
                Some(if is_video(&path) {
                    Clip::prepare(path, 1, false, Quality::Preview).map(|(_, frame)| frame)
                } else {
                    decode_preview(&path)
                })
            })
            .await;
            let Some(preview) = weak.upgrade() else {
                return;
            };
            if preview.generation.load(Ordering::Relaxed) != current {
                return;
            }
            if let Ok(Some(Ok(frame))) = frame {
                preview.picture.set_paintable(Some(&texture(frame)));
                preview.message.set_visible(false);
            } else {
                preview.message.set_text("Превью недоступно");
            }
        });
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
    }
}
