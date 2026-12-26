//! Lazily construct a read-only scene only for an expanded setting. Observers
//! read a widget; they never emit edit signals or call the settings writer.
use super::scene::SnapshotUnavailable;
use super::{Center, Field, Kind, V, clock, draw, duration, reduced, repr, scene, widgets};
use gtk::prelude::*;
use std::{cell::RefCell, rc::Rc};
fn value(w: &gtk::Widget, f: &Field) -> Option<V> {
    Some(match f.kind {
        Kind::Toggle => V::Boolean(w.downcast_ref::<gtk::Switch>()?.is_active()),
        Kind::Number(..) => V::Integer(w.downcast_ref::<gtk::SpinButton>()?.value_as_int().into()),
        Kind::Choice(opt) => V::String(
            opt.get(w.downcast_ref::<gtk::DropDown>()?.selected() as usize)?
                .0
                .into(),
        ),
        Kind::String => V::String(w.downcast_ref::<gtk::Entry>()?.text().into()),
        Kind::Color => {
            let c = w.downcast_ref::<gtk::ColorDialogButton>()?.rgba();
            V::String(format!(
                "#{:02X}{:02X}{:02X}",
                (c.red() * 255.).round() as u8,
                (c.green() * 255.).round() as u8,
                (c.blue() * 255.).round() as u8
            ))
        }
    })
}
/// Keep the last *effective* input (snapshot plus draft), not only the editor's
/// Gtk property. A loss and reconnect may carry exactly the old revision/value.
#[derive(Default)]
struct LastInput(Option<(Option<V>, Option<V>)>);
impl LastInput {
    fn changed(&mut self, snapshot: Option<&V>, draft: Option<&V>) -> bool {
        if self
            .0
            .as_ref()
            .is_some_and(|(old, value)| old.as_ref() == snapshot && value.as_ref() == draft)
        {
            return false;
        }
        self.0 = Some((snapshot.cloned(), draft.cloned()));
        true
    }
}
type PaintData = Rc<RefCell<Option<(V, scene::Scene)>>>;
struct Live {
    a: gtk::DrawingArea,
    text: gtk::Label,
    replay: gtk::glib::WeakRef<gtk::Button>,
    t: Rc<clock::Playback>,
    data: PaintData,
    input: RefCell<LastInput>,
}
pub(crate) fn attach(s: &Rc<Center>, parent: &gtk::Box, control: &gtk::Widget, f: &'static Field) {
    let expand = gtk::Expander::new(Some(s.t("Образец на странице", "Inline example")));
    expand.update_property(&[gtk::accessible::Property::Label(&format!(
        "{}: {}",
        s.t("Образец на странице", "Inline example"),
        s.tr(f.name)
    ))]);
    parent.append(&expand);
    let active = Rc::new(RefCell::new(None::<Live>));
    let state = active.clone();
    let owner = Rc::downgrade(s);
    let ctl = control.downgrade();
    let update = Rc::new(move |play: bool, source: Option<&V>| {
        let state = state.borrow();
        let (Some(st), Some(s), Some(w)) = (state.as_ref(), owner.upgrade(), ctl.upgrade()) else {
            return;
        };
        let draft = value(&w, f);
        if !st.input.borrow_mut().changed(source, draft.as_ref()) && !play {
            return;
        }
        let base = scene::Scene::from_snapshot(source, &st.a);
        let result = match (base, draft) {
            (Ok(base), Some(v))
                if source
                    .and_then(|cfg| super::fields::value(cfg, f.key))
                    .is_some() =>
            {
                Ok((v, base))
            }
            (Err(e), _) => Err(e),
            _ => Err(SnapshotUnavailable::Missing),
        };
        let replay = st.replay.upgrade();
        let (v, base) = match result {
            Ok(pair) => pair,
            Err(reason) => {
                st.t.stop(&st.a);
                st.data.take();
                st.a.set_visible(false);
                if let Some(replay) = replay {
                    replay.set_sensitive(false);
                }
                st.text.set_text(match reason {
                    SnapshotUnavailable::Missing => s.t(
                        "Нет данных сеанса. В отдельном образце доступны значения по умолчанию.",
                        "No session data. The separate sample offers defaults.",
                    ),
                    SnapshotUnavailable::Incompatible => s.t(
                        "Параметры сеанса несовместимы. В отдельном образце доступны значения по умолчанию.",
                        "Session settings are incompatible. The separate sample offers defaults.",
                    ),
                });
                return;
            }
        };
        let sample = base.trial(f.key, &v, &st.a);
        st.a.set_visible(true);
        if let Some(replay) = replay {
            replay.set_sensitive(true);
        }
        st.text.set_text(&format!("{}: {}", s.tr(f.name), repr(&v)));
        st.a.update_property(&[gtk::accessible::Property::Description(
            st.text.text().as_str(),
        )]);
        let static_ = sample.cfg.general.reduced_motion || reduced(f.key, &v);
        let span = duration(f.key, &v);
        st.data.replace(Some((v, sample)));
        if play {
            st.t.play(&st.a, span, static_);
        } else {
            st.t.stop(&st.a);
        }
    });
    // Center installs this binding *after* the corresponding editor binding.
    // Passive sync reads the final editor value without starting animation.
    let upd = update.clone();
    s.bindings.borrow_mut().push(Box::new(move |snap, _| {
        upd(false, snap.map(|snapshot| &snapshot.cfg));
    }));
    let ctl = control.downgrade();
    let center = Rc::downgrade(s);
    let state = active.clone();
    let upd = update.clone();
    expand.connect_expanded_notify(move |e| {
        if !e.is_expanded() {
            e.set_child(None::<&gtk::Widget>);
            state.borrow_mut().take();
            return;
        }
        let (Some(s), Some(_control)) = (center.upgrade(), ctl.upgrade()) else {
            return;
        };
        let en = s.en.get();
        let a = gtk::DrawingArea::builder()
            .content_height(112)
            .hexpand(true)
            .build();
        a.add_css_class("preview-frame");
        a.update_property(&[gtk::accessible::Property::Label(s.tr(f.name))]);
        let t = clock::Playback::bind(&a);
        let data: PaintData = Rc::new(RefCell::new(None));
        let d = data.clone();
        let time = t.clone();
        a.set_draw_func(move |a, c, x, y| {
            if let Some((value, scene)) = d.borrow_mut().as_mut() {
                scene.refresh(a);
                draw(c, (x, y), f.key, value, time.time(), en, scene);
            }
        });
        let col = gtk::Box::new(gtk::Orientation::Vertical, 3);
        let text = widgets::text("", "mosaic-muted");
        let replay = widgets::button(s.t("Повторить", "Replay"));
        let u = upd.clone();
        let owner = Rc::downgrade(&s);
        replay.connect_clicked(move |_| {
            if let Some(owner) = owner.upgrade() {
                u(true, owner.cfg.borrow().as_ref().map(|snap| &snap.cfg));
            }
        });
        col.append(&a);
        col.append(&text);
        col.append(&replay);
        e.set_child(Some(&col));
        state.replace(Some(Live {
            a,
            text,
            replay: replay.downgrade(),
            t,
            data,
            input: Default::default(),
        }));
        upd(false, s.cfg.borrow().as_ref().map(|snap| &snap.cfg));
    });
    let property = match f.kind {
        Kind::Toggle => "active",
        Kind::Number(..) => "value",
        Kind::Color => "rgba",
        Kind::String => "text",
        Kind::Choice(_) => "selected",
    };
    let owner = Rc::downgrade(s);
    control.connect_notify_local(Some(property), move |_, _| {
        if let Some(owner) = owner.upgrade()
            && !owner.syncing.get()
        {
            update(true, owner.cfg.borrow().as_ref().map(|snap| &snap.cfg));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_generation_and_availability_refresh_without_discarding_editor() {
        let mut last = LastInput::default();
        let source: V = toml::from_str("revision=1\n[theme]\nradius=6\nmode='dark'").unwrap();
        let draft = V::Integer(11);
        assert!(last.changed(Some(&source), Some(&draft)));
        assert!(!last.changed(Some(&source), Some(&draft)));
        assert!(last.changed(None, Some(&draft)));
        assert!(!last.changed(None, Some(&draft)));
        assert!(last.changed(Some(&source), Some(&draft)));
        let mut related = source;
        related["theme"]["mode"] = V::String("light".into());
        assert!(last.changed(Some(&related), Some(&draft)));
        assert!(!last.changed(Some(&related), Some(&draft)));
        assert!(last.changed(Some(&related), Some(&V::Integer(12))));
    }
}
