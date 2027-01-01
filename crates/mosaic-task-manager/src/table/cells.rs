//! Only currently bound cells are rendered. Stable row data and GTK widget lifetime are independent.
use super::CellText;
use crate::{locale::t, table::Row};
use gtk::{gio, glib, prelude::*};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
type Bound = HashMap<usize, (usize, CellText, glib::WeakRef<gtk::ListItem>)>;
#[derive(Clone, Default)]
pub(crate) struct Cells(
    Rc<RefCell<Bound>>,
    Rc<std::cell::Cell<Scale>>,
    Rc<std::cell::Cell<u64>>,
);
#[derive(Default, Copy, Clone, PartialEq, Eq)]
pub struct Scale {
    pub ram_kib: u64,
    pub disk: u64,
    pub network: u64,
    pub io: (u64, u64),
    pub tcp: (u64, u64),
}
impl Scale {
    fn share(self, idx: usize, r: &Row) -> Option<(u64, &'static str)> {
        let (value, total, unit) = match idx {
            5 => (
                u64::from(r.aggregate_cpu?),
                1000,
                t(
                    "общей мощности всех логических ядер",
                    "of all logical CPU cores",
                ),
            ),
            6 => (r.aggregate_ram?, self.ram_kib, t("всей RAM", "of host RAM")),
            8 => (
                r.resources.io?.0,
                self.io.0,
                t("максимума в списке", "of list maximum"),
            ),
            9 => (
                r.resources.io?.1,
                self.io.1,
                t("максимума в списке", "of list maximum"),
            ),
            12 => (
                u64::from(r.resources.gpu?),
                100,
                t("загрузки GPU", "of GPU utilization"),
            ),
            17 => (
                r.resources.tcp?.0,
                self.tcp.0,
                t("максимума в списке", "of list maximum"),
            ),
            18 => (
                r.resources.tcp?.1,
                self.tcp.1,
                t("максимума в списке", "of list maximum"),
            ),
            20 => (
                r.resources.disk_total()?,
                self.disk,
                t("максимума в списке", "of list maximum"),
            ),
            21 => (
                r.resources.tcp_total()?,
                self.network,
                t("максимума в списке", "of list maximum"),
            ),
            _ => return None,
        };
        (total > 0).then(|| {
            (
                (u128::from(value) * 100 / u128::from(total)).min(u128::from(u64::MAX)) as u64,
                unit,
            )
        })
    }
}
/// Bits refer only to drawn columns; changes to raw lifetime ticks never rebind / paint cells.
pub(crate) fn changed(a: &Row, b: &Row) -> u32 {
    let mut m = 0;
    let mut set = |i, on| {
        if on {
            m |= 1u32 << i;
        }
    };
    set(
        0,
        a.name != b.name
            || a.icon != b.icon
            || a.members != b.members
            || a.expanded != b.expanded
            || a.depth != b.depth
            || a.process.name != b.process.name,
    );
    set(2, a.process.parent != b.process.parent);
    set(3, a.category != b.category);
    set(4, a.process.state != b.process.state);
    set(5, a.aggregate_cpu != b.aggregate_cpu);
    set(6, a.aggregate_ram != b.aggregate_ram);
    set(7, a.resources.vm != b.resources.vm);
    set(
        8,
        a.resources.io.map(|x| x.0) != b.resources.io.map(|x| x.0),
    );
    set(
        9,
        a.resources.io.map(|x| x.1) != b.resources.io.map(|x| x.1),
    );
    set(10, a.resources.threads != b.resources.threads);
    set(11, a.process.user != b.process.user);
    set(
        12,
        a.resources.gpu != b.resources.gpu || (a.members > 1) != (b.members > 1),
    );
    set(
        13,
        a.resources.vram != b.resources.vram || (a.members > 1) != (b.members > 1),
    );
    set(14, a.process.nice != b.process.nice);
    set(15, a.resources.fds != b.resources.fds);
    set(16, a.process.elapsed_seconds != b.process.elapsed_seconds);
    set(
        17,
        a.resources.tcp.map(|x| x.0) != b.resources.tcp.map(|x| x.0),
    );
    set(
        18,
        a.resources.tcp.map(|x| x.1) != b.resources.tcp.map(|x| x.1),
    );
    set(20, a.resources.io != b.resources.io);
    set(21, a.resources.tcp != b.resources.tcp);
    set(22, a.description != b.description);
    set(
        23,
        a.process.cpu_core != b.process.cpu_core || a.members != b.members,
    );
    m
}
pub(crate) struct Anchor {
    pub(crate) id: crate::processes::Identity,
    pub(crate) y: f32,
}
impl Cells {
    pub(super) fn bind(&self, item: &gtk::ListItem, idx: usize, text: CellText) {
        self.0
            .borrow_mut()
            .insert(item.as_ptr() as usize, (idx, text, item.downgrade()));
        render(idx, text, item, self.1.get());
    }
    pub(super) fn unbind(&self, item: &glib::Object) {
        self.0.borrow_mut().remove(&(item.as_ptr() as usize));
    }

    #[cfg(test)]
    pub fn bound_count(&self) -> usize {
        self.0.borrow().len()
    }
    pub fn refresh(&self, changed: &HashMap<crate::processes::Identity, u32>, scale: Scale) {
        let old = self.1.replace(scale);
        let mut scales = 0u32;
        for (i, diff) in [
            (6, old.ram_kib != scale.ram_kib),
            (8, old.io.0 != scale.io.0),
            (9, old.io.1 != scale.io.1),
            (17, old.tcp.0 != scale.tcp.0),
            (18, old.tcp.1 != scale.tcp.1),
            (20, old.disk != scale.disk),
            (21, old.network != scale.network),
        ] {
            if diff {
                scales |= 1 << i;
            }
        }
        if scales == 0 && changed.is_empty() {
            return;
        }
        for (idx, text, weak) in self.0.borrow().values() {
            if let Some(item) = weak.upgrade()
                && let Some(o) = item.item().and_downcast::<glib::BoxedAnyObject>()
                && (scales
                    | changed
                        .get(&o.borrow::<Row>().process.identity)
                        .copied()
                        .unwrap_or(0))
                    & (1 << idx)
                    != 0
            {
                render(*idx, *text, &item, scale);
            }
        }
    }
    pub fn focus_key(&self, view: &gtk::ColumnView) -> Option<crate::processes::Identity> {
        let focus = view.root()?.focus()?;
        self.0
            .borrow()
            .values()
            .filter(|(i, _, _)| *i == 0)
            .find_map(|(_, _, weak)| {
                let item = weak.upgrade()?;
                let mut w = item.child()?;
                loop {
                    if w.css_name() == "row" {
                        break;
                    }
                    w = w.parent()?;
                    if w == view.clone().upcast::<gtk::Widget>() {
                        return None;
                    }
                }
                if focus == w || focus.is_ancestor(&w) {
                    Some(
                        item.item()
                            .and_downcast::<glib::BoxedAnyObject>()?
                            .borrow::<Row>()
                            .process
                            .identity,
                    )
                } else {
                    None
                }
            })
    }
    fn named_cells(&self, view: &gtk::ColumnView) -> Vec<(crate::processes::Identity, f32, u32)> {
        self.0
            .borrow()
            .values()
            .filter(|(i, _, _)| *i == 0)
            .filter_map(|(_, _, w)| {
                let item = w.upgrade()?;
                let widget = item.child()?;
                let y = widget.compute_bounds(view)?.y();
                let id = item
                    .item()
                    .and_downcast::<glib::BoxedAnyObject>()?
                    .borrow::<Row>()
                    .process
                    .identity;
                Some((id, y, item.position()))
            })
            .collect()
    }
    pub fn anchor(&self, view: &gtk::ColumnView, scroll: &gtk::ScrolledWindow) -> Option<Anchor> {
        let value = scroll.vadjustment().value();
        if value < 1.0 {
            return None;
        }
        let mut rows = self.named_cells(view);
        rows.retain(|(_, y, _)| *y >= 45. && *y < view.height() as f32);
        rows.sort_by(|a, b| a.1.total_cmp(&b.1));
        let &(id, y, _) = rows.first()?;
        Some(Anchor { id, y })
    }
    pub fn cancel_anchor(&self) {
        self.2.set(self.2.get().wrapping_add(1));
    }
    pub fn restore_anchor(
        &self,
        view: &gtk::ColumnView,
        scroll: &gtk::ScrolledWindow,
        a: Anchor,
        new: &[crate::processes::Identity],
    ) {
        self.cancel_anchor();
        let token = self.2.get();
        let Some(to) = new.iter().position(|v| *v == a.id) else {
            return;
        };
        let cells = self.clone();
        let adjust = scroll.vadjustment().downgrade();
        let mut_frame = std::cell::Cell::new(0);
        view.add_tick_callback(move |view, _| {
            let frame = mut_frame.get() + 1;
            mut_frame.set(frame);
            let Some(adj) = adjust.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if cells.2.get() != token || !view.is_mapped() || frame > 8 {
                return glib::ControlFlow::Break;
            }
            // GTK performs its own anchoring and virtualized allocation on layout.
            // Correct the actual cell after that layout, not an estimated row pitch.
            if frame < 2 {
                return glib::ControlFlow::Continue;
            }
            if let Some((_, y, _)) = cells
                .named_cells(view)
                .iter()
                .find(|(id, _, _)| *id == a.id)
            {
                let delta = f64::from(*y - a.y);
                if delta.abs() <= 0.75 {
                    return glib::ControlFlow::Break;
                }
                let next = (adj.value() + delta).clamp(
                    adj.lower(),
                    (adj.upper() - adj.page_size()).max(adj.lower()),
                );
                if (next - adj.value()).abs() < 0.75 {
                    return glib::ControlFlow::Break;
                }
                adj.set_value(next);
            } else {
                // The old identity is outside GTK's bound overscan: make it visible
                // without selecting or moving focus, then align its exact pixel offset.
                let info = gtk::ScrollInfo::new();
                info.set_enable_horizontal(false);
                view.scroll_to(
                    to as u32,
                    None::<&gtk::ColumnViewColumn>,
                    gtk::ListScrollFlags::NONE,
                    Some(info),
                );
            }
            glib::ControlFlow::Continue
        });
    }
}
fn render(idx: usize, text: CellText, i: &gtk::ListItem, scale: Scale) {
    let (Some(line), Some(o)) = (
        i.child().and_downcast::<gtk::Box>(),
        i.item().and_downcast::<glib::BoxedAnyObject>(),
    ) else {
        return;
    };
    let r = o.borrow::<Row>();
    let label = line.last_child().and_downcast::<gtk::Label>().unwrap();
    let mut value = text(&r);
    if r.members > 1 && matches!(idx, 12 | 13) && value != "—" {
        value = format!("{} {value}", t("макс.", "max"));
    }
    let absent = value == "—" || idx == 19;
    if absent {
        value = t("н/д", "N/A").into();
    }
    if label.text().as_str() != value {
        label.set_text(&value);
    }
    let mut hint = if idx == 19 {
        t("Энергия отдельного процесса не измеряется. В заголовке — общий разряд батареи, если доступен.","Per-process power is unavailable. The header shows battery discharge when available.").to_owned()
    } else if idx == 0 {
        format!(
            "{value}\n{}: {} · PID {}",
            t("Имя процесса", "Process name"),
            r.process.name,
            r.process.identity.pid
        )
    } else if idx == 6 && r.members > 1 {
        format!(
            "{value} · {}",
            t(
                "Сумма RSS. Общие страницы могут учитываться у нескольких процессов; при неполных измерениях сумма недоступна.",
                "Sum of RSS. Shared pages may count for multiple processes; a missing measurement makes the sum unavailable."
            )
        )
    } else if idx == 23 {
        format!(
            "{value} · {}",
            t(
                "Только отдельный процесс. 100% соответствует одному логическому ядру; многопоточный процесс может превышать 100%.",
                "Individual process only. 100% equals one logical core; multithreaded processes may exceed 100%."
            )
        )
    } else if idx == 21 && absent {
        t("Недостаточно однозначно связанных TCP-счётчиков. Включите измерение TCP в параметрах; UDP и общие сокеты не учитываются.", "No complete attributable TCP sample. Check TCP accounting in Settings; UDP and shared sockets are excluded.").into()
    } else if matches!(idx, 12 | 13) && absent {
        t(
            "Нет совместимых показаний драйвера для процесса или группы.",
            "No compatible driver measurement for this process or group.",
        )
        .into()
    } else if absent {
        t("Измерение недоступно", "Measurement unavailable").into()
    } else if idx == 20
        && let Some((read, write)) = r.resources.io
    {
        format!(
            "{}: {} · {}: {}",
            t("Чтение", "Read"),
            crate::display_values::rate(read),
            t("Запись", "Write"),
            crate::display_values::rate(write)
        )
    } else if idx == 21
        && let Some((rx, tx)) = r.resources.tcp
    {
        format!(
            "TCP ↓ {} · ↑ {} · {}",
            crate::display_values::rate(rx),
            crate::display_values::rate(tx),
            t(
                "только однозначно связанные соединения, без UDP",
                "attributable connections only; excludes UDP"
            )
        )
    } else if matches!(idx, 17 | 18) {
        format!(
            "{value} · {}",
            t(
                "Только измеренные TCP-соединения процесса. В заголовке — весь трафик интерфейсов.",
                "Measured process TCP only. Header: all interface traffic."
            )
        )
    } else {
        value.clone()
    };
    let fraction = scale.share(idx, &r);
    if let Some((pct, units)) = fraction {
        hint.push_str(&format!(
            " · {}: {pct}% {units}",
            t("Интенсивность", "Heat")
        ));
    }
    if label.tooltip_text().as_deref() != Some(hint.as_str()) {
        label.set_tooltip_text(Some(&hint));
    }
    if idx == 0
        && let Some(img) = line.first_child().and_downcast::<gtk::Image>()
    {
        let desc = if r.members > 1 {
            format!(
                "{} · {}: {} · {}",
                t("Группа процессов", "Process group"),
                t("Процессов", "Processes"),
                r.members,
                t(
                    "Enter: развернуть или свернуть",
                    "Enter to expand or collapse"
                )
            )
        } else if r.nested {
            format!("{} {}", t("Уровень дерева", "Tree level"), r.depth + 1)
        } else {
            String::new()
        };
        label.update_property(&[gtk::accessible::Property::Description(&desc)]);
        line.update_state(&[gtk::accessible::State::Expanded(
            (r.members > 1).then_some(r.expanded),
        )]);
        let margin = r.depth.min(8) as i32 * 12;
        if line.margin_start() != margin {
            line.set_margin_start(margin);
        }
        if let Some(icon) = r
            .icon
            .as_deref()
            .and_then(|s| gio::Icon::for_string(s).ok())
        {
            if !img
                .gicon()
                .is_some_and(|present| present.equal(Some(&icon)))
            {
                img.set_from_gicon(&icon);
            }
        } else if img.icon_name().as_deref() != Some("application-x-executable-symbolic") {
            img.set_icon_name(Some("application-x-executable-symbolic"));
        }
    }
    let heat = fraction.map_or(0, |(pct, _)| pct);
    for (class, active) in [
        ("heat-1", (1..10).contains(&heat)),
        ("heat-2", (10..30).contains(&heat)),
        ("heat-3", (30..55).contains(&heat)),
        ("heat-4", (55..80).contains(&heat)),
        ("heat-5", heat >= 80),
    ] {
        if line.has_css_class(class) != active {
            if active {
                line.add_css_class(class)
            } else {
                line.remove_css_class(class)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_heat_is_share_of_all_logical_cores_not_one() {
        let p = crate::table::stress::fixture(1);
        let row = Row {
            description: None,
            process: p.clone(),
            resources: crate::table::resources::Resources::one(&p),
            name: p.name.clone(),
            category: "app",
            aggregate_cpu: Some(125),
            aggregate_ram: p.rss_kib,
            icon: None,
            group: p.identity,
            members: 1,
            nested: false,
            depth: 0,
            expanded: false,
        };
        let (percent, units) = Scale::default().share(5, &row).unwrap();
        assert_eq!(percent, 12); // one saturated core out of eight, 12.5% host capacity, heat truncated
        assert_eq!(
            units,
            t(
                "общей мощности всех логических ядер",
                "of all logical CPU cores"
            )
        );
    }
}
