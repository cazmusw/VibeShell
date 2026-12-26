use super::*;

impl View {
    pub(super) fn light(&self) -> bool {
        match self.settings.borrow().theme.mode {
            ThemeMode::Dark => false,
            ThemeMode::Light => true,
            ThemeMode::System => gtk::Settings::default().is_some_and(|s| {
                s.gtk_interface_color_scheme() == gtk::InterfaceColorScheme::Light
            }),
        }
    }
    pub(super) fn style_window(&self, w: &gtk::ApplicationWindow) {
        if self.light() {
            w.add_css_class("light");
        } else {
            w.remove_css_class("light");
        }
    }
    pub(super) fn reduced_motion(&self) -> bool {
        self.settings.borrow().general.reduced_motion
            || gtk::Settings::default().is_some_and(|s| !s.is_gtk_enable_animations())
    }
    pub(super) fn reconfigure(self: &Rc<Self>) {
        let s = self.settings.borrow().clone();
        self.notifications.set_quiet(s.general.do_not_disturb);
        self.sync_appearance_style(&s);
        let reduced = self.reduced_motion();
        for dock in self.docks() {
            let previous_clearance = dock.dock.preview_clearance();
            if s.dock.edge != dock.dock.edge() {
                dock.close_cards();
                dock.close_popup();
            }
            dock.dock.configure(
                &s.dock,
                reduced,
                !self.path.is_symlink(),
                s.theme.animation_percent,
            );
            if dock.dock.preview_clearance() != previous_clearance {
                dock.close_cards();
            }
        }
        for w in self.app.windows() {
            if self.light() {
                w.add_css_class("light");
            } else {
                w.remove_css_class("light");
            }
        }
        self.sync_outputs();
        self.tray.set_compact(s.panel.compact_tray);
    }
    fn sync_appearance_style(&self, settings: &Settings) {
        let key = (
            settings.panel.clone(),
            settings.dock.clone(),
            settings.theme.symbolic_icon_weight,
        );
        if self.appearance_style.borrow().as_ref() == Some(&key) {
            return;
        }
        self.appearance_style.replace(Some(key));
        let values = (
            settings.panel.transparency_percent,
            settings.dock.transparency_percent,
            settings.theme.symbolic_icon_weight,
            settings.dock.background_color.as_str(),
        );
        let mut css = String::new();
        let stroke = match values.2 {
            SymbolicIconWeight::Default => None,
            SymbolicIconWeight::Medium => Some(0.45),
            SymbolicIconWeight::Bold => Some(0.9),
        };
        for (name, transparency) in [("panel", values.0), ("dock", values.1)] {
            if transparency > 0 {
                let coverage = 100 - transparency;
                let contrast = format!("var(--mosaic-{name}-contrast)");
                css.push_str(&format!(
                    "window.mosaic-{name} {{ --mosaic-{name}-coverage: {coverage}%; \
                     --mosaic-{name}-shadow: 0 1px 1px {contrast}, 0 -1px 1px {contrast}, \
                     1px 0 1px {contrast}, -1px 0 1px {contrast}; }}\n"
                ));
            }
            if let Some(stroke) = stroke {
                // Legacy symbolic assets use filled paths. Expand their silhouette
                // in CSS so the same control works with these and with outlined icons.
                let contrast_shadow = if transparency > 0 {
                    format!(", var(--mosaic-{name}-shadow)")
                } else {
                    String::new()
                };
                css.push_str(&format!(
                    "window.mosaic-{name} .mosaic-symbolic image {{ -gtk-icon-shadow: \
                     0 {stroke}px currentColor, 0 -{stroke}px currentColor, \
                     {stroke}px 0 currentColor, -{stroke}px 0 currentColor{contrast_shadow}; }}\n"
                ));
            }
        }
        if values.0 > 0 {
            let coverage = 100 - values.0.min(20);
            css.push_str(&format!(
                "window.mosaic-panel {{ --shell-popup-coverage: {coverage}%; }}\n"
            ));
        }
        if !values.3.is_empty() {
            css.push_str(&format!(
                "window.mosaic-dock {{ --mosaic-dock-custom-color: {}; }}\n",
                values.3,
            ));
        }
        if !settings.panel.background_color.is_empty() {
            css.push_str(&format!(
                "window.mosaic-panel, window.mosaic-panel.light {{ --mosaic-panel-color: {}; }}\n",
                settings.panel.background_color
            ));
        }
        css.push_str(&format!("window.mosaic-dock .dock-surface {{ border-radius: {}px; }} window.mosaic-panel .panel-button image, window.mosaic-panel .panel-clock image {{ -gtk-icon-size: {}px; }}",settings.dock.corner_radius,settings.panel.icon_size));
        self.appearance_css.load_from_string(&css);
    }
}
