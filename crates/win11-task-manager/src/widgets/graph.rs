//! Real-time Fluent area/line graphs rendered with Cairo.

use crate::theme::Palette;
use gtk::prelude::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

#[derive(Clone)]
struct GraphState {
    series: Vec<Vec<f64>>,
    colors: Vec<(f64, f64, f64)>,
    bg: (f64, f64, f64),
    grid: (f64, f64, f64),
    default_color: (f64, f64, f64),
    max: Option<f64>,
    hover: Option<f64>,
    spark: bool,
}

#[derive(Clone)]
pub struct Graph {
    pub widget: gtk::DrawingArea,
    state: Rc<RefCell<GraphState>>,
}

fn rgb((r, g, b): (u8, u8, u8)) -> (f64, f64, f64) {
    (f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0)
}

fn parse_hex(s: &str) -> (f64, f64, f64) {
    let s = s.trim_start_matches('#');
    if s.len() != 6 {
        return (0.0, 0.4, 0.75);
    }
    rgb((
        u8::from_str_radix(&s[0..2], 16).unwrap_or(0),
        u8::from_str_radix(&s[2..4], 16).unwrap_or(0),
        u8::from_str_radix(&s[4..6], 16).unwrap_or(0),
    ))
}

impl Graph {
    pub fn new(palette: &Palette, spark: bool) -> Self {
        let line = parse_hex(&palette.graph_line);
        let state = Rc::new(RefCell::new(GraphState {
            series: Vec::new(),
            colors: vec![line],
            bg: parse_hex(&palette.graph_bg),
            grid: parse_hex(&palette.graph_grid),
            default_color: line,
            max: None,
            hover: None,
            spark,
        }));
        let widget = gtk::DrawingArea::builder()
            .hexpand(!spark)
            .vexpand(false)
            .content_width(if spark { 62 } else { 320 })
            .content_height(if spark { 34 } else { 290 })
            .halign(if spark { gtk::Align::Start } else { gtk::Align::Fill })
            .valign(gtk::Align::Start)
            .build();
        widget.set_draw_func({
            let state = state.clone();
            move |_, c, width, height| {
                let st = state.borrow();
                draw(&st, c, width as f64, height as f64);
            }
        });
        if !spark {
            let motion = gtk::EventControllerMotion::new();
            let st = state.clone();
            let w = widget.clone();
            motion.connect_motion(move |_, x, y| {
                let mut s = st.borrow_mut();
                s.hover = if y >= 0.0 && x >= 0.0 { Some(x) } else { None };
                drop(s);
                w.queue_draw();
            });
            let st = state.clone();
            let w = widget.clone();
            motion.connect_leave(move |_| {
                st.borrow_mut().hover = None;
                w.queue_draw();
            });
            widget.add_controller(motion);
        }
        Self { widget, state }
    }

    pub fn set_series(&self, series: Vec<VecDeque<f64>>, max: Option<f64>) {
        let mut st = self.state.borrow_mut();
        st.series = series.into_iter().map(|v| v.into_iter().collect()).collect();
        st.max = max;
        drop(st);
        self.widget.queue_draw();
    }

    pub fn set_colors(&self, colors: Vec<String>) {
        let mut st = self.state.borrow_mut();
        st.colors = colors.iter().map(|s| parse_hex(s)).collect();
        if st.colors.is_empty() {
            let c = st.default_color;
            st.colors.push(c);
        }
        drop(st);
        self.widget.queue_draw();
    }

    pub fn set_palette(&self, palette: &Palette) {
        let mut st = self.state.borrow_mut();
        st.bg = parse_hex(&palette.graph_bg);
        st.grid = parse_hex(&palette.graph_grid);
        st.default_color = parse_hex(&palette.graph_line);
        if st.colors.is_empty() {
            let c = st.default_color;
            st.colors.push(c);
        }
        drop(st);
        self.widget.queue_draw();
    }
}

fn draw(st: &GraphState, c: &gtk::cairo::Context, w: f64, h: f64) {
    if w <= 2.0 || h <= 2.0 {
        return;
    }
    // Background
    c.set_source_rgb(st.bg.0, st.bg.1, st.bg.2);
    c.rectangle(0.0, 0.0, w, h);
    let _ = c.fill();

    // Grid
    c.set_source_rgba(st.grid.0, st.grid.1, st.grid.2, if st.spark { 0.9 } else { 1.0 });
    c.set_line_width(1.0);
    if st.spark {
        for k in 1..2 {
            let x = (w * k as f64 / 2.0).round() + 0.5;
            c.move_to(x, 0.0);
            c.line_to(x, h);
        }
        let y = (h / 2.0).round() + 0.5;
        c.move_to(0.0, y);
        c.line_to(w, y);
        let _ = c.stroke();
    } else {
        for k in 0..=10 {
            let x = (w * k as f64 / 10.0).round().clamp(0.5, w - 0.5) + 0.0;
            c.move_to(x, 0.0);
            c.line_to(x, h);
        }
        for k in 0..=10 {
            let y = (h * k as f64 / 10.0).round().clamp(0.5, h - 0.5);
            c.move_to(0.0, y);
            c.line_to(w, y);
        }
        let _ = c.stroke();
    }

    let mut ymax = st.max.unwrap_or(0.0);
    if st.max.is_none() {
        for s in &st.series {
            for &v in s {
                ymax = ymax.max(v);
            }
        }
        if ymax <= 0.0 {
            ymax = 1.0;
        } else {
            ymax *= 1.15;
        }
    }
    let ymax = ymax.max(1e-6);
    let steps = 60.0;

    for (idx, values) in st.series.iter().enumerate() {
        if values.is_empty() {
            continue;
        }
        let color = st.colors.get(idx).copied().unwrap_or(st.default_color);
        let n = values.len();
        let offset = (steps as usize).saturating_sub(n);
        let dx = offset as f64 / (steps - 1.0) * w;
        let point = |i: usize| -> (f64, f64) {
            let x = dx + w * (i as f64 / (steps - 1.0));
            let v = values[i].clamp(0.0, ymax);
            let y = h * (1.0 - v / ymax);
            (x, y)
        };
        // Area fill for the first series
        if idx == 0 {
            let grad = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
            let top = if st.spark { 0.55 } else { 0.52 };
            grad.add_color_stop_rgba(0.0, color.0, color.1, color.2, top);
            grad.add_color_stop_rgba(1.0, color.0, color.1, color.2, 0.22);
            c.move_to(dx, h);
            for i in 0..n {
                let (x, y) = point(i);
                c.line_to(x, y);
            }
            c.line_to(w, h);
            c.close_path();
            let _ = c.set_source(&grad);
            let _ = c.fill();
        }
        c.set_source_rgb(color.0, color.1, color.2);
        c.set_line_width(if st.spark { 1.3 } else { 1.8 });
        for i in 0..n {
            let (x, y) = point(i);
            if i == 0 {
                c.move_to(x, y);
            } else {
                c.line_to(x, y);
            }
        }
        let _ = c.stroke();
    }

    if let Some(hx) = st.hover.filter(|_| !st.spark) {
        c.set_source_rgba(1.0, 1.0, 1.0, 0.35);
        c.set_line_width(1.0);
        c.move_to(hx.round() + 0.5, 0.0);
        c.line_to(hx.round() + 0.5, h);
        let _ = c.stroke();
        if let Some(first) = st.series.first()
            && !first.is_empty()
        {
            let idx = ((hx / w) * (60.0 - 1.0)).round().clamp(0.0, 59.0) as usize;
            let at = idx.saturating_sub(60usize.saturating_sub(first.len()));
            let val = first.get(at).copied().unwrap_or(0.0);
            let label = format!("{val:.1}");
            c.set_source_rgb(st.bg.0 * 0.65, st.bg.1 * 0.65, st.bg.2 * 0.65);
            let tw = c.text_extents(&label).map(|e| e.width()).unwrap_or(24.0);
            let bx = (hx - tw - 12.0).max(2.0);
            c.rectangle(bx, 2.0, tw + 8.0, 16.0);
            let _ = c.fill();
            c.set_source_rgb(1.0, 1.0, 1.0);
            c.move_to(bx + 4.0, 14.0);
            let _ = c.show_text(&label);
        }
    }
}
