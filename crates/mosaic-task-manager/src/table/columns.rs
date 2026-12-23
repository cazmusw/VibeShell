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
pub(super) fn install(view: &gtk::ColumnView) {
    let cols: [(&str, i32, CellText, Compare, bool); 15] = [
        (
            t("Процесс", "Process"),
            0,
            |r| r.name.clone(),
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
            |r| mem(r.process.vm_kib),
            |a, b| a.process.vm_kib.cmp(&b.process.vm_kib),
            false,
        ),
        (
            t("Чтение", "Disk read"),
            105,
            |r| {
                r.process
                    .read_write_bps
                    .map(|n| rate(n.0))
                    .unwrap_or_else(|| "—".into())
            },
            |a, b| {
                a.process
                    .read_write_bps
                    .map(|v| v.0)
                    .cmp(&b.process.read_write_bps.map(|v| v.0))
            },
            true,
        ),
        (
            t("Запись", "Disk write"),
            105,
            |r| {
                r.process
                    .read_write_bps
                    .map(|n| rate(n.1))
                    .unwrap_or_else(|| "—".into())
            },
            |a, b| {
                a.process
                    .read_write_bps
                    .map(|v| v.1)
                    .cmp(&b.process.read_write_bps.map(|v| v.1))
            },
            false,
        ),
        (
            t("Потоки", "Threads"),
            80,
            |r| r.process.threads.to_string(),
            |a, b| a.process.threads.cmp(&b.process.threads),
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
                r.process
                    .gpu_busy_pct
                    .map_or_else(|| "—".into(), |x| format!("{x}%"))
            },
            |a, b| a.process.gpu_busy_pct.cmp(&b.process.gpu_busy_pct),
            false,
        ),
        (
            "VRAM",
            110,
            |r| mem(r.process.gpu_vram_bytes.map(|n| n / 1024)),
            |a, b| a.process.gpu_vram_bytes.cmp(&b.process.gpu_vram_bytes),
            false,
        ),
        (
            "Nice",
            80,
            |r| r.process.nice.to_string(),
            |a, b| a.process.nice.cmp(&b.process.nice),
            false,
        ),
    ];
    for (idx, (title, width, text, compare, visible)) in cols.into_iter().enumerate() {
        let f = gtk::SignalListItemFactory::new();
        f.connect_setup(move |_, item| {
            let i = item.downcast_ref::<gtk::ListItem>().unwrap();
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            if idx == 0 {
                let image = gtk::Image::new();
                image.set_pixel_size(16);
                line.append(&image);
            }
            let l = gtk::Label::builder()
                .xalign(if (5..11).contains(&idx) { 1. } else { 0. })
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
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
            let val = text(&r);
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
                8 => r.process.read_write_bps.map_or(0, |(a, _)| a / 100_000),
                9 => r.process.read_write_bps.map_or(0, |(_, b)| b / 100_000),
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
pub(super) fn chooser(view: &gtk::ColumnView) -> gtk::MenuButton {
    let b = gtk::MenuButton::builder()
        .icon_name("view-list-symbolic")
        .build();
    let name = t("Показать столбцы", "Visible columns");
    b.set_tooltip_text(Some(name));
    b.update_property(&[gtk::accessible::Property::Label(name)]);
    let pop = gtk::Popover::new();
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let columns = view.columns();
    for i in 0..columns.n_items() {
        let Some(col) = columns.item(i).and_downcast::<gtk::ColumnViewColumn>() else {
            continue;
        };
        let c = gtk::CheckButton::with_label(col.title().as_deref().unwrap_or(""));
        c.set_active(col.is_visible());
        c.set_sensitive(i != 0);
        c.connect_toggled(move |b| col.set_visible(b.is_active()));
        box_.append(&c);
    }
    pop.set_child(Some(&box_));
    b.set_popover(Some(&pop));
    b
}
