use super::{Charts, RANGES};
use crate::locale::t;
use gtk::prelude::*;
use std::{cell::RefCell, rc::Rc};

pub(super) fn install(ch: &Charts) {
    let graph = &ch.canvas;
    graph.set_focusable(true);
    graph.update_property(&[gtk::accessible::Property::Description(t(
        "Стрелки влево и вправо: соседние измерения. Home и End: первое и последнее.",
        "Left and Right inspect adjacent readings. Home and End select the oldest and newest.",
    ))]);
    let key = gtk::EventControllerKey::new();
    let picker = ch.picker.downgrade();
    let range = ch.range.downgrade();
    let data = ch.data.clone();
    let g = graph.downgrade();
    let point = ch.inspection.downgrade();
    let mark = ch.cursor.clone();
    let cursor: Rc<RefCell<Option<(String, u64)>>> = Default::default();
    key.connect_key_pressed(move |_, k, _, _| {
        use gtk::gdk::Key;
        if !matches!(k, Key::Home | Key::End | Key::Left | Key::Right) {
            return gtk::glib::Propagation::Proceed;
        }
        let (Some(g), Some(p), Some(r)) = (g.upgrade(), picker.upgrade(), range.upgrade()) else {
            return gtk::glib::Propagation::Proceed;
        };
        let d = data.borrow();
        let Some(name) = d.keys.get(p.selected() as usize) else {
            return gtk::glib::Propagation::Proceed;
        };
        let Some(s) = d.all.get(name) else {
            return gtk::glib::Propagation::Proceed;
        };
        let span = RANGES.get(r.selected() as usize).copied().unwrap_or(60_000);
        let pts: Vec<_> = s.history.recent(d.last, span).collect();
        if pts.is_empty() {
            g.announce(
                t("Нет измерений", "No samples"),
                gtk::AccessibleAnnouncementPriority::Medium,
            );
            return gtk::glib::Propagation::Stop;
        }
        let mut cursor = cursor.borrow_mut();
        let at = cursor
            .as_ref()
            .filter(|(id, _)| id == name)
            .map(|(_, ms)| pts.partition_point(|(t, _)| t < ms).min(pts.len() - 1))
            .unwrap_or(pts.len() - 1);
        let which = match k {
            Key::Home => 0,
            Key::End => pts.len() - 1,
            Key::Left => at.saturating_sub(1),
            _ => at.saturating_add(1).min(pts.len() - 1),
        };
        let (ms, v) = pts[which];
        let text = format!(
            "{} · {} {} · {}",
            s.name,
            d.last.saturating_sub(ms) / 1000,
            t("с назад", "s ago"),
            v.map_or_else(
                || t("нет измерения", "no reading").to_owned(),
                |v| super::super::quick::fmt(v, &s.unit)
            )
        );
        *cursor = Some((name.clone(), ms));
        mark.set(Some(ms));
        g.queue_draw();
        if let Some(label) = point.upgrade() {
            label.set_text(&text);
            label.set_visible(true);
        }
        g.update_property(&[gtk::accessible::Property::Description(&text)]);
        g.set_tooltip_text(Some(&text));
        g.announce(&text, gtk::AccessibleAnnouncementPriority::Medium);
        gtk::glib::Propagation::Stop
    });
    graph.add_controller(key);
}
