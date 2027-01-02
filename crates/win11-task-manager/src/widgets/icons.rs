//! Compact deterministic app icons (rounded Fluent tile + monogram).

use gtk::prelude::*;

const PALETTE: [(u8, u8, u8); 12] = [
    (0, 120, 215),
    (102, 72, 205),
    (0, 153, 145),
    (216, 87, 45),
    (205, 44, 118),
    (46, 140, 62),
    (185, 119, 12),
    (52, 110, 180),
    (138, 76, 180),
    (38, 145, 175),
    (196, 68, 68),
    (80, 96, 116),
];

fn hash(s: &str) -> usize {
    let mut h = 2166136261u32;
    for b in s.as_bytes() {
        h ^= u32::from(*b);
        h = h.wrapping_mul(16777619);
    }
    h as usize
}

pub struct AppIcon {
    pub widget: gtk::Overlay,
    tile: gtk::DrawingArea,
    color: std::rc::Rc<std::cell::Cell<usize>>,
    label: gtk::Label,
}

impl AppIcon {
    pub fn new(size: i32) -> Self {
        let overlay = gtk::Overlay::new();
        overlay.set_size_request(size, size);
        overlay.set_hexpand(false);
        overlay.set_valign(gtk::Align::Center);
        let color = std::rc::Rc::new(std::cell::Cell::new(0));
        let index = color.clone();
        let bg = gtk::DrawingArea::builder()
            .content_width(size)
            .content_height(size)
            .build();
        bg.set_draw_func(move |_, c, w, h| {
            let r = 4.0;
            let color = PALETTE[index.get()];
            c.set_source_rgb(
                f64::from(color.0) / 255.0,
                f64::from(color.1) / 255.0,
                f64::from(color.2) / 255.0,
            );
            rounded_rect(c, 0.5, 0.5, w as f64 - 1.0, h as f64 - 1.0, r);
            let _ = c.fill();
        });
        overlay.set_child(Some(&bg));
        let label = gtk::Label::new(None);
        label.add_css_class("app-letter");
        overlay.add_overlay(&label);
        Self {
            widget: overlay,
            tile: bg,
            color,
            label,
        }
    }
    pub fn update(&self, name: &str) {
        let index = hash(&name.to_ascii_lowercase()) % PALETTE.len();
        if self.color.replace(index) != index {
            self.tile.queue_draw();
        }
        let letter: String = name
            .chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_else(|| "•".into());
        if self.label.label().as_str() != letter {
            self.label.set_label(&letter);
        }
    }
}

fn rounded_rect(c: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    c.new_sub_path();
    c.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
    c.arc(x + w - r, y + h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
    c.arc(
        x + r,
        y + h - r,
        r,
        std::f64::consts::FRAC_PI_2,
        std::f64::consts::PI,
    );
    c.arc(
        x + r,
        y + r,
        r,
        std::f64::consts::PI,
        3.0 * std::f64::consts::FRAC_PI_2,
    );
    c.close_path();
}
