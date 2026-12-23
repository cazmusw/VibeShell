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
        scroller: &gtk::ScrolledWindow,
        selection: &gtk::MultiSelection,
    ) {
        let shade = gtk::DrawingArea::new();
        shade.set_can_target(false);
        shade.add_css_class("mosaic-marquee");
        shade.set_visible(false);
        body.add_overlay(&shade);
        let marquee = self.clone();
        shade.set_draw_func(move |area, cr, _, _| {
            if let Some(bounds) = marquee.bounds.get() {
                cr.rectangle(
                    bounds.x().into(),
                    bounds.y().into(),
                    bounds.width().into(),
                    bounds.height().into(),
                );
                let c = area.color();
                let (r, g, b) = (
                    f64::from(c.red()),
                    f64::from(c.green()),
                    f64::from(c.blue()),
                );
                cr.set_source_rgba(r, g, b, 0.22);
                let _ = cr.fill_preserve();
                cr.set_source_rgba(r, g, b, 0.9);
                let _ = cr.stroke();
            }
        });
        let gesture = gtk::GestureDrag::new();
        gesture.set_button(gdk::BUTTON_PRIMARY);
        gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
        let baseline = Rc::new(RefCell::new(None));
        let snapshot = baseline.clone();
        let model = selection.clone();
        let marquee = self.clone();
        let overlay = body.downgrade();
        let viewport = scroller.downgrade();
        gesture.connect_drag_begin(move |gesture, x, y| {
            snapshot.replace(None);
            let (Some(overlay), Some(viewport)) = (overlay.upgrade(), viewport.upgrade()) else {
                return;
            };
            // Let the view handle an actual icon, and let the scrollbar
            // receive its own click. The remaining area is the background.
            let point = graphene::Point::new(x as f32, y as f32);
            let mut picked = overlay.pick(x, y, gtk::PickFlags::DEFAULT);
            let mut scrollbar = false;
            while let Some(widget) = picked {
                scrollbar |= widget.is::<gtk::Scrollbar>();
                picked = widget.parent();
            }
            if scrollbar
                || marquee
                    .visible_cells(&overlay, &viewport)
                    .any(|(_, rect)| rect.contains_point(&point))
            {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            snapshot.replace(Some((model.selection(), gesture.current_event_state())));
            gesture.set_state(gtk::EventSequenceState::Claimed);
        });
        let marquee = self.clone();
        let overlay = body.downgrade();
        let viewport = scroller.downgrade();
        let drawing = shade.downgrade();
        let model = selection.clone();
        let snapshot = baseline.clone();
        gesture.connect_drag_update(move |gesture, dx, dy| {
            let (Some((x, y)), Some(overlay), Some(viewport), Some(drawing)) = (
                gesture.start_point(),
                overlay.upgrade(),
                viewport.upgrade(),
                drawing.upgrade(),
            ) else {
                return;
            };
            let snapshot = snapshot.borrow();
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
            let rect = rectangle(x, y, dx, dy);
            marquee.bounds.set(Some(rect));
            drawing.set_visible(true);
            drawing.queue_draw();

            let selected = gtk::Bitset::new_empty();
            for (position, cell) in marquee.visible_cells(&overlay, &viewport) {
                if cell.intersection(&rect).is_some() {
                    selected.add(position);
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
        let snapshot = baseline.clone();
        gesture.connect_drag_end(move |_, _, _| {
            let previous = snapshot.take();
            if marquee.bounds.take().is_none()
                && previous.is_some_and(|(_, modifiers)| {
                    !modifiers
                        .intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK)
                })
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
            baseline.replace(None);
            marquee.bounds.set(None);
            if let Some(drawing) = drawing.upgrade() {
                drawing.set_visible(false);
            }
        });
        body.add_controller(gesture);
    }

    fn visible_cells(
        &self,
        overlay: &gtk::Overlay,
        scroller: &gtk::ScrolledWindow,
    ) -> impl Iterator<Item = (u32, graphene::Rect)> {
        let viewport = scroller.compute_bounds(overlay);
        self.items
            .borrow()
            .iter()
            .filter_map(glib::WeakRef::upgrade)
            .filter_map(|item| {
                let row = item.child().filter(|row| row.is_mapped())?;
                let bounds = row.compute_bounds(overlay)?.intersection(&viewport?)?;
                item.is_selectable().then_some((item.position(), bounds))
            })
            .collect::<Vec<_>>()
            .into_iter()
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
