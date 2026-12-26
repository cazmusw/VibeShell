//! Persistent device shortcuts and a paged, keyboard-operable gallery of live counters.
//! Both sample the same timestamped histories as the large chart (including missing data).
use super::performance::{Data, plot};
use crate::locale::t;
use gtk::prelude::*;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::{Rc, Weak},
};

pub(super) fn fmt(v: f64, unit: &str) -> String {
    let (base, prefixes): (f64, &[&str]) = match unit {
        "B" | "B/s" => (1024., &["Ki", "Mi", "Gi", "Ti", "Pi"]),
        "Hz" => (1000., &["k", "M", "G", "T"]),
        _ => return format!("{v:.1} {unit}"),
    };
    let (mut value, mut prefix) = (v, "");
    for p in prefixes {
        if value.abs() < base {
            break;
        }
        value /= base;
        prefix = *p;
    }
    format!("{value:.1} {prefix}{unit}")
}

fn category(group: &str, stream: Option<&str>) -> String {
    let group = plot::human_source(group);
    if group == "gpu" {
        return stream.map_or_else(
            || t("Источник GPU", "GPU source").to_owned(),
            |name| format!("{} · {name}", t("Источник GPU", "GPU source")),
        );
    }
    let (section, device) = group.split_once(':').unwrap_or((group, ""));
    let label = match section {
        "cpu" => "CPU",
        "memory" => t("Память", "Memory"),
        "gpu" => t("Источник GPU", "GPU source"),
        "storage" => t("Диск", "Disk"),
        "network" => t("Сеть", "Network"),
        "power" => t("Датчики и питание", "Sensors & power"),
        "io" => t("Ввод-вывод", "I/O"),
        s => s,
    };
    if device.is_empty() {
        label.into()
    } else {
        format!("{device} · {label}")
    }
}

struct Mini {
    button: gtk::Button,
    title: gtk::Label,
    value: gtk::Label,
    area: gtk::DrawingArea,
    id: Rc<RefCell<String>>,
}
impl Mini {
    fn new(picker: &gtk::DropDown, data: Weak<RefCell<Data>>) -> Self {
        let button = gtk::Button::new();
        button.add_css_class("task-resource");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        let area = gtk::DrawingArea::builder()
            .content_width(40)
            .content_height(27)
            .valign(gtk::Align::Center)
            .build();
        area.add_css_class("task-plot");
        let labels = gtk::Box::new(gtk::Orientation::Vertical, 1);
        let title = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(17)
            .build();
        let value = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(17)
            .css_classes(["mosaic-muted", "task-number"])
            .build();
        labels.append(&title);
        labels.append(&value);
        row.append(&area);
        row.append(&labels);
        button.set_child(Some(&row));
        let id = Rc::new(RefCell::new(String::new()));
        let weak = picker.downgrade();
        let k = id.clone();
        let db = data.clone();
        button.connect_clicked(move |_| {
            if let (Some(db), Some(p)) = (db.upgrade(), weak.upgrade()) {
                let idx = db.borrow().keys.iter().position(|v| v == &*k.borrow());
                if let Some(i) = idx {
                    p.set_selected(i as u32);
                }
            }
        });
        let k = id.clone();
        area.set_draw_func(move |w, c, width, height| {
            let Some(db) = data.upgrade() else { return };
            let d = db.borrow();
            let Some(s) = d.all.get(&*k.borrow()) else {
                return;
            };
            let span = 30_000;
            let Some((min, max, _)) = s.history.stats(d.last, span) else {
                return;
            };
            let (lo, hi) = super::model::limits(min, max, &s.unit, None);
            let col = w.color();
            c.set_source_rgb(col.red().into(), col.green().into(), col.blue().into());
            c.set_line_width(1.7);
            for p in plot::path(s.history.recent(d.last, span), span, width.max(1) as u32) {
                let x = 2.
                    + f64::from(width - 4)
                        * (1. - (d.last.saturating_sub(p.ms) as f64) / (span as f64));
                let y =
                    1. + f64::from(height - 2) * (1. - ((p.value - lo) / (hi - lo)).clamp(0., 1.));
                if p.start {
                    c.move_to(x, y);
                    c.line_to(x + 0.35, y)
                } else {
                    c.line_to(x, y)
                }
            }
            let _ = c.stroke();
        });
        Self {
            button,
            title,
            value,
            area,
            id,
        }
    }
    fn bind(&self, id: &str, label: &str, d: &Data, active: bool) {
        if self.id.borrow().as_str() != id {
            id.clone_into(&mut self.id.borrow_mut());
        }
        let Some(s) = d.all.get(id) else { return };
        let latest = s.history.recent(d.last, 0).last().and_then(|(_, v)| v);
        let value =
            latest.map_or_else(|| t("Нет данных", "No reading").into(), |v| fmt(v, &s.unit));
        if self.title.text().as_str() != label {
            self.title.set_text(label);
        }
        if self.value.text().as_str() != value {
            self.value.set_text(&value);
        }
        // A category title alone does not tell which counter the miniature is graphing.
        let tip = format!("{label} · {}: {value}", s.name);
        if self.button.tooltip_text().as_deref() != Some(&tip) {
            self.button.set_tooltip_text(Some(&tip));
            self.button
                .update_property(&[gtk::accessible::Property::Label(&tip)]);
        }
        if active {
            self.button.add_css_class("current-resource");
        } else {
            self.button.remove_css_class("current-resource");
        }
        let visible = super::performance::plot_visible(self.area.upcast_ref());
        if visible {
            self.area.queue_draw();
        }
    }
}

const PAGE: usize = 4;
#[derive(Clone)]
pub struct Quick {
    pub root: gtk::ScrolledWindow,
    pub deck: gtk::Expander,
    inner: Rc<State>,
}
struct State {
    data: Weak<RefCell<Data>>,
    picker: gtk::glib::WeakRef<gtk::DropDown>,
    strip: gtk::Box,
    rail: RefCell<BTreeMap<String, Mini>>,
    grid: Vec<Mini>,
    deck: gtk::glib::WeakRef<gtk::Expander>,
    group: RefCell<String>,
    page: Cell<usize>,
    prev: gtk::Button,
    next: gtk::Button,
    page_label: gtk::Label,
}
impl State {
    fn refresh(&self) {
        let (Some(db), Some(p), Some(deck)) = (
            self.data.upgrade(),
            self.picker.upgrade(),
            self.deck.upgrade(),
        ) else {
            return;
        };
        let d = db.borrow();
        let selected = d
            .keys
            .get(p.selected() as usize)
            .map(String::as_str)
            .unwrap_or("");
        let group = plot::family(selected);
        if self.group.borrow().as_str() != group {
            self.page.set(0);
            group.clone_into(&mut self.group.borrow_mut());
        }
        // One shortcut per physical source. Use active time for disks, RX for a network device,
        // utilization for a GPU, rather than silently mixing unrelated devices.
        if self.strip.is_mapped() {
            let mut candidates: BTreeMap<&str, &str> = BTreeMap::new();
            for id in &d.keys {
                let key = plot::family(id);
                let before = candidates.entry(key).or_insert(id);
                if matches!(id.as_str(), "cpu:cpu" | "memory:used")
                    || ["storage:", "gpu:", "network:"]
                        .iter()
                        .any(|p| id.starts_with(p))
                        && matches!(
                            id.rsplit(':').next(),
                            Some("busy" | "gpu_busy_percent" | "rx")
                        )
                {
                    *before = id;
                }
            }
            let mut rail = self.rail.borrow_mut();
            rail.retain(|group, c| {
                let keep = candidates.contains_key(group.as_str());
                if !keep {
                    self.strip.remove(&c.button);
                }
                keep
            });
            // Order by collector's native device order, not lexicographically by human label.
            let mut seen = BTreeSet::new();
            for id in &d.keys {
                let key = plot::family(id);
                if !seen.insert(key) {
                    continue;
                }
                let c = rail.entry(key.into()).or_insert_with(|| {
                    let c = Mini::new(&p, self.data.clone());
                    self.strip.append(&c.button);
                    c
                });
                c.bind(
                    candidates[key],
                    &category(key, d.all.get(candidates[key]).map(|s| s.name.as_str())),
                    &d,
                    key == group,
                );
            }
        }
        if !deck.is_expanded() || !deck.is_mapped() {
            return;
        }
        let keys = d
            .keys
            .iter()
            .filter(|id| plot::family(id) == group)
            .collect::<Vec<_>>();
        let pages = keys.len().div_ceil(PAGE).max(1);
        let page = self.page.get().min(pages - 1);
        self.page.set(page);
        let label = format!(
            "{} · {} / {}",
            category(group, d.all.get(selected).map(|s| s.name.as_str())),
            page + 1,
            pages
        );
        if self.page_label.text().as_str() != label {
            self.page_label.set_text(&label);
        }
        self.prev.set_sensitive(page > 0);
        self.next.set_sensitive(page + 1 < pages);
        for (i, c) in self.grid.iter().enumerate() {
            let key = keys.get(page * PAGE + i);
            c.button.set_visible(key.is_some());
            if let Some(key) = key {
                c.bind(key, &d.all[*key].name, &d, selected == *key);
            }
        }
    }
}
impl Quick {
    pub(super) fn new(picker: &gtk::DropDown, data: &Rc<RefCell<Data>>) -> Self {
        let strip = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let root = gtk::ScrolledWindow::builder()
            .width_request(152)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .child(&strip)
            .build();
        root.add_css_class("task-resource-rail");
        let deck = gtk::Expander::builder()
            .label(t("Графики устройства", "Device graphs"))
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let page_label = gtk::Label::builder()
            .hexpand(true)
            .xalign(0.)
            .css_classes(["mosaic-muted"])
            .build();
        bar.append(&page_label);
        let prev = gtk::Button::from_icon_name("go-previous-symbolic");
        let next = gtk::Button::from_icon_name("go-next-symbolic");
        for (btn, txt) in [
            (&prev, t("Предыдущие графики", "Previous graphs")),
            (&next, t("Следующие графики", "Next graphs")),
        ] {
            btn.set_tooltip_text(Some(txt));
            btn.update_property(&[gtk::accessible::Property::Label(txt)]);
            bar.append(btn);
        }
        body.append(&bar);
        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .min_children_per_line(1)
            .max_children_per_line(4)
            .homogeneous(true)
            .build();
        let mut grid = Vec::new();
        for _ in 0..PAGE {
            let c = Mini::new(picker, Rc::downgrade(data));
            flow.insert(&c.button, -1);
            grid.push(c);
        }
        body.append(&flow);
        deck.set_child(Some(&body));
        let inner = Rc::new(State {
            data: Rc::downgrade(data),
            picker: picker.downgrade(),
            strip,
            rail: Default::default(),
            grid,
            deck: deck.downgrade(),
            group: Default::default(),
            page: Default::default(),
            prev: prev.clone(),
            next: next.clone(),
            page_label,
        });
        for (button, forward) in [(&prev, false), (&next, true)] {
            let weak = Rc::downgrade(&inner);
            button.connect_clicked(move |_| {
                if let Some(s) = weak.upgrade() {
                    s.page.set(if forward {
                        s.page.get().saturating_add(1)
                    } else {
                        s.page.get().saturating_sub(1)
                    });
                    s.refresh();
                }
            });
        }
        let weak = Rc::downgrade(&inner);
        deck.connect_expanded_notify(move |_| {
            if let Some(s) = weak.upgrade() {
                s.refresh();
            }
        });
        let weak = Rc::downgrade(&inner);
        picker.connect_selected_notify(move |_| {
            if let Some(s) = weak.upgrade() {
                s.refresh();
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.strip.connect_map(move |_| {
            if let Some(s) = weak.upgrade() {
                s.refresh();
            }
        });
        let weak = Rc::downgrade(&inner);
        root.vadjustment().connect_value_changed(move |_| {
            if let Some(s) = weak.upgrade() {
                s.refresh();
            }
        });
        Self { inner, root, deck }
    }
    pub(super) fn refresh(&self) {
        self.inner.refresh();
    }
}
