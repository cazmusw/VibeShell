use std::{cell::Cell, rc::Rc};

pub(crate) type EdgeEvent = Rc<dyn Fn(u32, bool)>;
type Deferred = Box<dyn FnOnce()>;

/// Deliver protocol notifications after the tracker's dispatch borrow ends.
pub(super) struct EdgeDelivery {
    pub(super) generation: u32,
    notify: EdgeEvent,
    live: Rc<Cell<bool>>,
    queued: bool,
}

impl EdgeDelivery {
    pub(super) fn new(generation: u32, notify: EdgeEvent) -> Self {
        Self {
            generation,
            notify,
            live: Rc::new(Cell::new(true)),
            queued: false,
        }
    }

    pub(super) fn held(&mut self) -> Option<Deferred> {
        if self.queued {
            return None;
        }
        self.queued = true;
        let live = self.live.clone();
        let notify = self.notify.clone();
        let generation = self.generation;
        Some(Box::new(move || {
            // Held may have been queued just before a finish, new arm, or
            // registry removal. Never resurrect an invalidated continuation.
            if live.get() {
                notify(generation, true);
            }
        }))
    }

    pub(super) fn finish(self) -> Deferred {
        self.live.set(false);
        let notify = self.notify.clone();
        let generation = self.generation;
        Box::new(move || notify(generation, false))
    }
}
impl Drop for EdgeDelivery {
    fn drop(&mut self) {
        self.live.set(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn cancelled_generation_never_delivers_a_deferred_held() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let copy = events.clone();
        let mut active = EdgeDelivery::new(1, Rc::new(move |g, h| copy.borrow_mut().push((g, h))));
        let late = active.held().expect("first held");
        assert!(active.held().is_none(), "coalesce duplicate held");
        let done = active.finish();
        late();
        done();
        assert_eq!(*events.borrow(), vec![(1, false)]);
    }

    #[test]
    fn a_fresh_generation_is_independent_and_drop_invalidates_pending_delivery() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let copy = events.clone();
        let notify: EdgeEvent = Rc::new(move |g, h| copy.borrow_mut().push((g, h)));
        let mut old = EdgeDelivery::new(1, notify.clone());
        let late = old.held().unwrap();
        drop(old);
        let mut fresh = EdgeDelivery::new(2, notify);
        fresh.held().unwrap()();
        late();
        fresh.finish()();
        assert_eq!(*events.borrow(), vec![(2, true), (2, false)]);
    }
}
