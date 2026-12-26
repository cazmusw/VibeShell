//! An illustrative output level, never an audio signal, light sensor or setter.
use super::t;
use gtk::prelude::*;
use std::rc::Rc;
#[derive(Clone, Copy)]
pub(crate) enum Level {
    Sound,
    Light,
}

pub(crate) fn build(
    mode: Level,
    source: &gtk::Scale,
    group: &gtk::Box,
    mute: Option<&gtk::CheckButton>,
) -> gtk::Expander {
    let sound = matches!(mode, Level::Sound);
    let name = if sound {
        t("Образец громкости", "Volume preview")
    } else {
        t("Образец яркости", "Brightness preview")
    };
    let e = gtk::Expander::new(Some(name));
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let description = gtk::Label::new(Some(if sound {
        t(
            "Образец системного индикатора. Звук не воспроизводится.",
            "System indicator example. No sound is played.",
        )
    } else {
        t(
            "Относительная яркость образца, не калибровка дисплея.",
            "Relative sample brightness, not display calibration.",
        )
    }));
    description.set_xalign(0.);
    description.set_wrap(true);
    box_.append(&description);
    let area = gtk::DrawingArea::builder()
        .content_height(66)
        .hexpand(true)
        .build();
    area.add_css_class("preview-frame");
    area.update_property(&[gtk::accessible::Property::Label(name)]);
    box_.append(&area);
    let trial = gtk::Scale::with_range(
        gtk::Orientation::Horizontal,
        if sound { 0. } else { 1. },
        100.,
        1.,
    );
    trial.set_draw_value(true);
    trial.set_digits(0);
    trial.update_property(&[gtk::accessible::Property::Label(if sound {
        t("Пробная громкость без звука", "Silent volume trial")
    } else {
        t("Пробная яркость миниатюры", "Miniature brightness trial")
    })]);
    box_.append(&trial);
    let caption = gtk::Label::new(None);
    caption.set_xalign(0.);
    caption.set_wrap(true);
    box_.append(&caption);
    let v = trial.downgrade();
    let muted = mute.map(|m| m.downgrade());
    area.set_draw_func(move |a, c, w, h| {
        let level = v.upgrade().map_or(0., |s| s.value().clamp(0., 100.) / 100.);
        let muted = muted
            .as_ref()
            .and_then(|x| x.upgrade())
            .is_some_and(|x| x.is_active());
        let color = a.color();
        let ink = |opacity: f64| {
            c.set_source_rgba(
                f64::from(color.red()),
                f64::from(color.green()),
                f64::from(color.blue()),
                opacity,
            )
        };
        let width = (f64::from(w) - 22.).clamp(1., 330.);
        let height = f64::from(h) - 16.;
        if sound {
            // Fixed destination level from the app control, not a fake VU waveform.
            let bars = 16;
            for i in 0..bars {
                let x = 10. + width * f64::from(i) / f64::from(bars);
                let high = 7. + 36. * f64::from(i + 1) / f64::from(bars);
                c.rectangle(x, 8. + height - high, width / 20., high);
                ink(if !muted && f64::from(i) < level * f64::from(bars) {
                    1.
                } else {
                    0.14
                });
                let _ = c.fill();
            }
        } else {
            ink(0.85);
            c.rectangle(10., 6., width, height);
            c.set_line_width(1.);
            let _ = c.stroke();
            let lum = 0.07 + 0.9 * level;
            c.set_source_rgb(lum, lum, lum);
            c.rectangle(11., 7., (width - 2.).max(1.), (height - 2.).max(1.));
            let _ = c.fill();
            c.set_source_rgb(lum * 0.52, lum * 0.52, lum * 0.52);
            c.move_to(11., height + 5.);
            c.line_to(11. + width * 0.37, 16.);
            c.line_to(11. + width * 0.62, 38.);
            c.line_to(11. + width * 0.73, 25.);
            c.line_to(9. + width, height + 5.);
            c.close_path();
            let _ = c.fill();
        }
    });
    let su = source.downgrade();
    let tr = trial.downgrade();
    let ac = area.downgrade();
    let cap = caption.downgrade();
    let muted = mute.map(|m| m.downgrade());
    let refresh = Rc::new(move || {
        let (Some(s), Some(tr), Some(a), Some(c)) =
            (su.upgrade(), tr.upgrade(), ac.upgrade(), cap.upgrade())
        else {
            return;
        };
        let suffix = if muted
            .as_ref()
            .and_then(|x| x.upgrade())
            .is_some_and(|x| x.is_active())
        {
            t(" · звук отключён", " · muted")
        } else {
            ""
        };
        c.set_text(&format!(
            "{}: {:.0}% · {}: {:.0}%{suffix}",
            t("Регулятор", "Control"),
            s.value(),
            t("Проба", "Trial"),
            tr.value()
        ));
        a.queue_draw();
    });
    let r = refresh.clone();
    trial.connect_value_changed(move |_| r());
    let tr = trial.downgrade();
    let r = refresh.clone();
    source.connect_value_changed(move |s| {
        if let Some(tr) = tr.upgrade() {
            tr.set_value(s.value());
            r();
        }
    });
    if let Some(m) = mute {
        let r = refresh.clone();
        m.connect_active_notify(move |_| r());
    }
    let su = source.downgrade();
    let tr = trial.downgrade();
    let r = refresh.clone();
    e.connect_expanded_notify(move |e| {
        if e.is_expanded()
            && let (Some(s), Some(tr)) = (su.upgrade(), tr.upgrade())
        {
            tr.set_value(s.value());
            r();
        }
    });
    let mw = e.downgrade();
    let g = group.downgrade();
    let su = source.downgrade();
    let available = Rc::new(move || {
        if let (Some(e), Some(g), Some(s)) = (mw.upgrade(), g.upgrade(), su.upgrade()) {
            e.set_visible(g.is_visible() && g.is_sensitive() && s.is_sensitive());
        }
    });
    let v = available.clone();
    group.connect_visible_notify(move |_| v());
    let v = available.clone();
    group.connect_sensitive_notify(move |_| v());
    let v = available.clone();
    source.connect_sensitive_notify(move |_| v());
    e.set_child(Some(&box_));
    trial.set_value(source.value());
    refresh();
    available();
    e
}
