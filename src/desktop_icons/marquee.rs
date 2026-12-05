use gtk::{gdk, glib, graphene, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Default)]
pub(super) struct Marquee {
    items: RefCell<Vec<glib::WeakRef<gtk::ListItem>>>,
    bounds: Cell<Option<graphene::Rect>>,
}

impl Marquee {
    pub(super) fn new() -> Rc<Self> {
        Rc::default()
    }

    pub(super) fn track(&self, item: &gtk::ListItem) {
        let mut items = self.items.borrow_mut();
        items.retain(|item| item.upgrade().is_some());
        items.push(item.downgrade());
    }

    pub(super) fn bind(
        self: &Rc<Self>,
        body: &gtk::Overlay,
        canvas: &gtk::DrawingArea,
        scroller: &gtk::ScrolledWindow,
        selection: &gtk::MultiSelection,
    ) {
        let shade = gtk::DrawingArea::new();
        shade.set_can_target(false);
        shade.set_visible(false);
        body.add_overlay(&shade);
        let marquee = self.clone();
        shade.set_draw_func(move |_, cr, _, _| {
            if let Some(bounds) = marquee.bounds.get() {
                cr.rectangle(
                    bounds.x().into(),
                    bounds.y().into(),
                    bounds.width().into(),
                    bounds.height().into(),
                );
                cr.set_source_rgba(0.23, 0.57, 0.94, 0.22);
                let _ = cr.fill_preserve();
                cr.set_source_rgba(0.29, 0.65, 1.0, 0.9);
                let _ = cr.stroke();
            }
        });
        let gesture = gtk::GestureDrag::new();
        gesture.set_button(gdk::BUTTON_PRIMARY);
        let baseline = Rc::new(RefCell::new(None));
        let snapshot = baseline.clone();
        let model = selection.clone();
        gesture.connect_drag_begin(move |gesture, _, _| {
            snapshot.replace(Some((model.selection(), gesture.current_event_state())));
        });
        let marquee = self.clone();
        let overlay = body.downgrade();
        let viewport = scroller.downgrade();
        let drawing = shade.downgrade();
        let model = selection.clone();
        gesture.connect_drag_update(move |gesture, dx, dy| {
            let (Some((x, y)), Some(overlay), Some(viewport), Some(drawing)) = (
                gesture.start_point(),
                overlay.upgrade(),
                viewport.upgrade(),
                drawing.upgrade(),
            ) else {
                return;
            };
            let snapshot = baseline.borrow();
            let Some((previous, modifiers)) = snapshot.as_ref() else {
                return;
            };
            if marquee.bounds.get().is_none()
                && !gesture.widget().is_some_and(|canvas| {
                    canvas.drag_check_threshold(0, 0, dx.round() as i32, dy.round() as i32)
                })
            {
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let rect = rectangle(x, y, dx, dy);
            marquee.bounds.set(Some(rect));
            drawing.set_visible(true);
            drawing.queue_draw();

            let selected = gtk::Bitset::new_empty();
            if let Some(viewport) = viewport.compute_bounds(&overlay) {
                for item in marquee
                    .items
                    .borrow()
                    .iter()
                    .filter_map(glib::WeakRef::upgrade)
                {
                    if let Some(row) = item.child()
                        && item.is_selectable()
                        && row.is_mapped()
                        && let Some(bounds) = row.compute_bounds(&overlay)
                        && let Some(visible) = bounds.intersection(&viewport)
                        && visible.intersection(&rect).is_some()
                    {
                        selected.add(item.position());
                    }
                }
            }
            if modifiers.contains(gdk::ModifierType::CONTROL_MASK) {
                selected.difference(previous);
            } else if modifiers.contains(gdk::ModifierType::SHIFT_MASK) {
                selected.union(previous);
            }
            model.set_selection(&selected, &gtk::Bitset::new_range(0, model.n_items()));
        });
        let marquee = self.clone();
        let drawing = shade.downgrade();
        let model = selection.clone();
        gesture.connect_drag_end(move |gesture, _, _| {
            if marquee.bounds.take().is_none()
                && !gesture
                    .current_event_state()
                    .intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK)
            {
                model.unselect_all();
            }
            if let Some(drawing) = drawing.upgrade() {
                drawing.set_visible(false);
            }
        });
        let marquee = self.clone();
        let drawing = shade.downgrade();
        gesture.connect_cancel(move |_, _| {
            marquee.bounds.set(None);
            if let Some(drawing) = drawing.upgrade() {
                drawing.set_visible(false);
            }
        });
        canvas.add_controller(gesture);
    }
}

fn rectangle(x: f64, y: f64, dx: f64, dy: f64) -> graphene::Rect {
    graphene::Rect::new(
        (x + dx.min(0.0)) as f32,
        (y + dy.min(0.0)) as f32,
        dx.abs() as f32,
        dy.abs() as f32,
    )
}
