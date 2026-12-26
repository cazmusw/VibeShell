use super::*;

fn max_value(a: &gtk::Adjustment) -> f64 {
    (a.upper() - a.page_size()).max(a.lower())
}

/// The list's own scroll controller gets first refusal only on its native
/// surface. A popover parented to a Dock button owns a different surface.
pub(crate) fn install_axis_scroll(
    owner: &impl IsA<gtk::Widget>,
    scroll: &gtk::ScrolledWindow,
    horizontal: impl Fn() -> bool + 'static,
    pitch: impl Fn() -> f64 + 'static,
    manual: impl Fn() + 'static,
) {
    let scroll = scroll.downgrade();
    let controller = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    controller.connect_scroll(move |controller, dx, dy| {
        let surface = controller
            .widget()
            .and_then(|w| w.native())
            .and_then(|n| n.surface());
        if surface.is_none() || surface != controller.current_event().and_then(|e| e.surface()) {
            return glib::Propagation::Proceed;
        }
        let Some(scroll) = scroll.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let horizontal = horizontal();
        let a = if horizontal {
            scroll.hadjustment()
        } else {
            scroll.vadjustment()
        };
        if max_value(&a) - a.lower() < 0.5 {
            return glib::Propagation::Proceed;
        }
        if dx != 0. || dy != 0. {
            manual();
        }
        // Leave genuine horizontal gestures, including a simultaneous vertical
        // component, to GTK's existing smooth/kinetic handling. Side Docks
        // already scroll vertically. A wheel notch corresponds to one slot.
        if !horizontal || dx != 0. || dy == 0. {
            return glib::Propagation::Proceed;
        }
        let movement = match controller.unit() {
            gdk::ScrollUnit::Wheel => dy * pitch().max(1.),
            gdk::ScrollUnit::Surface => dy,
            _ => return glib::Propagation::Proceed,
        };
        let value = (a.value() + movement).clamp(a.lower(), max_value(&a));
        if (value - a.value()).abs() < 0.0001 {
            return glib::Propagation::Proceed;
        }
        // The native scroller may still own an overshoot/deceleration
        // target (e.g. after horizontal wheel at the end of the filmstrip).
        // Cancel it before a redirected event, then restore GTK's usual
        // kinetic behaviour for the next native gesture.
        let kinetic = scroll.is_kinetic_scrolling();
        if kinetic {
            scroll.set_kinetic_scrolling(false);
        }
        a.set_value(value);
        if kinetic {
            scroll.set_kinetic_scrolling(true);
        }
        glib::Propagation::Stop
    });
    owner.add_controller(controller);
}

impl Inner {
    pub(super) fn axis_adjustment(&self) -> gtk::Adjustment {
        if self.config.borrow().edge.vertical() {
            self.scroll.vadjustment()
        } else {
            self.scroll.hadjustment()
        }
    }

    pub(super) fn manual_scroll(&self) {
        // Never allow an older rebuild position or edge compensation to
        // override a fresh user gesture. Keep edge auto-scroll disabled until
        // the next genuine pointer movement; GTK's kinetic tail may outlast
        // the initial wheel/touchpad event.
        self.anchor.take();
        self.manual_scrolling.set(true);
        self.edge_shift.set(0.);
    }

    pub(super) fn pointer_at(&self, point: Option<(f64, f64)>) {
        if self.pointer_xy.replace(point) != point {
            self.manual_scrolling.set(false);
            self.edge_shift.set(0.);
        }
    }

    pub(super) fn slot_pitch(&self) -> f64 {
        self.buttons.borrow().first().map_or_else(
            || f64::from(self.actual_size.get()) + f64::from(self.items.spacing()),
            |button| {
                self.along_axis(button.slot.width().into(), button.slot.height().into())
                    + f64::from(self.items.spacing())
            },
        )
    }

    pub(super) fn viewport_axis(&self) -> Option<(f64, f64)> {
        let r = self.viewport.compute_bounds(&self.root)?;
        let start = self.along_axis(r.x().into(), r.y().into()).max(0.);
        let end = self
            .along_axis((r.x() + r.width()).into(), (r.y() + r.height()).into())
            .min(self.along_axis(self.root.width().into(), self.root.height().into()));
        (end > start).then_some((start, end))
    }

    pub(super) fn update_scroll_hints(&self) {
        let a = self.axis_adjustment();
        self.leading_hint.set_visible(a.value() - a.lower() > 0.5);
        self.trailing_hint
            .set_visible(max_value(&a) - a.value() > 0.5);
    }

    pub(super) fn layout_scroll_hints(&self) {
        let side = self.config.borrow().edge.vertical();
        for (start, label) in [(true, &self.leading_hint), (false, &self.trailing_hint)] {
            let (glyph, name) = match (side, start) {
                (false, true) => ("‹", "Ещё приложения слева"),
                (false, false) => ("›", "Ещё приложения справа"),
                (true, true) => ("⌃", "Ещё приложения сверху"),
                (true, false) => ("⌄", "Ещё приложения снизу"),
            };
            label.set_label(glyph);
            label.update_property(&[gtk::accessible::Property::Label(name)]);
            let start_end = if start {
                gtk::Align::Start
            } else {
                gtk::Align::End
            };
            label.set_halign(if side { gtk::Align::End } else { start_end });
            label.set_valign(if side { start_end } else { gtk::Align::End });
        }
        self.update_scroll_hints();
    }
}
