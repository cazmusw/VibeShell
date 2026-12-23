use super::*;
use gtk::gdk;
use std::collections::{HashMap, VecDeque};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
type Cache = Rc<RefCell<VecDeque<(PathBuf, gdk::MemoryTexture)>>>;
pub(super) fn factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let cache: Cache = Default::default();
    let active: Rc<RefCell<HashMap<usize, Arc<AtomicBool>>>> = Default::default();
    let cancel = active.clone();
    factory.connect_unbind(move |_, obj| {
        if let Some(token) = cancel.borrow_mut().remove(&(obj.as_ptr() as usize)) {
            token.store(false, Ordering::Relaxed);
        }
    });
    factory.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        pad(&col, 6);
        col.add_css_class("mosaic-card");
        let pic = gtk::Picture::builder()
            .height_request(70)
            .can_shrink(true)
            .content_fit(gtk::ContentFit::Cover)
            .build();
        let title = gtk::Label::builder()
            .xalign(0.)
            .max_width_chars(23)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let sub = gtk::Label::builder()
            .xalign(0.)
            .max_width_chars(23)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        sub.add_css_class("mosaic-muted");
        col.append(&pic);
        col.append(&title);
        col.append(&sub);
        let menu = gtk::GestureClick::new();
        menu.set_button(3);
        let cell = item.downgrade();
        let row = col.downgrade();
        menu.connect_pressed(move |_, _, x, y| {
            if let (Some(cell), Some(row)) = (cell.upgrade(), row.upgrade())
                && let Some(grid) = row
                    .ancestor(gtk::GridView::static_type())
                    .and_downcast::<gtk::GridView>()
                && let Some(model) = grid.model()
            {
                if !model.is_selected(cell.position()) {
                    model.select_item(cell.position(), true);
                }
                super::catalog_actions::context(&row.upcast(), x, y);
            }
        });
        col.add_controller(menu);
        item.set_child(Some(&col));
    });
    factory.connect_bind(move |_, obj| {
        let Some(item) = obj.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(data) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };
        let cell = data.borrow::<Entry>();
        let Some(col) = item.child() else { return };
        let Some(pic) = col.first_child().and_downcast::<gtk::Picture>() else {
            return;
        };
        let Some(title) = pic.next_sibling().and_downcast::<gtk::Label>() else {
            return;
        };
        let Some(sub) = title.next_sibling().and_downcast::<gtk::Label>() else {
            return;
        };
        title.set_text(&cell.title);
        pic.set_alternative_text(Some(&cell.title));
        title.set_tooltip_text(Some(&cell.title));
        sub.set_text(super::catalog::kind(cell.kind.as_str()));
        pic.set_paintable(gdk::Paintable::NONE);
        let video = cell.preview.is_none() && cell.kind == "video";
        let Some(path) = cell.preview.clone().or_else(|| {
            video
                .then(|| cell.project.as_ref().ok().map(|p| p.source.clone()))
                .flatten()
        }) else {
            return;
        };
        drop(cell);
        if let Some((_, img)) = cache.borrow().iter().find(|(p, _)| p == &path) {
            pic.set_paintable(Some(img));
            return;
        }
        let token = Arc::new(AtomicBool::new(true));
        active
            .borrow_mut()
            .insert(obj.as_ptr() as usize, token.clone());
        let cache = cache.clone();
        let picture = pic.downgrade();
        let item = item.downgrade();
        let original = data.downgrade();
        glib::spawn_future_local(async move {
            let worker = path.clone();
            let result = gio::spawn_blocking(move || {
                let _guard = super::super::ui::DECODER
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if !token.load(Ordering::Relaxed) {
                    return Err(io::Error::other("Recycled thumbnail"));
                }
                if video {
                    use super::super::video::{Clip, Quality};
                    Clip::prepare(worker, 1, false, Quality::Preview).map(|(_, frame)| frame)
                } else {
                    super::super::decode_preview(&worker)
                }
            })
            .await;
            let (Ok(Ok(frame)), Some(pic), Some(item), Some(original)) = (
                result,
                picture.upgrade(),
                item.upgrade(),
                original.upgrade(),
            ) else {
                return;
            };
            if item.item().and_downcast::<glib::BoxedAnyObject>().as_ref() != Some(&original) {
                return;
            }
            let img = super::super::ui::texture(frame);
            let mut cache = cache.borrow_mut();
            if cache.len() >= 12 {
                cache.pop_front();
            }
            cache.push_back((path, img.clone()));
            pic.set_paintable(Some(&img));
        });
    });
    factory
}
