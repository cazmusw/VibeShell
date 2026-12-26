use super::*;

impl Dock {
    pub(crate) fn preview_parent(&self) -> &gtk::Overlay {
        &self.0.root
    }

    pub(crate) fn preview_anchor(&self, button: &gtk::Button) -> Option<gdk::Rectangle> {
        let bounds = button.parent()?.compute_bounds(&self.0.root)?;
        Some(gdk::Rectangle::new(
            bounds.x().round() as i32,
            bounds.y().round() as i32,
            bounds.width().round().max(1.) as i32,
            bounds.height().round().max(1.) as i32,
        ))
    }

    pub(crate) fn preview_moved(&self) {
        self.0.kick();
    }

    pub(crate) fn connect_preview_bridge(&self, popup: &gtk::Popover, id: &str, clearance: i32) {
        let already_bound = self
            .0
            .preview
            .borrow()
            .as_ref()
            .is_some_and(|(bound, _, _)| bound.upgrade().as_ref() == Some(popup));
        *self.0.preview.borrow_mut() = Some((popup.downgrade(), id.to_owned(), clearance));
        self.0.kick();
        if already_bound {
            return;
        }
        for mapped in [true, false] {
            let weak = Rc::downgrade(&self.0);
            let changed = move |_: &gtk::Popover| {
                if let Some(i) = weak.upgrade() {
                    i.kick();
                }
            };
            if mapped {
                popup.connect_map(changed);
            } else {
                popup.connect_unmap(changed);
            }
        }
    }
}

impl Inner {
    /// Real card controls live on their popup. The empty strip between the
    /// panel and the slot lives on the dock; painted icons take priority there.
    pub(super) fn preview_bridge(&self) -> Option<(gtk::cairo::RectangleInt, String)> {
        let binding = self.preview.borrow();
        let (weak, id, gap) = binding.as_ref()?;
        let p = weak.upgrade().filter(|p| p.is_mapped())?;
        let surface = p.surface()?;
        let popup = surface.downcast_ref::<gdk::Popup>()?;
        let (x, y, w, h) = (
            popup.position_x(),
            popup.position_y(),
            surface.width(),
            surface.height(),
        );
        let (x, y, w, h) = match self.config.borrow().edge {
            DockEdge::Bottom => (x, y + h, w, *gap),
            DockEdge::Left => (x - gap, y, *gap, h),
            DockEdge::Right => (x + w, y, *gap, h),
        };
        (w > 0 && h > 0).then(|| (gtk::cairo::RectangleInt::new(x, y, w, h), id.clone()))
    }
}
