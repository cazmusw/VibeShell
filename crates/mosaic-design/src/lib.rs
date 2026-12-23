//! Shared GTK surfaces and live user-session appearance. No polling, system writes or daemon launch.
mod config_watch;
mod language;
mod palette;
pub use language::{language_override, on_language_changed};
mod transport;

use gtk::{gdk, gio, glib, prelude::*};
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
    native_mode: Cell<Option<ThemeMode>>,
    online: Cell<bool>,
}
impl Design {
    fn apply(&self) {
        let config = self.current.borrow();
        language::set(config.general.language);
        // This GtkSettings instance belongs only to this application/display. Native
        // controls and transient dialogs should follow the same mode as our CSS.
        if self.native_mode.replace(Some(config.theme.mode)) != Some(config.theme.mode) {
            match config.theme.mode {
                ThemeMode::Dark => self
                    .gtk
                    .set_gtk_interface_color_scheme(gtk::InterfaceColorScheme::Dark),
                ThemeMode::Light => self
                    .gtk
                    .set_gtk_interface_color_scheme(gtk::InterfaceColorScheme::Light),
                ThemeMode::System => self.gtk.reset_property("gtk-interface-color-scheme"),
            }
        }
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
        let palette = palette::resolve(light, accent, tint, config.theme.surface_opacity);
        SWATCH.with_borrow_mut(|colors| {
            *colors = Some([palette.accent, palette.panel, palette.dock])
        });
        let mut css = palette.css;
        let pad = match config.theme.density {
            mosaic_core::settings::Density::Comfortable => 12,
            mosaic_core::settings::Density::Compact => 8,
            mosaic_core::settings::Density::Spacious => 16,
        };
        let duration = if config.general.reduced_motion {
            0
        } else {
            120u32 * 100 / config.theme.animation_percent.max(1)
        };
        css.push_str(&format!(".mosaic-surface .mosaic-card {{ padding: {pad}px; border-radius: {}px; }} .mosaic-surface button {{ transition-duration: {duration}ms; border-radius: {}px; }}",config.theme.radius,config.theme.radius.saturating_sub(2)));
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
thread_local! { static SWATCH: RefCell<Option<[String;3]>> = const { RefCell::new(None) }; }
pub enum Swatch {
    Accent,
    Panel,
    Dock,
}
/// Resolved session colors for native controls which accept a GdkRGBA rather than CSS.
pub fn swatch(role: Swatch) -> Option<gdk::RGBA> {
    SWATCH.with_borrow(|s| gdk::RGBA::parse(s.as_ref()?.get(role as usize)?).ok())
}
/// Theme lifetime for standalone GTK clients such as the capture source picker.
pub struct PaletteSession {
    _state: Rc<Design>,
    _signals: Rc<RefCell<Vec<gio::SignalSubscription>>>,
    _files: Rc<config_watch::Watch>,
    display: gdk::Display,
    fixed: gtk::CssProvider,
    colors: gtk::CssProvider,
}
impl Drop for PaletteSession {
    fn drop(&mut self) {
        self._signals.borrow_mut().clear();
        gtk::style_context_remove_provider_for_display(&self.display, &self.fixed);
        gtk::style_context_remove_provider_for_display(&self.display, &self.colors);
    }
}
/// Call once on startup of each native application.
pub fn install(app: &gtk::Application) {
    if let Some(display) = gdk::Display::default() {
        let guard = RefCell::new(Some(attach_display(&display)));
        app.connect_shutdown(move |_| {
            guard.borrow_mut().take();
        });
    }
}
pub fn attach_display(display: &gdk::Display) -> PaletteSession {
    let static_css = gtk::CssProvider::new();
    static_css.load_from_string(include_str!("surfaces.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &static_css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let css = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(
        display,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
    );
    let state = Rc::new(Design {
        gtk: gtk::Settings::for_display(display),
        css,
        current: RefCell::default(),
        portal_accent: RefCell::default(),
        wallpaper_accent: RefCell::default(),
        last_css: RefCell::default(),
        motion_overridden: Cell::new(false),
        native_mode: Cell::new(None),
        online: Cell::new(false),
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
    let signals = transport::connect(&state);
    let files = config_watch::Watch::start(&state);
    PaletteSession {
        display: display.clone(),
        fixed: static_css,
        colors: state.css.clone(),
        _files: files,
        _signals: signals,
        _state: state,
    }
}
