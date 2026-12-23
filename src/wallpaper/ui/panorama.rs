//! Allocate one virtual desktop canvas and expose a non-interactive window onto it.
use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use std::cell::{Cell, RefCell};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Region {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub pixel_w: u32,
    pub pixel_h: u32,
}
pub(super) fn region(list: &[gdk::Monitor], m: &gdk::Monitor) -> Option<Region> {
    let rects = list
        .iter()
        .map(|m| {
            let g = m.geometry();
            (g.x(), g.y(), g.width(), g.height(), m.scale())
        })
        .collect::<Vec<_>>();
    let g = m.geometry();
    bounds(&rects, (g.x(), g.y()))
}
fn bounds(rects: &[(i32, i32, i32, i32, f64)], current: (i32, i32)) -> Option<Region> {
    let x = rects.iter().map(|r| r.0).min()?;
    let y = rects.iter().map(|r| r.1).min()?;
    let right = rects
        .iter()
        .map(|r| r.0.checked_add(r.2))
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .max()?;
    let bottom = rects
        .iter()
        .map(|r| r.1.checked_add(r.3))
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .max()?;
    let w = right.checked_sub(x)?;
    let h = bottom.checked_sub(y)?;
    if !(1..=32768).contains(&w) || !(1..=32768).contains(&h) {
        return None;
    }
    let s = rects.iter().map(|r| r.4).fold(1., f64::max);
    Some(Region {
        x: current.0.checked_sub(x)?,
        y: current.1.checked_sub(y)?,
        w,
        h,
        pixel_w: (f64::from(w) * s).ceil() as u32,
        pixel_h: (f64::from(h) * s).ceil() as u32,
    })
}
mod imp {
    use super::*;
    #[derive(Default)]
    pub struct Canvas {
        pub(super) child: RefCell<Option<gtk::Picture>>,
        pub(super) region: Cell<Option<Region>>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "MosaicWallpaperSpanViewport";
        type Type = super::Canvas;
        type ParentType = gtk::Widget;
    }
    impl ObjectImpl for Canvas {
        fn dispose(&self) {
            if let Some(c) = self.child.borrow_mut().take() {
                c.unparent();
            }
        }
    }
    impl WidgetImpl for Canvas {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if let Some(c) = self.child.borrow().as_ref() {
                c.measure(orientation, for_size);
            }
            (0, 0, -1, -1)
        }
        fn size_allocate(&self, _: i32, _: i32, _: i32) {
            if let (Some(c), Some(r)) = (self.child.borrow().as_ref(), self.region.get()) {
                c.allocate(
                    r.w,
                    r.h,
                    -1,
                    Some(
                        gsk::Transform::new()
                            .translate(&graphene::Point::new(-r.x as f32, -r.y as f32)),
                    ),
                );
            }
        }
        fn snapshot(&self, s: &gtk::Snapshot) {
            if let Some(c) = self.child.borrow().as_ref() {
                self.obj().snapshot_child(c, s);
            }
        }
    }
}
glib::wrapper! {pub struct Canvas(ObjectSubclass<imp::Canvas>) @extends gtk::Widget,@implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget;}
impl Canvas {
    pub(super) fn new(p: &gtk::Picture, r: Region) -> Self {
        let obj: Self = glib::Object::new();
        obj.set_overflow(gtk::Overflow::Hidden);
        obj.set_can_target(false);
        obj.imp().region.set(Some(r));
        p.set_parent(&obj);
        obj.imp().child.replace(Some(p.clone()));
        obj
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn negative_origin_and_fractional_monitor_scale() {
        let list = [(-1280, 0, 1280, 720, 1.), (0, 0, 1280, 720, 1.5)];
        let a = bounds(&list, (-1280, 0)).unwrap();
        let b = bounds(&list, (0, 0)).unwrap();
        assert_eq!(
            (a.x, b.x, a.w, a.h, a.pixel_w, a.pixel_h),
            (0, 1280, 2560, 720, 3840, 1080)
        );
    }
}
