//! Shared explicit language. `None` preserves the application's existing locale selection.
use mosaic_core::settings::Language;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::atomic::{AtomicU8, Ordering},
};

static LANGUAGE: AtomicU8 = AtomicU8::new(0);
type Handler = Rc<dyn Fn()>;
thread_local! { static HANDLERS:RefCell<Vec<Handler>>=const {RefCell::new(Vec::new())}; }

/// May also be queried by non-GTK workers building localized rows.
pub fn language_override() -> Option<bool> {
    match LANGUAGE.load(Ordering::Acquire) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}
/// Connect from the main GTK thread. Capture windows or controllers weakly.
pub fn on_language_changed(callback: impl Fn() + 'static) {
    HANDLERS.with_borrow_mut(|v| v.push(Rc::new(callback)));
}
pub(super) fn set(value: Language) {
    let code = match value {
        Language::System => 0,
        Language::Ru => 1,
        Language::En => 2,
    };
    if LANGUAGE.swap(code, Ordering::AcqRel) != code {
        // Defer widget updates past the configuration borrow and coalesce at GTK idle.
        gtk::glib::idle_add_local_once(|| {
            let handlers = HANDLERS.with_borrow(Clone::clone);
            for f in handlers {
                f();
            }
        });
    }
}
