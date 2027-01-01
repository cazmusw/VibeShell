//! Opt-in diagnostic vocabulary only: never record file names, paths, or URIs.
use std::{cell::RefCell, io::Write, sync::LazyLock};

const LIMIT: usize = 256;

#[derive(Default)]
struct Budget {
    last: Option<&'static str>,
    count: usize,
}

impl Budget {
    fn record(&mut self, stage: &'static str) -> bool {
        if self.last == Some(stage) || self.count >= LIMIT {
            return false;
        }
        self.last = Some(stage);
        self.count += 1;
        true
    }
}

fn opted_in(value: Option<&str>) -> bool {
    value == Some("1")
}

static ENABLED: LazyLock<bool> =
    LazyLock::new(|| opted_in(std::env::var("MOSAIC_FILES_DND_TRACE").ok().as_deref()));

thread_local! { static BUDGET: RefCell<Budget> = RefCell::default(); }

pub(super) fn note(stage: &'static str) {
    if *ENABLED && BUDGET.with_borrow_mut(|b| b.record(stage)) {
        let _ = writeln!(std::io::stderr().lock(), "MOSAIC_FILES_DND {stage}");
    }
}

/// Report rejected preconditions without evaluating them twice.
pub(super) fn check(ok: bool, denied: &'static str) -> bool {
    if !ok {
        note(denied);
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trace_requires_explicit_one_and_bounds_duplicate_events() {
        for setting in [None, Some(""), Some("0"), Some("true"), Some("1 ")] {
            assert!(!opted_in(setting));
        }
        assert!(opted_in(Some("1")));
        let mut budget = Budget::default();
        assert!(budget.record("a"));
        assert!(!budget.record("a"));
        for i in 1..LIMIT {
            assert!(budget.record(if i % 2 == 0 { "a" } else { "b" }));
        }
        assert!(!budget.record("end"));
    }
}
