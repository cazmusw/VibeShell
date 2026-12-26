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
        // A live bottom contour already provides the entire plate mask. A
        // union with its old static rounded rectangle would intercept some
        // transparent pixels when the lower edge deforms asymmetrically.
        if !self.body.add_lens_input(
            &self.window,
            &region,
            self.config.borrow().corner_radius as f32,
        ) {
            let x = body.x().floor() as i32;
            let y = body.y().floor() as i32;
            let w = body.width().ceil() as i32;
            let h = body.height().ceil() as i32;
            let radius = (self.config.borrow().corner_radius as i32)
                .min(w / 2)
                .min(h / 2)
                .max(0);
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
        }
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
        if let Some((r, _)) = self.preview_bridge() {
            let _ = region.union_rectangle(&r);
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
    pub(super) fn hit(&self, x: f64, y: f64) -> Option<(String, gtk::Button)> {
        let p = gtk::graphene::Point::new(x as f32, y as f32);
        if self
            .scrollbar_bounds(&self.root)
            .is_some_and(|r| r.contains_point(&p))
        {
            return None;
        }
        let buttons = self.buttons.borrow();
        buttons
            .iter()
            .rev()
            .find(|b| {
                b.icon
                    .painted_bounds(&self.root)
                    .is_some_and(|r| r.contains_point(&p))
            })
            .or_else(|| {
                buttons.iter().rev().find(|b| {
                    b.button
                        .compute_bounds(&self.root)
                        .is_some_and(|r| r.contains_point(&p))
                })
            })
            .map(|b| (b.id.clone(), b.button.clone()))
    }
    /// Keep a visible preview while the pointer comes to rest in the real
    /// gap between adjacent app icons. This is hover continuity, never a click
    /// target; hit() remains the only geometry used by button gestures.
    fn preview_in_gap(&self, x: f64, y: f64) -> Option<(String, gtk::Button)> {
        let binding = self.preview.borrow();
        let (popup, current, _) = binding.as_ref()?;
        popup.upgrade().filter(|p| p.is_mapped())?;
        let point = gtk::graphene::Point::new(x as f32, y as f32);
        if self
            .scrollbar_bounds(&self.root)
            .is_some_and(|r| r.contains_point(&point))
        {
            return None;
        }
        let vertical = self.config.borrow().edge.vertical();
        let (axis, cross) = if vertical { (y, x) } else { (x, y) };
        let (start, end) = self.viewport_axis()?;
        if axis < start || axis >= end {
            return None;
        }
        let buttons = self.buttons.borrow();
        let mut before: Option<(usize, f64)> = None;
        let mut after: Option<(usize, f64)> = None;
        for (index, button) in buttons.iter().enumerate() {
            for rect in [
                button.icon.painted_bounds(&self.root),
                button.button.compute_bounds(&self.root),
            ]
            .into_iter()
            .flatten()
            {
                let (lead, trail, top, bottom) = if vertical {
                    (
                        rect.y(),
                        rect.y() + rect.height(),
                        rect.x(),
                        rect.x() + rect.width(),
                    )
                } else {
                    (
                        rect.x(),
                        rect.x() + rect.width(),
                        rect.y(),
                        rect.y() + rect.height(),
                    )
                };
                let (lead, trail) = (f64::from(lead).max(start), f64::from(trail).min(end));
                if trail <= lead || cross < f64::from(top) || cross >= f64::from(bottom) {
                    continue;
                }
                if trail <= axis && before.is_none_or(|(_, right)| trail > right) {
                    before = Some((index, trail));
                }
                if lead > axis && after.is_none_or(|(_, left)| lead < left) {
                    after = Some((index, lead));
                }
            }
        }
        let ((left, trail), (right, lead)) = (before?, after?);
        if left + 1 != right || lead - trail > self.slot_pitch() / 2. {
            return None;
        }
        [left, right].into_iter().find_map(|index| {
            let b = &buttons[index];
            (b.id == *current).then(|| (b.id.clone(), b.button.clone()))
        })
    }

    pub(super) fn refresh_hit(&self) {
        if self.anchor.borrow().is_some()
            || self.pointer_xy.get().is_none() && self.edge_watch_active()
        {
            return;
        }
        let hit = self.pointer_xy.get().and_then(|(x, y)| {
            self.hit(x, y)
                .or_else(|| {
                    let (r, id) = self.preview_bridge()?;
                    if x < f64::from(r.x())
                        || y < f64::from(r.y())
                        || x >= f64::from(r.x() + r.width())
                        || y >= f64::from(r.y() + r.height())
                    {
                        return None;
                    }
                    self.buttons
                        .borrow()
                        .iter()
                        .find(|b| b.id == id)
                        .map(|b| (id, b.button.clone()))
                })
                .or_else(|| self.preview_in_gap(x, y))
                .or_else(|| self.edge_padding_hover(x, y))
        });
        let id = hit.as_ref().map(|(id, _)| id.clone());
        if *self.hover_id.borrow() == id {
            return;
        }
        *self.hover_id.borrow_mut() = id;
        match hit {
            Some((id, b)) => self.emit(Action::Hover(id, b)),
            None => self.emit(Action::HoverLeave),
        }
    }

    pub(super) fn outside_click(&self, gesture: &gtk::GestureClick, x: f64, y: f64) {
        let Some((pressed, old_button)) = self.press.take() else {
            return;
        };
        let hit = self.hit(x, y);
        let Some((id, b)) = hit.filter(|(id, _)| *id == pressed) else {
            // A replacement beneath a held pointer must never inherit the click.
            gesture.set_state(gtk::EventSequenceState::Claimed);
            return;
        };
        let point = gtk::graphene::Point::new(x as f32, y as f32);
        let native = self
            .root
            .pick(x, y, gtk::PickFlags::DEFAULT)
            .is_some_and(|w| w == b || w.is_ancestor(&b));
        if b == old_button
            && native
            && b.compute_bounds(&self.root)
                .is_some_and(|r| r.contains_point(&point))
        {
            return;
        }
        let action = match gesture.current_button() {
            1 => Action::Activate(id),
            3 => Action::Menu(id, b),
            _ => return,
        };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        self.emit(action);
    }
    pub(super) fn scrollbar_bounds(
        &self,
        target: &impl IsA<gtk::Widget>,
    ) -> Option<gtk::graphene::Rect> {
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
