use super::*;
use crate::toplevel::Tracker;
use std::rc::Weak;

#[derive(Clone, PartialEq, Eq)]
struct Projection {
    app: String,
    left: i32,
    right: i32,
}

struct Watch {
    generation: u32,
    projection: Projection,
    held: bool,
}

#[derive(Default)]
pub(super) struct EdgeHold {
    tracker: Weak<RefCell<Tracker>>,
    attempted: Option<Projection>,
    watch: Option<Watch>,
    confirmation: Option<glib::SourceId>,
}

impl Dock {
    pub(crate) fn connect_edge_tracker(&self, tracker: &Rc<RefCell<Tracker>>) {
        self.0.edge_hold.borrow_mut().tracker = Rc::downgrade(tracker);
    }
}

impl Inner {
    fn edge_eligible(&self) -> bool {
        let c = self.config.borrow();
        c.enabled
            && c.edge == DockEdge::Bottom
            && c.bottom_margin > 0
            && c.hover.hold_to_bottom_edge
            && self.root.is_mapped()
            && !self.manual_scrolling.get()
            && !self.model.borrow().fullscreen
            && !self.model.borrow().dragging()
    }

    fn local_x(&self, x: f64) -> Option<f64> {
        Some(x + f64::from(self.root.compute_bounds(&self.window)?.x()))
    }

    fn edge_projection(&self, x: f64, y: f64) -> Option<Projection> {
        let (app, _) = self.hit(x, y)?;
        if self.hover_id.borrow().as_ref() != Some(&app) {
            return None;
        }
        let buttons = self.buttons.borrow();
        let button = buttons.iter().find(|b| b.id == app)?;
        let icon = button.icon.painted_bounds(&self.window)?;
        let viewport = self.viewport.compute_bounds(&self.window)?;
        let left = icon.x().max(viewport.x()).max(0.).ceil() as i32;
        let right = (icon.x() + icon.width())
            .min(viewport.x() + viewport.width())
            .min(self.window.width() as f32)
            .floor() as i32;
        let x = self.local_x(x)?;
        (right > left && right - left <= 160 && x >= f64::from(left) && x < f64::from(right))
            .then_some(Projection { app, left, right })
    }

    /// Keep the real hovered icon when moving down through its padding.
    /// This path is only used for hover continuity; click hit testing remains unchanged.
    pub(super) fn edge_padding_hover(&self, x: f64, y: f64) -> Option<(String, gtk::Button)> {
        let state = self.edge_hold.borrow();
        let projection = &state.watch.as_ref()?.projection;
        let local_x = self.local_x(x)?;
        if local_x < f64::from(projection.left) || local_x >= f64::from(projection.right) {
            return None;
        }
        let buttons = self.buttons.borrow();
        let b = buttons.iter().find(|b| b.id == projection.app)?;
        let icon = b.icon.painted_bounds(&self.root)?;
        (y >= f64::from(icon.y() + icon.height())).then(|| (b.id.clone(), b.button.clone()))
    }

    pub(super) fn edge_watch_active(&self) -> bool {
        self.edge_hold.borrow().watch.is_some()
    }

    pub(super) fn edge_update(self: &Rc<Self>) {
        let Some((x, y)) = self.pointer_xy.get() else {
            return;
        };
        if !self.edge_eligible() {
            if self.edge_watch_active() {
                self.edge_abort();
            }
            return;
        }
        let candidate = self.edge_projection(x, y);
        let Some(projection) = candidate else {
            if self.edge_padding_hover(x, y).is_none() {
                self.edge_abort();
            }
            return;
        };
        let tracker = {
            let state = self.edge_hold.borrow();
            if state.attempted.as_ref() == Some(&projection) {
                return;
            }
            state.tracker.upgrade()
        };
        let Some(tracker) = tracker else { return };
        let Ok(mut tracker) = tracker.try_borrow_mut() else {
            return;
        };
        if !tracker.bottom_edge_supported() {
            return;
        }
        let weak = Rc::downgrade(self);
        let generation = tracker.arm_bottom_edge(
            projection.left,
            projection.right,
            Rc::new(move |g, held| {
                if let Some(i) = weak.upgrade() {
                    i.edge_notification(g, held);
                }
            }),
        );
        drop(tracker);
        let mut state = self.edge_hold.borrow_mut();
        state.attempted = Some(projection.clone());
        state.watch = generation.map(|generation| Watch {
            generation,
            projection,
            held: false,
        });
        drop(state);
        self.sync();
    }

    /// Cancel only the active generation; a late completion must not clear a
    /// newer target. This never introduces a pointer position for hit tests.
    pub(super) fn edge_cancel(&self) {
        let (old, tracker) = {
            let mut state = self.edge_hold.borrow_mut();
            if let Some(timer) = state.confirmation.take() {
                timer.remove();
            }
            state.attempted = None;
            (state.watch.take(), state.tracker.upgrade())
        };
        if let (Some(old), Some(tracker)) = (old, tracker) {
            if let Ok(mut tracker) = tracker.try_borrow_mut() {
                tracker.cancel_bottom_edge(old.generation);
            } else {
                // A cancellation from a synchronous GTK callback can arrive
                // while the tracker is borrowed; defer the exact old token.
                let weak = Rc::downgrade(&tracker);
                glib::idle_add_local_once(move || {
                    if let Some(t) = weak.upgrade()
                        && let Ok(mut t) = t.try_borrow_mut()
                    {
                        t.cancel_bottom_edge(old.generation);
                    }
                });
            }
        }
    }

    pub(super) fn edge_abort(self: &Rc<Self>) {
        let active = self.edge_watch_active();
        self.edge_cancel();
        if active {
            if self.pointer_xy.get().is_none() {
                self.finish_pointer_leave();
            } else {
                self.sync();
            }
        }
    }

    pub(super) fn edge_departure(self: &Rc<Self>) {
        // Only a genuinely armed, visible, supported bottom dock can defer
        // the native leave. The physical point is cleared immediately so no
        // activation, drag, or press logic mistakes it for a hit.
        if self.edge_watch_active() {
            self.pointer_xy.set(None);
            let mut state = self.edge_hold.borrow_mut();
            let watch = state.watch.as_ref().unwrap();
            let generation = watch.generation;
            if watch.held || state.confirmation.is_some() {
                return;
            }
            let weak = Rc::downgrade(self);
            state.confirmation = Some(glib::timeout_add_local_once(
                Duration::from_millis(120),
                move || {
                    if let Some(i) = weak.upgrade() {
                        i.edge_hold.borrow_mut().confirmation.take();
                        if i.edge_hold
                            .borrow()
                            .watch
                            .as_ref()
                            .is_some_and(|w| w.generation == generation && !w.held)
                        {
                            i.edge_abort();
                        }
                    }
                },
            ));
        } else {
            self.edge_cancel();
            self.finish_pointer_leave();
        }
    }

    fn edge_notification(self: &Rc<Self>, generation: u32, held: bool) {
        let mut state = self.edge_hold.borrow_mut();
        let Some(watch) = state.watch.as_mut().filter(|w| w.generation == generation) else {
            return;
        };
        if held {
            watch.held = true;
        } else {
            state.watch = None;
        }
        if let Some(timer) = state.confirmation.take() {
            timer.remove();
        }
        drop(state);
        if !held && self.pointer_xy.get().is_none() {
            self.finish_pointer_leave();
        } else {
            self.sync();
        }
    }

    fn finish_pointer_leave(self: &Rc<Self>) {
        self.pointer_at(None);
        self.manual_scrolling.set(false);
        self.edge_shift.set(0.);
        self.refresh_hit();
        self.pointer.set(None);
        self.schedule_hover();
        self.event(Event::Leave);
    }
}
