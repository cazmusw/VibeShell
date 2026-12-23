//! Optional diagnostics. "FPS" counts new pictures delivered to GTK, not compositor scanout.
use super::{render_policy::FrameClock, tr};
use gtk::{glib, prelude::*};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

pub(super) fn label(picture: &gtk::Picture) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_halign(gtk::Align::Start);
    label.set_valign(gtk::Align::End);
    label.set_margin_start(10);
    label.set_margin_bottom(10);
    label.set_can_target(false);
    label.add_css_class("osd");
    label.set_tooltip_text(Some(tr(
        "Кадры, переданные GTK. Это не частота развёртки монитора.",
        "Frames delivered to GTK, not the monitor refresh rate.",
    )));
    let times = Rc::new(RefCell::new(FrameClock::default()));
    let clock = times.clone();
    picture.connect_paintable_notify(move |_| clock.borrow_mut().record(Instant::now()));
    let timer = Rc::new(RefCell::new(None::<glib::SourceId>));
    label.connect_map({
        let picture = picture.downgrade();
        let timer = timer.clone();
        move |label| {
            let picture = picture.clone();
            let show = label.downgrade();
            let times = times.clone();
            let update = move || {
                let (Some(label), Some(picture)) = (show.upgrade(), picture.upgrade()) else {
                    return glib::ControlFlow::Break;
                };
                let Some(texture) = picture.paintable() else {
                    label.set_text(tr("Нет кадра", "No frame"));
                    return glib::ControlFlow::Continue;
                };
                let (w, h) = (texture.intrinsic_width(), texture.intrinsic_height());
                let activity = times
                    .borrow()
                    .measure(Instant::now())
                    .map(|(fps, ms)| format!("{fps:.1} FPS · {ms:.1} ms"))
                    .unwrap_or_else(|| tr("Статика / пауза", "Still / paused").to_owned());
                label.set_text(&format!(" {w} × {h}  ·  {activity} "));
                glib::ControlFlow::Continue
            };
            let _ = update();
            *timer.borrow_mut() = Some(glib::timeout_add_local(Duration::from_millis(750), update));
        }
    });
    label.connect_unmap(move |_| {
        if let Some(id) = timer.borrow_mut().take() {
            id.remove();
        }
    });
    label
}
