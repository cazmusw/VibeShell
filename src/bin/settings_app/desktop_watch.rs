//! Cached controls mirror the actual GSettings object, not a second local store.
//! Signals and map re-check availability; reflection never invokes any writer.
use super::Center;
use gtk::{gio, prelude::*};
use std::rc::Rc;
const DIRTY: &str = "settings-has-draft";

pub(super) fn clean(w: &impl IsA<gtk::Widget>) {
    w.remove_css_class(DIRTY);
}
pub(super) fn draft(w: &impl IsA<gtk::Widget>) -> bool {
    w.has_css_class(DIRTY)
}
/// A genuine draft differs from both its last displayed acknowledgement and
/// a new external value. Returning a field to its last value is not a draft.
pub(super) fn reflect_text(current: &str, last: &str, next: &str, dirty: bool) -> bool {
    !dirty || current == last || current == next
}
pub(super) fn reflection(s: &Center, f: impl FnOnce()) {
    let old = s.syncing.replace(true);
    f();
    s.syncing.set(old);
}
pub(super) fn observe<W: IsA<gtk::Widget> + Clone + 'static>(
    center: &Rc<Center>,
    settings: &gio::Settings,
    key: &'static str,
    w: &W,
    reflect: impl Fn(&gio::Settings, &W) + 'static,
) {
    let weak_widget = w.downgrade();
    let weak_center = Rc::downgrade(center);
    // The Settings callbacks retain weak widgets only. The mapped widget owns
    // the Settings subscription for its complete cached lifetime.
    let sync = Rc::new(move |settings: &gio::Settings| {
        if let (Some(s), Some(w)) = (weak_center.upgrade(), weak_widget.upgrade()) {
            reflection(&s, || reflect(settings, &w));
        }
    });
    sync(settings);
    let changed = sync.clone();
    settings.connect_changed(Some(key), move |s, _| changed(s));
    let writable = sync.clone();
    settings.connect_writable_changed(Some(key), move |s, _| writable(s));
    let owned = settings.clone();
    w.connect_map(move |_| sync(&owned));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_genuine_unapplied_value_blocks_external_updates() {
        assert!(reflect_text("A", "A", "B", true));
        assert!(reflect_text("B", "A", "B", true));
        assert!(reflect_text("A", "A", "B", false));
        assert!(!reflect_text("draft", "A", "B", true));
    }
}
