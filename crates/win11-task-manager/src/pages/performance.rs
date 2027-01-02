//! Performance page: hardware rail with sparklines and detailed live graphs.

use crate::i18n::tr;
use crate::model::{format_bps, format_bytes, format_bytes_short, format_duration, format_pct};
use crate::pages::{PerfSelection, Shared};
use crate::theme::Palette;
use crate::widgets::graph::Graph;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

const COL_CPU: &str = "#4cc2ff";
const COL_MEM: &str = "#8a7cf0";
const COL_DISK: &str = "#37c871";
const COL_NET_RX: &str = "#e46aa6";
const COL_NET_TX: &str = "#f0a35e";
const COL_GPU: &str = "#37c871";

struct RailItem {
    id: PerfSelection,
    button: gtk::ToggleButton,
    spark: Graph,
    title: gtk::Label,
    subs: [gtk::Label; 2],
}

#[derive(Clone)]
pub struct PerformancePage {
    pub widget: gtk::Box,
    rail: gtk::Box,
    rail_items: Rc<RefCell<Vec<RailItem>>>,
    title: gtk::Label,
    model: gtk::Label,
    caption: gtk::Label,
    max_label: gtk::Label,
    legend: gtk::Box,
    big_graph: Graph,
    graph_stack: gtk::Stack,
    logical_grid: gtk::Grid,
    logical_graphs: Rc<RefCell<Vec<Graph>>>,
    left_stats: gtk::Grid,
    inline_box: gtk::Box,
    palette: RefCell<Palette>,
    state: Shared,
    suppress: Rc<Cell<bool>>,
}

impl PerformancePage {
    pub fn new(state: Shared, palette: Palette) -> Self {
        let rail = gtk::Box::new(gtk::Orientation::Vertical, 0);
        rail.add_css_class("perf-rail");
        let rail_scroll = gtk::ScrolledWindow::new();
        rail_scroll.set_child(Some(&rail));
        rail_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        rail_scroll.set_size_request(214, -1);
        rail_scroll.set_max_content_width(214);
        rail_scroll.set_propagate_natural_width(false);
        rail_scroll.set_vexpand(true);

        // ---- Right pane -------------------------------------------------
        let right = gtk::Box::new(gtk::Orientation::Vertical, 0);
        right.add_css_class("perf-right");
        right.set_hexpand(true);
        let right_scroll = gtk::ScrolledWindow::new();
        right_scroll.set_child(Some(&right));
        right_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        right_scroll.set_hexpand(true);
        right_scroll.set_vexpand(true);

        let title = gtk::Label::new(Some(tr("cpu")));
        title.add_css_class("perf-title");
        title.set_xalign(0.0);
        title.set_hexpand(true);
        let model = gtk::Label::new(None);
        model.add_css_class("perf-model");
        model.set_xalign(1.0);
        model.set_valign(gtk::Align::End);
        model.set_margin_bottom(4);
        model.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        header.append(&title);
        header.append(&model);

        let caption = gtk::Label::new(Some(tr("utilization_pct")));
        caption.add_css_class("perf-sub");
        caption.set_xalign(0.0);
        let legend = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        legend.set_margin_start(16);
        let max_label = gtk::Label::new(Some("100%"));
        max_label.add_css_class("perf-sub");
        max_label.set_xalign(1.0);
        max_label.set_hexpand(true);
        let cap_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        cap_row.add_css_class("perf-cap-row");
        cap_row.append(&caption);
        cap_row.append(&legend);
        cap_row.append(&max_label);

        let big_graph = Graph::new(&palette, false);
        big_graph.widget.set_content_height(330);
        big_graph.widget.set_content_width(640);
        big_graph.widget.set_hexpand(true);
        big_graph.widget.set_vexpand(false);
        big_graph.widget.set_halign(gtk::Align::Fill);
        big_graph.widget.set_valign(gtk::Align::Start);

        let logical_grid = gtk::Grid::new();
        logical_grid.add_css_class("perf-logical-grid");
        logical_grid.set_column_spacing(10);
        logical_grid.set_row_spacing(6);
        logical_grid.set_hexpand(true);
        logical_grid.set_halign(gtk::Align::Fill);
        logical_grid.set_valign(gtk::Align::Start);
        let graph_stack = gtk::Stack::new();
        graph_stack.add_named(&big_graph.widget, Some("big"));
        graph_stack.add_named(&logical_grid, Some("logical"));
        graph_stack.set_visible_child_name("big");
        graph_stack.set_vexpand(false);
        graph_stack.set_hexpand(true);

        let time_left = gtk::Label::new(Some(tr("seconds_60")));
        time_left.add_css_class("perf-sub");
        time_left.set_xalign(0.0);
        time_left.set_hexpand(true);
        let time_right = gtk::Label::new(Some("0"));
        time_right.add_css_class("perf-sub");
        time_right.set_xalign(1.0);
        let time_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        time_row.add_css_class("perf-time-row");
        time_row.append(&time_left);
        time_row.append(&time_right);

        let left_stats = gtk::Grid::new();
        left_stats.set_column_spacing(30);
        left_stats.set_row_spacing(12);
        left_stats.set_valign(gtk::Align::Start);
        let inline_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        inline_box.set_valign(gtk::Align::Start);
        inline_box.set_margin_start(26);
        let stats_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        stats_row.add_css_class("perf-stats");
        stats_row.append(&left_stats);
        stats_row.append(&inline_box);

        right.append(&header);
        right.append(&cap_row);
        right.append(&graph_stack);
        right.append(&time_row);
        right.append(&stats_row);

        let widget = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        widget.add_css_class("perf-pane");
        widget.append(&rail_scroll);
        widget.append(&right_scroll);

        let page = Self {
            widget,
            rail,
            rail_items: Rc::new(RefCell::new(Vec::new())),
            title,
            model,
            caption,
            max_label,
            legend,
            big_graph,
            graph_stack,
            logical_grid,
            logical_graphs: Rc::new(RefCell::new(Vec::new())),
            left_stats,
            inline_box,
            palette: RefCell::new(palette),
            state,
            suppress: Rc::new(Cell::new(false)),
        };
        page.rebuild_rail();
        page
    }

    pub fn set_palette(&self, palette: &Palette) {
        *self.palette.borrow_mut() = palette.clone();
        self.big_graph.set_palette(palette);
        for item in self.rail_items.borrow().iter() {
            item.spark.set_palette(palette);
        }
    }

    pub fn toggle_logical(&self) {
        let next = !self.state.borrow().show_logical;
        self.state.borrow_mut().show_logical = next;
        self.update();
    }

    fn rebuild_rail(&self) {
        let st = self.state.borrow();
        let Some(snap) = st.snapshot.as_ref() else {
            return;
        };
        let sys = &snap.sys;
        let mut items: Vec<(PerfSelection, String)> = Vec::new();
        items.push((PerfSelection::Cpu, tr("cpu").into()));
        items.push((PerfSelection::Memory, tr("memory").into()));
        for (i, d) in sys.disks.iter().enumerate() {
            let label = if d.mount.is_empty() {
                format!("{} ({})", tr("disk"), i)
            } else {
                format!("{} ({})", tr("disk"), d.mount)
            };
            items.push((PerfSelection::Disk(i), label));
        }
        for (i, n) in sys.nets.iter().enumerate() {
            let label = if n.kind.is_empty() {
                n.name.clone()
            } else {
                n.kind.clone()
            };
            items.push((PerfSelection::Net(i), label));
        }
        for (i, _g) in sys.gpus.iter().enumerate() {
            items.push((PerfSelection::Gpu(i), format!("GPU {i}")));
        }
        drop(st);
        while let Some(c) = self.rail.first_child() {
            self.rail.remove(&c);
        }
        let mut built = Vec::new();
        let cur_sel = self.state.borrow().perf;
        for (id, label) in items {
            let btn = gtk::ToggleButton::new();
            btn.add_css_class("perf-item");
            btn.set_halign(gtk::Align::Fill);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let spark = Graph::new(&self.palette.borrow(), true);
            spark.widget.set_content_width(62);
            spark.widget.set_content_height(34);
            spark.widget.set_valign(gtk::Align::Center);
            spark.widget.set_halign(gtk::Align::Start);
            row.append(&spark.widget);
            let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
            col.set_valign(gtk::Align::Center);
            col.set_hexpand(true);
            let lab = gtk::Label::new(Some(&label));
            lab.add_css_class("perf-rail-title");
            lab.set_xalign(0.0);
            lab.set_ellipsize(gtk::pango::EllipsizeMode::End);
            col.append(&lab);
            let sub1 = gtk::Label::new(None);
            sub1.add_css_class("perf-rail-sub");
            sub1.set_xalign(0.0);
            sub1.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let sub2 = gtk::Label::new(None);
            sub2.add_css_class("perf-rail-sub");
            sub2.set_xalign(0.0);
            sub2.set_ellipsize(gtk::pango::EllipsizeMode::End);
            col.append(&sub1);
            col.append(&sub2);
            row.append(&col);
            btn.set_child(Some(&row));
            let page = self.clone();
            let bid = id;
            btn.connect_toggled(move |b| {
                if b.is_active() && !page.suppress.get() {
                    page.state.borrow_mut().perf = bid;
                    page.update();
                }
            });
            self.rail.append(&btn);
            built.push(RailItem {
                id,
                button: btn,
                spark,
                title: lab,
                subs: [sub1, sub2],
            });
        }
        self.suppress.set(true);
        for item in &built {
            item.button.set_active(item.id == cur_sel);
        }
        self.suppress.set(false);
        *self.rail_items.borrow_mut() = built;
    }

    pub fn update(&self) {
        let (mut sel, show_logical, sys) = {
            let st = self.state.borrow();
            let Some(snap) = st.snapshot.as_ref() else {
                return;
            };
            (st.perf, st.show_logical, snap.sys.clone())
        };
        if match sel {
            PerfSelection::Net(i) => i >= sys.nets.len(),
            PerfSelection::Gpu(i) => i >= sys.gpus.len(),
            PerfSelection::Disk(i) => i >= sys.disks.len(),
            _ => false,
        } {
            sel = PerfSelection::Cpu;
            self.state.borrow_mut().perf = sel;
        }
        let rail_len = self.rail_items.borrow().len();
        let expected = 2 + sys.disks.len() + sys.nets.len() + sys.gpus.len();
        if rail_len != expected {
            self.rebuild_rail();
        }
        let sys = &sys;

        // Update rail sparklines and captions
        self.suppress.set(true);
        for item in self.rail_items.borrow().iter() {
            item.button.set_active(item.id == sel);
            let (series, color, sub1, sub2) = match item.id {
                PerfSelection::Cpu => (
                    vec![sys.cpu.avg_history.clone()],
                    COL_CPU,
                    format!(
                        "{} {:.2} {}",
                        format_pct(sys.cpu.total_pct),
                        sys.cpu.current_mhz as f64 / 1000.0,
                        "GHz"
                    ),
                    String::new(),
                ),
                PerfSelection::Memory => {
                    let pct = sys.mem.used as f64 / sys.mem.total.max(1) as f64 * 100.0;
                    (
                        vec![sys.mem.history.clone()],
                        COL_MEM,
                        format!("{} ({:.0}%)", mem_pair(&sys.mem), pct),
                        String::new(),
                    )
                }
                PerfSelection::Disk(i) => sys
                    .disks
                    .get(i)
                    .map(|d| {
                        (
                            vec![d.active_hist.clone()],
                            COL_DISK,
                            d.kind.clone(),
                            format_pct(d.active_pct),
                        )
                    })
                    .unwrap_or_else(|| (vec![], COL_DISK, String::new(), String::new())),
                PerfSelection::Net(i) => sys
                    .nets
                    .get(i)
                    .map(|n| {
                        (
                            vec![n.rx_hist.clone(), n.tx_hist.clone()],
                            COL_NET_RX,
                            n.name.clone(),
                            format!("S: {} R: {} Kbps", kbps(n.tx_bps), kbps(n.rx_bps)),
                        )
                    })
                    .unwrap_or_else(|| (vec![], COL_NET_RX, String::new(), String::new())),
                PerfSelection::Gpu(i) => sys
                    .gpus
                    .get(i)
                    .map(|g| {
                        (
                            vec![g.history.clone()],
                            COL_GPU,
                            g.name.clone(),
                            format_pct(g.util_pct),
                        )
                    })
                    .unwrap_or_else(|| (vec![], COL_GPU, String::new(), String::new())),
            };
            if matches!(item.id, PerfSelection::Net(_)) {
                item.spark.set_series(series, None);
                item.spark
                    .set_colors(vec![COL_NET_RX.to_string(), COL_NET_TX.to_string()]);
            } else {
                item.spark.set_colors(vec![color.to_string()]);
                item.spark.set_series(series, Some(100.0));
            }
            item.subs[0].set_label(&sub1);
            item.subs[1].set_label(&sub2);
            item.subs[1].set_visible(!sub2.is_empty());
        }
        self.suppress.set(false);

        // Main pane
        let mut heading = String::new();
        let mut model = String::new();
        let mut caption = tr("utilization_pct").to_string();
        let mut max_label = "100%".to_string();
        let mut series: Vec<VecDeque<f64>> = Vec::new();
        let mut colors: Vec<String> = Vec::new();
        let mut legend_items: Vec<(String, String)> = Vec::new();
        let mut ymax: Option<f64> = Some(100.0);
        let mut left: Vec<(String, String)> = Vec::new();
        let mut inline: Vec<(String, String)> = Vec::new();

        match sel {
            PerfSelection::Cpu => {
                heading = tr("cpu").into();
                model = sys.cpu.model.clone();
                series.push(sys.cpu.avg_history.clone());
                colors.push(COL_CPU.into());
                left = vec![
                    (tr("utilization").into(), format_pct(sys.cpu.total_pct)),
                    (
                        tr("speed").into(),
                        format!("{:.2} GHz", sys.cpu.current_mhz as f64 / 1000.0),
                    ),
                    (tr("processes").into(), sys.processes.to_string()),
                    (tr("threads").into(), sys.threads.to_string()),
                    (tr("handles").into(), sys.handles.to_string()),
                    (tr("up_time").into(), format_duration(sys.uptime_sec)),
                ];
                inline = vec![
                    (
                        tr("base_speed").into(),
                        format!("{:.2} GHz", sys.cpu.base_mhz as f64 / 1000.0),
                    ),
                    (tr("sockets").into(), sys.cpu.sockets.to_string()),
                    (tr("virtual_processors").into(), sys.cpu.logical.to_string()),
                    (
                        tr("virtual_machine").into(),
                        virtualization_yes(&sys.cpu.virtualization),
                    ),
                    (tr("l1_cache").into(), tr("not_available").into()),
                ];
            }
            PerfSelection::Memory => {
                heading = tr("memory").into();
                model = format_bytes(sys.mem.total);
                caption = tr("memory_utilization").into();
                series.push(sys.mem.history.clone());
                colors.push(COL_MEM.into());
                left = vec![
                    (tr("in_use").into(), format_bytes(sys.mem.used)),
                    (tr("available").into(), format_bytes(sys.mem.available)),
                    (
                        tr("committed").into(),
                        format!(
                            "{} / {}",
                            format_bytes_short(sys.mem.committed),
                            format_bytes_short(sys.mem.commit_limit)
                        ),
                    ),
                    (tr("cached").into(), format_bytes(sys.mem.cached)),
                    (
                        tr("swap_total").into(),
                        format!(
                            "{} / {}",
                            format_bytes_short(sys.mem.swap_used),
                            format_bytes_short(sys.mem.swap_total)
                        ),
                    ),
                ];
                inline = vec![
                    (
                        tr("speed").into(),
                        match sys.mem.speed_mhz {
                            Some(m) => format!("{m} {}", tr("mhz")),
                            None => tr("not_available").into(),
                        },
                    ),
                    (tr("total").into(), format_bytes(sys.mem.total)),
                    (tr("swap_total").into(), format_bytes(sys.mem.swap_total)),
                ];
            }
            PerfSelection::Disk(i) => {
                if let Some(d) = sys.disks.get(i) {
                    heading = if d.mount.is_empty() {
                        format!("{} ({})", tr("disk"), i)
                    } else {
                        format!("{} ({})", tr("disk"), d.mount)
                    };
                    model = d.model.clone();
                    caption = tr("active_time_pct").into();
                    series.push(d.active_hist.clone());
                    colors.push(COL_DISK.into());
                    left = vec![
                        (tr("active_time").into(), format_pct(d.active_pct)),
                        (tr("read_speed").into(), format_bps(d.read_bps)),
                        (tr("write_speed").into(), format_bps(d.write_bps)),
                        (tr("capacity").into(), format_bytes_short(d.capacity)),
                        (tr("type").into(), d.kind.clone()),
                    ];
                    inline = vec![
                        (tr("model").into(), d.model.clone()),
                        (tr("type").into(), d.kind.clone()),
                        (
                            tr("mount").into(),
                            if d.mount.is_empty() {
                                "—".into()
                            } else {
                                d.mount.clone()
                            },
                        ),
                    ];
                }
            }
            PerfSelection::Net(i) => {
                if let Some(n) = sys.nets.get(i) {
                    heading = if n.kind.is_empty() {
                        n.name.clone()
                    } else {
                        n.kind.clone()
                    };
                    model = n.name.clone();
                    caption = tr("throughput").into();
                    series.push(n.rx_hist.clone());
                    series.push(n.tx_hist.clone());
                    colors.push(COL_NET_RX.into());
                    colors.push(COL_NET_TX.into());
                    legend_items.push((tr("receive").to_string(), COL_NET_RX.into()));
                    legend_items.push((tr("send").to_string(), COL_NET_TX.into()));
                    ymax = None;
                    max_label = String::new();
                    left = vec![
                        (tr("send").into(), format_bps(n.tx_bps)),
                        (tr("receive").into(), format_bps(n.rx_bps)),
                    ];
                    inline = vec![
                        (tr("name").into(), n.name.clone()),
                        (
                            tr("ssid").into(),
                            if n.ssid.is_empty() {
                                "—".into()
                            } else {
                                n.ssid.clone()
                            },
                        ),
                        (
                            tr("ipv4").into(),
                            if n.ipv4.is_empty() {
                                "—".into()
                            } else {
                                n.ipv4.clone()
                            },
                        ),
                        (
                            tr("ipv6").into(),
                            if n.ipv6.is_empty() {
                                "—".into()
                            } else {
                                n.ipv6.clone()
                            },
                        ),
                        (
                            tr("link_speed").into(),
                            if n.link_mbps == 0 {
                                tr("n_a").into()
                            } else {
                                format!("{} {}", n.link_mbps, tr("mbps"))
                            },
                        ),
                        (tr("bytes_sent").into(), format_bytes(n.bytes_tx)),
                        (tr("bytes_received").into(), format_bytes(n.bytes_rx)),
                    ];
                }
            }
            PerfSelection::Gpu(i) => {
                if let Some(g) = sys.gpus.get(i) {
                    heading = format!("GPU {i}");
                    model = g.name.clone();
                    series.push(g.history.clone());
                    colors.push(COL_GPU.into());
                    left = vec![
                        (tr("utilization").into(), format_pct(g.util_pct)),
                        (
                            tr("dedicated_gpu_memory").into(),
                            if g.vram_total == 0 {
                                tr("n_a").into()
                            } else {
                                format!(
                                    "{} / {}",
                                    format_bytes_short(g.vram_used),
                                    format_bytes_short(g.vram_total)
                                )
                            },
                        ),
                        (
                            tr("driver_version").into(),
                            if g.driver.is_empty() {
                                "—".into()
                            } else {
                                g.driver.clone()
                            },
                        ),
                        (tr("type").into(), g.vendor.clone()),
                    ];
                    inline = vec![
                        (tr("name").into(), g.name.clone()),
                        (
                            tr("driver_version").into(),
                            if g.driver.is_empty() {
                                "—".into()
                            } else {
                                g.driver.clone()
                            },
                        ),
                    ];
                }
            }
        }

        self.title.set_label(&heading);
        self.model.set_label(&model);
        self.caption.set_label(&caption);
        self.max_label.set_label(&max_label);
        self.max_label.set_visible(!max_label.is_empty());
        let palette = self.palette.borrow().clone();
        self.big_graph.set_palette(&palette);
        self.big_graph.set_colors(colors);
        self.big_graph.set_series(series, ymax);
        let logical_mode =
            matches!(sel, PerfSelection::Cpu) && show_logical && !sys.cpu.history.is_empty();
        if logical_mode {
            self.graph_stack.set_visible_child_name("logical");
            let n = sys.cpu.history.back().map(|r| r.len()).unwrap_or(0);
            self.update_logical(&sys.cpu.history, n, &palette);
        } else {
            self.graph_stack.set_visible_child_name("big");
        }

        // Preserve the existing label widgets across samples of the same view.
        let reusable = |container: &gtk::Widget, pairs: &[(String, String)]| {
            let mut child = container.first_child();
            for (key, value) in pairs {
                let Some(row) = child else {
                    return false;
                };
                let Some(k) = row.first_child().and_downcast::<gtk::Label>() else {
                    return false;
                };
                let Some(v) = row.last_child().and_downcast::<gtk::Label>() else {
                    return false;
                };
                if k.label().as_str() != key {
                    return false;
                }
                if v.label().as_str() != value {
                    v.set_label(value);
                }
                child = row.next_sibling();
            }
            child.is_none()
        };
        let same_grid = left.iter().enumerate().all(|(i, (key, _))| {
            self.left_stats
                .child_at((i % 3) as i32, (i / 3) as i32)
                .and_then(|w| w.first_child())
                .and_downcast::<gtk::Label>()
                .is_some_and(|l| l.label().as_str() == key)
        }) && self
            .left_stats
            .child_at((left.len() % 3) as i32, (left.len() / 3) as i32)
            .is_none();
        if same_grid && reusable(self.inline_box.upcast_ref(), &inline) {
            for (i, (_, value)) in left.iter().enumerate() {
                if let Some(v) = self
                    .left_stats
                    .child_at((i % 3) as i32, (i / 3) as i32)
                    .and_then(|w| w.last_child())
                    .and_downcast::<gtk::Label>()
                    && v.label().as_str() != value
                {
                    v.set_label(value);
                }
            }
            return;
        }
        while let Some(c) = self.legend.first_child() {
            self.legend.remove(&c);
        }
        for (name, color) in legend_items {
            let item = gtk::Box::new(gtk::Orientation::Horizontal, 5);
            let sw = gtk::DrawingArea::new();
            sw.set_size_request(10, 10);
            sw.set_valign(gtk::Align::Center);
            let (r, g, b) = hex_rgb(&color);
            sw.set_draw_func(move |_, c, w, h| {
                c.set_source_rgb(r, g, b);
                c.rectangle(0.0, 0.0, w as f64, h as f64);
                let _ = c.fill();
            });
            let l = gtk::Label::new(Some(&name));
            l.add_css_class("perf-sub");
            item.append(&sw);
            item.append(&l);
            self.legend.append(&item);
        }

        // Left stats grid: 3 columns of key/value cells.
        while let Some(c) = self.left_stats.first_child() {
            self.left_stats.remove(&c);
        }
        for (i, (k, v)) in left.iter().enumerate() {
            let cell = gtk::Box::new(gtk::Orientation::Vertical, 0);
            cell.set_hexpand(true);
            let key = gtk::Label::new(Some(k));
            key.add_css_class("perf-kv-key");
            key.set_xalign(0.0);
            key.set_halign(gtk::Align::Start);
            let val = gtk::Label::new(Some(v));
            val.add_css_class("perf-kv-val");
            val.set_xalign(0.0);
            val.set_halign(gtk::Align::Start);
            val.set_ellipsize(gtk::pango::EllipsizeMode::End);
            cell.append(&key);
            cell.append(&val);
            self.left_stats
                .attach(&cell, (i % 3) as i32, (i / 3) as i32, 1, 1);
        }

        // Right inline list: small key/value lines.
        while let Some(c) = self.inline_box.first_child() {
            self.inline_box.remove(&c);
        }
        for (k, v) in inline {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            let key = gtk::Label::new(Some(&k));
            key.add_css_class("perf-inline-key");
            key.set_xalign(0.0);
            key.set_size_request(140, -1);
            let colon = gtk::Label::new(Some(":"));
            colon.add_css_class("perf-inline-key");
            colon.set_margin_end(6);
            let val = gtk::Label::new(Some(&v));
            val.add_css_class("perf-inline-val");
            val.set_xalign(0.0);
            val.set_hexpand(true);
            val.set_ellipsize(gtk::pango::EllipsizeMode::End);
            row.append(&key);
            row.append(&colon);
            row.append(&val);
            self.inline_box.append(&row);
        }
    }

    fn update_logical(&self, history: &VecDeque<Vec<f64>>, n: usize, palette: &Palette) {
        if self.logical_graphs.borrow().len() != n {
            while let Some(c) = self.logical_grid.first_child() {
                self.logical_grid.remove(&c);
            }
            self.logical_graphs.borrow_mut().clear();
            let cols = if n <= 4 {
                n.max(1)
            } else if n <= 16 {
                4
            } else {
                6
            };
            for i in 0..n {
                let cell = gtk::Box::new(gtk::Orientation::Vertical, 2);
                cell.set_hexpand(true);
                cell.set_halign(gtk::Align::Fill);
                let label = gtk::Label::new(Some(&format!("CPU {i}")));
                label.add_css_class("perf-sub");
                label.set_xalign(0.0);
                let g = Graph::new(palette, false);
                g.widget.set_content_height(74);
                g.widget.set_content_width(60);
                g.widget.set_hexpand(true);
                g.widget.set_halign(gtk::Align::Fill);
                g.widget.set_valign(gtk::Align::Start);
                cell.append(&label);
                cell.append(&g.widget);
                self.logical_grid
                    .attach(&cell, (i % cols) as i32, (i / cols) as i32, 1, 1);
                self.logical_graphs.borrow_mut().push(g);
            }
        }
        let graphs = self.logical_graphs.borrow();
        for (i, g) in graphs.iter().enumerate() {
            let h: VecDeque<f64> = history
                .iter()
                .map(|row| row.get(i).copied().unwrap_or(0.0))
                .collect();
            let hue = (200.0 + i as f64 * 137.5 / n.max(1) as f64) % 360.0;
            g.set_palette(palette);
            g.set_colors(vec![COL_CPU.to_string()]);
            g.set_series(vec![h], Some(100.0));
            let _ = hue;
        }
    }
}

fn mem_pair(mem: &crate::model::MemInfo) -> String {
    let gb = 1024.0 * 1024.0 * 1024.0;
    if mem.total as f64 >= gb {
        format!(
            "{:.1}/{:.1} GB",
            mem.used as f64 / gb,
            mem.total as f64 / gb
        )
    } else {
        let mb = 1024.0 * 1024.0;
        format!(
            "{:.0}/{:.0} MB",
            mem.used as f64 / mb,
            mem.total as f64 / mb
        )
    }
}

fn kbps(bps: f64) -> String {
    let k = bps * 8.0 / 1000.0;
    if k < 0.5 {
        "0".into()
    } else if k >= 100.0 {
        format!("{k:.0}")
    } else {
        format!("{k:.1}")
    }
}

fn virtualization_yes(v: &str) -> String {
    let l = v.to_lowercase();
    if l.is_empty() || l.contains("disabled") || l.contains("no") || l.contains("нет") {
        tr("no").to_string()
    } else {
        tr("yes").to_string()
    }
}

fn hex_rgb(s: &str) -> (f64, f64, f64) {
    let s = s.trim_start_matches('#');
    if s.len() != 6 {
        return (0.0, 0.4, 0.75);
    }
    let parse = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).unwrap_or(0);
    (
        f64::from(parse(0)) / 255.0,
        f64::from(parse(2)) / 255.0,
        f64::from(parse(4)) / 255.0,
    )
}

fn hsl_color(h: f64, s: f64, l: f64) -> String {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h as u32 / 60 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    format!(
        "#{:02x}{:02x}{:02x}",
        ((r + m) * 255.0).round() as u8,
        ((g + m) * 255.0).round() as u8,
        ((b + m) * 255.0).round() as u8
    )
}
