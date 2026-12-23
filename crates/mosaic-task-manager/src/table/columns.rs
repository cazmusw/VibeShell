use crate::{
    display_values::{mem, pct, rate},
    locale::{state, t},
    menu,
    table::{Row, category_label},
};
use gtk::{gio, glib, prelude::*};
use std::cmp::Ordering;
type CellText = fn(&Row) -> String;
type Compare = fn(&Row, &Row) -> Ordering;
type Column = (&'static str, i32, CellText, Compare, bool);
fn specs() -> [Column; 19] {
    [
        (
            t("Процесс", "Process"),
            0,
            |r| r.name.clone(),
            |a, b| a.process.name.cmp(&b.process.name),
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
            "CPU",
            86,
            |r| pct(r.aggregate_cpu),
            |a, b| a.aggregate_cpu.cmp(&b.aggregate_cpu),
            true,
        ),
        (
            "RAM",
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
    ]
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
pub(super) fn install(view: &gtk::ColumnView) {
    for (idx, (title, width, text, compare, visible)) in specs().into_iter().enumerate() {
        let f = gtk::SignalListItemFactory::new();
        f.connect_setup(move |_, item| {
            let i = item.downcast_ref::<gtk::ListItem>().unwrap();
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            if idx == 0 {
                let image = gtk::Image::new();
                image.set_pixel_size(16);
                line.append(&image);
            }
            let numeric = matches!(idx,1|2|5..=10|12..=18);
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
        f.connect_bind(move |_, item| {
            let i = item.downcast_ref::<gtk::ListItem>().unwrap();
            let (Some(box_), Some(o)) = (
                i.child().and_downcast::<gtk::Box>(),
                i.item().and_downcast::<glib::BoxedAnyObject>(),
            ) else {
                return;
            };
            let r = o.borrow::<Row>();
            let l = box_.last_child().and_downcast::<gtk::Label>().unwrap();
            let mut val = text(&r);
            if r.members > 1 && matches!(idx, 12 | 13) && val != "—" {
                val = format!("{} {val}", t("макс.", "max"));
            }
            l.set_text(&val);
            l.set_tooltip_text(Some(&val));
            if idx == 0
                && let Some(im) = box_.first_child().and_downcast::<gtk::Image>()
            {
                if let Some(icon) = r
                    .icon
                    .as_deref()
                    .and_then(|s| gio::Icon::for_string(s).ok())
                {
                    im.set_from_gicon(&icon);
                } else {
                    im.set_icon_name(Some("application-x-executable-symbolic"));
                }
            }
            for cls in ["heat-1", "heat-2", "heat-3"] {
                box_.remove_css_class(cls);
            }
            let value = match idx {
                5 => r.aggregate_cpu.unwrap_or(0) as u64,
                6 => r.aggregate_ram.unwrap_or(0) / 2048,
                8 => r.resources.io.map_or(0, |(a, _)| a / 100_000),
                9 => r.resources.io.map_or(0, |(_, b)| b / 100_000),
                12 => u64::from(r.resources.gpu.unwrap_or(0)) * 3,
                13 => r.resources.vram.unwrap_or(0) / (2 * 1024 * 1024),
                17 => r.resources.tcp.map_or(0, |(r, _)| r / 100_000),
                18 => r.resources.tcp.map_or(0, |(_, w)| w / 100_000),
                _ => 0,
            };
            if value > 0 {
                box_.add_css_class(if value >= 250 {
                    "heat-3"
                } else if value >= 50 {
                    "heat-2"
                } else {
                    "heat-1"
                });
            }
        });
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
}
