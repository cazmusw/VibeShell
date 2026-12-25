use super::*;

impl Inner {
    pub(super) fn input_region(&self) {
        let Some(surface) = self.window.surface() else {
            return;
        };
        let Some(body) = self.body.painted_bounds(&self.window) else {
            return;
        };
        let region = gtk::cairo::Region::create();
        let x = body.x().floor() as i32;
        let y = body.y().floor() as i32;
        let w = body.width().ceil() as i32;
        let h = body.height().ceil() as i32;
        let radius = 18_i32.min(w / 2).min(h / 2).max(0);
        if w > 0 && h > 2 * radius {
            let _ = region.union_rectangle(&gtk::cairo::RectangleInt::new(
                x,
                y + radius,
                w,
                h - 2 * radius,
            ));
        }
        for distance in 1..=radius {
            let inset = (f64::from(radius)
                - (f64::from(radius * radius - distance * distance)).sqrt())
            .ceil() as i32;
            if w > 2 * inset {
                for row in [radius - distance, h - radius - 1 + distance] {
                    let _ = region.union_rectangle(&gtk::cairo::RectangleInt::new(
                        x + inset,
                        y + row,
                        w - 2 * inset,
                        1,
                    ));
                }
            }
        }
        self.body.add_lens_input(
            &self.window,
            &region,
            self.config.borrow().corner_radius as f32,
        );
        if let Some(r) = self.scrollbar_bounds(&self.window) {
            let _ = region.union_rectangle(&gtk::cairo::RectangleInt::new(
                r.x().floor() as i32,
                r.y().floor() as i32,
                r.width().ceil() as i32,
                r.height().ceil() as i32,
            ));
        }
        for b in self.buttons.borrow().iter() {
            if let Some(r) = b.icon.painted_bounds(&self.window) {
                let left = r.x().floor().max(0.) as i32;
                let top = r.y().floor().max(0.) as i32;
                let right = (r.x() + r.width()).ceil().min(self.window.width() as f32) as i32;
                let bottom = (r.y() + r.height()).ceil().min(self.window.height() as f32) as i32;
                if right > left && bottom > top {
                    let _ = region.union_rectangle(&gtk::cairo::RectangleInt::new(
                        left,
                        top,
                        right - left,
                        bottom - top,
                    ));
                }
            }
        }
        surface.set_input_region(Some(&region));
        // A resize can settle without changing icon scale. Request a frame
        // so the input region is committed even when the icons are unchanged.
        self.root.queue_draw();
        let (width, height) = if self.config.borrow().edge.vertical() {
            (2, self.window.height())
        } else {
            (self.window.width(), 2)
        };
        if width > 0 && height > 0 {
            self.trigger.set_default_size(width, height);
        }
    }
    pub(super) fn outside_click(&self, gesture: &gtk::GestureClick, x: f64, y: f64) {
        let point = gtk::graphene::Point::new(x as f32, y as f32);
        if self
            .scrollbar_bounds(&self.root)
            .is_some_and(|r| r.contains_point(&point))
        {
            return;
        }
        let buttons = self.buttons.borrow();
        let native = buttons.iter().find(|b| {
            b.button
                .compute_bounds(&self.root)
                .is_some_and(|r| r.contains_point(&point))
        });
        let candidate = buttons.iter().find(|b| {
            b.icon
                .painted_bounds(&self.root)
                .is_some_and(|r| r.contains_point(&point))
        });
        if let Some(b) = candidate.filter(|b| native.is_none_or(|hit| hit.id != b.id)) {
            let action = match gesture.current_button() {
                1 => Action::Activate(b.id.clone()),
                3 => Action::Menu(b.id.clone(), b.button.clone()),
                _ => return,
            };
            drop(buttons);
            gesture.set_state(gtk::EventSequenceState::Claimed);
            self.emit(action);
        }
    }
    fn scrollbar_bounds(&self, target: &impl IsA<gtk::Widget>) -> Option<gtk::graphene::Rect> {
        let side = self.config.borrow().edge.vertical();
        let (bar, adjustment) = if side {
            (self.scroll.vscrollbar(), self.scroll.vadjustment())
        } else {
            (self.scroll.hscrollbar(), self.scroll.hadjustment())
        };
        if !bar.is_mapped() || adjustment.upper() <= adjustment.page_size() {
            return None;
        }
        bar.compute_bounds(target)
    }
}
