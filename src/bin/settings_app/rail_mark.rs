//! A single accent mark follows the selected category; movement never allocates a row.
use gtk::{glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
#[derive(Clone)]
pub(super) struct RailMark {
    area: gtk::DrawingArea,
    target: Rc<RefCell<Option<glib::WeakRef<gtk::Button>>>>,
    y: Rc<Cell<Option<f64>>>,
    serial: Rc<Cell<u64>>,
}
impl RailMark {
    pub fn new(list: &gtk::Box) -> (Self, gtk::Overlay) {
        let area = gtk::DrawingArea::builder()
            .can_target(false)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        area.add_css_class("settings-active-mark");
        let s = Self {
            area: area.clone(),
            target: Default::default(),
            y: Default::default(),
            serial: Default::default(),
        };
        let target = s.target.clone();
        let current = s.y.clone();
        area.set_draw_func(move |w, c, _, _| {
            let Some(b) = target.borrow().as_ref().and_then(|b| b.upgrade()) else {
                return;
            };
            let Some(box_) = b.compute_bounds(w) else {
                return;
            };
            let y = current
                .get()
                .unwrap_or(f64::from(box_.y() + box_.height() / 2.));
            let color = w.color();
            c.set_source_rgba(
                color.red().into(),
                color.green().into(),
                color.blue().into(),
                1.,
            );
            c.set_line_width(3.);
            c.set_line_cap(gtk::cairo::LineCap::Round);
            c.move_to(2.5, y - 6.);
            c.line_to(2.5, y + 6.);
            let _ = c.stroke();
        });
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(list));
        overlay.add_overlay(&area);
        overlay.set_measure_overlay(&area, false);
        (s, overlay)
    }
    pub fn select(&self, button: Option<&gtk::Button>, animate: bool) {
        let old = self.target.borrow().as_ref().and_then(|w| w.upgrade());
        if old.as_ref() == button {
            return;
        }
        let start = self.y.get().or_else(|| {
            let b = old?.compute_bounds(&self.area)?;
            Some(f64::from(b.y() + b.height() / 2.))
        });
        self.target.replace(button.map(|b| b.downgrade()));
        let serial = self.serial.get().wrapping_add(1);
        self.serial.set(serial);
        self.y.set(None);
        self.area.queue_draw();
        let (Some(b), Some(start)) = (button, start) else {
            return;
        };
        if !animate || !self.area.is_mapped() {
            return;
        }
        let b = b.downgrade();
        let start_time = Cell::new(None);
        let y = self.y.clone();
        let gen_ = self.serial.clone();
        self.area.add_tick_callback(move |w, clock| {
            if gen_.get() != serial {
                return glib::ControlFlow::Break;
            }
            let Some(box_) = b.upgrade().and_then(|b| b.compute_bounds(w)) else {
                return glib::ControlFlow::Break;
            };
            let end = f64::from(box_.y() + box_.height() / 2.);
            let now = clock.frame_time();
            let from = start_time.get().unwrap_or(now);
            start_time.set(Some(from));
            let t = ((now - from) as f64 / 150_000.).clamp(0., 1.);
            y.set((t < 1.).then_some(start + (end - start) * (1. - (1. - t).powi(3))));
            w.queue_draw();
            if t >= 1. {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }
}
