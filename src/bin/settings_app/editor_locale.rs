//! Only bind captions; no language callback may alter a model, draft or transaction.
use super::{system, widgets};
use gtk::prelude::*;
#[derive(Default)]
pub(super) struct Translator(Vec<Box<dyn Fn(bool)>>);
impl Translator {
    pub(super) fn bind<W: Clone + 'static>(
        &mut self,
        widget: &W,
        ru: &'static str,
        en: &'static str,
        set: impl Fn(&W, &str) + 'static,
    ) {
        let widget = widget.clone();
        let cb = move |english| set(&widget, if english { en } else { ru });
        cb(system::english());
        self.0.push(Box::new(cb));
    }
    pub(super) fn relabel(&self) {
        let en = system::english();
        for cb in &self.0 {
            cb(en);
        }
    }
    pub(super) fn text(&mut self, ru: &'static str, en: &'static str, css: &str) -> gtk::Label {
        let w = widgets::text("", css);
        self.bind(&w, ru, en, gtk::Label::set_text);
        w
    }
    pub(super) fn button(&mut self, ru: &'static str, en: &'static str) -> gtk::Button {
        let w = widgets::button("");
        self.bind(&w, ru, en, |w, s| w.set_label(s));
        w
    }
    pub(super) fn accessible<W: IsA<gtk::Accessible> + Clone + 'static>(
        &mut self,
        w: &W,
        ru: &'static str,
        en: &'static str,
    ) {
        self.bind(w, ru, en, |w, s| {
            w.update_property(&[gtk::accessible::Property::Label(s)])
        });
    }
    pub(super) fn append_name(
        &mut self,
        parent: &gtk::Box,
        ru: &'static str,
        en: &'static str,
        widget: &impl IsA<gtk::Widget>,
    ) {
        parent.append(&self.text(ru, en, "heading"));
        parent.append(widget);
    }
}
