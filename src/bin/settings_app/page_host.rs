//! Keep transaction roots attached, and keep editable route controls alive between visits.
use super::Binding;
use gtk::{glib, prelude::*};
use std::{cell::RefCell, collections::HashMap};
pub(super) struct Pages {
    pub stack: gtk::Stack,
    current: RefCell<String>,
    cached: RefCell<HashMap<String, (bool, Vec<Binding>)>>,
}
impl Pages {
    pub fn new() -> Self {
        let stack = gtk::Stack::builder()
            .hhomogeneous(false)
            .vhomogeneous(false)
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(190)
            .build();
        let s = Self {
            stack,
            current: Default::default(),
            cached: Default::default(),
        };
        s.for_route("home");
        s.current.replace("home".into());
        s
    }
    pub fn for_route(&self, id: &str) -> gtk::Box {
        self.stack
            .child_by_name(id)
            .and_then(|w| w.downcast().ok())
            .unwrap_or_else(|| {
                let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
                root.add_css_class("settings-register");
                self.stack.add_named(&root, Some(id));
                root
            })
    }
    pub fn active(&self) -> gtk::Box {
        self.for_route(&self.current.borrow())
    }
    pub fn first_child(&self) -> Option<gtk::Widget> {
        self.active().first_child()
    }
    pub fn append(&self, widget: &impl IsA<gtk::Widget>) {
        self.active().append(widget);
    }
    pub fn remove(&self, widget: &gtk::Widget) {
        self.active().remove(widget);
    }
    pub fn select(
        &self,
        id: &str,
        locale: bool,
        old_locale: bool,
        bindings: &RefCell<Vec<Binding>>,
        ready: bool,
    ) -> bool {
        let old = self.current.replace(id.to_owned());
        let prior = bindings.take();
        if ready && cacheable(&old) {
            self.cached
                .borrow_mut()
                .insert(old.clone(), (old_locale, prior));
        }
        self.for_route(id);
        self.stack.set_visible_child_name(id);
        if old != id && !cacheable(&old) {
            // GTK may still be crossfading this child. Dispose only after the
            // transition, never a page which has since been re-entered.
            let stack = self.stack.downgrade();
            let previous = self.stack.child_by_name(&old).map(|w| w.downgrade());
            glib::timeout_add_local_once(std::time::Duration::from_millis(240), move || {
                if let (Some(s), Some(w)) = (stack.upgrade(), previous.and_then(|w| w.upgrade()))
                    && s.visible_child().as_ref() != Some(&w)
                    && w.parent().as_ref() == Some(s.upcast_ref())
                {
                    s.remove(&w);
                }
            });
        }
        if let Some((en, pending)) = self.cached.borrow_mut().remove(id)
            && en == locale
        {
            bindings.replace(pending);
            true
        } else {
            false
        }
    }
}
fn cacheable(id: &str) -> bool {
    // These pages own live providers, compositor handles, or on-demand observations.
    if matches!(
        id,
        "home"
            | ".search"
            | "wifi"
            | "bluetooth"
            | "audio"
            | "brightness"
            | "power"
            | "media"
            | "display"
            | "temperatures"
            | "wallpaper"
            | "wallpaper-performance"
    ) {
        return false;
    }
    super::catalog::category(id).is_some()
        || matches!(id, "nixos" | "installed" | "panel" | "control-center")
        || super::fields::FIELDS.iter().any(|f| f.page == id)
        || super::catalog::DESKTOP_FIELDS.iter().any(|f| f.page == id)
}
