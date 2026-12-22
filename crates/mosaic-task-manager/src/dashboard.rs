#[path = "dashboard/meter.rs"]
mod meter;

use crate::{
    display_values::{capacity, pct, rate},
    metrics::Load,
};
use gtk::prelude::*;
use meter::Meter;

pub struct Dashboard([Meter; 5]);

impl Dashboard {
    pub fn new(parent: &gtk::Box) -> Self {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_homogeneous(true);
        row.add_css_class("meters");
        parent.append(&row);
        Self([
            Meter::new(&row, "ЦП", (0.33, 0.70, 1.), true),
            Meter::new(&row, "Память", (0.72, 0.54, 1.), true),
            Meter::new(&row, "ГП", (0.39, 0.85, 0.67), true),
            Meter::new(&row, "Диск", (1., 0.74, 0.36), false),
            Meter::new(&row, "Сеть", (0.28, 0.83, 0.91), false),
        ])
    }
    pub fn update(&self, load: Load, threads: u64) {
        let [cpu, mem, gpu, disk, net] = &self.0;
        cpu.set(
            load.cpu.map(|v| v as f64 / 10.),
            pct(load.cpu),
            format!("Потоков: {threads}"),
        );
        if let Some((used, total)) = load.memory {
            let percent = 100. * used as f64 / total as f64;
            mem.set(
                Some(percent),
                format!("{percent:.0} %"),
                capacity(used * 1024, total * 1024),
            );
        } else {
            mem.set(None, "—".into(), "Нет данных".into());
        }
        if let Some((name, busy, (used, total))) = load.gpu {
            gpu.set(
                Some(busy as f64),
                format!("{busy} %"),
                format!("VRAM  {}", capacity(used, total)),
            );
            gpu.detail.set_tooltip_text(Some(&format!(
                "{name} · Видеопамять {}",
                capacity(used, total)
            )));
            gpu.graph.set_tooltip_text(Some(&name));
        } else {
            gpu.set(None, "—".into(), "Нет данных".into());
        }
        for (meter, data, a, b) in [
            (disk, load.disk, "Чт.", "Зап."),
            (net, load.network, "↓", "↑"),
        ] {
            if let Some((rx, tx)) = data {
                let total = rx.saturating_add(tx);
                meter.set(
                    Some(total as f64),
                    rate(total),
                    format!("{a} {}  {b} {}", rate(rx), rate(tx)),
                );
            } else {
                meter.set(None, "—".into(), "Нет данных".into());
            }
        }
    }
}
