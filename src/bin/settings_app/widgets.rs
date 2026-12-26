#[path = "field_snapshot.rs"]
mod field_snapshot;
use super::{
    Center, Snapshot,
    fields::{self, Field, Kind},
};
use gtk::{gdk, glib, prelude::*};
use std::rc::Rc;
pub fn text(s: &str, css: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.set_xalign(0.);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    if !css.is_empty() {
        l.add_css_class(css)
    }
    l
}
pub fn icon_button(icon: &str, name: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    b.set_tooltip_text(Some(name));
    b.update_property(&[gtk::accessible::Property::Label(name)]);
    b
}
pub fn card(name: &str, desc: &str) -> gtk::Box {
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 4);
    box_.add_css_class("mosaic-card");
    box_.add_css_class("settings-card");
    box_.append(&text(name, "heading"));
    if !desc.is_empty() {
        box_.append(&text(desc, "mosaic-muted"));
    }
    box_
}
pub fn link(name: &str, desc: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("flat");
    b.add_css_class("settings-link");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    col.set_hexpand(true);
    col.append(&text(name, "heading"));
    col.append(&text(desc, "mosaic-muted"));
    row.append(&col);
    row.append(&gtk::Image::from_icon_name("go-next-symbolic"));
    b.set_child(Some(&row));
    b.update_property(&[
        gtk::accessible::Property::Label(name),
        gtk::accessible::Property::Description(desc),
    ]);
    b
}
pub fn button(name: &str) -> gtk::Button {
    let b = gtk::Button::with_label(name);
    b.set_halign(gtk::Align::Start);
    b
}
pub fn confirm(
    window: &gtk::Window,
    heading: &str,
    msg: &str,
    no: &str,
    yes: &str,
    apply: impl FnOnce() + 'static,
) {
    let alert = gtk::AlertDialog::builder()
        .message(heading)
        .detail(msg)
        .modal(true)
        .buttons([no, yes])
        .cancel_button(0)
        .default_button(0)
        .build();
    let w = window.clone();
    glib::spawn_future_local(async move {
        if alert.choose_future(Some(&w)).await == Ok(1) {
            apply()
        }
    });
}
impl Center {
    fn field_orientation(width: i32) -> gtk::Orientation {
        if width >= 820 {
            gtk::Orientation::Horizontal
        } else {
            gtk::Orientation::Vertical
        }
    }
    pub(super) fn fit_fields(&self, width: i32) {
        let desired = Self::field_orientation(width);
        let mut next = self.items.first_child();
        while let Some(w) = next {
            next = w.next_sibling();
            if w.has_css_class("settings-home-pair")
                && let Some(row) = w.downcast_ref::<gtk::Box>()
            {
                let wide = width >= 1000;
                let layout = if wide {
                    gtk::Orientation::Horizontal
                } else {
                    gtk::Orientation::Vertical
                };
                if row.orientation() != layout {
                    row.set_orientation(layout);
                    row.set_homogeneous(wide);
                }
            }
            if w.has_css_class("settings-inline")
                && let Ok(row) = w.downcast::<gtk::Box>()
                && row.orientation() != desired
            {
                row.set_orientation(desired);
            }
        }
    }
    pub fn field(self: &Rc<Self>, f: &'static Field, focus: bool) {
        // A setting name and its control share one row on desktop. Text-entry
        // controls keep their own line so combined input + Apply never clips.
        let row = gtk::Box::new(gtk::Orientation::Vertical, 8);
        row.add_css_class("settings-field");
        if !matches!(f.kind, Kind::String | Kind::Color) {
            row.add_css_class("settings-inline");
            row.set_orientation(Self::field_orientation(self.window.width()));
        }
        let copy = gtk::Box::new(gtk::Orientation::Vertical, 3);
        copy.set_hexpand(true);
        copy.set_valign(gtk::Align::Center);
        copy.append(&text(self.tr(f.name), "heading"));
        copy.append(&text(self.tr(f.desc), "mosaic-muted"));
        row.append(&copy);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        line.set_valign(gtk::Align::Center);
        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        toolbar.set_valign(gtk::Align::Center);
        toolbar.append(&line);
        toolbar.append(&super::field_preview::button(self, f));
        row.append(&toolbar);
        self.items.append(&row);
        let has_slider = matches!(
            f.key,
            "theme.surface_opacity"
                | "theme.radius"
                | "theme.animation_percent"
                | "dock.spacing"
                | "dock.transparency_percent"
        );
        let unavailable = text(
            self.t("Текущее значение недоступно", "Current value unavailable"),
            "mosaic-muted",
        );
        if has_slider {
            unavailable.set_visible(false);
            copy.append(&unavailable);
        }
        let change = |widget: gtk::Widget, update: Box<dyn Fn(&toml::Value)>| {
            widget.set_widget_name(f.key);
            widget.update_property(&[
                gtk::accessible::Property::Label(self.tr(f.name)),
                gtk::accessible::Property::Description(self.tr(f.desc)),
            ]);
            let control = line.clone();
            let missing = unavailable.clone();
            let center = Rc::downgrade(self);
            let accepted = std::cell::RefCell::new(field_snapshot::Accepted::default());
            self.bindings
                .borrow_mut()
                .push(Box::new(move |snap: Option<&Snapshot>, enabled| {
                    let v = snap.and_then(|s| fields::value(&s.cfg, f.key));
                    // Pending coalesced requests retain their rows. Apply-style
                    // text/number fields are locked individually until their ACK,
                    // so another draft cannot be overwritten by an older reply.
                    let pending = center.upgrade().is_some_and(|s| {
                        s.in_flight.borrow().as_deref() == Some(f.key)
                            || s.queued.borrow().iter().any(|(key, _)| key == f.key)
                    });
                    if has_slider {
                        control.set_visible(v.is_some());
                        missing.set_visible(v.is_none());
                    }
                    control.set_sensitive(field_snapshot::editable(
                        enabled,
                        v.is_some(),
                        matches!(f.kind, Kind::String | Kind::Number(..)),
                        pending,
                    ));
                    if pending {
                        return;
                    }
                    if let Some(v) = v
                        && (!matches!(f.kind, Kind::String | Kind::Number(..))
                            || accepted.borrow_mut().changed(v))
                    {
                        update(v);
                    }
                }));
            super::field_preview::inline(self, &copy, &widget, f);
            if focus {
                let w = widget.clone();
                glib::idle_add_local_once(move || {
                    w.grab_focus();
                });
            }
        };
        match f.kind {
            Kind::Toggle => {
                let w = gtk::Switch::new();
                line.append(&w);
                let weak = Rc::downgrade(self);
                w.connect_active_notify(move |w| {
                    if let Some(s) = weak.upgrade() {
                        s.patch(f.key, toml::Value::Boolean(w.is_active()));
                    }
                });
                let x = w.clone();
                change(
                    w.upcast(),
                    Box::new(move |v| {
                        if let Some(b) = v.as_bool() {
                            x.set_active(b)
                        }
                    }),
                );
            }
            Kind::Number(min, max, step) => {
                let w = gtk::SpinButton::with_range(min as f64, max as f64, step as f64);
                // The slider and exact numeric entry share a single draft.
                // Neither dispatches a real change until the existing Apply button.
                if has_slider {
                    let slider =
                        gtk::Scale::new(gtk::Orientation::Horizontal, Some(&w.adjustment()));
                    slider.set_widget_name(&format!("slider:{}", f.key));
                    line.bind_property("sensitive", &slider, "sensitive")
                        .sync_create()
                        .build();
                    line.bind_property("visible", &slider, "visible")
                        .sync_create()
                        .build();
                    slider.set_draw_value(false);
                    slider.set_hexpand(true);
                    slider.update_property(&[
                        gtk::accessible::Property::Label(self.tr(f.name)),
                        gtk::accessible::Property::Description(self.tr(f.desc)),
                    ]);
                    copy.append(&slider);
                }
                line.append(&w);
                let b = button(self.t("Применить", "Apply"));
                line.append(&b);
                let x = w.clone();
                let weak = Rc::downgrade(self);
                b.connect_clicked(move |_| {
                    if let Some(s) = weak.upgrade() {
                        s.patch(f.key, toml::Value::Integer(i64::from(x.value_as_int())));
                    }
                });
                let x = w.clone();
                change(
                    w.upcast(),
                    Box::new(move |v| {
                        if let Some(n) = v.as_integer() {
                            x.set_value(n as f64)
                        }
                    }),
                );
            }
            Kind::Choice(values) => {
                let choices = values.iter().map(|(_, l)| self.tr(*l)).collect::<Vec<_>>();
                let w = gtk::DropDown::from_strings(&choices);
                line.append(&w);
                let weak = Rc::downgrade(self);
                w.connect_selected_notify(move |w| {
                    if let (Some(s), Some((id, _))) =
                        (weak.upgrade(), values.get(w.selected() as usize))
                    {
                        if f.key == "theme.accent_source" {
                            if !s.syncing.get()
                                && let Some(snap) = s.cfg.borrow().as_ref()
                            {
                                s.mutate(
                                    "ApplyPatch",
                                    (
                                        snap.rev,
                                        format!("theme.accent_source=\"{id}\"\ntheme.accent=\"\""),
                                    )
                                        .to_variant(),
                                );
                            }
                        } else {
                            s.patch(f.key, toml::Value::String((*id).into()));
                        }
                    }
                });
                let x = w.clone();
                change(
                    w.upcast(),
                    Box::new(move |v| {
                        if let Some(i) = values.iter().position(|(id, _)| v.as_str() == Some(*id)) {
                            x.set_selected(i as u32)
                        }
                    }),
                );
            }
            Kind::String => {
                let w = gtk::Entry::new();
                w.set_max_length(256);
                w.set_hexpand(true);
                line.append(&w);
                let b = button(self.t("Применить", "Apply"));
                line.append(&b);
                let x = w.clone();
                let weak = Rc::downgrade(self);
                b.connect_clicked(move |_| {
                    if let Some(s) = weak.upgrade() {
                        s.patch(f.key, toml::Value::String(x.text().into()));
                    }
                });
                let x = w.clone();
                change(
                    w.upcast(),
                    Box::new(move |v| {
                        if let Some(s) = v.as_str() {
                            x.set_text(s)
                        }
                    }),
                );
            }
            Kind::Color => {
                let dlg = gtk::ColorDialog::builder()
                    .title(self.tr(f.name))
                    .with_alpha(false)
                    .build();
                let w = gtk::ColorDialogButton::new(Some(dlg));
                line.append(&w);
                let b = button(self.t("Цвет темы", "Use theme color"));
                line.append(&b);
                let weak = Rc::downgrade(self);
                b.connect_clicked(move |_| {
                    if let Some(s) = weak.upgrade() {
                        s.patch(f.key, toml::Value::String(String::new()));
                    }
                });
                let weak = Rc::downgrade(self);
                w.connect_rgba_notify(move |w| {
                    if let Some(s) = weak.upgrade() {
                        let c = w.rgba();
                        let [r, g, b] =
                            [c.red(), c.green(), c.blue()].map(|v| (v * 255.).round() as u8);
                        s.patch(
                            f.key,
                            toml::Value::String(format!("#{r:02X}{g:02X}{b:02X}")),
                        );
                    }
                });
                let x = w.clone();
                let caption = text("", "mosaic-muted");
                line.append(&caption);
                let default = self.t("Из темы", "From theme");
                change(
                    w.upcast(),
                    Box::new(move |v| {
                        let s = v.as_str().unwrap_or("");
                        caption.set_text(if s.is_empty() { default } else { s });
                        let role = match f.key {
                            "panel.background_color" => mosaic_design::Swatch::Panel,
                            "dock.background_color" => mosaic_design::Swatch::Dock,
                            _ => mosaic_design::Swatch::Accent,
                        };
                        if let Some(c) = gdk::RGBA::parse(s)
                            .ok()
                            .or_else(|| mosaic_design::swatch(role))
                        {
                            x.set_rgba(&c);
                        }
                    }),
                );
            }
        }
    }
    pub fn dock_preview(&self) {
        let name = self.t("Предпросмотр Dock", "Dock preview");
        let row = card(
            name,
            self.t(
                "Образец расположения и размеров, не список запущенных приложений.",
                "Layout and size preview, not a list of running apps.",
            ),
        );
        let surface = gtk::Box::new(gtk::Orientation::Vertical, 0);
        surface.set_size_request(-1, 116);
        let dock = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        dock.add_css_class("settings-dock-sample");
        let provider = gtk::CssProvider::new();
        let display = dock.display();
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 5,
        );
        let css = provider.clone();
        row.connect_destroy(move |_| {
            gtk::style_context_remove_provider_for_display(&display, &css)
        });
        let base = Rc::new(std::cell::Cell::new(25));
        let zoom = Rc::new(std::cell::Cell::new(100));
        let icons: Vec<_> = [
            "user-home-symbolic",
            "system-file-manager-symbolic",
            "preferences-system-symbolic",
        ]
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let image = gtk::Image::from_icon_name(name);
            // The overlay image may grow; only this fixed sample slot participates
            // in measurement. Hover never moves adjacent hit targets.
            let slot = gtk::Overlay::new();
            let measure = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            measure.set_size_request(25, 25);
            slot.set_child(Some(&measure));
            image.set_halign(gtk::Align::Center);
            image.set_valign(gtk::Align::Center);
            slot.add_overlay(&image);
            slot.set_measure_overlay(&image, false);
            slot.set_clip_overlay(&image, false);
            col.append(&slot);
            let mark = gtk::Label::new(Some("•"));
            col.append(&mark);
            dock.append(&col);
            let m = gtk::EventControllerMotion::new();
            let b = base.clone();
            let z = zoom.clone();
            let img = image.clone();
            m.connect_enter(move |_, _, _| img.set_pixel_size(b.get() * z.get() / 100));
            let img = image.clone();
            let b = base.clone();
            m.connect_leave(move |_| img.set_pixel_size(b.get()));
            col.add_controller(m);
            (i, col, image, mark, measure)
        })
        .collect();
        surface.append(&dock);
        row.append(&surface);
        self.items.append(&row);
        self.bindings.borrow_mut().push(Box::new(move |snap, _| {
            let Some(s) = snap else { return };
            let size = fields::value(&s.cfg, "dock.icon_size")
                .and_then(|v| v.as_integer())
                .unwrap_or(48);
            let pct = fields::value(&s.cfg, "dock.icon_visual_percent")
                .and_then(|v| v.as_integer())
                .unwrap_or(100);
            let int=|k,fallback|fields::value(&s.cfg,k).and_then(toml::Value::as_integer).unwrap_or(fallback);
            let boolean=|k,d|fields::value(&s.cfg,k).and_then(toml::Value::as_bool).unwrap_or(d);
            base.set((size*pct/200).clamp(16,40) as i32);zoom.set(if boolean("dock.magnification",true){100+int("dock.hover.zoom_percent",0) as i32}else{100});
            dock.set_visible(boolean("dock.enabled",true));dock.set_spacing(int("dock.spacing",0) as i32);
            let custom=fields::value(&s.cfg,"dock.background_color").and_then(toml::Value::as_str).and_then(|v|gdk::RGBA::parse(v).ok());
            let alpha=100-int("dock.transparency_percent",0).clamp(0,100);
            let color=custom.map_or_else(||"var(--mosaic-card)".into(),|c|c.to_string());
            provider.load_from_string(&format!(".settings-dock-sample {{background: color-mix(in srgb, {color} {alpha}%, transparent); border-radius: {}px; padding: {}px;}}",int("dock.corner_radius",18),int("dock.padding",0)));
            for (i,col,img,mark,measure) in &icons {
                let size=base.get()*zoom.get()/100;measure.set_size_request(size,size);
                img.set_pixel_size(base.get());
                col.set_visible(*i!=0 || boolean("dock.show_pins",true));
                mark.set_visible(*i>0 && boolean("dock.show_running_indicators",true));
            }
            let edge = fields::value(&s.cfg, "dock.edge")
                .and_then(|v| v.as_str())
                .unwrap_or("bottom");
            dock.set_orientation(if edge == "bottom" {
                gtk::Orientation::Horizontal
            } else {
                gtk::Orientation::Vertical
            });
            dock.set_halign(match edge {
                "left" => gtk::Align::Start,
                "right" => gtk::Align::End,
                _ => gtk::Align::Center,
            });
            dock.set_valign(if edge == "bottom" {
                gtk::Align::End
            } else {
                gtk::Align::Center
            });
            dock.set_vexpand(true);
        }));
    }
}
