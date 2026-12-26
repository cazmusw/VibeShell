use super::*;

/// A position in output coordinates, not in the list (or in the initially
/// unallocated replacement widgets). Closest old neighbours follow the anchor.
pub(super) struct Anchor {
    ids: Vec<String>,
    center: f64,
    attempts: u8,
}

impl Inner {
    pub(super) fn set_keyboard_focus(&self, on: bool) {
        self.window.set_keyboard_mode(if on {
            KeyboardMode::Exclusive
        } else {
            KeyboardMode::None
        });
        // A GtkViewport otherwise animates to a replacement focus widget for
        // ~200ms even on a layer which accepts no keyboard input. That second
        // movement overrides the restored pointer anchor after the next frame.
        self.viewport.set_scroll_to_focus(on);
    }

    fn slot_axis(&self, b: &Button) -> Option<(f64, f64)> {
        if b.slot.width() == 0 || b.slot.height() == 0 {
            return None;
        }
        let r = b.slot.compute_bounds(&self.root)?;
        if self.config.borrow().edge.vertical() {
            Some((r.y().into(), r.height().into()))
        } else {
            Some((r.x().into(), r.width().into()))
        }
    }

    fn output_origin(&self) -> f64 {
        // The dock is centered on its output along its scrolling axis.
        let (w, h) = self.monitor_size.get();
        let delta = if self.config.borrow().edge.vertical() {
            h - self.root.height()
        } else {
            w - self.root.width()
        };
        f64::from(delta) / 2.
    }

    pub(super) fn save_anchor(&self) {
        if self.anchor.borrow().is_some() || !self.root.is_mapped() {
            return;
        }
        let buttons = self.buttons.borrow();
        let hovered = self
            .pointer_xy
            .get()
            .and_then(|(x, y)| self.hit(x, y))
            .and_then(|(id, _)| buttons.iter().position(|b| b.id == id));
        let axis = self.along_axis(self.root.width().into(), self.root.height().into());
        let Some(index) = hovered.or_else(|| {
            buttons
                .iter()
                .enumerate()
                .filter_map(|(i, b)| {
                    let (x, w) = self.slot_axis(b)?;
                    (x >= 0. && x + w <= axis).then_some((i, x))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|p| p.0)
        }) else {
            return;
        };
        let Some((x, w)) = self.slot_axis(&buttons[index]) else {
            return;
        };
        let mut order: Vec<_> = (0..buttons.len()).collect();
        // Prefer the successor for equidistant surviving neighbours.
        order.sort_by_key(|i| (i.abs_diff(index), *i < index));
        *self.anchor.borrow_mut() = Some(Anchor {
            ids: order.into_iter().map(|i| buttons[i].id.clone()).collect(),
            center: self.output_origin() + x + w / 2.,
            attempts: 0,
        });
    }

    pub(super) fn restore_anchor(&self) {
        let Some(mut hold) = self.anchor.take() else {
            return;
        };
        let buttons = self.buttons.borrow();
        let Some(target) = hold
            .ids
            .iter()
            .find_map(|id| buttons.iter().find(|b| &b.id == id))
        else {
            return;
        };
        let current = self
            .slot_axis(target)
            .map(|(x, w)| self.output_origin() + x + w / 2.);
        let adjustment = if self.config.borrow().edge.vertical() {
            self.scroll.vadjustment()
        } else {
            self.scroll.hadjustment()
        };
        if let Some(current) = current {
            let lower = adjustment.lower();
            let upper = (adjustment.upper() - adjustment.page_size()).max(lower);
            let value = (adjustment.value() + current - hold.center).clamp(lower, upper);
            if (value - adjustment.value()).abs() <= 0.51 {
                return;
            }
            adjustment.set_value(value);
        }
        // GTK allocates the new child and applies the adjustment between
        // frame callbacks. Several rapid toplevel events share the saved ID.
        hold.attempts += 1;
        if hold.attempts < 5 {
            self.settle.set(2);
            *self.anchor.borrow_mut() = Some(hold);
        }
    }
}
