use gtk::prelude::*;
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

pub(super) struct Meter {
    value: gtk::Label,
    pub(super) detail: gtk::Label,
    pub(super) graph: gtk::DrawingArea,
    history: Rc<RefCell<VecDeque<f64>>>,
}

impl Meter {
    pub(super) fn new(parent: &gtk::Box, title: &str, color: (f64, f64, f64), fixed: bool) -> Self {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 3);
        card.add_css_class("meter");
        let caption = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let name = gtk::Label::builder()
            .label(title)
            .xalign(0.)
            .hexpand(true)
            .build();
        name.add_css_class("metric-name");
        let value = gtk::Label::new(Some("—"));
        value.add_css_class("metric-value");
        caption.append(&name);
        caption.append(&value);
        card.append(&caption);
        let graph = gtk::DrawingArea::builder()
            .content_height(40)
            .hexpand(true)
            .build();
        card.append(&graph);
        let detail = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        detail.add_css_class("metric-detail");
        card.append(&detail);
        parent.append(&card);
        let history = Rc::new(RefCell::new(VecDeque::<f64>::new()));
        graph.set_draw_func({
            let values = history.clone();
            move |_, ctx, w, h| {
                let values = values.borrow();
                let (w, h) = (w as f64, h as f64);
                let (r, g, b) = color;
                ctx.set_line_width(1.);
                ctx.set_source_rgba(r, g, b, 0.12);
                for i in 1..=3 {
                    let y = (h * i as f64 / 4.).floor() + 0.5;
                    ctx.move_to(0., y);
                    ctx.line_to(w, y);
                }
                let _ = ctx.stroke();
                if values.is_empty() {
                    return;
                }
                let scale = if fixed {
                    100.
                } else {
                    values.iter().copied().fold(1024., f64::max) * 1.12
                };
                let step = w / (values.len().max(2) - 1) as f64;
                let start = if values.len() == 1 { w } else { 0. };
                for (i, v) in values.iter().enumerate() {
                    let x = start + step * i as f64;
                    let y = h - 2. - (h - 4.) * (v / scale).clamp(0., 1.);
                    if i == 0 {
                        ctx.move_to((x - 3.).max(0.), y);
                    }
                    ctx.line_to(x, y);
                }
                ctx.set_line_width(1.7);
                ctx.set_source_rgb(r, g, b);
                let _ = ctx.stroke_preserve();
                ctx.line_to(w, h);
                ctx.line_to(start, h);
                ctx.set_source_rgba(r, g, b, 0.18);
                let _ = ctx.fill();
            }
        });
        Self {
            value,
            detail,
            graph,
            history,
        }
    }

    pub(super) fn set(&self, point: Option<f64>, value: String, detail: String) {
        self.value.set_text(&value);
        self.detail.set_text(&detail);
        self.detail.set_tooltip_text(Some(&detail));
        let mut history = self.history.borrow_mut();
        if let Some(point) = point {
            if history.len() == 60 {
                history.pop_front();
            }
            history.push_back(point);
        } else {
            history.clear();
        }
        self.graph.queue_draw();
    }
}
