//! Update only UI strings with explicit catalogue keys. Filenames, search input
//! and active operations are never traversed, translated, reloaded or cancelled.
use gtk::{glib, prelude::*};
use std::cell::RefCell;
type Apply = fn(&gtk::Widget, &str);
struct Binding(glib::WeakRef<gtk::Widget>, &'static str, Apply);
thread_local! { static BINDINGS: RefCell<Vec<Binding>>=const {RefCell::new(Vec::new())}; }
fn track(w: &impl IsA<gtk::Widget>, key: &'static str, apply: Apply) {
    let w = w.as_ref();
    apply(w, crate::locale::tr(key));
    BINDINGS.with_borrow_mut(|v| {
        if v.len().is_multiple_of(128) {
            v.retain(|b| b.0.upgrade().is_some());
        }
        v.push(Binding(w.downgrade(), key, apply));
    });
}
pub(crate) fn refresh() {
    BINDINGS.with_borrow_mut(|v| {
        v.retain(|Binding(w, k, apply)| {
            if let Some(w) = w.upgrade() {
                apply(&w, crate::locale::tr(k));
                true
            } else {
                false
            }
        })
    });
}
pub(crate) fn label(w: &gtk::Label, key: &'static str) {
    track(w, key, |w, s| {
        if let Some(l) = w.downcast_ref::<gtk::Label>() {
            l.set_text(s)
        }
    });
}
pub(crate) fn title(w: &gtk::ApplicationWindow, key: &'static str) {
    track(w, key, |w, s| {
        if let Some(l) = w.downcast_ref::<gtk::ApplicationWindow>() {
            l.set_title(Some(s))
        }
    });
}
pub(crate) fn accessible(w: &impl IsA<gtk::Widget>, key: &'static str) {
    track(w, key, |w, s| {
        w.update_property(&[gtk::accessible::Property::Label(s)])
    });
}
pub(crate) fn update_trash_label(w: &gtk::Widget) {
    let title = crate::locale::tr(if w.has_css_class("files-trash-location") {
        "Удалить из корзины"
    } else {
        "Переместить в корзину"
    });
    let tip = format!("{title} (Delete)");
    if w.tooltip_text().as_deref() != Some(&tip) {
        w.set_tooltip_text(Some(&tip));
        w.update_property(&[gtk::accessible::Property::Label(title)]);
    }
}
pub(crate) fn trash_button() -> gtk::Button {
    let b = gtk::Button::builder()
        .icon_name("user-trash-symbolic")
        .build();
    track(&b, "Переместить в корзину", |w, _| {
        update_trash_label(w)
    });
    b
}
pub(crate) fn icon_button(icon: &str, key: &'static str) -> gtk::Button {
    let b = crate::tab::icon_button(icon, crate::locale::tr(key));
    track(&b, key, |w, s| {
        w.set_tooltip_text(Some(s));
        w.update_property(&[gtk::accessible::Property::Label(s)])
    });
    b
}
