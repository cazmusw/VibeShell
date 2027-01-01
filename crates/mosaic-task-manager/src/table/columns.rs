use crate::{
    display_values::{mem, pct, rate},
    locale::{state, t},
    menu,
    table::{Row, category_label},
};
use gtk::{glib, prelude::*};
use std::cmp::Ordering;
pub(super) type CellText = fn(&Row) -> String;
pub(super) type Compare = fn(&Row, &Row) -> Ordering;
type Column = (&'static str, i32, CellText, Compare, bool);
fn single_cpu_core(r: &Row) -> Option<u32> {
    (r.members == 1).then_some(r.process.cpu_core).flatten()
}
fn specs() -> [Column; 24] {
    [
        (
            t("Имя", "Name"),
            220,
            |r| {
                if r.members > 1 {
                    format!(
                        "{} {} ({})",
                        if r.expanded { "▾" } else { "▸" },
                        r.name,
                        r.members
                    )
                } else {
                    r.name.clone()
                }
            },
            |a, b| a.name.cmp(&b.name),
            true,
        ),
        (
            "PID",
            75,
            |r| r.process.identity.pid.to_string(),
            |a, b| a.process.identity.pid.cmp(&b.process.identity.pid),
            true,
        ),
        (
            "PPID",
            75,
            |r| r.process.parent.to_string(),
            |a, b| a.process.parent.cmp(&b.process.parent),
            false,
        ),
        (
            t("Тип", "Category"),
            115,
            |r| category_label(r.category).into(),
            |a, b| a.category.cmp(b.category),
            true,
        ),
        (
            t("Состояние", "State"),
            110,
            |r| state(r.process.state).into(),
            |a, b| a.process.state.cmp(b.process.state),
            false,
        ),
        (
            t("ЦП", "CPU"),
            86,
            |r| pct(r.aggregate_cpu),
            |a, b| a.aggregate_cpu.cmp(&b.aggregate_cpu),
            true,
        ),
        (
            t("Память (RSS)", "Memory (RSS)"),
            112,
            |r| mem(r.aggregate_ram),
            |a, b| a.aggregate_ram.cmp(&b.aggregate_ram),
            true,
        ),
        (
            t("Вирт. память", "Virtual memory"),
            120,
            |r| mem(r.resources.vm),
            |a, b| a.resources.vm.cmp(&b.resources.vm),
            false,
        ),
        (
            t("Чтение", "Disk read"),
            105,
            |r| {
                r.resources
                    .io
                    .map(|n| rate(n.0))
                    .unwrap_or_else(|| "—".into())
            },
            |a, b| {
                a.resources
                    .io
                    .map(|v| v.0)
                    .cmp(&b.resources.io.map(|v| v.0))
            },
            true,
        ),
        (
            t("Запись", "Disk write"),
            105,
            |r| {
                r.resources
                    .io
                    .map(|n| rate(n.1))
                    .unwrap_or_else(|| "—".into())
            },
            |a, b| {
                a.resources
                    .io
                    .map(|v| v.1)
                    .cmp(&b.resources.io.map(|v| v.1))
            },
            false,
        ),
        (
            t("Потоки", "Threads"),
            80,
            |r| r.resources.threads.to_string(),
            |a, b| a.resources.threads.cmp(&b.resources.threads),
            true,
        ),
        (
            t("Пользователь", "User"),
            120,
            |r| r.process.user.clone(),
            |a, b| a.process.user.cmp(&b.process.user),
            false,
        ),
        (
            "GPU",
            80,
            |r| {
                r.resources
                    .gpu
                    .map_or_else(|| "—".into(), |x| format!("{x}%"))
            },
            |a, b| a.resources.gpu.cmp(&b.resources.gpu),
            false,
        ),
        (
            "VRAM",
            110,
            |r| mem(r.resources.vram.map(|n| n / 1024)),
            |a, b| a.resources.vram.cmp(&b.resources.vram),
            false,
        ),
        (
            "Nice",
            80,
            |r| r.process.nice.to_string(),
            |a, b| a.process.nice.cmp(&b.process.nice),
            false,
        ),
        (
            t("Дескрипторы", "File descriptors"),
            114,
            |r| {
                r.resources
                    .fds
                    .map_or_else(|| "—".into(), |v| v.to_string())
            },
            |a, b| a.resources.fds.cmp(&b.resources.fds),
            false,
        ),
        (
            t("Время работы", "Elapsed time"),
            120,
            |r| crate::display_values::elapsed(r.process.elapsed_seconds),
            |a, b| a.process.elapsed_seconds.cmp(&b.process.elapsed_seconds),
            false,
        ),
        (
            t("TCP приём", "TCP receive"),
            120,
            |r| r.resources.tcp.map_or_else(|| "—".into(), |(v, _)| rate(v)),
            |a, b| {
                a.resources
                    .tcp
                    .map(|v| v.0)
                    .cmp(&b.resources.tcp.map(|v| v.0))
            },
            false,
        ),
        (
            t("TCP отправка", "TCP send"),
            120,
            |r| r.resources.tcp.map_or_else(|| "—".into(), |(_, v)| rate(v)),
            |a, b| {
                a.resources
                    .tcp
                    .map(|v| v.1)
                    .cmp(&b.resources.tcp.map(|v| v.1))
            },
            false,
        ),
        (
            t("Мощность", "Power"),
            116,
            |_| t("н/д", "N/A").to_owned(),
            |_, _| Ordering::Equal,
            false,
        ),
        (
            t("Диск", "Disk"),
            105,
            |r| r.resources.disk_total().map_or_else(|| "—".into(), rate),
            |a, b| a.resources.disk_total().cmp(&b.resources.disk_total()),
            false,
        ),
        (
            t("Сеть (TCP)", "Network (TCP)"),
            115,
            |r| r.resources.tcp_total().map_or_else(|| "—".into(), rate),
            |a, b| a.resources.tcp_total().cmp(&b.resources.tcp_total()),
            false,
        ),
        (
            t("Описание", "Description"),
            160,
            |r| r.description.clone().unwrap_or_else(|| "—".into()),
            |a, b| a.description.cmp(&b.description),
            false,
        ),
        (
            t("ЦП · 100% на ядро", "CPU · 100% per core"),
            150,
            |r| pct(single_cpu_core(r)),
            |a, b| single_cpu_core(a).cmp(&single_cpu_core(b)),
            false,
        ),
    ]
}
pub(super) fn sum(v: Option<(u64, u64)>) -> Option<u64> {
    v.map(|(a, b)| a.saturating_add(b))
}
pub(super) fn clipboard_spec(key: &str) -> Option<(&'static str, CellText)> {
    let i = super::layout::KEYS.iter().position(|k| *k == key)?;
    let (name, _, f, ..) = specs()[i];
    Some((name, f))
}
pub(super) fn tsv_field(s: &str) -> String {
    let clean: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.trim_start().starts_with(['=', '+', '-', '@']) {
        format!("'{clean}")
    } else {
        clean
    }
}
#[cfg(test)]
mod clipboard_tests {
    #[test]
    fn hostile_names_remain_one_literal_spreadsheet_cell() {
        assert_eq!(super::tsv_field(" =A1\tX\nY"), "' =A1 X Y");
        assert_eq!(super::tsv_field("Добро"), "Добро");
        for key in ["argv", "env", "exe-path"] {
            assert!(super::clipboard_spec(key).is_none());
        }
    }
}
pub(super) fn grouped_sort(view: &gtk::ColumnView) -> Option<(Compare, bool)> {
    let sorter = view.sorter().and_downcast::<gtk::ColumnViewSorter>()?;
    let id = sorter.primary_sort_column()?.id()?;
    let i = super::layout::KEYS.iter().position(|k| *k == id.as_str())?;
    Some((
        specs()[i].3,
        sorter.primary_sort_order() == gtk::SortType::Descending,
    ))
}
pub(super) fn fit_width(view: &gtk::ColumnView, col: &gtk::ColumnViewColumn) -> i32 {
    let key = col.id().unwrap_or_default();
    if key == "name" {
        return -1;
    }
    let standard = super::layout::KEYS
        .iter()
        .position(|id| *id == key.as_str())
        .map_or(90, |i| specs()[i].1);
    let example = match key.as_str() {
        "read" | "write" | "tcp-rx" | "tcp-tx" | "disk" | "network" => "999.9 MB/s",
        "rss" | "vram" | "vm" => "99999.9 MiB",
        "elapsed" => "99999:59:59",
        "cpu" | "cpu-core" | "gpu" => "9999.9 %",
        _ => "999999",
    };
    let title = col.title().unwrap_or_default();
    let measured = view
        .create_pango_layout(Some(&title))
        .pixel_size()
        .0
        .max(view.create_pango_layout(Some(example)).pixel_size().0);
    standard.max(measured + 28).clamp(52, 640)
}
pub(super) fn title(key: &str) -> Option<&'static str> {
    let i = super::layout::KEYS.iter().position(|k| *k == key)?;
    Some(specs()[i].0)
}
pub(super) fn update_totals(view: &gtk::ColumnView, l: &crate::metrics::Load) {
    use crate::display_values::{pct, rate};
    let names = specs();
    let cols = view.columns();
    for i in 0..cols.n_items() {
        let Some(c) = cols.item(i).and_downcast::<gtk::ColumnViewColumn>() else {
            continue;
        };
        let Some(key) = c.id() else { continue };
        let Some(n) = super::layout::KEYS.iter().position(|k| *k == key.as_str()) else {
            continue;
        };
        let unavailable = || t("н/д", "N/A").to_owned();
        let value = match key.as_str() {
            "cpu" => l.cpu.map_or_else(unavailable, |v| pct(Some(v))),
            "rss" => l
                .memory
                .filter(|(_, total)| *total > 0)
                .map_or_else(unavailable, |(used, total)| {
                    format!("{} %", u128::from(used) * 100 / u128::from(total))
                }),
            "read" | "write" => l
                .disk
                .map_or_else(unavailable, |(a, b)| rate(if n == 8 { a } else { b })),
            "tcp-rx" | "tcp-tx" => l.network.map_or_else(unavailable, |(a, b)| {
                format!(
                    "{} {}",
                    t("все:", "all:"),
                    rate(if n == 17 { a } else { b })
                )
            }),
            "disk" => sum(l.disk).map_or_else(unavailable, rate),
            "network" => sum(l.network).map_or_else(unavailable, rate),
            "gpu" => l
                .gpu_busy_percent
                .map_or_else(unavailable, |v| format!("{v} %")),
            "power" => l.power_watts.map_or_else(unavailable, |v| {
                format!(
                    "{}{v:.1} {}",
                    if l.power_estimated { "≈" } else { "" },
                    t("Вт", "W")
                )
            }),
            _ => continue,
        };
        let text = format!("{value}\n{}", names[n].0);
        if c.title().as_deref() != Some(&text) {
            c.set_title(Some(&text));
        }
    }
}
pub(super) fn headers() -> gtk::SignalListItemFactory {
    let f = gtk::SignalListItemFactory::new();
    f.connect_setup(|_, item| {
        let h = item.downcast_ref::<gtk::ListHeader>().unwrap();
        let label = gtk::Label::builder().xalign(0.).build();
        label.add_css_class("task-category-heading");
        h.set_child(Some(&label));
    });
    f.connect_bind(|_, item| {
        let h = item.downcast_ref::<gtk::ListHeader>().unwrap();
        if let (Some(row), Some(label)) = (
            h.item().and_downcast::<glib::BoxedAnyObject>(),
            h.child().and_downcast::<gtk::Label>(),
        ) {
            let text = match row.borrow::<Row>().category {
                "app" => t("Приложения", "Applications"),
                "system" => t("Системные процессы", "System processes"),
                _ => t("Фоновые процессы", "Background processes"),
            };
            label.set_text(text);
        }
    });
    f
}
#[path = "cells.rs"]
mod cells;
pub(super) use cells::{Cells, Scale, changed};
pub(super) fn install(view: &gtk::ColumnView) -> Cells {
    let cells = Cells::default();
    for (idx, (title, width, text, compare, visible)) in specs().into_iter().enumerate() {
        let f = gtk::SignalListItemFactory::new();
        f.connect_setup(move |_, item| {
            let i = item.downcast_ref::<gtk::ListItem>().unwrap();
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            if idx == 0 {
                let image = gtk::Image::builder()
                    .accessible_role(gtk::AccessibleRole::Presentation)
                    .build();
                image.set_pixel_size(16);
                line.append(&image);
            }
            let numeric = matches!(idx,1|2|5..=10|12..=18|20|21|23);
            let l = gtk::Label::builder()
                .xalign(if numeric { 1. } else { 0. })
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            if numeric {
                l.add_css_class("task-number");
            }
            menu::install(&l, i);
            line.append(&l);
            i.set_child(Some(&line));
        });
        let bound = cells.clone();
        f.connect_bind(move |_, obj| {
            let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
            bound.bind(item, idx, text);
        });
        let bound = cells.clone();
        f.connect_unbind(move |_, obj| bound.unbind(obj));
        let col = gtk::ColumnViewColumn::new(Some(title), Some(f));
        col.set_id(Some(super::layout::KEYS[idx]));
        col.set_expand(idx == 0);
        if width > 0 {
            col.set_fixed_width(width);
        }
        col.set_resizable(true);
        col.set_visible(visible);
        col.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| {
            let a = a.downcast_ref::<glib::BoxedAnyObject>().unwrap();
            let b = b.downcast_ref::<glib::BoxedAnyObject>().unwrap();
            compare(&a.borrow(), &b.borrow()).into()
        })));
        view.append_column(&col);
        if idx == 5 {
            view.sort_by_column(Some(&col), gtk::SortType::Descending);
        }
    }
    cells
}
