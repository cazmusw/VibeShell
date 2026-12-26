//! User-invoked, isolated setting previews. Only the fixed canvas is repainted.
#[path = "preview_model.rs"]
mod model;
use super::{
    Center,
    fields::{self, Field, Kind},
    widgets,
};
use gtk::{cairo, gdk, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
type V = toml::Value;

pub(super) fn button(s: &Rc<Center>, f: &'static Field) -> gtk::Button {
    let name = format!("{}: {}", s.t("Предпросмотр", "Preview"), s.tr(f.name));
    let b = widgets::icon_button("media-playback-start-symbolic", &name);
    let weak = Rc::downgrade(s);
    b.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            show(&s, f);
        }
    });
    b
}
fn repr(v: &V) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}
fn alternative(f: &Field, value: &V, original: &V) -> V {
    if value != original {
        return original.clone();
    }
    match f.kind {
        Kind::Toggle => V::Boolean(!value.as_bool().unwrap_or(false)),
        Kind::Number(min, max, _) => V::Integer(if value.as_integer() == Some(min) {
            max
        } else {
            min
        }),
        Kind::Choice(opt) => V::String(
            opt.iter()
                .find(|(k, _)| Some(*k) != value.as_str())
                .map_or("", |(k, _)| *k)
                .into(),
        ),
        Kind::Color => V::String(
            if value.as_str() == Some("#2A7759") {
                "#4675AC"
            } else {
                "#2A7759"
            }
            .into(),
        ),
        Kind::String => V::String(
            if value.as_str() == Some("HDMI-1") {
                "DP-1"
            } else {
                "HDMI-1"
            }
            .into(),
        ),
    }
}
fn temporal(k: &str) -> bool {
    matches!(
        k,
        "theme.animation_percent"
            | "general.reduced_motion"
            | "dock.auto_hide"
            | "dock.show_delay_ms"
            | "dock.hide_delay_ms"
            | "dock.magnification"
            | "dock.hover.zoom_percent"
            | "dock.hover.radius_percent"
            | "dock.hover.background_percent"
            | "dock.hover.grow_ms"
            | "dock.hover.shrink_ms"
            | "dock.hover.easing"
            | "dock.hover.cards_enabled"
            | "dock.hover.cards_show_delay_ms"
            | "dock.hover.cards_hide_delay_ms"
            | "dock.hover.hold_to_bottom_edge"
            | "dock.minimize_on_click"
            | "general.do_not_disturb"
    )
}
fn show(s: &Rc<Center>, f: &'static Field) {
    let current = s
        .cfg
        .borrow()
        .as_ref()
        .and_then(|snap| fields::value(&snap.cfg, f.key))
        .cloned();
    let from_session = current.is_some();
    let Some(value) = current.or_else(|| {
        toml::Value::try_from(mosaic_core::settings::Settings::default())
            .ok()
            .and_then(|v| fields::value(&v, f.key).cloned())
    }) else {
        return;
    };
    let w = gtk::Window::builder()
        .transient_for(&s.window)
        .modal(true)
        .destroy_with_parent(true)
        .title(s.tr(f.name))
        .default_width(430)
        .build();
    w.add_css_class("mosaic-settings");
    w.add_css_class("mosaic-surface");
    let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
    col.set_margin_start(12);
    col.set_margin_end(12);
    col.set_margin_top(12);
    col.set_margin_bottom(12);
    col.append(&widgets::text(s.tr(f.name), "heading"));
    col.append(&widgets::text(s.tr(f.desc), "mosaic-muted"));
    col.append(&widgets::text(
        s.t(
            "Это образец. Пробное значение не записывается в настройки.",
            "This is a sample. The trial value is not saved.",
        ),
        "mosaic-muted",
    ));
    let caption = widgets::text(
        &format!(
            "{}: {}",
            if from_session {
                s.t("Текущее значение", "Current value")
            } else {
                s.t("Значение по умолчанию", "Default value")
            },
            repr(&value)
        ),
        "",
    );
    col.append(&caption);
    let trial = Rc::new(RefCell::new(value.clone()));
    let frame = Rc::new(Cell::new(f64::INFINITY));
    let generation = Rc::new(Cell::new(0_u64));
    let a = gtk::DrawingArea::builder()
        .content_width(180)
        .content_height(148)
        .hexpand(true)
        .build();
    a.add_css_class("settings-sample-canvas");
    a.update_property(&[
        gtk::accessible::Property::Label(s.tr(f.name)),
        gtk::accessible::Property::Description(s.tr(f.desc)),
    ]);
    let val = trial.clone();
    let time = frame.clone();
    let en = s.en.get();
    let original = value.clone();
    a.set_draw_func(move |w, c, width, height| {
        let v = val.borrow();
        let ms = time.get();
        let blend = if temporal(f.key) {
            1.0
        } else {
            model::progress(ms, 140., 320.)
        };
        // Crossfade two actual semantic states for properties with no intrinsic motion.
        // Cairo groups and saved CTM keep every frame inside the same fixed allocation.
        if blend < 1.0 {
            let from = alternative(f, &v, &original);
            let _ = c.save();
            c.push_group();
            draw(w, c, (width, height), f.key, &from, f64::INFINITY, en);
            let _ = c.pop_group_to_source();
            let _ = c.paint_with_alpha(1. - blend);
            let _ = c.restore();
        }
        if blend > 0.0 {
            let _ = c.save();
            c.push_group();
            draw(w, c, (width, height), f.key, &v, ms, en);
            let _ = c.pop_group_to_source();
            let _ = c.paint_with_alpha(blend);
            let _ = c.restore();
        }
    });
    col.append(&a);
    let result = widgets::text("", "");
    col.append(&result);
    let heading = s.t("Пробное значение", "Trial value");
    col.append(&widgets::text(heading, "heading"));
    let set: Rc<dyn Fn(V)> = Rc::new({
        let val = trial.clone();
        let a = a.clone();
        let frame = frame.clone();
        let gen_ = generation.clone();
        let result = result.clone();
        let original = value.clone();
        move |v| {
            gen_.set(gen_.get().wrapping_add(1));
            frame.set(f64::INFINITY);
            val.replace(v.clone());
            a.queue_draw();
            let from = alternative(f, &v, &original);
            let name = if temporal(f.key) {
                if en { "Trial" } else { "Проба" }
            } else if en {
                "Sample comparison"
            } else {
                "Сравнение в образце"
            };
            result.set_text(&if temporal(f.key) {
                format!("{name}: {}", repr(&v))
            } else {
                format!("{name}: {} → {}", repr(&from), repr(&v))
            });
        }
    });
    set(value.clone());
    match f.kind {
        Kind::Toggle => {
            let b = gtk::CheckButton::with_label(s.t("Включено", "Enabled"));
            b.set_active(value.as_bool().unwrap_or(false));
            b.connect_toggled(move |b| set(V::Boolean(b.is_active())));
            col.append(&b);
        }
        Kind::Number(min, max, step) => {
            let b = gtk::SpinButton::with_range(min as f64, max as f64, step as f64);
            b.set_value(value.as_integer().unwrap_or(min) as f64);
            b.update_property(&[gtk::accessible::Property::Label(heading)]);
            b.connect_value_changed(move |b| set(V::Integer(b.value_as_int().into())));
            col.append(&b);
        }
        Kind::Choice(opt) => {
            let choices = opt.iter().map(|(_, n)| s.tr(*n)).collect::<Vec<_>>();
            let b = gtk::DropDown::from_strings(&choices);
            b.update_property(&[gtk::accessible::Property::Label(heading)]);
            if let Some(i) = opt.iter().position(|(id, _)| Some(*id) == value.as_str()) {
                b.set_selected(i as u32)
            }
            b.connect_selected_notify(move |b| {
                if let Some((id, _)) = opt.get(b.selected() as usize) {
                    set(V::String((*id).into()))
                }
            });
            col.append(&b);
        }
        Kind::Color | Kind::String => {
            let b = gtk::Entry::new();
            b.set_max_length(256);
            b.set_text(value.as_str().unwrap_or(""));
            b.update_property(&[gtk::accessible::Property::Label(heading)]);
            b.connect_changed(move |b| set(V::String(b.text().into())));
            col.append(&b);
        }
    }
    let play = widgets::button(s.t("Показать действие", "Play example"));
    col.append(&play);
    let stop = widgets::button(s.t("Закрыть", "Close"));
    col.append(&stop);
    let ww = w.downgrade();
    stop.connect_clicked(move |_| {
        if let Some(w) = ww.upgrade() {
            w.close();
        }
    });
    let gen_ = generation.clone();
    let val = trial.clone();
    let t = frame.clone();
    let canvas = a.clone();
    play.connect_clicked(move |_| {
        let token = gen_.get().wrapping_add(1);
        gen_.set(token);
        let reduced = gtk::Settings::default().is_some_and(|s| !s.is_gtk_enable_animations())
            || (f.key == "general.reduced_motion" && val.borrow().as_bool() == Some(true));
        if reduced {
            t.set(f64::INFINITY);
            canvas.queue_draw();
            result.set_text(&format!(
                "{}: {}",
                if en {
                    "Static example (reduced motion)"
                } else {
                    "Статический образец (движение ограничено)"
                },
                repr(&val.borrow())
            ));
            return;
        }
        let total = model::span(f.key, val.borrow().as_integer().unwrap_or(100) as f64);
        let start = Cell::new(None::<i64>);
        let t = t.clone();
        let gen_ = gen_.clone();
        t.set(0.);
        canvas.queue_draw();
        canvas.add_tick_callback(move |area, clock| {
            if gen_.get() != token || !area.is_mapped() {
                return glib::ControlFlow::Break;
            }
            let now = clock.frame_time();
            let first = start.get().unwrap_or(now);
            start.set(Some(first));
            let ms = (now - first) as f64 / 1000.;
            t.set(ms.min(total));
            area.queue_draw();
            if ms >= total {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    });
    let gen_ = generation;
    w.connect_unmap(move |_| gen_.set(gen_.get().wrapping_add(1)));
    w.set_child(Some(&col));
    w.present();
}

fn fill(c: &cairo::Context, color: &gdk::RGBA, alpha: f64) {
    c.set_source_rgba(
        color.red().into(),
        color.green().into(),
        color.blue().into(),
        alpha,
    );
}
fn rect(c: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.max(0.).min(w / 2.).min(h / 2.);
    if r < 0.5 {
        c.rectangle(x, y, w, h);
        return;
    }
    let pi = std::f64::consts::PI;
    c.new_sub_path();
    c.arc(x + w - r, y + r, r, -pi / 2., 0.);
    c.arc(x + w - r, y + h - r, r, 0., pi / 2.);
    c.arc(x + r, y + h - r, r, pi / 2., pi);
    c.arc(x + r, y + r, r, pi, 1.5 * pi);
    c.close_path();
}
fn shape(c: &cairo::Context, fg: &gdk::RGBA, box_: (f64, f64, f64, f64), radius: f64, a: f64) {
    fill(c, fg, a);
    rect(c, box_.0, box_.1, box_.2, box_.3, radius);
    let _ = c.fill();
}
fn words(c: &cairo::Context, fg: &gdk::RGBA, x: f64, y: f64, s: &str) {
    fill(c, fg, 1.);
    c.move_to(x, y);
    let _ = c.show_text(s);
}
fn draw(
    area: &gtk::DrawingArea,
    c: &cairo::Context,
    (w, h): (i32, i32),
    k: &str,
    v: &V,
    ms: f64,
    en: bool,
) {
    if w < 1 || h < 1 {
        return;
    }
    let factor = (w as f64 / 320.).min(h as f64 / 140.);
    c.translate(
        (w as f64 - 320. * factor) / 2.,
        (h as f64 - 140. * factor) / 2.,
    );
    c.scale(factor, factor);
    let ink = area.color();
    let accent = mosaic_design::swatch(mosaic_design::Swatch::Accent).unwrap_or(ink);
    let stage = model::progress(ms, 0., 350.);
    let n = v.as_integer().unwrap_or(0) as f64;
    let b = v.as_bool().unwrap_or(false);
    let s = v.as_str().unwrap_or("");
    let t = |r: &'static str, e: &'static str| if en { e } else { r };
    c.set_font_size(13.);
    let screen = |x: f64, width: f64| {
        fill(c, &ink, 0.64);
        rect(c, x, 4., width, 128., 6.);
        c.set_line_width(1.5);
        let _ = c.stroke();
    };
    let is_dual = matches!(
        k,
        "dock.all_outputs"
            | "panel.all_outputs"
            | "dock.current_output_only"
            | "dock.preferred_output"
    );
    if is_dual {
        for (i, x) in [5., 164.].into_iter().enumerate() {
            screen(x, 150.);
            words(c, &ink, x + 9., 26., if i == 0 { "DP-1" } else { "HDMI-1" });
            let chosen = match k {
                "dock.preferred_output" => {
                    if s.is_empty() || s == "DP-1" {
                        i == 0
                    } else if s == "HDMI-1" {
                        i == 1
                    } else {
                        false
                    }
                }
                "dock.current_output_only" => true,
                _ => i == 0 || b,
            };
            if chosen {
                let y = if k == "panel.all_outputs" { 37. } else { 103. };
                shape(c, &accent, (x + 14., y, 121., 12.), 3., 0.85);
                if k == "dock.current_output_only" {
                    for j in 0..if b { 1 } else { 2 } {
                        shape(
                            c,
                            &ink,
                            (x + 28. + j as f64 * 28., y - 13., 15., 12.),
                            2.,
                            1.,
                        );
                    }
                }
            }
        }
        if k == "dock.preferred_output" && !s.is_empty() && s != "DP-1" && s != "HDMI-1" {
            words(
                c,
                &ink,
                13.,
                68.,
                t("Нет в этом образце", "Not in this example"),
            );
        }
        return;
    }
    screen(5., 310.);
    if k.starts_with("panel.") {
        let y = if k == "panel.edge" && s == "bottom" {
            94.
        } else {
            14.
        };
        let ph = if k == "panel.height" { n * 0.68 } else { 28. };
        let alpha = if k == "panel.transparency_percent" {
            1. - n / 100.
        } else {
            0.42
        };
        let bg = if k == "panel.background_color" {
            gdk::RGBA::parse(s).unwrap_or(accent)
        } else {
            accent
        };
        shape(c, &bg, (12., y, 296., ph), 3., alpha);
        let size = if k == "panel.icon_size" {
            n * 0.65
        } else {
            14.
        };
        let gap = if k == "panel.compact_tray" && b {
            2.
        } else {
            8.
        };
        for i in 0..3 {
            shape(
                c,
                &ink,
                (
                    22. + i as f64 * (size + gap),
                    y + (ph - size) / 2.,
                    size,
                    size,
                ),
                3.,
                0.92,
            );
        }
        let clock = match s {
            "time12" => "5:45 PM",
            "date_time" => "16.05 · 17:45",
            "weekday_time" => t("Пн 17:45", "Mon 17:45"),
            _ => "17:45",
        };
        words(c, &ink, 198., y + ph / 2. + 5., clock);
        return;
    }
    if k.starts_with("dock.") {
        let mut visible = true;
        let mut cards = false;
        let mut window = true;
        let mut mag = 1.;
        let mut cursor = 0.;
        let reverse = matches!(
            k,
            "dock.hover.shrink_ms" | "dock.hide_delay_ms" | "dock.hover.cards_hide_delay_ms"
        );
        match k {
            "dock.enabled" => visible = b,
            "dock.auto_hide" => visible = !b || ms < 250.,
            "dock.show_delay_ms" | "dock.hide_delay_ms" => {
                let disp = model::progress(ms, 100. + n, 100.);
                visible = if reverse { disp < 1. } else { disp > 0. };
            }
            "dock.hover.cards_show_delay_ms" | "dock.hover.cards_hide_delay_ms" => {
                let disp = model::progress(ms, 100. + n, 80.);
                cards = if reverse { disp < 1. } else { disp > 0. };
            }
            "dock.hover.cards_enabled" => cards = b && stage > 0.3,
            "dock.magnification" => mag += if b { 0.6 * stage } else { 0. },
            "dock.hover.zoom_percent" => mag += n / 100. * stage,
            "dock.hover.radius_percent" => {
                cursor = 0.55;
                mag += 0.7 * (1. - 55. / n.max(1.)).max(0.) * stage;
            }
            "dock.hover.grow_ms" | "dock.hover.shrink_ms" => {
                let disp = model::progress(ms, 100., n);
                mag += 0.65 * if reverse { 1. - disp } else { disp };
            }
            "dock.hover.easing" => mag += 0.8 * model::easing(s, model::progress(ms, 50., 500.)),
            "dock.hover.hold_to_bottom_edge" => {
                cursor = 1.;
                mag += if b || stage < 0.5 { 0.6 } else { 0. };
            }
            "dock.minimize_on_click" => window = !b || stage < 0.6,
            _ => {}
        }
        if k == "dock.minimize_on_click" && window {
            shape(c, &ink, (75., 25., 148., 42.), 3., 0.45);
        }
        if cards {
            shape(c, &ink, (137., 34., 62., 36.), 4., 0.56);
        }
        if !visible {
            return;
        }
        let vertical = k == "dock.edge" && s != "bottom";
        let cell = if k == "dock.icon_size" {
            (n * 0.5).clamp(16., 40.)
        } else {
            25.
        };
        let visual = if k == "dock.icon_visual_percent" {
            n / 100.
        } else {
            0.8
        };
        let gap = if k == "dock.spacing" { n * 0.55 } else { 6. };
        let padding = if k == "dock.padding" { n * 0.65 } else { 6. };
        let count = if (k == "dock.show_pins" || k == "dock.show_utilities") && !b {
            2
        } else {
            3
        };
        let extent = (cell + gap) * count as f64 - gap + 2. * padding;
        let extra = if k == "dock.hover.background_percent" {
            n * 0.5 * stage
        } else {
            0.
        };
        let height = cell + 2. * padding + extra;
        let margin = if k == "dock.bottom_margin" {
            n * 0.78
        } else {
            8.
        };
        let mut x = (320. - extent) / 2.;
        let mut y = 127. - height - margin;
        if k == "dock.window_gap" {
            shape(c, &ink, (22., 8., 276., y - 8. - n * 0.78), 4., 0.45);
        }
        if vertical {
            x = if s == "right" { 278. } else { 15. };
            y = (136. - extent) / 2.;
        }
        let bg = if k == "dock.background_color" {
            gdk::RGBA::parse(s).unwrap_or(accent)
        } else {
            accent
        };
        let alpha = if k == "dock.transparency_percent" {
            1. - n / 100.
        } else {
            0.52
        };
        let radius = if k == "dock.corner_radius" {
            n * 0.64
        } else {
            7.
        };
        shape(
            c,
            &bg,
            if vertical {
                (x, y, height, extent)
            } else {
                (x, y, extent, height)
            },
            radius,
            alpha,
        );
        for i in 0..count {
            let span = cell * visual * if i == 1 { mag } else { 1. };
            let pos = padding + i as f64 * (cell + gap) + cell / 2.;
            let (cx, cy) = if vertical {
                (x + height / 2., y + pos)
            } else {
                (x + pos, y + height / 2.)
            };
            if k == "dock.icon_filter" {
                bitmap(c, &ink, cx - span / 2., cy - span / 2., span, s);
            } else {
                shape(
                    c,
                    &ink,
                    (cx - span / 2., cy - span / 2., span, span),
                    if i == 0 { 7. } else { 2. },
                    0.95,
                );
            }
            if k == "dock.show_running_indicators" && b {
                shape(c, &ink, (cx - 2., cy + span / 2. + 1., 4., 2.), 1., 1.);
            }
        }
        if cursor > 0. {
            let x = 160. + if cursor < 1. { 16. } else { 0. };
            let y = if cursor == 1. { 127. } else { 72. };
            fill(c, &ink, 1.);
            c.move_to(x, y);
            c.line_to(x + 8., y + 4.);
            c.line_to(x + 3., y + 10.);
            c.close_path();
            let _ = c.fill();
        }
        return;
    }
    let fg = if k == "theme.mode" && s != "system" {
        if s == "light" {
            gdk::RGBA::BLACK
        } else {
            gdk::RGBA::WHITE
        }
    } else {
        ink
    };
    if k == "theme.mode" && s != "system" {
        shape(
            c,
            if s == "light" {
                &gdk::RGBA::WHITE
            } else {
                &gdk::RGBA::BLACK
            },
            (8., 7., 304., 122.),
            3.,
            1.,
        );
    }
    if k == "general.do_not_disturb" {
        if !b && stage > 0. {
            shape(c, &accent, (90., 18., 201., 28.), 4., 0.45);
            words(c, &fg, 103., 37., t("Уведомление", "Notification"));
        }
        return;
    }
    let sample = if k == "general.language" {
        match s {
            "ru" => "Настройки",
            "en" => "Settings",
            _ => t("Настройки", "Settings"),
        }
    } else {
        t("Настройки", "Settings")
    };
    let gap = if k == "theme.density" {
        match s {
            "compact" => 3.,
            "spacious" => 14.,
            _ => 8.,
        }
    } else {
        7.
    };
    let radius = if k == "theme.radius" { n * 0.65 } else { 4. };
    let bg = if k == "theme.accent" {
        gdk::RGBA::parse(s).unwrap_or(accent)
    } else {
        accent
    };
    let opacity = if k == "theme.surface_opacity" {
        n / 100.
    } else {
        0.26
    };
    if k == "theme.material" && s == "wallpaper_tint" {
        shape(c, &accent, (24., 15., 272., 101.), 8., 0.25);
    }
    if k == "theme.accent_source" {
        words(
            c,
            &fg,
            23.,
            32.,
            if s == "wallpaper" {
                t("Акцент: из обоев", "Accent: wallpaper")
            } else {
                t("Акцент: системный", "Accent: system")
            },
        );
    } else {
        words(c, &fg, 23., 32., sample);
    }
    let shift = if k == "theme.animation_percent" {
        model::progress(ms, 30., 120. * 100. / n.max(1.)) * 48.
    } else if k == "general.reduced_motion" {
        if b { 48. } else { stage * 48. }
    } else {
        0.
    };
    for i in 0..2 {
        let y = 44. + i as f64 * (23. + gap);
        shape(c, &bg, (24. + shift, y, 126., 22.), radius, opacity);
        fill(c, &fg, 1.);
        c.set_line_width(if k == "theme.symbolic_icon_weight" {
            match s {
                "bold" => 3.2,
                "medium" => 2.3,
                _ => 1.3,
            }
        } else {
            1.6
        });
        c.move_to(34. + shift, y + 10.);
        c.line_to(38. + shift, y + 14.);
        c.line_to(46. + shift, y + 6.);
        let _ = c.stroke();
    }
}
fn bitmap(c: &cairo::Context, fg: &gdk::RGBA, x: f64, y: f64, size: f64, filter: &str) {
    let Ok(surf) = cairo::ImageSurface::create(cairo::Format::ARgb32, 4, 4) else {
        return;
    };
    let Ok(p) = cairo::Context::new(&surf) else {
        return;
    };
    fill(&p, fg, 1.);
    for (a, b) in [(0, 0), (1, 1), (2, 2), (3, 3), (3, 0), (2, 1)] {
        p.rectangle(a as f64, b as f64, 1., 1.);
    }
    let _ = p.fill();
    let _ = c.save();
    c.translate(x, y);
    c.scale(size / 4., size / 4.);
    if c.set_source_surface(&surf, 0., 0.).is_ok() {
        c.source().set_filter(match filter {
            "nearest" => cairo::Filter::Nearest,
            "smooth" => cairo::Filter::Best,
            _ => cairo::Filter::Bilinear,
        });
        let _ = c.paint();
    }
    let _ = c.restore();
}
