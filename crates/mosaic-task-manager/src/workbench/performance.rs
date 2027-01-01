use super::model::SeriesHistory;
use crate::{locale::t, metrics::Telemetry};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::Instant,
};
#[path = "performance_cursor.rs"]
mod cursor;
#[path = "performance_plot.rs"]
pub(super) mod plot;
const RANGES: [u64; 5] = [30_000, 60_000, 300_000, 900_000, 3_600_000];
#[derive(Default)]
pub(super) struct Stream {
    pub(super) name: String,
    pub(super) unit: String,
    pub(super) history: SeriesHistory,
    seen: u64,
    raw_name: String,
}
pub(super) struct Data {
    pub(super) last: u64,
    pub(super) all: BTreeMap<String, Stream>,
    pub(super) keys: Vec<String>,
    notes: Vec<(&'static str, String, String)>,
    memory: Option<(u64, u64)>,
}
#[derive(Clone)]
pub struct Charts {
    pub root: gtk::Box,
    picker: gtk::DropDown,
    range: gtk::DropDown,
    manual: gtk::SpinButton,
    canvas: gtk::DrawingArea,
    summary: gtk::Label,
    title: gtk::Label,
    export: gtk::Button,
    memory: gtk::ProgressBar,
    inspection: gtk::Label,
    cursor: Rc<std::cell::Cell<Option<u64>>>,
    details: gtk::Label,
    more: gtk::Expander,
    data: Rc<RefCell<Data>>,
    origin: Instant,
    slide: Rc<Slide>,
    requested: Rc<RefCell<Option<String>>>,
    installing: Rc<Cell<bool>>,
    quick: super::quick::Quick,
}
// A mapped widget may be entirely clipped by any of its ancestor viewports.
// Gtk::Viewport bounds (in widget coordinates) exclude scroller borders and bars.
pub(super) fn plot_visible(widget: &gtk::Widget) -> bool {
    if !widget.is_mapped() {
        return false;
    }
    let mut parent = widget.parent();
    while let Some(p) = parent {
        if p.is::<gtk::Viewport>() || p.is::<gtk::ScrolledWindow>() {
            let Some(b) = widget.compute_bounds(&p) else {
                return false;
            };
            if b.width() <= 0.
                || b.height() <= 0.
                || b.x() + b.width() <= 0.
                || b.y() + b.height() <= 0.
                || b.x() >= p.width() as f32
                || b.y() >= p.height() as f32
            {
                return false;
            }
        }
        parent = p.parent();
    }
    true
}
#[derive(Default)]
struct Slide {
    from: Cell<u64>,
    to: Cell<u64>,
    start: Cell<Option<Instant>>,
    displayed_end: Cell<Option<f64>>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
}
impl Slide {
    fn end(&self) -> f64 {
        let t = self
            .start
            .get()
            .map_or(1., |start| (start.elapsed().as_secs_f64() / 0.16).min(1.));
        self.to.get() as f64
            - self.to.get().saturating_sub(self.from.get()) as f64 * (1. - t) * (1. - t)
    }
    fn last_displayed_end(&self) -> f64 {
        self.displayed_end.get().unwrap_or_else(|| self.end())
    }
    fn hover_reading(
        &self,
        source: &SeriesHistory,
        span: u64,
        fraction: f64,
    ) -> Option<(u64, Option<f64>)> {
        let end = self.last_displayed_end();
        plot::nearest_visible(
            source.recent(end.max(0.).ceil() as u64, span + 1),
            end,
            span,
            fraction,
        )
    }
    fn stop(&self) {
        self.start.set(None);
        if let Some(t) = self.tick.borrow_mut().take() {
            t.remove();
        }
    }
    fn stop_if_clipped(&self, g: &gtk::DrawingArea) {
        if !plot_visible(g.upcast_ref()) {
            self.stop();
        }
    }
    fn move_to(self: &Rc<Self>, g: &gtk::DrawingArea, last: u64) {
        let prior = self.to.replace(last);
        self.stop();
        let delta = last.saturating_sub(prior);
        if prior == 0
            || delta == 0
            || delta > 6000
            || !plot_visible(g.upcast_ref())
            || !g.settings().property::<bool>("gtk-enable-animations")
        {
            return;
        }
        self.from.set(prior);
        self.start.set(Some(Instant::now()));
        let weak = Rc::downgrade(self);
        *self.tick.borrow_mut() = Some(g.add_tick_callback(move |g, _| {
            let Some(state) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let visible = plot_visible(g.upcast_ref());
            if visible {
                g.queue_draw();
            }
            if state
                .start
                .get()
                .is_none_or(|t| t.elapsed().as_millis() >= 160)
                || !visible
            {
                state.start.set(None);
                state.tick.borrow_mut().take();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        }));
    }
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
        export.update_property(&[gtk::accessible::Property::Label(cap)]);
        export_reason(&export, false);
        tools.append(&picker);
        tools.append(&range);
        tools.append(&export);
        root.append(&tools);
        let card = gtk::Box::new(gtk::Orientation::Vertical, 8);
        card.add_css_class("task-card");
        let cap = t("История измерений", "Measurement history");
        let title = gtk::Label::builder()
            .label(cap)
            .xalign(0.)
            .css_classes(["mosaic-section-title"])
            .build();
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        title.set_hexpand(true);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        heading.append(&title);
        let copy = gtk::Button::from_icon_name("edit-copy-symbolic");
        let text = t("Копировать сводку графика", "Copy chart summary");
        copy.set_tooltip_text(Some(text));
        copy.update_property(&[gtk::accessible::Property::Label(text)]);
        let compact = gtk::ToggleButton::new();
        compact.set_icon_name("view-fullscreen-symbolic");
        let text = t("Только выбранный график", "Show only this chart");
        compact.set_tooltip_text(Some(text));
        compact.update_property(&[gtk::accessible::Property::Label(text)]);
        heading.append(&copy);
        heading.append(&compact);
        card.append(&heading);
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
        summary.add_css_class("task-number");
        card.append(&summary);
        let inspection = gtk::Label::builder()
            .xalign(0.)
            .wrap(true)
            .selectable(true)
            .visible(false)
            .build();
        card.append(&inspection);
        let memory = gtk::ProgressBar::new();
        memory.set_show_text(true);
        memory.set_visible(false);
        memory.update_property(&[gtk::accessible::Property::Label(t(
            "Распределение памяти",
            "Memory distribution",
        ))]);
        card.append(&memory);
        let data = Rc::new(RefCell::new(Data {
            last: 0,
            all: BTreeMap::new(),
            keys: vec![],
            notes: Default::default(),
            memory: None,
        }));
        let slide = Rc::new(Slide::default());
        let observer = slide.clone();
        canvas.connect_unmap(move |_| observer.stop());
        let quick = super::quick::Quick::new(&picker, &data);
        // The resource picker exposes the same series when the shortcuts no longer fit.
        let rail = quick.root.downgrade();
        let compact_state = compact.downgrade();
        window.connect_realize(move |win| {
            if let Some(surface) = win.surface() {
                let rail = rail.clone();
                let compact_state = compact_state.clone();
                surface.connect_layout(move |_, width, _| {
                    if let Some(rail) = rail.upgrade() {
                        rail.set_visible(
                            width >= 630 && !compact_state.upgrade().is_some_and(|b| b.is_active()),
                        );
                    }
                });
            }
        });
        let middle = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        middle.set_vexpand(true);
        middle.append(&quick.root);
        card.set_hexpand(true);
        middle.append(&card);
        root.append(&middle);
        root.append(&quick.deck);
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
        let more = gtk::Expander::builder()
            .label(t(
                "Сведения об оборудовании раздела",
                "Hardware details for this category",
            ))
            .build();
        let (scroll, details) = super::text_view();
        scroll.set_height_request(108);
        more.set_child(Some(&scroll));
        root.append(&more);
        // Keep the toggle, picker and range available even on a narrow window; switching presentation never resets the sampled data.
        let rail = quick.root.downgrade();
        let deck = quick.deck.downgrade();
        let low = lower.downgrade();
        let advanced = more.downgrade();
        let window_ref = window.downgrade();
        compact.connect_toggled(move |b| {
            let normal = !b.is_active();
            if let Some(w) = rail.upgrade() {
                w.set_visible(normal && window_ref.upgrade().is_some_and(|w| w.width() >= 630));
            }
            if let Some(w) = deck.upgrade() {
                w.set_visible(normal);
            }
            if let Some(w) = low.upgrade() {
                w.set_visible(normal);
            }
            if let Some(w) = advanced.upgrade() {
                w.set_visible(normal);
            }
        });
        let db = data.clone();
        let source = picker.downgrade();
        let span = range.downgrade();
        copy.connect_clicked(move |b| {
            if let (Some(source), Some(span)) = (source.upgrade(), span.upgrade()) {
                b.clipboard().set_text(&summary_text(
                    &db.borrow(),
                    source.selected(),
                    span.selected(),
                ));
            }
        });
        // Keep every control reachable when the device gallery and hardware details are open
        // together. The chart can still fill a tall window.
        let scroller = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&root)
            .build();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&scroller);
        // Scrolling can clip the graph before the next animation frame. A callback also
        // checks the actual ancestor viewport bounds after allocation changes.
        let graph = canvas.downgrade();
        let observe = slide.clone();
        scroller.vadjustment().connect_value_changed(move |_| {
            if let Some(g) = graph.upgrade() {
                observe.stop_if_clipped(&g);
                if plot_visible(g.upcast_ref()) {
                    g.queue_draw();
                }
            }
        });
        let result = Self {
            root,
            picker,
            range,
            manual,
            canvas,
            summary,
            title,
            export: export.clone(),
            memory,
            data,
            slide,
            requested: Default::default(),
            installing: Default::default(),
            origin: Instant::now(),
            quick,
            inspection,
            cursor: Default::default(),
            details,
            more,
        };
        cursor::install(&result);
        let requested = result.requested.clone();
        let installing = result.installing.clone();
        result.picker.connect_selected_notify(move |p| {
            if !installing.get() && p.selected() != gtk::INVALID_LIST_POSITION {
                requested.borrow_mut().take();
            }
        });
        let selected = result.picker.downgrade();
        let range = result.range.downgrade();
        let manual = result.manual.downgrade();
        let data = result.data.clone();
        let cursor = result.cursor.clone();
        let slide = result.slide.clone();
        let cache = RefCell::new(None);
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
            let view_end = slide.end();
            slide.displayed_end.set(Some(view_end));
            let x_frac = |ms: u64| 1. - (view_end - ms as f64) / span as f64;
            let cutoff = d.last.saturating_sub(span);
            let companion = d
                .keys
                .get(sel.selected() as usize)
                .and_then(|k| pair(k))
                .and_then(|k| d.all.get(&k));
            let stamp = (
                d.last,
                sel.selected(),
                width,
                span,
                m.is_sensitive().then(|| m.value().to_bits()),
            );
            let mut cached = cache.borrow_mut();
            if cached
                .as_ref()
                .is_none_or(|(key, _, _, _, _)| *key != stamp)
            {
                let a = s.history.stats(d.last, span);
                let b = companion.and_then(|s| s.history.stats(d.last, span));
                let (min, max) = a
                    .into_iter()
                    .chain(b)
                    .fold((0f64, 0f64), |(lo, hi), (a, b, _)| (lo.min(a), hi.max(b)));
                let (lo, hi) =
                    super::model::limits(min, max, &s.unit, m.is_sensitive().then(|| m.value()));
                // Include one extra monitoring interval behind the moving viewport, not a held/estimated endpoint.
                let visible = span + 6_000;
                let compact = |h: &SeriesHistory| {
                    plot::path(h.recent(d.last, visible), span, width.max(1) as u32)
                };
                *cached = Some((
                    stamp,
                    lo,
                    hi,
                    compact(&s.history),
                    companion.map(|s| compact(&s.history)),
                ));
            }
            let (_, lo, hi, primary, secondary) = cached.as_ref().expect("chart cache populated");
            let (lo, hi) = (*lo, *hi);
            let (width, height) = (f64::from(width).max(1.), f64::from(height).max(1.));
            let color = w.color();
            let (r, g, b) = (
                f64::from(color.red()),
                f64::from(color.green()),
                f64::from(color.blue()),
            );
            let grid = w.parent().map(|p| p.color()).unwrap_or(color);
            c.set_source_rgba(
                grid.red().into(),
                grid.green().into(),
                grid.blue().into(),
                0.13,
            );
            c.set_line_width(1.);
            for k in 1..=4 {
                let y = height * k as f64 / 4. - 0.5;
                c.move_to(0., y);
                c.line_to(width, y);
            }
            let _ = c.stroke();
            let _ = c.save();
            c.set_source_rgba(
                grid.red().into(),
                grid.green().into(),
                grid.blue().into(),
                0.95,
            );
            c.set_font_size(11.);
            c.move_to(4., 13.);
            let _ = c.show_text(&super::quick::fmt(hi, &s.unit));
            c.move_to(4., height - 4.);
            let _ = c.show_text(&super::quick::fmt(lo, &s.unit));
            let _ = c.restore();
            if let Some(ms) = cursor.get()
                && ms >= cutoff
                && ms <= d.last
            {
                let x = width * x_frac(ms);
                c.set_line_width(1.5);
                c.set_dash(&[2., 3.], 0.);
                c.set_source_rgba(r, g, b, 0.9);
                c.move_to(x, 0.);
                c.line_to(x, height);
                let _ = c.stroke();
                c.set_dash(&[], 0.);
            }
            c.set_source_rgb(r, g, b);
            c.set_line_width(2.);
            for (points, dashed) in
                std::iter::once((primary, false)).chain(secondary.as_ref().map(|p| (p, true)))
            {
                c.set_dash(if dashed { &[5., 4.] } else { &[] }, 0.);
                for p in points {
                    let x = width * x_frac(p.ms);
                    let y = (height - 2.) * (1. - ((p.value - lo) / (hi - lo)).clamp(0., 1.)) + 1.;
                    if p.start {
                        c.move_to(x, y);
                        c.line_to(x + 0.5, y);
                    } else {
                        c.line_to(x, y);
                    }
                }
                let _ = c.stroke();
            }
        });
        for dropdown in [&result.picker, &result.range] {
            let cursor = result.cursor.clone();
            let inspection = result.inspection.downgrade();
            let graph = result.canvas.downgrade();
            let note = result.summary.downgrade();
            let picker = result.picker.downgrade();
            let range = result.range.downgrade();
            let data = result.data.clone();
            let export = result.export.downgrade();
            dropdown.connect_selected_notify(move |_| {
                cursor.set(None);
                if let Some(row) = inspection.upgrade() {
                    row.set_visible(false);
                }
                if let (Some(g), Some(n), Some(p), Some(r)) = (
                    graph.upgrade(),
                    note.upgrade(),
                    picker.upgrade(),
                    range.upgrade(),
                ) {
                    let d = data.borrow();
                    summarize(&n, &d, p.selected(), r.selected());
                    if let Some(e) = export.upgrade() {
                        sync_export(&e, &d, p.selected(), r.selected());
                    }
                    g.trigger_tooltip_query();
                    g.queue_draw();
                }
            });
        }
        let sync = {
            let win = result.picker.downgrade();
            let cap = result.title.downgrade();
            let more = result.more.downgrade();
            let detail = result.details.downgrade();
            let mem = result.memory.downgrade();
            let data = result.data.clone();
            Rc::new(move || {
                if let (Some(p), Some(cap), Some(more), Some(detail), Some(mem)) = (
                    win.upgrade(),
                    cap.upgrade(),
                    more.upgrade(),
                    detail.upgrade(),
                    mem.upgrade(),
                ) {
                    sync_context(&data.borrow(), p.selected(), &cap, &more, &detail, &mem);
                }
            })
        };
        let trigger = sync.clone();
        result.picker.connect_selected_notify(move |_| trigger());
        let trigger = sync.clone();
        result.more.connect_expanded_notify(move |_| trigger());
        result.root.connect_map(move |_| sync());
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
        // A tooltip can be queried after a motion event's delay. Read the actual
        // rendered viewport at query time instead of pinning future values to x.
        result.canvas.set_has_tooltip(true);
        let pick = result.picker.downgrade();
        let r = result.range.downgrade();
        let data = result.data.clone();
        let slide = result.slide.clone();
        let mark = result.cursor.clone();
        result
            .canvas
            .connect_query_tooltip(move |g, x, _, keyboard, tooltip| {
                let (Some(p), Some(r)) = (pick.upgrade(), r.upgrade()) else {
                    return false;
                };
                let d = data.borrow();
                let Some(s) = d.keys.get(p.selected() as usize).and_then(|k| d.all.get(k)) else {
                    return false;
                };
                let end = slide.last_displayed_end();
                let span = RANGES.get(r.selected() as usize).copied().unwrap_or(60_000);
                let reading = if keyboard {
                    mark.get()
                        .and_then(|ms| s.history.recent(ms, 0).last())
                        .filter(|p| p.0 as f64 <= end)
                } else {
                    slide.hover_reading(
                        &s.history,
                        span,
                        f64::from(x) / f64::from(g.width().max(1)),
                    )
                };
                let Some((ms, value)) = reading else {
                    return false;
                };
                let label = format!(
                    "{} · {} {} · {}",
                    s.name,
                    ((end - ms as f64).max(0.) / 1000.) as u64,
                    t("с до края графика", "s before chart end"),
                    value.map_or_else(
                        || t("нет измерения", "no reading").to_owned(),
                        |v| super::quick::fmt(v, &s.unit)
                    )
                );
                tooltip.set_text(Some(&label));
                true
            });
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
    pub fn break_history(&self) {
        let now = self.origin.elapsed().as_millis() as u64;
        let mut d = self.data.borrow_mut();
        d.last = now.max(d.last);
        let last = d.last;
        for stream in d.all.values_mut() {
            stream.history.push(last, None);
        }
        drop(d);
        self.slide.stop();
        self.slide.to.set(last);
        sync_export(
            &self.export,
            &self.data.borrow(),
            self.picker.selected(),
            self.range.selected(),
        );
        if plot_visible(self.canvas.upcast_ref()) {
            self.canvas.queue_draw();
        }
    }
    pub fn update_memory(&self, usage: Option<(u64, u64)>) {
        self.data.borrow_mut().memory = usage;
        if self.root.is_mapped() {
            apply_memory(&self.memory, &self.data.borrow(), self.picker.selected());
        }
    }
    pub fn search(&self, q: &str) {
        if q.is_empty() {
            return;
        }
        let d = self.data.borrow();
        let index = d.keys.iter().position(|k| {
            k.to_lowercase().contains(q)
                || d.all
                    .get(k)
                    .is_some_and(|s| s.name.to_lowercase().contains(q))
        });
        drop(d);
        if let Some(i) = index
            && self.picker.selected() != i as u32
        {
            self.requested.borrow_mut().take();
            self.picker.set_selected(i as u32);
        }
    }
    pub fn select_section(&self, section: &str) {
        let d = self.data.borrow();
        let prefix = if section == "system" { "cpu" } else { section };
        let p = d
            .keys
            .iter()
            .position(|k| k.split(':').next() == Some(prefix));
        let unavailable = p.is_none().then(|| missing_choice(prefix, &d));
        let model = unavailable
            .as_ref()
            .map(|message| resource_choices(&d, Some(message)));
        let pos = p.unwrap_or(d.keys.len()) as u32;
        drop(d);
        *self.requested.borrow_mut() = p.is_none().then(|| prefix.to_owned());
        self.installing.set(true);
        if let Some(model) = model {
            self.picker.set_model(Some(&model));
        }
        self.picker.set_selected(pos);
        self.installing.set(false);
    }
    pub fn update(&self, snapshot: &Telemetry, paint: bool) {
        let ms = snapshot
            .collected_at
            .unwrap_or_else(Instant::now)
            .saturating_duration_since(self.origin)
            .as_millis() as u64;
        let mut d = self.data.borrow_mut();
        // A sample begun before a pause may arrive after its gap marker.
        if ms < d.last {
            return;
        }
        d.last = ms;
        let keys = snapshot
            .series
            .iter()
            .map(|s| plot::series_key(&s.id, s.generation.as_deref(), &s.label))
            .collect::<Vec<_>>();
        let mut changed = self.requested.borrow().is_none()
            && self
                .picker
                .model()
                .is_some_and(|m| m.n_items() as usize > d.keys.len())
            || d.keys != keys;
        for (series, key) in snapshot.series.iter().zip(&keys) {
            if !d.all.contains_key(key) {
                d.all.insert(key.clone(), Stream::default());
            }
            let s = d.all.get_mut(key).expect("stream inserted");
            // If identity is unknown, no cross-sample physical continuity can be established.
            // Keep the latest datapoint (or unavailable reading), not an invented history.
            let unknown = plot::identity_sensitive(&series.id)
                && series.generation.as_deref().is_none_or(str::is_empty);
            if unknown {
                s.history.clear();
            }
            if s.raw_name != series.label || s.unit != series.unit {
                s.name = super::translate::field(&series.label);
                if unknown {
                    s.name.push_str(t(
                        " · источник неизвестен, только текущее",
                        " · source identity unknown, current only",
                    ));
                }
                s.raw_name.clone_from(&series.label);
                series.unit.clone_into(&mut s.unit);
                changed = true;
            }
            s.seen = ms;
            s.history.push(ms, series.value);
        }
        if paint {
            // Inventory often remains unchanged for a minute. Reuse its string buffers; do not
            // translate or format dormant hardware sections on every poll.
            d.notes.truncate(snapshot.details.len());
            for (i, v) in snapshot.details.iter().enumerate() {
                if let Some((section, name, value)) = d.notes.get_mut(i) {
                    *section = v.section;
                    if name != &v.name {
                        name.clone_from(&v.name);
                    }
                    if value != &v.value {
                        value.clone_from(&v.value);
                    }
                } else {
                    d.notes.push((v.section, v.name.clone(), v.value.clone()));
                }
            }
        }
        if changed {
            let selected = d.keys.get(self.picker.selected() as usize).cloned();
            d.keys = keys;
            // On device removal stay on a missing-data view, not an unrelated live counter.
            // A user-selected replacement wins; otherwise the same source resumes on hotplug.
            let mut requested = self.requested.borrow_mut();
            if requested.is_none()
                && let Some(old) = selected.as_ref()
                && !d.keys.contains(old)
            {
                *requested = Some(old.clone());
            }
            let pos = if let Some(target) = requested.as_ref() {
                d.keys
                    .iter()
                    .position(|id| {
                        if target.contains(':') {
                            id == target
                        } else {
                            id.split(':').next() == Some(target.as_str())
                        }
                    })
                    .map_or(gtk::INVALID_LIST_POSITION, |i| i as u32)
            } else {
                selected
                    .and_then(|k| d.keys.iter().position(|v| v == &k))
                    .unwrap_or(0) as u32
            };
            let unavailable = (pos == gtk::INVALID_LIST_POSITION)
                .then(|| missing_choice(requested.as_deref().unwrap_or(""), &d));
            let model = resource_choices(&d, unavailable.as_deref());
            let missing = unavailable.is_some();
            let pos = if missing { d.keys.len() as u32 } else { pos };
            drop(requested);
            let present: BTreeSet<_> = d.keys.iter().cloned().collect();
            // Retain a short, bounded hotplug grace period. A detached device creates a gap,
            // never a fabricated zero or a line between two unrelated observations.

            let mut retained = 0usize;
            d.all.retain(|id, s| {
                if present.contains(id) {
                    return true;
                }
                s.history.push(ms, None);
                if ms.saturating_sub(s.seen) <= 60_000 && retained < 32 {
                    retained += 1;
                    true
                } else {
                    false
                }
            });
            drop(d);
            self.installing.set(true);
            self.picker.set_model(Some(&model));
            self.picker.set_selected(pos);
            self.installing.set(false);
            if !missing {
                self.requested.borrow_mut().take();
            }
        } else {
            drop(d);
        }
        if !paint {
            if !plot_visible(self.canvas.upcast_ref()) {
                self.slide.to.set(ms);
            }
            return;
        }
        self.slide.move_to(&self.canvas, ms);
        if !self.root.is_mapped() {
            return;
        }
        self.quick.refresh();
        sync_export(
            &self.export,
            &self.data.borrow(),
            self.picker.selected(),
            self.range.selected(),
        );
        sync_context(
            &self.data.borrow(),
            self.picker.selected(),
            &self.title,
            &self.more,
            &self.details,
            &self.memory,
        );
        summarize(
            &self.summary,
            &self.data.borrow(),
            self.picker.selected(),
            self.range.selected(),
        );
        if plot_visible(self.canvas.upcast_ref()) {
            self.canvas.queue_draw();
        }
    }
}
fn export_reason(button: &gtk::Button, ready: bool) {
    let label = if ready {
        t("Сохранить измерения в CSV", "Export readings to CSV")
    } else {
        t(
            "CSV недоступен: нет измерений выбранного ресурса",
            "CSV unavailable: no readings for selected resource",
        )
    };
    if button.is_sensitive() != ready {
        button.set_sensitive(ready);
    }
    if button.tooltip_text().as_deref() != Some(label) {
        button.set_tooltip_text(Some(label));
        button.update_property(&[gtk::accessible::Property::Description(label)]);
    }
}
fn sync_export(button: &gtk::Button, d: &Data, sel: u32, range: u32) {
    let span = RANGES.get(range as usize).copied().unwrap_or(60_000);
    let ready = d
        .keys
        .get(sel as usize)
        .and_then(|k| d.all.get(k))
        .is_some_and(|s| s.history.recent(d.last, span).any(|(_, v)| v.is_some()));
    export_reason(button, ready);
}
// GTK DropDown auto-selects its first real item and cannot display an unset selection.
// This is an explicit status choice, never added to the telemetry or chart history.
fn resource_choices(d: &Data, missing: Option<&str>) -> gtk::StringList {
    let labels = d
        .keys
        .iter()
        .filter_map(|k| d.all.get(k))
        .map(|s| s.name.as_str())
        .chain(missing)
        .collect::<Vec<_>>();
    gtk::StringList::new(&labels)
}
fn missing_choice(source: &str, d: &Data) -> String {
    let fallback = source.rsplit_once(':').map_or_else(
        || source.to_owned(),
        |(family, metric)| format!("{}:{metric}", plot::human_source(family)),
    );
    let name = d
        .all
        .get(source)
        .map(|s| s.name.as_str())
        .unwrap_or(fallback.as_str());
    format!(
        "{name} · {}",
        t("показатель недоступен", "counter unavailable")
    )
}
fn sync_context(
    d: &Data,
    sel: u32,
    cap: &gtk::Label,
    more: &gtk::Expander,
    details: &gtk::Label,
    memory: &gtk::ProgressBar,
) {
    let id = d.keys.get(sel as usize).map_or("", String::as_str);
    let text = d.all.get(id).map(|s| s.name.as_str()).unwrap_or_else(|| {
        t(
            "Нет показателей для этого ресурса",
            "No counters for this resource",
        )
    });
    if cap.text().as_str() != text {
        cap.set_text(text);
    }
    apply_memory(memory, d, sel);
    if !more.is_expanded() {
        return;
    }
    let section = id.split(':').next().unwrap_or("");
    let mut notes = d
        .notes
        .iter()
        .filter(|(k, _, _)| *k == section)
        .map(|(_, k, v)| format!("{}: {v}", super::translate::field(k)))
        .collect::<Vec<_>>();
    if section == "gpu" {
        let group = plot::family(id);
        let counters = || d.keys.iter().filter(|k| plot::family(k) == group);
        let has_temp = counters().any(|k| d.all.get(k).is_some_and(|s| s.unit == "°C"));
        let has_util = counters().any(|k| k.ends_with(":busy") || k.ends_with(":gpu_busy_percent"));
        let has_vram =
            counters().any(|k| k.ends_with(":vram") || k.ends_with(":mem_info_vram_used"));
        for (supplied, name) in [
            (has_temp, t("Температура", "Temperature")),
            (has_util, t("Загрузка GPU", "GPU utilization")),
            (has_vram, "VRAM"),
        ] {
            if !supplied {
                notes.push(format!(
                    "{name}: {}",
                    t(
                        "этот источник не предоставляет",
                        "not exposed by this counter source"
                    )
                ));
            }
        }
    }
    let rows = notes.join("\n");
    let text = if rows.is_empty() {
        t(
            "Драйвер не предоставил дополнительные сведения.",
            "The driver exposes no additional details.",
        )
    } else {
        rows.as_str()
    };
    if details.text().as_str() != text {
        details.set_text(text);
    }
}
fn apply_memory(memory: &gtk::ProgressBar, d: &Data, sel: u32) {
    let memory_selected = d
        .keys
        .get(sel as usize)
        .is_some_and(|id| id.starts_with("memory:"));
    if let Some((used, total)) = d.memory.filter(|(_, t)| *t > 0)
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
        let fraction = (used as f64 / total as f64).clamp(0., 1.);
        if memory.fraction() != fraction {
            memory.set_fraction(fraction);
        }
        if memory.text().as_deref() != Some(&label) {
            memory.set_text(Some(&label));
        }
        memory.set_visible(true);
    } else {
        memory.set_visible(false);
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
    let text = summary_text(d, sel, range);
    if label.text().as_str() != text {
        label.set_text(&text);
    }
}
fn summary_text(d: &Data, sel: u32, range: u32) -> String {
    let span = RANGES.get(range as usize).copied().unwrap_or(60_000);
    let text = d
        .keys
        .get(sel as usize)
        .and_then(|k| d.all.get(k))
        .and_then(|s| {
            s.history.stats(d.last, span).map(|(min, max, avg)| {
                let since = d.last.min(span) / 1000;
                format!(
                    "{} · {}: {}   ·   {} {} {} → {}\n{}: {}    {}: {}    {}: {}",
                    s.name,
                    t("Сейчас", "Current"),
                    s.history
                        .recent(d.last, 0)
                        .last()
                        .and_then(|(_, v)| v)
                        .map_or_else(
                            || t("нет данных", "no reading").to_owned(),
                            |v| super::quick::fmt(v, &s.unit)
                        ),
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
    if let Some((s, o)) = d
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
    }
}

#[cfg(test)]
#[path = "performance_tests.rs"]
mod tests;
