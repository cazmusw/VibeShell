//! At most one walk is running and one (latest) query is waiting, across all tabs.
//! Closing a bounded channel wakes a producer even if it is waiting on a full UI queue.
use super::search;
use async_channel::{Receiver, Sender};
use gtk::{gio, glib};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) enum Event {
    Found(PathBuf),
    Finished(bool),
}

#[derive(Clone)]
pub(super) struct Stop {
    cancelled: Arc<AtomicBool>,
    events: Sender<Event>,
}

impl Stop {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.events.close();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

struct Job {
    query: String,
    hidden: bool,
    stop: Stop,
}

impl Job {
    fn walk(self) {
        if self.stop.is_cancelled() {
            return;
        }
        let limited = search(
            Path::new("/"),
            &self.query,
            self.hidden,
            &self.stop.cancelled,
            |path| self.stop.events.send_blocking(Event::Found(path)).is_ok(),
        );
        if !self.stop.is_cancelled() {
            let _ = self.stop.events.send_blocking(Event::Finished(limited));
        }
        self.stop.events.close();
    }
}

#[derive(Default)]
struct Queue {
    active: Option<Stop>,
    pending: Option<Job>,
}

impl Queue {
    fn submit(&mut self, job: Job) -> Option<Job> {
        if let Some(active) = &self.active {
            active.cancel();
            if let Some(old) = self.pending.replace(job) {
                old.stop.cancel();
            }
            None
        } else {
            self.active = Some(job.stop.clone());
            Some(job)
        }
    }

    fn next(&mut self) -> Option<Job> {
        let next = self.pending.take().filter(|j| !j.stop.is_cancelled());
        self.active = next.as_ref().map(|j| j.stop.clone());
        next
    }
}

thread_local! { static QUEUE: RefCell<Queue> = RefCell::default(); }

pub(super) fn start(query: &str, hidden: bool) -> (Stop, Receiver<Event>) {
    let (events, rx) = async_channel::bounded(16);
    let stop = Stop {
        cancelled: Arc::new(AtomicBool::new(false)),
        events,
    };
    let first = QUEUE.with_borrow_mut(|q| {
        q.submit(Job {
            query: query.to_owned(),
            hidden,
            stop: stop.clone(),
        })
    });
    if let Some(first) = first {
        glib::spawn_future_local(async move {
            let mut active = first;
            loop {
                // A failed worker must release the slot and wake the receiver, too.
                let events = active.stop.events.clone();
                let _ = gio::spawn_blocking(move || active.walk()).await;
                events.close();
                let Some(next) = QUEUE.with_borrow_mut(Queue::next) else {
                    break;
                };
                active = next;
            }
        });
    }
    (stop, rx)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_latest_query_survives_and_cancel_unblocks_backpressure() {
        let mut queue = Queue::default();
        let job = |q: &str| {
            let (events, rx) = async_channel::bounded(1);
            let stop = Stop {
                cancelled: Default::default(),
                events,
            };
            (
                Job {
                    query: q.into(),
                    hidden: false,
                    stop: stop.clone(),
                },
                stop,
                rx,
            )
        };
        let (a, stop_a, rx_a) = job("a");
        let (b, stop_b, _rx_b) = job("b");
        let (c, _, _rx_c) = job("c");
        assert!(queue.submit(a).is_some());
        assert!(stop_a.events.try_send(Event::Finished(true)).is_ok());
        assert!(queue.submit(b).is_none());
        assert!(stop_a.is_cancelled() && rx_a.is_closed());
        assert!(queue.submit(c).is_none());
        assert!(stop_b.is_cancelled());
        assert_eq!(queue.next().unwrap().query, "c");
        assert!(queue.next().is_none());
    }
}
