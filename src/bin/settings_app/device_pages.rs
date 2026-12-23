use super::{Center, fields, widgets};
use gtk::{gio, glib, prelude::*};
use mosaic_shell_tools::{
    panel::{LayoutEdit, LayoutEditor},
    settings::Panel,
};
use std::rc::Rc;
impl Center {
    pub(super) fn quick_page(self: &Rc<Self>) {
        for key in [
            "general.do_not_disturb",
            "general.reduced_motion",
            "theme.mode",
            "theme.symbolic_icon_weight",
        ] {
            if let Some(f) = fields::FIELDS.iter().find(|f| f.key == key) {
                self.field(f, false);
            }
        }
        let lock = widgets::button(self.t("Заблокировать экран", "Lock screen"));
        let weak = Rc::downgrade(self);
        lock.connect_clicked(move |b| {
            let weak = weak.clone();
            let button = b.downgrade();
            b.set_sensitive(false);
            glib::spawn_future_local(async move {
                let result = mosaic_shell_tools::device_settings::lock().await;
                if let Err(e) = result
                    && let Some(s) = weak.upgrade()
                {
                    s.status(e);
                }
                if let Some(b) = button.upgrade() {
                    b.set_sensitive(true);
                }
            });
        });
        self.items.append(&lock);
        for id in [
            "wifi",
            "bluetooth",
            "brightness",
            "audio",
            "media",
            "power",
            "temperatures",
            "notifications",
            "theme",
        ] {
            self.route_link(id);
        }
    }
    pub(super) fn panel_layout(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let editor = LayoutEditor::new(move |edit| {
            let Some(s) = weak.upgrade() else { return };
            if s.syncing.get() || s.managed {
                return;
            }
            let current = s.cfg.borrow();
            let Some(config) = current.as_ref() else {
                return;
            };
            let Some(mut p) = config
                .cfg
                .get("panel")
                .and_then(|v| v.clone().try_into::<Panel>().ok())
            else {
                return;
            };
            match edit {
                LayoutEdit::CompactTray(value) => p.compact_tray = value,
                LayoutEdit::Move(item, delta) => {
                    let Some(index) = p.order.iter().position(|v| *v == item) else {
                        return;
                    };
                    let Some(next) = index.checked_add_signed(delta) else {
                        return;
                    };
                    if next >= p.order.len() {
                        return;
                    };
                    p.order.swap(index, next);
                }
                LayoutEdit::Visible(item, on) => {
                    if !item.can_hide() {
                        return;
                    }
                    p.hidden.retain(|v| *v != item);
                    if on {
                        if !p.order.contains(&item) {
                            p.order.push(item);
                        }
                    } else {
                        p.hidden.push(item);
                    }
                }
                LayoutEdit::Reset => {
                    let base = Panel::default();
                    p.order = base.order;
                    p.hidden = base.hidden;
                    p.compact_tray = base.compact_tray;
                }
            }
            // One revision-checked patch; order + hidden must never be split across writes.
            let table = toml::Value::try_from(&p);
            if let Ok(v) = table {
                let patch = format!(
                    "panel.order={}\npanel.hidden={}\npanel.compact_tray={}",
                    v["order"], v["hidden"], p.compact_tray
                );
                let rev = config.rev;
                drop(current);
                s.mutate("ApplyPatch", (rev, patch).to_variant());
            }
        });
        self.items.append(editor.widget());
        self.bindings.borrow_mut().push(Box::new(move |snap, on| {
            editor.widget().set_sensitive(on);
            if let Some(p) = snap
                .and_then(|s| s.cfg.get("panel"))
                .and_then(|v| v.clone().try_into::<Panel>().ok())
            {
                editor.sync(&p);
            }
        }));
    }
    pub(super) fn temperatures(self: &Rc<Self>) {
        use mosaic_shell_tools::temperatures::{self, Kind, Reading};
        let text = widgets::text(self.t("Чтение датчиков…", "Reading sensors…"), "");
        text.set_selectable(true);
        self.items.append(&text);
        let history = widgets::text("", "mosaic-muted");
        self.items.append(&history);
        let label = text.downgrade();
        let series = history.downgrade();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let mut samples = std::collections::VecDeque::with_capacity(30);
            loop {
                let Ok(snap) = gio::spawn_blocking(temperatures::read_system).await else {
                    break;
                };
                {
                    let (Some(s), Some(l), Some(hist)) =
                        (weak.upgrade(), label.upgrade(), series.upgrade())
                    else {
                        break;
                    };
                    if s.route.borrow().as_str() != "temperatures" || !s.window.is_visible() {
                        break;
                    }
                    let mut rows = Vec::new();
                    for sense in &snap.sensors {
                        let value = match sense.reading {
                            Reading::Value { milli_celsius } => {
                                format!("{:.1} °C", f64::from(milli_celsius) / 1000.)
                            }
                            Reading::Suspended => s.t("Устройство спит", "Device suspended").into(),
                            Reading::Unavailable => s.t("Нет данных", "Unavailable").into(),
                        };
                        let group = match sense.kind {
                            Kind::Cpu => "CPU",
                            Kind::Gpu => "GPU",
                            Kind::Storage => s.t("Накопители", "Storage"),
                            Kind::Other => s.t("Прочее", "Other"),
                        };
                        rows.push(format!(
                            "{group} · {} · {}: {value}",
                            sense.source, sense.label
                        ));
                    }
                    if rows.is_empty() {
                        rows.push(
                            s.t(
                                "Доступных датчиков температуры нет",
                                "No temperature sensors available",
                            )
                            .into(),
                        );
                    }
                    let current = rows.join("\n");
                    if l.text() != current {
                        l.set_text(&current);
                    }
                    if samples.len() == 30 {
                        samples.pop_front();
                    }
                    samples.push_back(snap.hottest(Kind::Cpu));
                    let history = samples
                        .iter()
                        .map(|n| {
                            n.map_or_else(|| "–".into(), |m| format!("{:.0}", f64::from(m) / 1000.))
                        })
                        .collect::<Vec<_>>()
                        .join(" · ");
                    hist.set_text(&format!(
                        "{}: {history}",
                        s.t(
                            "История максимума CPU (°C, шаг 3 с)",
                            "CPU maximum history (°C, every 3 s)"
                        )
                    ));
                }
                glib::timeout_future(std::time::Duration::from_secs(3)).await;
                if label.upgrade().is_none() {
                    break;
                }
            }
        });
    }
}
