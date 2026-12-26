use super::*;

const TRANSITION_US: i64 = 80_000;

// Interrupted transitions always begin at the currently presented center.
fn ease(from: f64, to: f64, elapsed: i64) -> f64 {
    let t = (elapsed as f64 / TRANSITION_US as f64).clamp(0., 1.);
    from + (to - from) * (1. - (1. - t) * (1. - t))
}

fn at_center(mut rect: gdk::Rectangle, center: f64, vertical: bool) -> gdk::Rectangle {
    if vertical {
        rect.set_y((center - f64::from(rect.height()) / 2.).round() as i32);
    } else {
        rect.set_x((center - f64::from(rect.width()) / 2.).round() as i32);
    }
    rect
}
fn center(rect: &gdk::Rectangle, vertical: bool) -> f64 {
    if vertical {
        f64::from(rect.y()) + f64::from(rect.height()) / 2.
    } else {
        f64::from(rect.x()) + f64::from(rect.width()) / 2.
    }
}

impl View {
    pub(super) fn card_center(dock: &DockView, popup: &gtk::Popover) -> Option<f64> {
        let surface = popup.surface()?;
        if !surface.is_mapped() || surface.width() <= 1 || surface.height() <= 1 {
            return None;
        }
        let native = surface.downcast_ref::<gdk::Popup>()?;
        let parent = dock
            .dock
            .preview_parent()
            .compute_bounds(dock.dock.window())?;
        let vertical = dock.dock.edge().vertical();
        Some(if vertical {
            f64::from(native.position_y()) + f64::from(surface.height()) / 2.
                - f64::from(parent.y())
        } else {
            f64::from(native.position_x()) + f64::from(surface.width()) / 2. - f64::from(parent.x())
        })
    }

    pub(super) fn move_cards(
        self: &Rc<Self>,
        dock: &Rc<DockView>,
        popup: &gtk::Popover,
        destination: gdk::Rectangle,
        from: Option<f64>,
        first: bool,
    ) {
        let vertical = dock.dock.edge().vertical();
        let target = center(&destination, vertical);
        let start = from.unwrap_or(target);
        let immediate = first || self.reduced_motion() || (start - target).abs() <= 0.5;
        let last = if immediate {
            destination
        } else {
            at_center(destination, start, vertical)
        };
        popup.set_pointing_to(Some(&last));
        if first {
            popup.popup();
        } else {
            popup.present();
        }
        dock.dock.preview_moved();
        if immediate {
            return;
        }
        let last = Cell::new(last);
        let generation = {
            let cards = dock.cards.borrow();
            let Some(open) = cards.as_ref() else { return };
            open.generation.clone()
        };
        let weak_view = Rc::downgrade(self);
        let weak_dock = Rc::downgrade(dock);
        let weak_popup = popup.downgrade();
        let started = glib::monotonic_time();
        let callback = dock
            .dock
            .preview_parent()
            .add_tick_callback(move |_, clock| {
                let (Some(view), Some(dock), Some(popup)) = (
                    weak_view.upgrade(),
                    weak_dock.upgrade(),
                    weak_popup.upgrade(),
                ) else {
                    return glib::ControlFlow::Break;
                };
                let elapsed = clock.frame_time() - started;
                let done = elapsed >= TRANSITION_US || view.reduced_motion();
                let next = if done {
                    destination
                } else {
                    at_center(destination, ease(start, target, elapsed), vertical)
                };
                {
                    let cards = dock.cards.borrow();
                    let Some(open) = cards
                        .as_ref()
                        .filter(|open| Rc::ptr_eq(&open.generation, &generation))
                    else {
                        return glib::ControlFlow::Break;
                    };
                    if done {
                        open.motion_tick.take();
                    }
                }
                if next != last.replace(next) {
                    popup.set_pointing_to(Some(&next));
                    popup.present();
                    dock.dock.preview_moved();
                }
                if done {
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        if let Some(open) = dock.cards.borrow().as_ref() {
            open.motion_tick.set(Some(callback));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn easing_has_no_overshoot_and_retarget_starts_at_current_position() {
        let start = 10.;
        let target = 74.;
        let midpoint = ease(start, target, 40_000);
        assert!(start < midpoint && midpoint < target);
        assert_eq!(ease(midpoint, 4., 0), midpoint);
        assert!(ease(midpoint, 4., 40_000) < midpoint);
        assert_eq!(ease(midpoint, 4., 80_000), 4.);
        assert_eq!(ease(midpoint, 4., 200_000), 4.);
    }
    #[test]
    fn anchor_keeps_cross_axis_and_size() {
        let r = gdk::Rectangle::new(10, 20, 52, 60);
        let moved = at_center(r, 48., false);
        assert_eq!(center(&moved, false), 48.);
        assert_eq!((moved.y(), moved.width(), moved.height()), (20, 52, 60));
        let moved = at_center(r, 120., true);
        assert_eq!(center(&moved, true), 120.);
        assert_eq!((moved.x(), moved.width(), moved.height()), (10, 52, 60));
    }
}
