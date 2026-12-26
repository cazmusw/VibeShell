#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    Initial,
    Manual,
    Controls,
    Timer,
    Drain,
}
impl Reason {
    pub fn samples(self, paused: bool, automatic: bool, minimized: bool) -> bool {
        match self {
            Self::Drain => false,
            Self::Manual => true,
            Self::Initial => !paused,
            Self::Controls | Self::Timer => !paused && automatic && !minimized,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_timer_cannot_cross_pause_manual_remains_explicit() {
        assert!(Reason::Initial.samples(false, true, false));
        let armed = Reason::Timer;
        assert!(
            !armed.samples(true, true, false),
            "a timeout armed before Pause must not collect"
        );
        assert!(
            !Reason::Controls.samples(true, true, false),
            "settings/page navigation is not manual refresh"
        );
        assert!(Reason::Manual.samples(true, true, false));
        assert!(
            Reason::Controls.samples(false, true, false),
            "resume wakes immediately"
        );
        assert!(
            !Reason::Timer.samples(false, false, false),
            "manual mode must not consume previous timer"
        );
    }
}

/// A completed reading must be accepted by the GTK owner before any history is accrued.
pub fn accepted(token: u64, current: u64, epoch: u64, current_epoch: u64) -> bool {
    token == current && epoch == current_epoch
}
#[cfg(test)]
#[test]
fn superseded_results_and_history_clear_are_not_accepted() {
    assert!(accepted(1, 1, 0, 0));
    assert!(!accepted(1, 3, 0, 0)); // quick pause then resume while worker held
    assert!(!accepted(1, 1, 0, 1));
    assert!(!Reason::Drain.samples(false, true, false));
    assert!(!Reason::Drain.samples(true, false, false));
}
