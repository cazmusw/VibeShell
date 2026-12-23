use super::{Center, backend, widgets};
use gtk::{glib, prelude::*};
use std::{rc::Rc, time::Duration};

fn number(v: &toml::Value) -> Option<f64> {
    v.as_float()
        .or_else(|| v.as_integer().map(|n| n as f64))
        .filter(|n| n.is_finite() && *n >= 0.0)
}
fn translate(raw: &str, en: bool) -> &str {
    let labels = &[
        ("running", "Активно", "Running"),
        ("static", "Статично", "Static"),
        ("paused", "Приостановлено", "Paused"),
        ("idle", "Простой", "Idle"),
        ("unavailable", "Недоступно", "Unavailable"),
        ("color", "Цвет", "Color"),
        ("image", "Изображение", "Image"),
        ("animation", "Анимация", "Animation"),
        ("video", "Видео", "Video"),
        ("none", "Нет", "None"),
        ("scene", "Сцена", "Scene"),
        ("web", "Веб", "Web"),
        ("reduced_motion", "Уменьшение движения", "Reduced motion"),
        ("covered", "Перекрыто окнами", "Covered"),
        ("fullscreen", "Полноэкранное окно", "Fullscreen window"),
        ("battery", "От батареи", "Battery power"),
        ("power_saver", "Энергосбережение", "Power saver"),
        ("no_frames", "Нет кадров", "No frames"),
        ("web", "Веб-проект", "Web project"),
        ("scene2d", "Двумерная сцена", "2D scene"),
        ("no_wallpaper", "Обои не заданы", "No wallpaper"),
        ("session_locked", "Сеанс заблокирован", "Session locked"),
        ("sleeping", "Система спит", "Sleeping"),
    ];
    labels
        .iter()
        .find(|(k, _, _)| *k == raw)
        .map_or(raw, |(_, ru, en_label)| if en { en_label } else { ru })
}
fn describe(raw: &str, en: bool) -> Result<String, String> {
    if raw.len() > 65536 {
        return Err("Report too large".into());
    }
    let cfg: toml::Value = toml::from_str(raw).map_err(|e| e.to_string())?;
    if cfg.get("schema_version").and_then(toml::Value::as_integer) != Some(1) {
        return Err("Unsupported diagnostics format".into());
    }
    let t = |ru, en_s| if en { en_s } else { ru };
    let mut groups = Vec::new();
    if let Some(outputs) = cfg.get("outputs").and_then(toml::Value::as_array) {
        for o in outputs.iter().take(128) {
            let val = |k| o.get(k).and_then(toml::Value::as_str);
            let strval = |k| val(k).map(|s| translate(s, en)).unwrap_or("—");
            let mut lines = vec![format!(
                "{} · {} · {}",
                val("connector").unwrap_or("—"),
                strval("kind"),
                strval("state")
            )];
            if let Some(r) = val("reason").filter(|s| !s.is_empty()) {
                lines.push(format!("{}: {}", t("Причина", "Reason"), translate(r, en)));
            }
            if let (Some(w), Some(h)) = (
                o.get("width").and_then(toml::Value::as_integer),
                o.get("height").and_then(toml::Value::as_integer),
            ) {
                lines.push(format!(
                    "{}: {w} × {h}",
                    t("Декодированный кадр", "Decoded frame")
                ));
            }
            let n = |k| o.get(k).and_then(number);
            let opt = |k, div| n(k).map_or_else(|| "—".into(), |x| format!("{:.1}", x / div));
            lines.push(format!(
                "{}: {} FPS · {} ms",
                t("Доставка кадров GTK", "GTK frame delivery"),
                opt("fps", 1.),
                opt("frame_ms", 1.)
            ));
            if let Some(pid) = o.get("decoder_pid").and_then(toml::Value::as_integer) {
                lines.push(format!(
                    "{} PID {pid} · CPU {}% · Σ RSS {} MiB",
                    t("Рендерер", "Renderer"),
                    opt("decoder_cpu_percent", 1.),
                    opt("decoder_rss_bytes", 1048576.)
                ));
            }
            groups.push(lines.join("\n"));
        }
    }
    Ok(if groups.is_empty() {
        t("Нет активных выходов.", "No active outputs.").into()
    } else {
        groups.join("\n\n")
    })
}
impl Center {
    pub fn wallpaper_stats(self: &Rc<Self>) {
        let area=widgets::card(self.t("Показатели по мониторам","Per-monitor readings"),self.t("FPS измеряется при доставке кадров, не по герцовке экрана. Прочерк означает отсутствие измерения. Один декодер может обслуживать несколько выходов. RSS суммируется по процессам рендерера и может включать общие страницы.","FPS measures delivered frames, not display refresh. A dash means not measured. One decoder may serve multiple outputs. Summed renderer RSS can include shared pages."));
        let label = widgets::text(self.t("Чтение…", "Reading…"), "");
        label.set_selectable(true);
        area.append(&label);
        self.items.append(&area);
        let weak = Rc::downgrade(self);
        let target = label.downgrade();
        glib::spawn_future_local(async move {
            loop {
                let (Some(s), Some(l)) = (weak.upgrade(), target.upgrade()) else {
                    break;
                };
                if !l.is_mapped() {
                    if l.root().is_none() {
                        break;
                    }
                } else {
                    let bus = s.bus.borrow().clone();
                    let raw = if let Some(bus) = bus {
                        backend::call(&bus, "GetWallpaperRuntime", None)
                            .await
                            .and_then(|v| {
                                v.get::<(String,)>()
                                    .map(|(raw,)| raw)
                                    .ok_or("Unexpected diagnostics reply".into())
                            })
                    } else {
                        Err("D-Bus".into())
                    };
                    let out = raw
                        .and_then(|r| describe(&r, s.en.get()))
                        .unwrap_or_else(|e| {
                            format!(
                                "{}: {e}",
                                s.t("Показатели недоступны", "Metrics unavailable")
                            )
                        });
                    if l.text().as_str() != out {
                        l.set_text(&out);
                    }
                }
                drop(l);
                drop(s);
                glib::timeout_future(Duration::from_secs(2)).await;
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_telemetry_not_zero() {
        let s = describe(
            "schema_version=1\n[[outputs]]\nconnector='DP-1'\nkind='image'\nstate='static'\n",
            true,
        )
        .unwrap();
        assert!(s.contains("DP-1 · Image · Static") && s.contains("— FPS") && !s.contains("PID"));
        assert!(describe("schema_version=8", false).is_err());
    }
}
