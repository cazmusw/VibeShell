//! Attention from newly delivered notifications, independent of banner history and launching.
use super::{Application, Window, match_app};

#[derive(Default)]
pub struct Attention {
    // Preserve arrival order for the temporary items belonging to installed apps without windows.
    pending: Vec<String>,
}
impl Attention {
    pub fn notified(&mut self, key: &str, active: bool) -> bool {
        if active || self.contains(key) {
            return false;
        }
        self.pending.push(key.into());
        true
    }
    pub fn entered(&mut self, key: &str) {
        self.pending.retain(|candidate| candidate != key);
    }
    pub fn contains(&self, key: &str) -> bool {
        self.pending.iter().any(|candidate| candidate == key)
    }
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.pending.iter().map(String::as_str)
    }
    pub fn retain(&mut self, f: impl FnMut(&String) -> bool) {
        self.pending.retain(f);
    }
}
/// Temporary notification-only entries must never reparent a widget during interaction.
#[derive(Default)]
pub struct TemporaryLayout {
    shown: Vec<String>,
}
impl TemporaryLayout {
    pub fn reconcile(&mut self, wanted: Vec<String>, protected: bool) -> (&[String], bool) {
        let deferred = protected && self.shown != wanted;
        if !deferred {
            self.shown = wanted;
        }
        (&self.shown, deferred)
    }
}
/// Independent capture state for native pointer/touch sequences. A utility
/// or scrollbar press is just as layout-sensitive as an application press.
pub struct PointerHold<K> {
    active: Vec<K>,
}
impl<K> Default for PointerHold<K> {
    fn default() -> Self {
        Self { active: Vec::new() }
    }
}
impl<K: PartialEq> PointerHold<K> {
    pub fn press(&mut self, key: K) {
        if !self.active.contains(&key) {
            self.active.push(key);
        }
    }
    pub fn release(&mut self, key: &K) {
        self.active.retain(|candidate| candidate != key);
    }
    pub fn cancel(&mut self) {
        self.active.clear();
    }
    pub fn held(&self) -> bool {
        !self.active.is_empty()
    }
}
/// Last compositor-confirmed activation of one real toplevel.
#[derive(Default)]
pub struct ConfirmedFocus(Option<String>);
impl ConfirmedFocus {
    pub fn current(&self) -> Option<&str> {
        self.0.as_deref()
    }
    pub fn commit(&mut self, w: &Window) -> Option<&str> {
        let active =
            (w.active && !w.minimized && !w.app_id.is_empty()).then_some(w.app_id.as_str());
        if active == self.current() {
            return None;
        }
        self.0 = active.map(str::to_owned);
        self.current()
    }
}
fn unique<'a>(mut values: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let first = values.next()?;
    values.all(|other| other == first).then_some(first)
}
fn safe_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}
pub fn window_key(w: &Window, apps: &[Application]) -> Option<String> {
    (!w.app_id.is_empty())
        .then(|| match_app(&w.app_id, apps).unwrap_or_else(|| format!("window:{}", w.app_id)))
}
pub fn source(
    hint: Option<&str>,
    label: &str,
    apps: &[Application],
    names: &[(&str, &str)],
    windows: &[Window],
) -> Option<String> {
    // A client-declared hint is for decoration only. Never invoke or acquire a service from it.
    // A bad explicit hint cannot redirect to a different app via a coincidental display name.
    let id = hint.unwrap_or(label);
    if hint.is_some() && !safe_id(id) {
        return None;
    }
    if safe_id(id) {
        // This block accepts ASCII IDs only. Preserve the case of the actual
        // desktop/window ID but accept case variations of the conventional suffix.
        let raw = id
            .rsplit_once('.')
            .filter(|(_, suffix)| suffix.eq_ignore_ascii_case("desktop"))
            .map_or(id, |(stem, _)| stem);
        if raw.is_empty() {
            return None;
        }
        if let Some(key) = match_app(raw, apps) {
            return Some(key);
        }
        let exact = windows.iter().find(|w| w.app_id == raw);
        let key = exact.map(|w| w.app_id.as_str()).or_else(|| {
            unique(
                windows
                    .iter()
                    .filter(|w| w.app_id.eq_ignore_ascii_case(raw))
                    .map(|w| w.app_id.as_str()),
            )
        });
        if let Some(real) = key {
            return Some(match_app(real, apps).unwrap_or_else(|| format!("window:{real}")));
        }
    }
    if hint.is_some()
        || label.trim().is_empty()
        || label.len() > 255
        || label.chars().any(char::is_control)
    {
        return None;
    }
    let folded = label.to_lowercase();
    unique(
        names
            .iter()
            .filter(|(_, name)| name.to_lowercase() == folded)
            .map(|(id, _)| *id),
    )
    .map(str::to_owned)
}

const PERIOD: u64 = 1200;
const HOP: u64 = 320;
fn phase(elapsed_ms: u64, speed: u32) -> u64 {
    ((u128::from(elapsed_ms) * u128::from(speed.clamp(50, 200)) / 100) % u128::from(PERIOD)) as u64
}
pub fn lift(elapsed_ms: u64, speed: u32) -> f32 {
    let at = phase(elapsed_ms, speed);
    if at >= HOP {
        return 0.;
    }
    let t = at as f32 / HOP as f32;
    6. * 4. * t * (1. - t)
}
// Outside a hop a one-shot timer can sleep until the next onset instead of redrawing the Dock.
pub fn rest_ms(elapsed_ms: u64, speed: u32) -> Option<u64> {
    let at = phase(elapsed_ms, speed);
    (at >= HOP).then(|| ((PERIOD - at) * 100).div_ceil(u64::from(speed.clamp(50, 200))))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app(id: &str, class: &str) -> Application {
        Application {
            id: id.to_owned(),
            wm_class: Some(class.to_owned()),
        }
    }
    fn window(id: &str) -> Window {
        Window {
            epoch: 1,
            id: 2,
            app_id: id.into(),
            title: "Not used".into(),
            active: false,
            minimized: false,
            fullscreen: false,
            outputs: vec![],
        }
    }
    #[test]
    fn confirming_focus_records_short_visits_even_when_display_snapshots_coalesce() {
        let mut focus = ConfirmedFocus::default();
        let mut w = window("RawApp");
        assert_eq!(focus.commit(&w), None);
        w.active = true;
        assert_eq!(focus.commit(&w), Some("RawApp"));
        assert_eq!(focus.current(), Some("RawApp"));
        assert_eq!(focus.commit(&w), None);
        w.minimized = true;
        assert_eq!(focus.commit(&w), None);
        assert_eq!(focus.current(), None);
        w.minimized = false;
        w.app_id = "Other".into();
        assert_eq!(focus.commit(&w), Some("Other"));
        w.app_id = String::new();
        assert_eq!(focus.commit(&w), None);
        assert_eq!(focus.current(), None);
    }
    #[test]
    fn utility_and_scrollbar_native_sequences_defer_temporary_layout_until_release() {
        let mut layout = TemporaryLayout::default();
        let mut pointer = PointerHold::default();
        let (shown, deferred) = layout.reconcile(vec!["old".into()], pointer.held());
        assert_eq!(shown, ["old"]);
        assert!(!deferred);
        // These targets deliberately have no app ID and never become activation targets.
        pointer.press("grid");
        pointer.press("scrollbar");
        pointer.press("grid"); // duplicate native delivery does not create another hold
        let (shown, deferred) = layout.reconcile(vec!["new".into()], pointer.held());
        assert_eq!(shown, ["old"]);
        assert!(deferred);
        pointer.release(&"grid");
        pointer.release(&"unknown");
        assert!(pointer.held());
        pointer.release(&"scrollbar");
        assert!(!pointer.held());
        let (shown, deferred) = layout.reconcile(vec!["new".into()], pointer.held());
        assert_eq!(shown, ["new"]);
        assert!(!deferred);
        pointer.press("trash");
        assert!(pointer.held());
        pointer.cancel(); // native cancellation / unmap
        assert!(!pointer.held());
    }

    #[test]
    fn unrelated_attention_does_not_replace_an_anchor_focus_or_pressed_target() {
        let mut layout = TemporaryLayout::default();
        let wanted = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        assert_eq!(
            layout.reconcile(wanted(&["a"]), false),
            (&wanted(&["a"])[..], false)
        );
        // New notifications and an acknowledgement both arrive during the same interaction.
        assert_eq!(
            layout.reconcile(wanted(&["a", "b"]), true),
            (&wanted(&["a"])[..], true)
        );
        assert_eq!(
            layout.reconcile(wanted(&["b", "c"]), true),
            (&wanted(&["a"])[..], true)
        );
        assert_eq!(
            layout.reconcile(wanted(&["b", "c"]), false),
            (&wanted(&["b", "c"])[..], false)
        );
        // A notification already acknowledged while held must never flash on release.
        assert_eq!(
            layout.reconcile(wanted(&["b", "c", "d"]), true),
            (&wanted(&["b", "c"])[..], true)
        );
        assert_eq!(
            layout.reconcile(wanted(&["b", "c"]), true),
            (&wanted(&["b", "c"])[..], false)
        );
    }
    #[test]
    fn attention_waits_for_confirmed_entry_and_is_per_application() {
        let mut a = Attention::default();
        assert!(a.notified("alpha.desktop", false));
        assert!(!a.notified("alpha.desktop", false));
        assert!(a.notified("beta.desktop", false));
        assert!(!a.notified("active.desktop", true));
        assert_eq!(
            a.ids().collect::<Vec<_>>(),
            ["alpha.desktop", "beta.desktop"]
        );
        a.entered("unrelated.desktop");
        assert!(a.contains("alpha.desktop"));
        a.entered("alpha.desktop");
        assert!(!a.contains("alpha.desktop"));
        assert!(a.contains("beta.desktop"));
        assert!(a.notified("alpha.desktop", false));
    }
    #[test]
    fn authoritative_hint_maps_non_dbus_apps_and_never_redirects_unknown_hint() {
        let apps = [
            app("firefox.desktop", "Navigator"),
            app("org.test.Editor.desktop", "Ed"),
        ];
        assert_eq!(
            source(Some("FIREFOX"), "Ed", &apps, &[], &[]).as_deref(),
            Some("firefox.desktop")
        );
        assert_eq!(
            source(Some("org.test.Editor.desktop"), "wrong", &apps, &[], &[]).as_deref(),
            Some("org.test.Editor.desktop")
        );
        assert_eq!(
            source(Some("no-such.desktop"), "Navigator", &apps, &[], &[]),
            None
        );
        assert_eq!(
            source(Some("/tmp/firefox.desktop"), "Navigator", &apps, &[], &[]),
            None
        );
    }
    #[test]
    fn fallback_needs_unique_known_identity_and_never_guesses_from_title() {
        let apps = [app("alpha.desktop", "ALPHA"), app("beta.desktop", "BETA")];
        let names = [("alpha.desktop", "The Reader"), ("beta.desktop", "Other")];
        assert_eq!(
            source(None, "the reader", &apps, &names, &[]).as_deref(),
            Some("alpha.desktop")
        );
        assert_eq!(
            source(
                None,
                "The Reader",
                &apps,
                &[
                    ("alpha.desktop", "The Reader"),
                    ("beta.desktop", "THE READER")
                ],
                &[]
            ),
            None
        );
        assert_eq!(
            source(
                None,
                "NaTiVe",
                &apps,
                &names,
                &[window("Native"), window("Native")]
            )
            .as_deref(),
            Some("window:Native")
        );
        assert_eq!(
            source(
                None,
                "native",
                &apps,
                &names,
                &[window("Native"), window("NATIVE")]
            ),
            None
        );
        assert_eq!(
            source(None, "Not used", &apps, &names, &[window("Native")]),
            None
        );
        assert_eq!(source(None, "does not exist", &apps, &names, &[]), None);
    }
    #[test]
    fn case_folded_desktop_suffix_maps_to_canonical_dock_key() {
        let apps = [app("org.example.Note.desktop", "Note")];
        assert_eq!(
            source(
                Some("ORG.EXAMPLE.NOTE.DESKTOP"),
                "irrelevant",
                &apps,
                &[],
                &[]
            )
            .as_deref(),
            Some("org.example.Note.desktop")
        );
        assert_eq!(
            source(
                Some("RAW.DESKTOP"),
                "irrelevant",
                &[],
                &[],
                &[window("Raw")]
            )
            .as_deref(),
            Some("window:Raw")
        );
    }
    #[test]
    fn clock_sleeps_during_rest_without_early_wake() {
        for speed in [50, 79, 100, 151, 200] {
            for elapsed in 0..4000 {
                if let Some(wait) = rest_ms(elapsed, speed) {
                    assert!(wait > 0);
                    assert!(rest_ms(elapsed + wait, speed).is_none());
                    assert_eq!(lift(elapsed, speed), 0.);
                }
            }
        }
    }
    #[test]
    fn bounce_is_bounded_repeats_and_respects_the_theme_speed() {
        assert_eq!(lift(0, 100), 0.);
        assert_eq!(lift(900, 100), 0.);
        assert!(lift(125, 100) > 4.);
        assert_eq!(lift(250, 100), lift(125, 200));
        assert_eq!(lift(125, 100), lift(1325, 100));
        assert!((0..4000).all(|t| (0.0..=6.0).contains(&lift(t, 200))));
    }
}
