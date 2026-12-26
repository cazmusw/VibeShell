//! Miniature system surfaces use the live schema & palette, never OS actions.
use super::{V, fill, model, rect, shape, words};
use gtk::{cairo, gdk, prelude::*};
use mosaic_core::settings::{
    ClockFormat, Density, DockEdge, PanelEdge, Settings, SymbolicIconWeight,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SnapshotUnavailable {
    Missing,
    Incompatible,
}
/// A live snapshot is either valid for this renderer or explicitly unavailable.
/// Serde alone accepts e.g. a future schema version with otherwise valid fields.
pub(super) fn snapshot_settings(source: Option<&V>) -> Result<Settings, SnapshotUnavailable> {
    let source = source.ok_or(SnapshotUnavailable::Missing)?;
    let cfg: Settings = source
        .clone()
        .try_into()
        .map_err(|_| SnapshotUnavailable::Incompatible)?;
    mosaic_core::settings::validate(&cfg).map_err(|_| SnapshotUnavailable::Incompatible)?;
    Ok(cfg)
}

pub(super) struct Scene {
    pub cfg: Settings,
    pub colors: mosaic_design::SceneColors,
    pub generation: u64,
}
impl Scene {
    pub fn from_snapshot(
        source: Option<&V>,
        w: &gtk::DrawingArea,
    ) -> Result<Self, SnapshotUnavailable> {
        snapshot_settings(source).map(|cfg| Self::new(cfg, w))
    }
    pub(super) fn new(cfg: Settings, w: &gtk::DrawingArea) -> Self {
        let colors = mosaic_design::scene_colors(
            &cfg.theme,
            w.settings().gtk_interface_color_scheme() == gtk::InterfaceColorScheme::Light,
        );
        Self {
            cfg,
            colors,
            generation: mosaic_design::scene_version(),
        }
    }
    pub fn refresh(&mut self, w: &gtk::DrawingArea) {
        let generation = mosaic_design::scene_version();
        if self.generation == generation {
            return;
        }
        self.generation = generation;
        self.colors = mosaic_design::scene_colors(
            &self.cfg.theme,
            w.settings().gtk_interface_color_scheme() == gtk::InterfaceColorScheme::Light,
        );
    }
    pub fn trial(&self, key: &str, v: &V, w: &gtk::DrawingArea) -> Self {
        let patch = format!("{key}={v}");
        let mut cfg =
            mosaic_core::settings::patched(&self.cfg, &patch).unwrap_or_else(|_| self.cfg.clone());
        if key == "theme.accent_source" {
            cfg.theme.accent.clear();
        }
        Self::new(cfg, w)
    }
    /// Schematic paper backdrop makes translucency visible without reading wallpaper files.
    pub fn desktop(&self, c: &cairo::Context) {
        let p = &self.colors;
        shape(c, &p.canvas, (5., 4., 310., 129.), 7., 1.);
        let _ = c.save();
        rect(c, 5., 4., 310., 129., 7.);
        c.clip();
        fill(c, &p.accent_ink, 0.12);
        c.move_to(5., 110.);
        c.line_to(95., 24.);
        c.line_to(173., 105.);
        c.line_to(227., 59.);
        c.line_to(315., 120.);
        c.line_to(315., 135.);
        c.line_to(5., 135.);
        c.close_path();
        let _ = c.fill();
        let _ = c.restore();
        fill(c, &p.secondary, 0.75);
        rect(c, 5., 4., 310., 129., 7.);
        c.set_line_width(1.);
        let _ = c.stroke();
    }
    pub fn window(&self, c: &cairo::Context, (x, y, w, h): (f64, f64, f64, f64), en: bool) {
        let p = &self.colors;
        let r = f64::from(self.cfg.theme.radius) * 0.55;
        let opacity = f64::from(self.cfg.theme.surface_opacity) / 100.;
        shape(c, &p.card, (x, y, w, h), r, opacity);
        fill(c, &p.secondary, 0.65);
        rect(c, x, y, w, h, r);
        c.set_line_width(1.);
        let _ = c.stroke();
        let _ = c.save();
        rect(c, x, y, w, h, r);
        c.clip();
        shape(c, &p.panel, (x, y, w, 16.), 0., opacity);
        c.set_font_size(9.);
        words(
            c,
            &p.text,
            x + 8.,
            y + 11.,
            if en { "Settings" } else { "Настройки" },
        );
        shape(c, &p.accent_ink, (x + 4., y + 23., 2., 11.), 1., 1.);
        let gap = match self.cfg.theme.density {
            Density::Compact => 3.,
            Density::Comfortable => 5.,
            Density::Spacious => 9.,
        };
        let sw = match self.cfg.theme.symbolic_icon_weight {
            SymbolicIconWeight::Default => 1.,
            SymbolicIconWeight::Medium => 1.5,
            SymbolicIconWeight::Bold => 2.3,
        };
        for i in 0..3 {
            let yy = y + 25. + f64::from(i) * (9. + gap);
            fill(c, &p.secondary, 1.);
            rect(c, x + 10., yy, 5., 5., 1.);
            c.set_line_width(sw);
            let _ = c.stroke();
            shape(c, &p.secondary, (x + 22., yy + 2., w * 0.19, 2.), 1., 0.9);
            shape(c, &p.panel, (x + w * 0.48, yy - 3., w * 0.45, 10.), 2., 1.);
            shape(
                c,
                &p.accent_ink,
                (x + w * 0.55, yy + 1., w * 0.22, 2.),
                1.,
                1.,
            );
        }
        let _ = c.restore();
    }
    pub fn panel(&self, c: &cairo::Context, en: bool) {
        let p = &self.colors;
        let panel = &self.cfg.panel;
        let h = (f64::from(panel.height) * 0.34).clamp(7., 27.);
        let y = if panel.edge == PanelEdge::Top {
            5.
        } else {
            132. - h
        };
        let color = gdk::RGBA::parse(&panel.background_color).unwrap_or(p.panel);
        shape(
            c,
            &color,
            (6., y, 308., h),
            2.,
            1. - f64::from(panel.transparency_percent) / 100.,
        );
        let icon = (f64::from(panel.icon_size) * 0.35).min(h - 1.).max(2.);
        let gap = if panel.compact_tray { 2. } else { 6. };
        for i in 0..3 {
            shape(
                c,
                &p.text,
                (
                    12. + f64::from(i) * (icon + gap),
                    y + (h - icon) / 2.,
                    icon,
                    icon,
                ),
                2.,
                0.9,
            );
        }
        c.set_font_size(8.);
        let time = match panel.clock_format {
            ClockFormat::Time12 => "5:45 PM",
            ClockFormat::DateTime => "16.05 · 17:45",
            ClockFormat::WeekdayTime => {
                if en {
                    "Mon 17:45"
                } else {
                    "Пн 17:45"
                }
            }
            _ => "17:45",
        };
        words(c, &p.text, 254., y + h / 2. + 2.8, time);
    }
    pub fn dock(&self, c: &cairo::Context) {
        let d = &self.cfg.dock;
        if !d.enabled {
            return;
        }
        let p = &self.colors;
        let sz = f64::from(d.icon_size) * 0.27;
        let gap = f64::from(d.spacing) * 0.27;
        let pad = f64::from(d.padding) * 0.27 + 1.;
        let n = 1 + usize::from(d.show_pins) + usize::from(d.show_utilities);
        let len = (sz + gap) * n as f64 - gap + 2. * pad;
        let thick = sz + 2. * pad;
        let margin = 2. + f64::from(d.bottom_margin) * 0.27;
        let (x, y, w, h) = match d.edge {
            DockEdge::Bottom => (160. - len / 2., 132. - thick - margin, len, thick),
            DockEdge::Left => (6. + margin, 69. - len / 2., thick, len),
            DockEdge::Right => (314. - margin - thick, 69. - len / 2., thick, len),
        };
        let bg = gdk::RGBA::parse(&d.background_color).unwrap_or(p.card);
        shape(
            c,
            &bg,
            (x, y, w, h),
            f64::from(d.corner_radius) * 0.27,
            1. - f64::from(d.transparency_percent) / 100.,
        );
        for i in 0..n {
            let center = pad + sz / 2. + i as f64 * (sz + gap);
            let (cx, cy) = if d.edge.vertical() {
                (x + w / 2., y + center)
            } else {
                (x + center, y + h / 2.)
            };
            let icon = sz * f64::from(d.icon_visual_percent) / 100.;
            shape(
                c,
                if i == 0 { &p.accent_ink } else { &p.secondary },
                (cx - icon / 2., cy - icon / 2., icon, icon),
                2.,
                1.,
            );
            if i == 0 && d.show_running_indicators {
                shape(c, &p.text, (cx - 2., cy + icon / 2., 4., 1.5), 0.7, 1.);
            }
        }
    }
    pub fn overview(&self, c: &cairo::Context, en: bool, ms: f64) {
        self.desktop(c);
        self.panel(c, en);
        let t = model::easing("ease_out", model::progress(ms, 0., 220.));
        self.window(c, (82. + 5. * (1. - t), 26., 158., 76.), en);
        self.dock(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_or_newer_snapshot_never_decodes_as_current() {
        let original = V::try_from(Settings::default()).unwrap();
        assert_eq!(snapshot_settings(None), Err(SnapshotUnavailable::Missing));
        assert_eq!(
            snapshot_settings(Some(&original)).unwrap(),
            Settings::default()
        );
        for (key, value) in [
            ("schema_version", V::Integer(999)),
            ("future_option", V::Boolean(true)),
            ("theme", V::String("bad".into())),
        ] {
            let mut raw = original.clone();
            raw.as_table_mut().unwrap().insert(key.into(), value);
            assert_eq!(
                snapshot_settings(Some(&raw)),
                Err(SnapshotUnavailable::Incompatible)
            );
        }
        let mut raw = original;
        raw["theme"]["radius"] = V::Integer(999);
        assert_eq!(
            snapshot_settings(Some(&raw)),
            Err(SnapshotUnavailable::Incompatible)
        );
    }
}
