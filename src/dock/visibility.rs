use super::*;

impl Inner {
    pub(super) fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
    pub(super) fn emit(&self, action: Action) {
        let callback = self.callback.borrow().clone();
        if let Some(callback) = callback {
            callback(action);
        }
    }
    pub(super) fn event(self: &Rc<Self>, event: Event) {
        if matches!(event, Event::Drag(true)) {
            self.edge_abort();
        }
        self.model.borrow_mut().event(event, self.now());
        // A native drag completion is a terminating pointer event even if
        // GDK's button release is routed to another drag destination.
        if matches!(event, Event::Drag(false)) {
            self.pointer_hold.borrow_mut().cancel();
        }
        self.sync();
        if matches!(event, Event::Drag(_)) {
            self.schedule_hover();
            self.kick();
        }
    }
    pub(super) fn sync(self: &Rc<Self>) {
        self.resume_attention();
        let (visible, trigger, deadline) = {
            let m = self.model.borrow();
            (m.visible, m.enabled && !m.fullscreen, m.deadline)
        };
        let enabled = self.config.borrow().enabled;
        self.window
            .set_visible(enabled && visible && self.available.get());
        // The existing 2-pixel autohide trigger must not intercept clicks
        // while a visible, genuinely hovered bottom icon owns a continuation.
        self.trigger.set_visible(
            enabled && trigger && self.available.get() && !(visible && self.edge_watch_active()),
        );
        if self.timer_deadline.replace(deadline) != deadline {
            if let Some(timer) = self.timer.borrow_mut().take() {
                timer.remove();
            }
            if let Some(deadline) = deadline {
                let weak = Rc::downgrade(self);
                let timer = glib::timeout_add_local_once(
                    Duration::from_millis(deadline.saturating_sub(self.now())),
                    move || {
                        if let Some(i) = weak.upgrade() {
                            i.timer.borrow_mut().take();
                            i.timer_deadline.set(None);
                            i.event(Event::Timer);
                        }
                    },
                );
                *self.timer.borrow_mut() = Some(timer);
            }
        }
        if visible && enabled {
            self.kick();
        }
    }
}
