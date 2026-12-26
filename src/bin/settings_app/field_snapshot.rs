//! Incoming snapshots can be delivered twice (ConfigChanged plus method reply).

pub(super) struct Accepted<T> {
    last: Option<T>,
}
impl<T> Default for Accepted<T> {
    fn default() -> Self {
        Self { last: None }
    }
}
impl<T: PartialEq + Clone> Accepted<T> {
    pub(super) fn changed(&mut self, value: &T) -> bool {
        if self.last.as_ref() == Some(value) {
            return false;
        }
        self.last = Some(value.clone());
        true
    }
}
pub(super) fn editable(enabled: bool, has_value: bool, needs_apply: bool, pending: bool) -> bool {
    enabled && has_value && !(needs_apply && pending)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn submitted_row_locked_until_ack_other_fields_stay_editable() {
        assert!(editable(true, true, true, false));
        assert!(!editable(true, true, true, true));
        assert!(editable(true, true, true, false)); // unrelated row
        assert!(editable(true, true, false, true)); // toggles may queue newer intent
        assert!(!editable(false, true, true, false));
        assert!(!editable(true, false, true, false));
        assert!(editable(true, true, true, false)); // ack or error unlocks
    }
    #[test]
    fn unrelated_snapshot_does_not_replace_unsaved_text_or_number() {
        let mut accepted = Accepted::default();
        let mut entry = "first".to_owned();
        if accepted.changed(&"DP-1") {
            entry = "DP-1".into();
        }
        assert_eq!(entry, "DP-1");
        entry.push_str(" draft");
        if accepted.changed(&"DP-1") {
            entry = "DP-1".into();
        }
        assert_eq!(entry, "DP-1 draft");
        assert!(accepted.changed(&"DP-2"));
        let mut spin = Accepted::default();
        assert!(spin.changed(&48));
        assert!(!spin.changed(&48));
        assert!(spin.changed(&64));
    }
}
