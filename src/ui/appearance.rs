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
            dock.dock
                .configure(&s.dock, reduced, !self.path.is_symlink());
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
        self.sync_preferences();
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
    pub(super) fn sync_preferences(&self) {
        let s = self.settings.borrow();
        self.tray.set_compact(s.panel.compact_tray);
        self.syncing.set(true);
        if let Some(quick) = self.quick_appearance.borrow().as_ref() {
            let managed = self.path.is_symlink();
            shell_style::popup(&quick.popup, s.panel.transparency_percent > 0);
            quick.managed_note.set_visible(managed);
            quick.controls.set_sensitive(!managed);
            quick.quiet.set_sensitive(!managed);
            quick.quiet.set_active(s.general.do_not_disturb);
            quick.error.set_visible(false);
            quick.appearance.sync(&s);
        }
        if let Some(p) = self.preferences.borrow().as_ref() {
            self.sync_full_preferences(p, &s);
        }
        if let Some(prefs) = self.notification_preferences.borrow().as_ref() {
            let managed = self.path.is_symlink();
            prefs.quiet.set_active(s.general.do_not_disturb);
            prefs.quiet.set_sensitive(!managed);
            prefs.managed_note.set_visible(managed);
            prefs.error.set_visible(false);
        }
        self.syncing.set(false);
    }
    fn sync_full_preferences(&self, p: &Preferences, s: &Settings) {
        p.error.set_visible(false);
        p.appearance.sync(s);
        p.dock_edge.set_selected(match s.dock.edge {
            DockEdge::Bottom => 0,
            DockEdge::Left => 1,
            DockEdge::Right => 2,
        });
        p.preferred.set_text(&s.dock.preferred_output);
        p.current_output_only.set_active(s.dock.current_output_only);
        p.all_outputs.set_active(s.dock.all_outputs);
        p.show_utilities.set_active(s.dock.show_utilities);
        p.auto_hide.set_active(s.dock.auto_hide);
        p.magnification.set_active(s.dock.magnification);
        let hover = &s.dock.hover;
        for (spin, value) in p.hover_values.iter().zip([
            hover.zoom_percent,
            hover.radius_percent,
            hover.background_percent,
            hover.grow_ms,
            hover.shrink_ms,
            hover.cards_show_delay_ms,
            hover.cards_hide_delay_ms,
        ]) {
            spin.set_value(f64::from(value));
        }
        let easing = HOVER_EASINGS
            .iter()
            .position(|(curve, _, _)| *curve == hover.easing)
            .unwrap_or(1);
        p.hover_easing.set_selected(easing as u32);
        p.hover_cards.set_active(hover.cards_enabled);
        p.minimize.set_active(s.dock.minimize_on_click);
        p.size.set_value(f64::from(s.dock.icon_size));
        p.visual_size
            .set_value(f64::from(s.dock.icon_visual_percent));
        p.icon_filter.set_selected(
            ICON_FILTERS
                .iter()
                .position(|(filter, _, _)| *filter == s.dock.icon_filter)
                .unwrap_or(0) as u32,
        );
        p.show_delay.set_value(s.dock.show_delay_ms as f64);
        p.hide_delay.set_value(s.dock.hide_delay_ms as f64);
        p.panel_transparency
            .set_value(f64::from(s.panel.transparency_percent));
        p.dock_transparency
            .set_value(f64::from(s.dock.transparency_percent));
        let default_dock_color = if self.light() { "#e2edf9" } else { "#081537" };
        let custom_dock_color = &s.dock.background_color;
        if let Ok(color) = gdk::RGBA::parse(if custom_dock_color.is_empty() {
            default_dock_color
        } else {
            custom_dock_color
        }) {
            p.dock_color.set_rgba(&color);
        }
        p.reset_dock_color
            .set_sensitive(!custom_dock_color.is_empty());
        p.panel.sync(&s.panel);
    }
    pub(super) fn edit_panel(self: &Rc<Self>, edit: LayoutEdit) {
        if self.syncing.get() {
            return;
        }
        let mut panel = self.settings.borrow().panel.clone();
        match edit {
            LayoutEdit::CompactTray(compact) => panel.compact_tray = compact,
            LayoutEdit::Move(item, direction) => {
                let Some(index) = panel.order.iter().position(|id| *id == item) else {
                    return;
                };
                let Some(next) = index.checked_add_signed(direction) else {
                    return;
                };
                if next >= panel.order.len() {
                    return;
                }
                panel.order.swap(index, next);
            }
            LayoutEdit::Visible(item, visible) => {
                if !item.can_hide() {
                    return;
                }
                panel.hidden.retain(|id| *id != item);
                if visible {
                    if !panel.order.contains(&item) {
                        panel.order.push(item);
                    }
                } else {
                    panel.hidden.push(item);
                }
            }
            LayoutEdit::Reset => {
                let defaults = settings::Panel::default();
                panel.order = defaults.order;
                panel.hidden = defaults.hidden;
                panel.compact_tray = defaults.compact_tray;
            }
        }
        self.change(&format!("[panel]\n{}", toml::to_string(&panel).unwrap()));
    }
}
