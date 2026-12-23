//! Shared GTK surfaces and live user-session appearance. No polling, system writes or daemon launch.
mod language;
mod palette;
pub use language::{language_override, on_language_changed};
mod transport;

use gtk::{gdk, glib};
use mosaic_core::settings::{Settings, ThemeMode};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

struct Design {
    gtk: gtk::Settings,
    css: gtk::CssProvider,
    current: RefCell<Settings>,
    portal_accent: RefCell<String>,
    wallpaper_accent: RefCell<String>,
    last_css: RefCell<String>,
    motion_overridden: Cell<bool>,
}
impl Design {
    fn apply(&self) {
        let config = self.current.borrow();
        language::set(config.general.language);
        let light = match config.theme.mode {
            ThemeMode::Dark => false,
            ThemeMode::Light => true,
            ThemeMode::System => {
                self.gtk.gtk_interface_color_scheme() == gtk::InterfaceColorScheme::Light
            }
        };
        let portal = self.portal_accent.borrow();
        let wallpaper = self.wallpaper_accent.borrow();
        let accent = if config.theme.accent.is_empty()
            && config.theme.accent_source == mosaic_core::settings::AccentSource::Wallpaper
            && !wallpaper.is_empty()
        {
            wallpaper.as_str()
        } else if config.theme.accent.is_empty() {
            portal.as_str()
        } else {
            &config.theme.accent
        };
        let tint = (config.theme.material == mosaic_core::settings::Material::WallpaperTint)
            .then(|| palette::rgb(&wallpaper))
            .flatten();
        let mut css = palette::css(light, accent, tint, config.theme.surface_opacity);
        let pad = match config.theme.density {
            mosaic_core::settings::Density::Comfortable => 12,
            mosaic_core::settings::Density::Compact => 8,
            mosaic_core::settings::Density::Spacious => 16,
        };
        let duration = if config.general.reduced_motion {
            0
        } else {
            140u32 * 100 / config.theme.animation_percent.max(1)
        };
        css.push_str(&format!(".mosaic-surface .mosaic-card {{ padding: {pad}px; border-radius: {}px; }} .mosaic-surface button {{ transition-duration: {duration}ms; border-radius: {}px; }}",config.theme.radius,config.theme.radius.saturating_sub(4)));
        if *self.last_css.borrow() != css {
            self.css.load_from_string(&css);
            self.last_css.replace(css);
        }
        if self
            .motion_overridden
            .replace(config.general.reduced_motion)
            != config.general.reduced_motion
        {
            if config.general.reduced_motion {
                self.gtk.set_gtk_enable_animations(false);
            } else {
                self.gtk.reset_property("gtk-enable-animations");
            }
        }
    }
    fn receive(&self, value: &glib::Variant) {
        if let Some((revision, text)) = value.get::<(u64, String)>()
            && text.len() <= 65_536
            && let Ok(next) = mosaic_core::settings::decode(&text)
            && next.revision == revision
        {
            self.current.replace(next);
            self.apply();
        }
    }
}
/// Call once on startup of each native application.
pub fn install(app: &gtk::Application) {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let static_css = gtk::CssProvider::new();
    static_css.load_from_string(include_str!("surfaces.css"));
    gtk::style_context_add_provider_for_display(
        &display,
        &static_css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let css = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(
        &display,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
    );
    let state = Rc::new(Design {
        gtk: gtk::Settings::for_display(&display),
        css,
        current: RefCell::default(),
        portal_accent: RefCell::default(),
        wallpaper_accent: RefCell::default(),
        last_css: RefCell::default(),
        motion_overridden: Cell::new(false),
    });
    // One bounded read permits independent operation while Shell1 is offline.
    if let Ok(config) =
        mosaic_platform::config::load(&glib::user_config_dir().join("mosaic-shell/config.toml"))
    {
        state.current.replace(config);
    }
    state.apply();
    let weak = Rc::downgrade(&state);
    state
        .gtk
        .connect_gtk_interface_color_scheme_notify(move |_| {
            if let Some(s) = weak.upgrade() {
                s.apply();
            }
        });
    transport::connect(app, &state);
}
