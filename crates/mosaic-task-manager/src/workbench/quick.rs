use crate::{locale::t, metrics::Telemetry};
use gtk::prelude::*;
use std::{cell::RefCell, collections::VecDeque, rc::Rc};
#[derive(Clone)]
pub struct Quick {
    pub root: gtk::ScrolledWindow,
    entries: Vec<Card>,
}
#[derive(Clone)]
struct Card {
    button: gtk::Button,
    txt: gtk::Label,
    graph: gtk::DrawingArea,
    samples: Rc<RefCell<VecDeque<Option<f64>>>>,
    index: Rc<std::cell::Cell<Option<u32>>>,
    kind: &'static str,
}
fn match_series(kind: &str, id: &str, unit: &str) -> bool {
    match kind {
        "cpu" => id == "cpu:cpu",
        "ram" => id == "memory:used",
        "swap" => id == "memory:swap",
        "gpu" => {
            id.starts_with("gpu:")
                && (id.ends_with(":busy")
                    || id.ends_with(":gpu_busy_percent")
                    || id.ends_with(":utilization")
                    || id.ends_with(":3d"))
        }
        "vram" => {
            id.starts_with("gpu:")
                && (id.ends_with(":vram_used")
                    || id.ends_with(":mem_info_vram_used")
                    || id.ends_with(":vram"))
        }
        "disk" => id.starts_with("storage:") && id.ends_with(":read"),
        "ethernet" => {
            id.starts_with("network:")
                && id.ends_with(":rx")
                && !id.contains(":wl")
                && !id.contains(":lo:")
        }
        "wifi" => id.starts_with("network:wl") && id.ends_with(":rx"),
        "temp" => unit == "°C",
        "power" => unit == "W",
        _ => false,
    }
}
pub(super) fn fmt(v: f64, unit: &str) -> String {
    if unit == "B" || unit == "B/s" {
        let mut v = v;
        let mut s = "";
        for m in ["Ki", "Mi", "Gi", "Ti"] {
            if v.abs() < 1024. {
                break;
            }
            v /= 1024.;
            s = m;
        }
        return format!("{v:.1} {s}{unit}");
    }
    format!("{v:.1} {unit}")
}
impl Quick {
    pub fn new(picker: &gtk::DropDown) -> Self {
        let strip = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let mut entries = Vec::new();
        for (kind, title) in [
            ("cpu", "CPU"),
            ("ram", "RAM"),
            ("swap", "Swap"),
            ("gpu", "GPU"),
            ("vram", "VRAM"),
            ("disk", t("Накопитель", "Storage")),
            ("ethernet", "Ethernet"),
            ("wifi", "Wi-Fi"),
            ("temp", t("Температура", "Temperature")),
            ("power", t("Питание", "Power")),
        ] {
            let button = gtk::Button::new();
            button.add_css_class("task-resource");
            let cell = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let graph = gtk::DrawingArea::builder()
                .content_width(40)
                .content_height(27)
                .valign(gtk::Align::Center)
                .build();
            graph.add_css_class("task-plot");
            let labels = gtk::Box::new(gtk::Orientation::Vertical, 2);
            let header = gtk::Label::builder().label(title).xalign(0.).build();
            let txt = gtk::Label::builder()
                .label("—")
                .xalign(0.)
                .css_classes(["mosaic-muted"])
                .build();
            labels.append(&header);
            labels.append(&txt);
            cell.append(&graph);
            cell.append(&labels);
            button.set_child(Some(&cell));
            strip.append(&button);
            let samples = Rc::new(RefCell::new(VecDeque::<Option<f64>>::new()));
            let history = samples.clone();
            graph.set_draw_func(move |w, c, width, height| {
                let h = history.borrow();
                let vals = h.iter().filter_map(|v| *v);
                let max = vals.clone().fold(0., f64::max);
                let min = vals.fold(max, f64::min);
                let col = w.color();
                c.set_source_rgb(col.red() as f64, col.green() as f64, col.blue() as f64);
                c.set_line_width(1.6);
                let mut contiguous = false;
                for (i, value) in h.iter().enumerate() {
                    if let Some(value) = value {
                        let x = 2. + (width - 4) as f64 * i as f64 / (h.len().max(2) - 1) as f64;
                        let y = if max > min {
                            f64::from(height - 2)
                                - f64::from(height - 4) * (value - min) / (max - min)
                        } else {
                            f64::from(height) / 2.
                        };
                        if contiguous {
                            c.line_to(x, y);
                        } else {
                            c.move_to(x, y);
                            c.line_to(x + 0.5, y);
                        }
                        contiguous = true;
                    } else {
                        contiguous = false;
                    }
                }
                let _ = c.stroke();
            });
            let index = Rc::new(std::cell::Cell::new(None));
            let idx = index.clone();
            let weak = picker.downgrade();
            button.connect_clicked(move |_| {
                if let (Some(p), Some(i)) = (weak.upgrade(), idx.get()) {
                    p.set_selected(i);
                }
            });
            button.set_visible(false);
            entries.push(Card {
                button,
                txt,
                graph,
                samples,
                index,
                kind,
            });
        }
        let root = gtk::ScrolledWindow::builder()
            .width_request(155)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .child(&strip)
            .build();
        root.add_css_class("task-resource-rail");
        for card in &entries {
            let weak = card.button.downgrade();
            let index = card.index.clone();
            picker.connect_selected_notify(move |s| {
                if let Some(b) = weak.upgrade() {
                    mark_current(&b, index.get() == Some(s.selected()));
                }
            });
        }
        Self { root, entries }
    }
    pub fn break_history(&self) {
        for c in &self.entries {
            let mut h = c.samples.borrow_mut();
            if h.len() >= 45 {
                h.pop_front();
            }
            h.push_back(None);
        }
    }
    pub fn update(&self, tel: &Telemetry, selected: u32) {
        for c in &self.entries {
            if let Some((idx, s)) = tel
                .series
                .iter()
                .take(512)
                .enumerate()
                .find(|(_, s)| match_series(c.kind, &s.id, s.unit))
            {
                c.index.set(Some(idx as u32));
                mark_current(&c.button, selected == idx as u32);
                c.button.set_visible(true);
                let val = s
                    .value
                    .map(|v| fmt(v, s.unit))
                    .unwrap_or_else(|| "—".into());
                if c.txt.text().as_str() != val {
                    c.txt.set_text(&val);
                }
                c.button
                    .set_tooltip_text(Some(&super::translate::field(&s.label)));
                let mut h = c.samples.borrow_mut();
                if h.len() >= 45 {
                    h.pop_front();
                }
                h.push_back(s.value);
                drop(h);
                if c.root_visible() {
                    c.graph.queue_draw();
                }
            } else {
                c.button.set_visible(false);
                c.index.set(None);
                c.samples.borrow_mut().clear();
            }
        }
    }
}
fn mark_current(button: &gtk::Button, selected: bool) {
    if selected {
        button.add_css_class("current-resource");
    } else {
        button.remove_css_class("current-resource");
    }
}
impl Card {
    fn root_visible(&self) -> bool {
        self.button.is_mapped()
    }
}
