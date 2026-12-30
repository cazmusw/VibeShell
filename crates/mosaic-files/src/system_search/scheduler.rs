//! GTK's main context owns the queue. Only the submitting tab can cancel its job.
use std::collections::VecDeque;

pub(super) struct Queue<T> {
    running: usize,
    waiting: VecDeque<T>,
}
impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self {
            running: 0,
            waiting: VecDeque::new(),
        }
    }
}
impl<T> Queue<T> {
    pub(super) fn submit(&mut self, job: T, live: impl Fn(&T) -> bool) -> Option<T> {
        self.waiting.retain(live);
        if self.running < 2 {
            self.running += 1;
            Some(job)
        } else {
            self.waiting.push_back(job);
            None
        }
    }
    pub(super) fn next(&mut self, live: impl Fn(&T) -> bool) -> Option<T> {
        while let Some(next) = self.waiting.pop_front() {
            if live(&next) {
                return Some(next);
            }
        }
        self.running -= 1;
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_tabs_do_not_cancel_each_other_and_waiters_are_fifo() {
        let mut q = Queue::default();
        assert_eq!(q.submit(1, |_| true), Some(1));
        assert_eq!(q.submit(2, |_| true), Some(2));
        for n in 3..=5 {
            assert_eq!(q.submit(n, |_| true), None);
        }
        assert_eq!(q.next(|n| *n != 4), Some(3));
        assert_eq!(q.next(|n| *n != 4), Some(5));
        assert_eq!(q.next(|_| true), None);
        assert_eq!(q.next(|_| true), None);
        assert_eq!(q.running, 0);
    }
}
