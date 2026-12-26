//! Preserve only explicit Apply-style edits when a locale change rebuilds a page.
//! These are window-local text values; they never reach a real settings writer.
use super::{Center, fields};
use gtk::prelude::*;
use std::rc::Rc;
type Values = Vec<(String, String, Option<(i32, i32)>)>;
fn each(root: &gtk::Widget, visit: &mut impl FnMut(&gtk::Widget, gtk::Editable)) {
    let name = root.widget_name();
    if (name.starts_with("system:") || fields::FIELDS.iter().any(|f| f.key == name.as_str()))
        && let Ok(edit) = root.clone().downcast::<gtk::Editable>()
    {
        visit(root, edit);
    }
    let mut child = root.first_child();
    while let Some(w) = child {
        child = w.next_sibling();
        each(&w, visit);
    }
}
pub(super) fn collect(root: &gtk::Box) -> Values {
    let mut out = Vec::new();
    each(root.upcast_ref(), &mut |w, c| {
        if w.has_css_class("settings-has-draft") {
            out.push((
                w.widget_name().to_string(),
                c.text().to_string(),
                c.selection_bounds(),
            ));
        }
    });
    out
}
pub(super) fn restore(root: &gtk::Box, s: &Rc<Center>, values: &Values) {
    each(root.upcast_ref(), &mut |w, c| {
        if let Some((_, value, selection)) = values
            .iter()
            .find(|(k, _, _)| *k == w.widget_name().as_str())
        {
            c.set_text(value);
            if let Some((a, b)) = selection {
                c.select_region(*a, *b);
            }
            w.add_css_class("settings-has-draft");
        }
        let weak = Rc::downgrade(s);
        let widget = w.downgrade();
        c.connect_changed(move |_| {
            if let (Some(s), Some(w)) = (weak.upgrade(), widget.upgrade()) {
                if s.syncing.get() {
                    w.remove_css_class("settings-has-draft");
                } else {
                    w.add_css_class("settings-has-draft");
                }
            }
        });
    });
}
