#[path = "display/capabilities.rs"]
mod capabilities;
#[path = "display/model.rs"]
mod model;
use super::{Center, widgets};
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::Cell,
    io::{BufRead, Write},
    process::{Command, Stdio},
    rc::Rc,
    time::Duration,
};
pub fn guard_entry() -> Option<glib::ExitCode> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("--display-guard") {
        return None;
    }
    let code = match model::guard(&args[1..]) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    };
    Some(glib::ExitCode::from(code as u8))
}
fn size(mode: &str, scale: f64, transform: &str) -> (f64, f64) {
    let (m, _) = mode.split_once('@').unwrap_or((mode, ""));
    let (w, hg) = m.split_once('x').unwrap_or(("1", "1"));
    let mut w = w.parse::<f64>().unwrap_or(1.) / scale;
    let mut ht = hg.parse::<f64>().unwrap_or(1.) / scale;
    if transform.ends_with("90") || transform.ends_with("270") {
        std::mem::swap(&mut w, &mut ht)
    }
    (w, ht)
}
impl Center {
    pub fn displays(self: &Rc<Self>) {
        let area=widgets::card(self.t("Подключённые дисплеи","Connected displays"),self.t("Перетащите выбранный экран на схеме или введите координаты. Изменения требуют подтверждения.","Drag the selected display in the diagram or enter its coordinates. Changes require confirmation."));
        self.items.append(&area);
        if let Some(d) = gdk::Display::default() {
            for m in d.monitors().iter::<gdk::Monitor>().flatten() {
                let g = m.geometry();
                let hz = m.refresh_rate();
                let rate = if hz > 0 {
                    format!(", {:.2} Hz", f64::from(hz) / 1000.)
                } else {
                    String::new()
                };
                area.append(&widgets::text(
                    &format!(
                        "{} · {} × {}{} · {}×",
                        m.connector().unwrap_or_default(),
                        g.width(),
                        g.height(),
                        rate,
                        m.scale()
                    ),
                    "",
                ));
            }
        }
        let refresh = widgets::button(self.t("Обновить список дисплеев", "Refresh displays"));
        let w = Rc::downgrade(self);
        refresh.connect_clicked(move |_| {
            if let Some(s) = w.upgrade() {
                s.paint(None);
            }
        });
        area.append(&refresh);
        let weak = Rc::downgrade(self);
        let target = area.downgrade();
        glib::spawn_future_local(async move {
            let states = gio::spawn_blocking(model::editable).await;
            let (Some(s), Some(area)) = (weak.upgrade(), target.upgrade()) else {
                return;
            };
            match states{Ok(Ok(outputs))if !outputs.is_empty()=>s.display_editor(&area,outputs),_=>area.append(&widgets::text(s.t("Композитор не предоставил изменяемые режимы. Доступны только сведения GDK.","The compositor did not expose editable modes. Only GDK display information is available."),"mosaic-muted"))}
        });
    }
    fn display_editor(self: &Rc<Self>, parent: &gtk::Box, outputs: Vec<model::Output>) {
        let names = outputs.iter().map(|h| h.name.as_str()).collect::<Vec<_>>();
        let select = gtk::DropDown::from_strings(&names);
        select.update_property(&[gtk::accessible::Property::Label(
            self.t("Выбранный монитор", "Selected monitor"),
        )]);
        parent.append(&select);
        let form = gtk::Box::new(gtk::Orientation::Vertical, 7);
        parent.append(&form);
        let outputs = Rc::new(outputs);
        let weak = Rc::downgrade(self);
        let build = Rc::new(move |index: usize| {
            let Some(s) = weak.upgrade() else { return };
            while let Some(w) = form.first_child() {
                form.remove(&w);
            }
            let Some(h) = outputs.get(index) else { return };
            let h = h.clone();
            let opts = h.modes.iter().map(String::as_str).collect::<Vec<_>>();
            let mode = gtk::DropDown::from_strings(&opts);
            mode.set_selected(h.modes.iter().position(|v| *v == h.now.mode).unwrap_or(0) as u32);
            let x = gtk::SpinButton::with_range(-65536., 65536., 1.);
            x.set_value(h.now.x as f64);
            let y = gtk::SpinButton::with_range(-65536., 65536., 1.);
            y.set_value(h.now.y as f64);
            let scale = gtk::SpinButton::with_range(0.25, 8., 0.25);
            scale.set_digits(2);
            scale.set_value(h.now.scale);
            let rot = gtk::DropDown::from_strings(model::ROT);
            rot.set_selected(
                model::ROT
                    .iter()
                    .position(|v| *v == h.now.transform)
                    .unwrap_or(0) as u32,
            );
            let scheme = gtk::DrawingArea::new();
            scheme.set_content_height(125);
            scheme.set_hexpand(true);
            scheme.update_property(&[gtk::accessible::Property::Label(
                s.t("Схема расположения дисплеев", "Display arrangement diagram"),
            )]);
            form.append(&scheme);
            super::field_preview::numeric(&form, &scale, "display-scale", s.en.get());
            let o = outputs.clone();
            let md = mode.clone();
            let rt = rot.clone();
            let sc = scale.clone();
            let x2 = x.clone();
            let y2 = y.clone();
            let rect = Rc::new(Cell::new((0.0, 0.0, 0.0, 0.0)));
            let hit = rect.clone();
            let factor = Rc::new(Cell::new(0.1));
            let f = factor.clone();
            scheme.set_draw_func(move |w, c, width, height| {
                let rects = o
                    .iter()
                    .enumerate()
                    .map(|(i, hh)| {
                        let (width, height) = if i == index {
                            size(
                                hh.modes
                                    .get(md.selected() as usize)
                                    .map_or(hh.now.mode.as_str(), String::as_str),
                                sc.value(),
                                model::ROT.get(rt.selected() as usize).unwrap_or(&"normal"),
                            )
                        } else {
                            size(&hh.now.mode, hh.now.scale, &hh.now.transform)
                        };
                        (
                            if i == index {
                                x2.value()
                            } else {
                                hh.now.x as f64
                            },
                            if i == index {
                                y2.value()
                            } else {
                                hh.now.y as f64
                            },
                            width,
                            height,
                        )
                    })
                    .collect::<Vec<_>>();
                let minx = rects.iter().map(|r| r.0).fold(f64::INFINITY, f64::min);
                let miny = rects.iter().map(|r| r.1).fold(f64::INFINITY, f64::min);
                let maxx = rects
                    .iter()
                    .map(|r| r.0 + r.2)
                    .fold(f64::NEG_INFINITY, f64::max);
                let maxy = rects
                    .iter()
                    .map(|r| r.1 + r.3)
                    .fold(f64::NEG_INFINITY, f64::max);
                let k = ((width as f64 - 10.) / (maxx - minx).max(1.))
                    .min((height as f64 - 10.) / (maxy - miny).max(1.))
                    .max(0.001);
                f.set(k);
                let color = w.color();
                c.set_source_rgba(
                    color.red() as f64,
                    color.green() as f64,
                    color.blue() as f64,
                    1.,
                );
                for (i, (a, b, ww, hh)) in rects.into_iter().enumerate() {
                    let xx = 5. + (a - minx) * k;
                    let yy = 5. + (b - miny) * k;
                    if i == index {
                        hit.set((xx, yy, xx + ww * k, yy + hh * k));
                    }
                    c.set_line_width(if i == index { 3. } else { 1. });
                    c.rectangle(
                        xx + 2.,
                        yy + 2.,
                        (ww * k - 4.).max(1.),
                        (hh * k - 4.).max(1.),
                    );
                    let _ = c.stroke();
                    c.move_to(xx + 7., yy + 17.);
                    let _ = c.show_text(&(i + 1).to_string());
                }
            });
            let start = Rc::new(Cell::new((0., 0., 1.)));
            let begin = start.clone();
            let x0 = x.clone();
            let y0 = y.clone();
            let drag = gtk::GestureDrag::new();
            drag.connect_drag_begin(move |g, px, py| {
                let (a, b, c, d) = rect.get();
                if px < a || px > c || py < b || py > d {
                    g.set_state(gtk::EventSequenceState::Denied);
                    return;
                }
                begin.set((x0.value(), y0.value(), factor.get()))
            });
            let x0 = x.clone();
            let y0 = y.clone();
            drag.connect_drag_update(move |_, dx, dy| {
                let (a, b, k) = start.get();
                x0.set_value((a + dx / k).round());
                y0.set_value((b + dy / k).round());
            });
            scheme.add_controller(drag);
            let weak = scheme.downgrade();
            x.connect_value_changed(move |_| {
                if let Some(sc) = weak.upgrade() {
                    sc.queue_draw()
                }
            });
            let weak = scheme.downgrade();
            y.connect_value_changed(move |_| {
                if let Some(sc) = weak.upgrade() {
                    sc.queue_draw()
                }
            });
            let redraw = scheme.downgrade();
            mode.connect_selected_notify(move |_| {
                if let Some(sc) = redraw.upgrade() {
                    sc.queue_draw();
                }
            });
            let redraw = scheme.downgrade();
            rot.connect_selected_notify(move |_| {
                if let Some(sc) = redraw.upgrade() {
                    sc.queue_draw();
                }
            });
            let redraw = scheme.downgrade();
            scale.connect_value_changed(move |_| {
                if let Some(sc) = redraw.upgrade() {
                    sc.queue_draw();
                }
            });
            if let Some(neighbour) = outputs.iter().find(|other| other.name != h.name) {
                let (w, _) = size(
                    &neighbour.now.mode,
                    neighbour.now.scale,
                    &neighbour.now.transform,
                );
                let right = f64::from(neighbour.now.x) + w.round();
                let top = neighbour.now.y;
                let b = widgets::button(&format!(
                    "{} {}",
                    s.t("Расширить справа от", "Extend to the right of"),
                    neighbour.name
                ));
                let px = x.clone();
                let py = y.clone();
                b.connect_clicked(move |_| {
                    px.set_value(right);
                    py.set_value(f64::from(top));
                });
                form.append(&b);
            }
            for (name, input) in [
                (
                    s.t("Разрешение и частота", "Resolution & refresh rate"),
                    mode.clone().upcast::<gtk::Widget>(),
                ),
                (s.t("Координата X", "X coordinate"), x.clone().upcast()),
                (s.t("Координата Y", "Y coordinate"), y.clone().upcast()),
                (s.t("Масштаб", "Scale"), scale.clone().upcast()),
                (s.t("Ориентация", "Orientation"), rot.clone().upcast()),
            ] {
                let r = gtk::Box::new(gtk::Orientation::Horizontal, 5);
                let l = widgets::text(name, "");
                l.set_hexpand(true);
                r.append(&l);
                input.update_property(&[gtk::accessible::Property::Label(name)]);
                r.append(&input);
                form.append(&r);
            }
            if let Some(hdr) = h.hdr {
                form.append(&widgets::text(
                    &format!(
                        "{}: {hdr}. {}",
                        s.t("HDR по данным монитора", "Display-reported HDR"),
                        s.t(
                            "Это возможности устройства, а не активный режим вывода.",
                            "This is a hardware capability, not the current output mode."
                        )
                    ),
                    "mosaic-muted",
                ));
            }
            let vrr = gtk::CheckButton::with_label(s.t(
                "Переменная частота обновления (VRR)",
                "Variable refresh rate (VRR)",
            ));
            if h.vrr_editable {
                vrr.set_active(h.now.vrr.unwrap_or(false));
                form.append(&vrr);
            } else {
                let info = match h.now.vrr {
                    Some(true) => s.t(
                        "VRR включена. Композитор не разрешил переключение.",
                        "VRR is on. The compositor did not allow switching.",
                    ),
                    _ => s.t(
                        "Переключение VRR недоступно для этого выхода.",
                        "VRR switching is unavailable for this output.",
                    ),
                };
                form.append(&widgets::text(info, "mosaic-muted"));
            }
            let b = widgets::button(s.t(
                "Проверить изменения на 15 секунд…",
                "Preview changes for 15 seconds…",
            ));
            form.append(&b);
            let weak = Rc::downgrade(&s);
            b.connect_clicked(move |btn| {
                let Some(s) = weak.upgrade() else { return };
                let Some(m) = h.modes.get(mode.selected() as usize) else {
                    return;
                };
                let Some(rot) = model::ROT.get(rot.selected() as usize) else {
                    return;
                };
                let target = model::State {
                    mode: m.clone(),
                    x: x.value_as_int(),
                    y: y.value_as_int(),
                    scale: scale.value(),
                    transform: rot.to_string(),
                    vrr: if h.vrr_editable {
                        Some(vrr.is_active())
                    } else {
                        h.now.vrr
                    },
                };
                if target.same(&h.now) {
                    s.status(s.t("Параметры не изменились.", "No changes to preview."));
                    return;
                }
                s.preview(btn, &h, &target);
            });
        });
        let b = build.clone();
        select.connect_selected_notify(move |d| b(d.selected() as usize));
        build(0);
    }
    fn preview(self: &Rc<Self>, button: &gtk::Button, h: &model::Output, new: &model::State) {
        let mut args = vec!["--display-guard".into(), h.name.clone()];
        args.extend(h.now.wire());
        args.extend(new.wire());
        let Ok(bin) = std::env::current_exe() else {
            return;
        };
        let s = self.clone();
        let b = button.downgrade();
        button.set_sensitive(false);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || -> Result<_, String> {
                let mut child = Command::new(bin)
                    .args(args)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|e| e.to_string())?;
                let mut line = String::new();
                std::io::BufReader::new(child.stdout.take().ok_or("stdout")?)
                    .read_line(&mut line)
                    .map_err(|e| e.to_string())?;
                if line.trim() != "APPLIED" {
                    let e = child.wait_with_output().map_err(|e| e.to_string())?;
                    return Err(String::from_utf8_lossy(&e.stderr)
                        .chars()
                        .take(500)
                        .collect());
                }
                Ok(child)
            })
            .await;
            let mut child = match result {
                Ok(Ok(c)) => c,
                Ok(Err(e)) => {
                    s.status(&format!(
                        "{}: {e}",
                        s.t("Изменения не применены", "Changes not applied")
                    ));
                    if let Some(b) = b.upgrade() {
                        b.set_sensitive(true)
                    }
                    return;
                }
                Err(_) => {
                    s.status(s.t("Не удалось запустить проверку.", "Could not start preview."));
                    if let Some(b) = b.upgrade() {
                        b.set_sensitive(true)
                    }
                    return;
                }
            };
            let dialog=gtk::AlertDialog::builder().modal(true).message(s.t("Сохранить параметры дисплея?","Keep display changes?")).detail(s.t("Без подтверждения исходные параметры будут возвращены автоматически.","The previous settings will be restored automatically unless you keep these changes.")).buttons([s.t("Вернуть","Revert"),s.t("Сохранить","Keep")]).cancel_button(0).default_button(0).build();
            let keep = futures_lite::future::race(
                async { dialog.choose_future(Some(&s.window)).await == Ok(1) },
                async {
                    glib::timeout_future(Duration::from_secs(13)).await;
                    false
                },
            )
            .await;
            let result = gio::spawn_blocking(move || {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(if keep { b"KEEP\n" } else { b"REVERT\n" });
                }
                child.wait().ok().and_then(|v| v.code())
            })
            .await
            .ok()
            .flatten();
            s.status(match result {
                Some(0) => s.t("Параметры дисплея сохранены.", "Display settings kept."),
                Some(10) => s.t(
                    "Исходные параметры дисплея восстановлены.",
                    "Previous display settings restored.",
                ),
                _ => s.t(
                    "Дисплей изменился или отключился. Проверьте текущие параметры.",
                    "Display changed or disconnected. Review the current settings.",
                ),
            });
            if s.route.borrow().as_str() == "display" {
                s.paint(None);
            }
        });
    }
}
