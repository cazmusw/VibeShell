//! User-invoked, isolated setting previews. Only the fixed canvas is repainted.
#[path = "preview_clock.rs"]
mod clock;
#[path = "preview_controls.rs"]
mod controls;
#[path = "preview_model.rs"]
mod model;
#[path = "preview_scene.rs"]
mod scene;
pub(super) use controls::{contrast, numeric};
#[path = "preview_inline.rs"]
mod live;
use super::{
    Center,
    fields::{self, Field, Kind},
    widgets,
};
use gtk::{cairo, gdk, prelude::*};
pub(super) use live::attach as inline;
use std::{cell::RefCell, rc::Rc};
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
    let (cfg, current, unavailable) = {
        let source = s.cfg.borrow();
        let raw = source.as_ref().map(|snap| &snap.cfg);
        match scene::snapshot_settings(raw) {
            Ok(cfg) => (
                cfg,
                raw.and_then(|v| fields::value(v, f.key)).cloned(),
                None,
            ),
            Err(reason) => (
                mosaic_core::settings::Settings::default(),
                None,
                Some(reason),
            ),
        }
    };
    let from_session = current.is_some();
    let Some(value) = current.or_else(|| {
        toml::Value::try_from(&cfg)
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
    w.add_css_class("mosaic-workbench");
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
            } else if unavailable == Some(scene::SnapshotUnavailable::Incompatible) {
                s.t(
                    "Значение по умолчанию: несовместимые параметры сеанса",
                    "Default value; incompatible session settings",
                )
            } else {
                s.t("Значение по умолчанию", "Default value")
            },
            repr(&value)
        ),
        "",
    );
    col.append(&caption);
    let trial = Rc::new(RefCell::new(value.clone()));

    let a = gtk::DrawingArea::builder()
        .content_width(180)
        .content_height(148)
        .hexpand(true)
        .build();
    a.add_css_class("settings-sample-canvas");
    a.add_css_class("preview-frame");
    let frame = clock::Playback::bind(&a);
    let base = scene::Scene::new(cfg, &a);
    let states = Rc::new(RefCell::new((
        base.trial(f.key, &alternative(f, &value, &value), &a),
        base.trial(f.key, &value, &a),
    )));
    let render_states = states.clone();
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
        let ms = time.time();
        let mut states = render_states.borrow_mut();
        states.0.refresh(w);
        states.1.refresh(w);
        let blend = if temporal(f.key) {
            1.0
        } else {
            model::progress(ms, 0., 180.)
        };
        // Crossfade two actual semantic states for properties with no intrinsic motion.
        // Cairo groups and saved CTM keep every frame inside the same fixed allocation.
        if blend < 1.0 {
            let from = alternative(f, &v, &original);
            let _ = c.save();
            c.push_group();
            draw(
                c,
                (width, height),
                f.key,
                &from,
                f64::INFINITY,
                en,
                &states.0,
            );
            let _ = c.pop_group_to_source();
            let _ = c.paint_with_alpha(1. - blend);
            let _ = c.restore();
        }
        if blend > 0.0 {
            let _ = c.save();
            c.push_group();
            draw(c, (width, height), f.key, &v, ms, en, &states.1);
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

        let result = result.clone();
        let original = value.clone();
        move |v| {
            let from = alternative(f, &v, &original);
            states.replace((base.trial(f.key, &from, &a), base.trial(f.key, &v, &a)));
            frame.play(&a, duration(f.key, &v), reduced(f.key, &v));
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
    let canvas = a.clone();
    play.connect_clicked(move |_| {
        let v = trial.borrow();
        let static_mode = reduced(f.key, &v) || !canvas.settings().is_gtk_enable_animations();
        frame.play(&canvas, duration(f.key, &v), static_mode);
        if static_mode {
            result.set_text(&format!(
                "{}: {}",
                if en {
                    "Static example (reduced motion)"
                } else {
                    "Статический образец (движение ограничено)"
                },
                repr(&v)
            ));
        }
    });
    w.set_child(Some(&col));
    w.present();
}

fn duration(key: &str, v: &V) -> f64 {
    if temporal(key) {
        model::span(key, v.as_integer().unwrap_or(100) as f64)
    } else {
        180.
    }
}
fn reduced(key: &str, v: &V) -> bool {
    key == "general.reduced_motion" && v.as_bool() == Some(true)
}
fn fit(c: &cairo::Context, w: i32, h: i32) {
    let factor = (f64::from(w) / 320.).min(f64::from(h) / 140.);
    c.translate(
        (f64::from(w) - 320. * factor) / 2.,
        (f64::from(h) - 140. * factor) / 2.,
    );
    c.scale(factor, factor);
}
/// Read-only Home scene: use the applied session snapshot, not invented settings.
pub(super) fn appearance_card(s: &Rc<Center>) -> gtk::Box {
    let card = widgets::card(
        s.t("Текущее оформление Mosaic", "Current Mosaic appearance"),
        "",
    );
    let a = gtk::DrawingArea::builder()
        .content_height(135)
        .hexpand(true)
        .build();
    a.set_widget_name("mosaic-preview-home");
    a.add_css_class("preview-frame");
    a.update_property(&[gtk::accessible::Property::Label(
        s.t("Образец рабочего стола", "Desktop sample"),
    )]);
    let caption = widgets::text("", "mosaic-muted");
    let en = s.en.get();
    // The binding below initializes the actual scene and its provenance together.
    let state = Rc::new(RefCell::new(scene::Scene::new(
        mosaic_core::settings::Settings::default(),
        &a,
    )));
    let clock = clock::Playback::bind(&a);
    let st = state.clone();
    let cclock = clock.clone();
    a.set_draw_func(move |a, c, w, h| {
        if w > 0 && h > 0 {
            fit(c, w, h);
            let mut scene = st.borrow_mut();
            scene.refresh(a);
            scene.overview(c, en, cclock.time());
        }
    });
    let replay = widgets::button(s.t("Повторить образец", "Replay sample"));
    let st = state.clone();
    let ca = a.clone();
    let playback = clock.clone();
    replay.connect_clicked(move |_| {
        let st = st.borrow();
        clock.play(&ca, 220., st.cfg.general.reduced_motion);
    });
    let canvas = a.downgrade();
    let note = caption.downgrade();
    let update = move |snap: Option<&super::backend::Snapshot>, _: bool| {
        let (Some(a), Some(note)) = (canvas.upgrade(), note.upgrade()) else {
            return;
        };
        let (scene, provenance) = match scene::Scene::from_snapshot(snap.map(|s| &s.cfg), &a) {
            Ok(scene) => (scene, None),
            Err(reason) => (
                scene::Scene::new(mosaic_core::settings::Settings::default(), &a),
                Some(reason),
            ),
        };
        let mode = match scene.cfg.theme.mode {
            mosaic_core::settings::ThemeMode::Dark => {
                if en {
                    "Dark"
                } else {
                    "Тёмная"
                }
            }
            mosaic_core::settings::ThemeMode::Light => {
                if en {
                    "Light"
                } else {
                    "Светлая"
                }
            }
            mosaic_core::settings::ThemeMode::System => {
                if en {
                    "System"
                } else {
                    "Системная"
                }
            }
        };
        let where_ = match (provenance, en) {
            (None, true) => "Session settings",
            (None, false) => "Параметры сеанса",
            (Some(scene::SnapshotUnavailable::Missing), true) => {
                "Default settings; session unavailable"
            }
            (Some(scene::SnapshotUnavailable::Missing), false) => {
                "Параметры по умолчанию: сеанс недоступен"
            }
            (Some(scene::SnapshotUnavailable::Incompatible), true) => {
                "Default settings; incompatible session settings"
            }
            (Some(scene::SnapshotUnavailable::Incompatible), false) => {
                "Параметры по умолчанию: несовместимые параметры сеанса"
            }
        };
        let label = format!(
            "{where_} · {mode} · {} px · {}%",
            scene.cfg.theme.radius, scene.cfg.theme.surface_opacity
        );
        note.set_text(&label);
        a.update_property(&[gtk::accessible::Property::Description(&label)]);
        state.replace(scene);
        playback.stop(&a);
    };
    update(s.cfg.borrow().as_ref(), false);
    s.bindings.borrow_mut().push(Box::new(update));
    card.append(&a);
    card.append(&caption);
    card.append(&replay);
    card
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
    c: &cairo::Context,
    (w, h): (i32, i32),
    k: &str,
    v: &V,
    ms: f64,
    en: bool,
    sc: &scene::Scene,
) {
    if w < 1 || h < 1 {
        return;
    }
    fit(c, w, h);
    let ink = sc.colors.text;
    let accent = sc.colors.accent_ink;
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
    sc.desktop(c);
    if k.starts_with("theme.") || k == "general.language" {
        let language = if k == "general.language" && s != "system" {
            s == "en"
        } else {
            en
        };
        sc.panel(c, language);
        let shift = if k == "theme.animation_percent" {
            18. * (1. - model::easing("ease_out", model::progress(ms, 0., 120. * 100. / n.max(1.))))
        } else {
            0.
        };
        sc.window(c, (76. + shift, 25., 166., 78.), language);
        sc.dock(c);
        return;
    }
    if k.starts_with("panel.") {
        sc.window(c, (82., 29., 155., 80.), en);
        sc.panel(c, en);
        return;
    }
    if k.starts_with("dock.") {
        let d = &sc.cfg.dock;
        let mut shown = 1.;
        let mut card_t = 0.;
        let mut hover = 0.;
        let mut pointer: Option<f64> = None;
        let vertical = d.edge.vertical();
        let clamp = |v: f64| v.clamp(0., 1.);
        let at = |start: f64, duration: f64| {
            mosaic_core::dock_model::ease(d.hover.easing, model::progress(ms, start, duration))
        };
        match k {
            "dock.auto_hide" if d.auto_hide => {
                shown = at(90., 120.);
                pointer = Some(0.);
            }
            "dock.show_delay_ms" => {
                shown = at(100. + n, 100.);
                pointer = Some(0.);
            }
            "dock.hide_delay_ms" => {
                shown = 1. - at(100. + n, 100.);
            }
            "dock.hover.cards_show_delay_ms" => {
                card_t = at(100. + n, 100.);
                pointer = Some(0.);
            }
            "dock.hover.cards_hide_delay_ms" => {
                card_t = 1. - at(100. + n, 100.);
            }
            "dock.hover.cards_enabled" => {
                card_t = at(50., 180.);
                pointer = Some(0.);
            }
            "dock.hover.shrink_ms" => {
                hover = 1. - at(50., n);
            }
            "dock.hover.hold_to_bottom_edge" => {
                pointer = Some(0.);
                hover = if d.hover.hold_to_bottom_edge || stage < 0.5 {
                    1.
                } else {
                    0.
                };
            }
            "dock.magnification"
            | "dock.hover.zoom_percent"
            | "dock.hover.radius_percent"
            | "dock.hover.grow_ms"
            | "dock.hover.background_percent"
            | "dock.hover.easing" => {
                hover = at(50., f64::from(d.hover.grow_ms));
                pointer = Some(if k == "dock.hover.radius_percent" {
                    0.7
                } else {
                    0.
                });
            }
            _ => {}
        }
        let cell = f64::from(d.icon_size) * 0.43;
        let visual = f64::from(d.icon_visual_percent) / 100.;
        let gap = f64::from(d.spacing) * 0.43;
        let padding = f64::from(d.padding) * 0.43;
        let count = 1 + usize::from(d.show_pins) + usize::from(d.show_utilities);
        let extent = (cell + gap) * count as f64 - gap + 2. * padding;
        let amount = if d.magnification && !sc.cfg.general.reduced_motion {
            clamp(hover)
        } else {
            0.
        };
        let centers = [
            padding + cell / 2.,
            padding + 1.5 * cell + gap,
            padding + 2.5 * cell + 2. * gap,
        ];
        let target = usize::min(1, count - 1);
        let cursor = centers[target] + pointer.unwrap_or(0.) * cell;
        let lens = mosaic_core::dock_model::dock_lens(
            &centers[..count],
            cursor,
            cell,
            cell * visual,
            amount,
            &d.hover,
        );
        let extra = cell * f64::from(d.hover.background_percent) / 100. * amount;
        let height = cell + 2. * padding + extra;
        let margin = 2. + f64::from(d.bottom_margin) * 0.43;
        let mut x = (320. - extent) / 2.;
        let mut y = 130. - height - margin + (1. - shown) * height;
        if vertical {
            x = if d.edge == mosaic_core::settings::DockEdge::Right {
                313. - height - margin + (1. - shown) * height
            } else {
                7. + margin - (1. - shown) * height
            };
            y = (136. - extent) / 2.;
        }
        let (cx, cy) = if vertical {
            (x + height / 2., y + centers[target])
        } else {
            (x + centers[target], y + height / 2.)
        };
        if k == "dock.window_gap" {
            let gap = f64::from(d.window_gap) * 0.43;
            let (left, top, right, bottom) = match d.edge {
                mosaic_core::settings::DockEdge::Bottom => (20., 15., 300., y - gap),
                mosaic_core::settings::DockEdge::Right => (20., 15., x - gap, 120.),
                mosaic_core::settings::DockEdge::Left => (x + height + gap, 15., 300., 120.),
            };
            sc.window(
                c,
                (left, top, (right - left).max(5.), (bottom - top).max(5.)),
                en,
            );
        } else if k == "dock.minimize_on_click" {
            let u = if d.enabled && d.minimize_on_click {
                at(60., 220.)
            } else {
                0.
            };
            if u < 1. {
                let _ = c.save();
                c.translate((cx - 138.) * u, (cy - 52.) * u);
                c.translate(138., 52.);
                c.scale(1. - u * 0.9, 1. - u * 0.9);
                sc.window(c, (-64., -29., 128., 58.), en);
                let _ = c.restore();
            }
        }
        if !d.enabled {
            words(c, &ink, 25., 117., t("Dock выключен", "Dock is off"));
            return;
        }
        if card_t > 0. && d.hover.cards_enabled {
            let _ = c.save();
            c.translate(
                (cx - 40.).clamp(15., 215.),
                (cy - 68.).clamp(7., 70.) + 5. * (1. - card_t),
            );
            c.scale(0.60, 0.60);
            sc.window(c, (0., 0., 120., 68.), en);
            let _ = c.restore();
        }
        if shown <= 0. {
            words(c, &ink, 25., 117., t("Dock скрыт", "Dock hidden"));
            return;
        }
        let bg = gdk::RGBA::parse(&d.background_color).unwrap_or(sc.colors.card);
        let alpha = 1. - f64::from(d.transparency_percent) / 100.;
        let radius = f64::from(d.corner_radius) * 0.43;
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
            let span = cell * visual * lens[i].scale;
            let pos = centers[i] + lens[i].offset;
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
            if i == target && d.show_running_indicators {
                shape(c, &ink, (cx - 2., cy + span / 2. + 1., 4., 2.), 1., 1.);
            }
        }
        if pointer.is_some() {
            let (x, y) = if vertical {
                (cx + cell / 2., y + cursor)
            } else {
                (x + cursor, cy + cell / 2.)
            };
            fill(c, &ink, 1.);
            c.move_to(x, y);
            c.line_to(x + 8., y + 4.);
            c.line_to(x + 3., y + 10.);
            c.close_path();
            let _ = c.fill();
        }
        return;
    }
    if k == "general.do_not_disturb" {
        sc.window(c, (41., 31., 157., 79.), en);
        let p = &sc.colors;
        if b {
            words(
                c,
                &p.text,
                45.,
                121.,
                t("Баннер скрыт", "Banner suppressed"),
            );
        } else {
            let xx = 111. + 18. * (1. - stage);
            shape(c, &p.card, (xx, 14., 181., 39.), 6., 1.);
            fill(c, &p.secondary, 1.);
            rect(c, xx, 14., 181., 39., 6.);
            let _ = c.stroke();
            shape(c, &p.accent_ink, (xx + 7., 22., 11., 11.), 3., 1.);
            words(c, &p.text, xx + 25., 34., t("Уведомление", "Notification"));
        }
    } else {
        let t = if b { 1. } else { stage };
        sc.panel(c, en);
        sc.window(c, (42. + 40. * t, 26., 154., 76.), en);
        sc.dock(c);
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

#[cfg(test)]
#[path = "preview_render_tests.rs"]
mod render_tests;
