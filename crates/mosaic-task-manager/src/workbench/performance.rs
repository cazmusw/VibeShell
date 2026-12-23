use super::model::SeriesHistory;
use crate::{locale::t, metrics::Telemetry};
use gtk::{gio, glib, prelude::*};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, time::Instant};
const RANGES: [u64; 5] = [30_000, 60_000, 300_000, 900_000, 3_600_000];
#[derive(Default)]
struct Stream {
    name: String,
    unit: String,
    history: SeriesHistory,
}
struct Data {
    last: u64,
    all: BTreeMap<String, Stream>,
    keys: Vec<String>,
}
#[derive(Clone)]
pub struct Charts {
    pub root: gtk::Box,
    picker: gtk::DropDown,
    range: gtk::DropDown,
    manual: gtk::SpinButton,
    canvas: gtk::DrawingArea,
    summary: gtk::Label,
    memory: gtk::ProgressBar,
    data: Rc<RefCell<Data>>,
    origin: Instant,
    quick: super::quick::Quick,
}
impl Charts {
    pub fn new(window: &gtk::ApplicationWindow) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        root.add_css_class("task-body");
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        tools.add_css_class("task-tools");
        let picker = gtk::DropDown::from_strings(&[]);
        picker.set_enable_search(true);
        picker.set_hexpand(true);
        let cap = t("Измеряемый ресурс", "Resource");
        picker.set_tooltip_text(Some(cap));
        picker.update_property(&[gtk::accessible::Property::Label(cap)]);
        let range = gtk::DropDown::from_strings(&[
            t("30 с", "30 s"),
            t("1 мин", "1 min"),
            t("5 мин", "5 min"),
            t("15 мин", "15 min"),
            t("1 ч", "1 h"),
        ]);
        range.set_selected(1);
        let cap = t("Интервал графика", "Chart time range");
        range.set_tooltip_text(Some(cap));
        range.update_property(&[gtk::accessible::Property::Label(cap)]);
        let export = gtk::Button::from_icon_name("document-save-as-symbolic");
        let cap = t("Сохранить измерения в CSV", "Export readings to CSV");
        export.set_tooltip_text(Some(cap));
        export.update_property(&[gtk::accessible::Property::Label(cap)]);
        tools.append(&picker);
        tools.append(&range);
        tools.append(&export);
        root.append(&tools);
        let card = gtk::Box::new(gtk::Orientation::Vertical, 8);
        card.add_css_class("mosaic-card");
        card.add_css_class("task-card");
        let cap = t("История измерений", "Measurement history");
        let title = gtk::Label::builder()
            .label(cap)
            .xalign(0.)
            .css_classes(["mosaic-section-title"])
            .build();
        card.append(&title);
        let canvas = gtk::DrawingArea::builder()
            .content_height(190)
            .hexpand(true)
            .vexpand(true)
            .build();
        canvas.add_css_class("task-plot");
        canvas.update_property(&[gtk::accessible::Property::Label(cap)]);
        card.append(&canvas);
        let summary = gtk::Label::builder()
            .wrap(true)
            .xalign(0.)
            .selectable(true)
            .build();
        card.append(&summary);
        let memory = gtk::ProgressBar::new();
        memory.set_show_text(true);
        memory.set_visible(false);
        memory.update_property(&[gtk::accessible::Property::Label(t(
            "Распределение памяти",
            "Memory distribution",
        ))]);
        card.append(&memory);
        let quick = super::quick::Quick::new(&picker);
        let middle = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        middle.set_vexpand(true);
        middle.append(&quick.root);
        card.set_hexpand(true);
        middle.append(&card);
        root.append(&middle);
        let lower = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let limit = gtk::CheckButton::with_label(t("Фиксировать шкалу", "Fixed scale"));
        let manual = gtk::SpinButton::with_range(0.01, 1e15, 1.);
        manual.set_numeric(true);
        manual.set_value(100.);
        manual.set_sensitive(false);
        let cap = t("Верхняя граница шкалы", "Maximum value");
        manual.set_tooltip_text(Some(cap));
        manual.update_property(&[gtk::accessible::Property::Label(cap)]);
        lower.append(&limit);
        lower.append(&manual);
        root.append(&lower);
        let result = Self {
            root,
            picker,
            range,
            manual,
            canvas,
            summary,
            memory,
            data: Rc::new(RefCell::new(Data {
                last: 0,
                all: BTreeMap::new(),
                keys: vec![],
            })),
            origin: Instant::now(),
            quick,
        };
        let selected = result.picker.downgrade();
        let range = result.range.downgrade();
        let manual = result.manual.downgrade();
        let data = result.data.clone();
        result.canvas.set_draw_func(move |w, c, width, height| {
            let (Some(sel), Some(range), Some(m)) =
                (selected.upgrade(), range.upgrade(), manual.upgrade())
            else {
                return;
            };
            let d = data.borrow();
            let Some(s) = d
                .keys
                .get(sel.selected() as usize)
                .and_then(|id| d.all.get(id))
            else {
                return;
            };
            let span = RANGES
                .get(range.selected() as usize)
                .copied()
                .unwrap_or(60_000);
            let span = span.min(d.last.max(1));
            let cutoff = d.last.saturating_sub(span);
            let companion = d
                .keys
                .get(sel.selected() as usize)
                .and_then(|k| pair(k))
                .and_then(|k| d.all.get(&k));
            let max = if m.is_sensitive() {
                m.value()
            } else {
                s.history.stats(d.last, span).map_or(1., |(_, max, _)| {
                    let max = max.max(
                        companion
                            .and_then(|s| s.history.stats(d.last, span))
                            .map_or(0., |(_, max, _)| max),
                    );
                    if s.unit == "%" {
                        100f64.max(max)
                    } else {
                        (max * 1.08).max(0.0001)
                    }
                })
            };
            let (width, height) = (f64::from(width).max(1.), f64::from(height).max(1.));
            let color = w.color();
            let (r, g, b) = (
                f64::from(color.red()),
                f64::from(color.green()),
                f64::from(color.blue()),
            );
            c.set_source_rgba(r, g, b, 0.2);
            c.set_line_width(1.);
            for k in 1..=4 {
                let y = height * k as f64 / 4. - 0.5;
                c.move_to(0., y);
                c.line_to(width, y);
            }
            let _ = c.stroke();
            c.set_source_rgb(r, g, b);
            c.set_line_width(2.);
            for (stream, dashed) in
                std::iter::once((s, false)).chain(companion.map(|other| (other, true)))
            {
                c.set_dash(if dashed { &[5., 4.] } else { &[] }, 0.);
                let mut contiguous = false;
                for (ms, v) in stream.history.recent(d.last, span) {
                    match v {
                        Some(v) => {
                            let x = width * (ms.saturating_sub(cutoff) as f64) / (span as f64);
                            let y = (height - 2.) * (1. - (v / max).clamp(0., 1.)) + 1.;
                            if contiguous {
                                c.line_to(x, y)
                            } else {
                                c.move_to(x, y);
                                c.line_to(x + 0.5, y);
                            }
                            contiguous = true;
                        }
                        None => contiguous = false,
                    }
                }
                let _ = c.stroke();
            }
        });
        for dropdown in [&result.picker, &result.range] {
            let graph = result.canvas.downgrade();
            let note = result.summary.downgrade();
            let picker = result.picker.downgrade();
            let range = result.range.downgrade();
            let data = result.data.clone();
            dropdown.connect_selected_notify(move |_| {
                if let (Some(g), Some(n), Some(p), Some(r)) = (
                    graph.upgrade(),
                    note.upgrade(),
                    picker.upgrade(),
                    range.upgrade(),
                ) {
                    summarize(&n, &data.borrow(), p.selected(), r.selected());
                    g.queue_draw();
                }
            });
        }
        let graph = result.canvas.downgrade();
        let spin = result.manual.downgrade();
        limit.connect_toggled(move |b| {
            if let (Some(g), Some(s)) = (graph.upgrade(), spin.upgrade()) {
                s.set_sensitive(b.is_active());
                g.queue_draw();
            }
        });
        let g = result.canvas.downgrade();
        result.manual.connect_value_changed(move |_| {
            if let Some(g) = g.upgrade() {
                g.queue_draw();
            }
        });
        let motion = gtk::EventControllerMotion::new();
        let g = result.canvas.downgrade();
        let pick = result.picker.downgrade();
        let r = result.range.downgrade();
        let data = result.data.clone();
        motion.connect_motion(move |_, x, _| {
            let (Some(g), Some(p), Some(r)) = (g.upgrade(), pick.upgrade(), r.upgrade()) else {
                return;
            };
            let d = data.borrow();
            let Some(s) = d.keys.get(p.selected() as usize).and_then(|k| d.all.get(k)) else {
                return;
            };
            let span = RANGES.get(r.selected() as usize).copied().unwrap_or(60_000);
            let span = span.min(d.last.max(1));
            let ms = d
                .last
                .saturating_sub(span)
                .saturating_add((x / f64::from(g.width().max(1)) * span as f64) as u64);
            let label = s
                .history
                .recent(d.last, span)
                .min_by_key(|(t, _)| t.abs_diff(ms))
                .map(|(when, v)| {
                    format!(
                        "{} {} · {}",
                        d.last.saturating_sub(when) / 1000,
                        t("с назад", "s ago"),
                        v.map_or_else(|| "—".into(), |v| super::quick::fmt(v, &s.unit))
                    )
                });
            g.set_tooltip_text(label.as_deref());
        });
        result.canvas.add_controller(motion);
        let weak = window.downgrade();
        let picker = result.picker.downgrade();
        let rr = result.range.downgrade();
        let data = result.data.clone();
        export.connect_clicked(move |_| {
            let (Some(win), Some(p), Some(r)) = (weak.upgrade(), picker.upgrade(), rr.upgrade())
            else {
                return;
            };
            let csv = {
                let d = data.borrow();
                let Some(s) = d.keys.get(p.selected() as usize).and_then(|k| d.all.get(k)) else {
                    return;
                };
                let span = RANGES.get(r.selected() as usize).copied().unwrap_or(60_000);
                let mut csv = String::from("elapsed_ms,value,unit\n");
                for (ms, v) in s.history.recent(d.last, span) {
                    csv.push_str(&format!(
                        "{ms},{},{}\n",
                        v.map(|v| v.to_string()).unwrap_or_default(),
                        s.unit
                    ));
                }
                csv
            };
            glib::spawn_future_local(async move {
                let dialog = gtk::FileDialog::builder()
                    .title(t("Сохранить измерения", "Save readings"))
                    .initial_name("mosaic-metrics.csv")
                    .build();
                if let Ok(file) = dialog.save_future(Some(&win)).await
                    && let Err((_, err)) = file
                        .replace_contents_future(
                            csv.into_bytes(),
                            None,
                            false,
                            gio::FileCreateFlags::NONE,
                        )
                        .await
                {
                    gtk::AlertDialog::builder()
                        .message(t("Не удалось сохранить CSV", "Could not save CSV"))
                        .detail(err.to_string())
                        .build()
                        .show(Some(&win));
                }
            });
        });
        result
    }
    pub fn update_memory(&self, usage: Option<(u64, u64)>) {
        let d = self.data.borrow();
        let memory_selected = d
            .keys
            .get(self.picker.selected() as usize)
            .is_some_and(|id| id.starts_with("memory:"));
        if let Some((used, total)) = usage.filter(|(_, t)| *t > 0)
            && memory_selected
        {
            let available = total.saturating_sub(used);
            let label = format!(
                "{} {} · {} {}",
                t("Занято", "Used"),
                crate::display_values::mem(Some(used)),
                t("Доступно", "Available"),
                crate::display_values::mem(Some(available))
            );
            self.memory
                .set_fraction((used as f64 / total as f64).clamp(0., 1.));
            self.memory.set_text(Some(&label));
            self.memory.set_visible(true);
        } else {
            self.memory.set_visible(false);
        }
    }
    pub fn select_section(&self, section: &str) {
        let d = self.data.borrow();
        let prefix = if section == "system" { "cpu" } else { section };
        let p = d
            .keys
            .iter()
            .position(|k| k.split(':').next() == Some(prefix));
        drop(d);
        if let Some(p) = p {
            self.picker.set_selected(p as u32);
        }
    }
    pub fn update(&self, snapshot: &Telemetry) {
        self.quick.update(snapshot);
        let ms = self.origin.elapsed().as_millis() as u64;
        let mut d = self.data.borrow_mut();
        d.last = ms;
        let mut next = Vec::new();
        for series in snapshot.series.iter().take(512) {
            let s = d.all.entry(series.id.clone()).or_default();
            s.name = super::translate::field(&series.label);
            s.unit = series.unit.to_owned();
            s.history.push(ms, series.value);
            next.push(series.id.clone());
        }
        if next != d.keys {
            let selected = d.keys.get(self.picker.selected() as usize).cloned();
            d.keys = next;
            let labels = d
                .keys
                .iter()
                .filter_map(|k| d.all.get(k))
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>();
            let model = gtk::StringList::new(&labels);
            let pos = selected
                .and_then(|k| d.keys.iter().position(|v| v == &k))
                .unwrap_or(0);
            let present = d.keys.clone();
            d.all.retain(|id, _| present.contains(id));
            drop(d);
            self.picker.set_model(Some(&model));
            self.picker.set_selected(pos as u32);
        } else {
            drop(d);
        }
        summarize(
            &self.summary,
            &self.data.borrow(),
            self.picker.selected(),
            self.range.selected(),
        );
        if self.root.is_mapped() {
            self.canvas.queue_draw();
        }
    }
}
fn pair(key: &str) -> Option<String> {
    let (p, end) = key.rsplit_once(':')?;
    let alt = match end {
        "rx" => "tx",
        "tx" => "rx",
        "read" => "write",
        "write" => "read",
        _ => return None,
    };
    Some(format!("{p}:{alt}"))
}
fn summarize(label: &gtk::Label, d: &Data, sel: u32, range: u32) {
    let span = RANGES.get(range as usize).copied().unwrap_or(60_000);
    let text = d
        .keys
        .get(sel as usize)
        .and_then(|k| d.all.get(k))
        .and_then(|s| {
            s.history.stats(d.last, span).map(|(min, max, avg)| {
                let since = d.last.min(span) / 1000;
                format!(
                    "{} · {} {} {} → {}\n{}: {}    {}: {}    {}: {}",
                    s.name,
                    since,
                    t("с", "s"),
                    t("назад", "ago"),
                    t("сейчас", "now"),
                    t("Мин.", "Min"),
                    super::quick::fmt(min, &s.unit),
                    t("Среднее", "Mean"),
                    super::quick::fmt(avg, &s.unit),
                    t("Макс.", "Max"),
                    super::quick::fmt(max, &s.unit)
                )
            })
        })
        .unwrap_or_else(|| {
            t(
                "Для выбранного ресурса нет доступных измерений.",
                "No readings available for this resource.",
            )
            .into()
        });
    let text = if let Some((s, o)) = d
        .keys
        .get(sel as usize)
        .and_then(|k| Some((d.all.get(k)?, d.all.get(&pair(k)?)?)))
    {
        format!(
            "{text}\n{}: {} · {}: {}",
            t("Сплошная", "Solid"),
            s.name,
            t("Пунктир", "Dashed"),
            o.name
        )
    } else {
        text
    };
    if label.text().as_str() != text {
        label.set_text(&text);
    }
}
