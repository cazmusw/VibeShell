//! Draft previews observe native controls. They never set them or write a backend.
use super::{fill, shape, widgets, words};
use gtk::{gdk, prelude::*};
use std::rc::Rc;
fn name(en: bool, r: &'static str, e: &'static str) -> &'static str {
    if en { e } else { r }
}
pub(crate) fn numeric(parent: &gtk::Box, input: &gtk::SpinButton, key: &str, en: bool) {
    if !matches!(key, "cursor-size" | "text-scaling-factor" | "display-scale") {
        return;
    }
    let sample = gtk::Box::new(gtk::Orientation::Vertical, 4);
    sample.add_css_class("preview-frame");
    let title = widgets::text(
        match key {
            "text-scaling-factor" => name(en, "Образец размера текста", "Text size preview"),
            "cursor-size" => name(en, "Размер указателя · схема", "Pointer size · schematic"),
            _ => name(
                en,
                "Масштаб интерфейса · схема",
                "Interface scale · schematic",
            ),
        },
        "heading",
    );
    sample.append(&title);
    let note = widgets::text("", "mosaic-muted");
    note.set_selectable(true);
    if key == "text-scaling-factor" {
        let view = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .min_content_height(85)
            .max_content_height(85)
            .build();
        let sample_text = widgets::text("", "");
        sample_text.set_valign(gtk::Align::Center);
        let string = name(
            en,
            "Проверьте размер букв до применения настройки.",
            "Read these words before applying the setting.",
        );
        let txt = sample_text.downgrade();
        let caption = note.downgrade();
        let update = move |spin: &gtk::SpinButton| {
            let (Some(txt), Some(caption)) = (txt.upgrade(), caption.upgrade()) else {
                return;
            };
            let value = spin.value().clamp(0.5, 3.0);
            txt.set_markup(&format!(
                "<span size=\"{}\">{string}</span>",
                (12. * 1024. * value).round() as u32
            ));
            caption.set_text(&format!(
                "{}: {:.0}% · {}",
                name(en, "Проба", "Trial"),
                value * 100.,
                name(en, "базовый образец 12 пт", "12 pt sample baseline")
            ));
        };
        update(input);
        input.connect_value_changed(update);
        view.set_child(Some(&sample_text));
        sample.append(&view);
    } else {
        let pointer = key == "cursor-size";
        let area = gtk::DrawingArea::builder()
            .content_height(80)
            .hexpand(true)
            .build();
        let draft = Rc::new(std::cell::Cell::new(input.value()));
        let val = draft.clone();
        area.set_draw_func(move |a, c, w, h| {
            let ink = a.color();
            let n = val.get();
            let _ = c.save();
            c.rectangle(0., 0., f64::from(w), f64::from(h));
            c.clip();
            if pointer {
                let s = n.clamp(8., 128.);
                c.translate(16., 5.);
                let factor = (f64::from(h) - 10.) / 128.;
                c.scale(factor, factor);
                fill(c, &ink, 1.);
                c.move_to(0., 0.);
                c.line_to(0., s);
                c.line_to(s * 0.26, s * 0.72);
                c.line_to(s * 0.47, s);
                c.line_to(s * 0.57, s * 0.94);
                c.line_to(s * 0.4, s * 0.64);
                c.line_to(s * 0.76, s * 0.63);
                c.close_path();
                let _ = c.fill();
                for i in [8., 24., 64., 128.] {
                    shape(c, &ink, (167., i, 12., 1.), 0., 1.);
                }
            } else {
                let z = n.clamp(0.25, 8.);
                c.translate(8., 5.);
                c.scale(z, z);
                shape(c, &ink, (1., 1., 95., 55.), 4., 0.14);
                c.set_font_size(11.);
                words(c, &ink, 6., 18., name(en, "Настройки", "Settings"));
                shape(c, &ink, (6., 26., 42., 4.), 1., 0.8);
            }
            let _ = c.restore();
        });
        let ca = area.downgrade();
        let caption = note.downgrade();
        let update = move |spin: &gtk::SpinButton| {
            let v = spin.value();
            draft.set(v);
            if let Some(a) = ca.upgrade() {
                a.queue_draw();
            }
            if let Some(c) = caption.upgrade() {
                c.set_text(&if pointer {
                    format!("{v:.0} px")
                } else {
                    format!("{v:.2}×")
                });
            }
        };
        update(input);
        input.connect_value_changed(update);
        sample.append(&area);
    }
    sample.append(&note);
    parent.append(&sample);
}
pub(crate) fn contrast(parent: &gtk::Box, switch: &gtk::Switch, en: bool) {
    let label = name(
        en,
        "Высокая контрастность · образец границ",
        "High contrast · example boundaries",
    );
    let area = gtk::DrawingArea::builder()
        .content_height(54)
        .hexpand(true)
        .build();
    area.add_css_class("preview-frame");
    area.update_property(&[gtk::accessible::Property::Label(label)]);
    let w = switch.downgrade();
    area.set_draw_func(move |a, c, width, _| {
        let high = w.upgrade().is_some_and(|s| s.is_active());
        let ink = if high { gdk::RGBA::WHITE } else { a.color() };
        if high {
            shape(
                c,
                &gdk::RGBA::BLACK,
                (0., 0., f64::from(width), 54.),
                0.,
                1.,
            );
        }
        fill(c, &ink, 1.);
        c.set_line_width(if high { 3. } else { 1. });
        super::rect(c, 8., 8., (f64::from(width) - 16.).max(1.), 38., 4.);
        let _ = c.stroke();
        c.set_font_size(12.);
        words(
            c,
            &ink,
            17.,
            32.,
            name(en, "Текст и граница", "Text and boundary"),
        );
    });
    let ca = area.downgrade();
    switch.connect_active_notify(move |_| {
        if let Some(a) = ca.upgrade() {
            a.queue_draw();
        }
    });
    parent.append(&widgets::text(label, "mosaic-muted"));
    parent.append(&area);
}
