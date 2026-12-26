use super::*;
use crate::desktop::attention;

impl Dock {
    pub(crate) fn temporary_attention(
        &self,
        wanted: Vec<String>,
        refresh: impl FnOnce() + 'static,
    ) -> Vec<String> {
        let mut layout = self.0.attention_layout.borrow_mut();
        let (shown, deferred) = layout.reconcile(wanted, self.0.protect_attention_layout());
        let mut pending = self.0.deferred_attention.borrow_mut();
        if deferred {
            if pending.is_none() {
                *pending = Some(Box::new(refresh));
            }
        } else {
            pending.take();
        }
        shown.to_vec()
    }
}
impl Inner {
    fn protect_attention_layout(&self) -> bool {
        self.model.borrow().interaction_held() || self.pointer_hold.borrow().held()
    }
    pub(super) fn observe_pointer_hold(&self, event: &gdk::Event) {
        // Popovers have their own native surfaces. Never use their pointer
        // sequence to acquire or release a hold on the Dock's button tree.
        if self.window.surface().is_none() || event.surface() != self.window.surface() {
            return;
        }
        let kind = event.event_type();
        let mut hold = self.pointer_hold.borrow_mut();
        match kind {
            gdk::EventType::ButtonPress | gdk::EventType::ButtonRelease => {
                let Some(button) = event.downcast_ref::<gdk::ButtonEvent>() else {
                    return;
                };
                let token = PointerToken::Button(event.device(), button.button());
                if kind == gdk::EventType::ButtonPress {
                    hold.press(token);
                } else {
                    hold.release(&token);
                }
            }
            gdk::EventType::TouchBegin | gdk::EventType::TouchEnd | gdk::EventType::TouchCancel => {
                let token = PointerToken::Touch(event.event_sequence());
                if kind == gdk::EventType::TouchBegin {
                    hold.press(token);
                } else {
                    hold.release(&token);
                }
            }
            gdk::EventType::GrabBroken => hold.cancel(),
            _ => return,
        }
        let ended = !hold.held();
        drop(hold);
        if ended {
            // A capture-phase release precedes GTK's target callback; the
            // existing deferred idle refresh must run only afterwards.
            self.resume_attention();
        }
    }

    pub(super) fn resume_attention(&self) {
        if self.deferred_attention.borrow().is_none() || self.protect_attention_layout() {
            return;
        }
        if let Some(refresh) = self.deferred_attention.borrow_mut().take() {
            // Complete GTK's release/menu dismissal before rebuilding. The idle
            // handler recomputes from live state, including any newly opened menu.
            glib::idle_add_local_once(refresh);
        }
    }

    /// Keep a normal visible indicator in all modes; only animate a real painted Dock.
    /// During the pause between hops there is no animation tick or per-frame hit work.
    pub(super) fn paint_attention(self: &Rc<Self>) -> (bool, bool) {
        let now = self.now();
        let speed = self.attention_speed.get();
        let animate =
            !self.reduced.get() && self.window.is_mapped() && !self.model.borrow().dragging();
        let mut hopping = false;
        let mut earliest = None;
        let mut moved = false;
        for b in self.buttons.borrow().iter() {
            let mut distance = 0.;
            if animate && let Some(since) = b.attention_since.get() {
                let elapsed = now.saturating_sub(since);
                distance = attention::lift(elapsed, speed);
                if let Some(rest) = attention::rest_ms(elapsed, speed) {
                    let wake = now.saturating_add(rest);
                    earliest = Some(earliest.map_or(wake, |current: u64| current.min(wake)));
                } else {
                    hopping = true
                }
            }
            moved |= b.icon.set_attention_lift(distance);
        }
        let next = if hopping { None } else { earliest };
        if self.attention_wake.borrow().as_ref().map(|(at, _)| *at) != next {
            if let Some((_, timer)) = self.attention_wake.borrow_mut().take() {
                timer.remove()
            }
            if let Some(at) = next {
                let weak = Rc::downgrade(self);
                let timer = glib::timeout_add_local_once(
                    Duration::from_millis(at.saturating_sub(now).max(1)),
                    move || {
                        if let Some(inner) = weak.upgrade() {
                            inner.attention_wake.borrow_mut().take();
                            if inner.window.is_mapped() {
                                inner.kick();
                            }
                        }
                    },
                );
                *self.attention_wake.borrow_mut() = Some((at, timer));
            }
        }
        (hopping, moved)
    }
}
