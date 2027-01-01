mod actions;
mod browser;
mod classic;
mod commands;
mod customize;
mod data;
mod prefs;
mod rows;
mod shell;
mod table;
mod transfer;
pub use customize::settings;
pub use shell::App;
thread_local! {
    static PALETTE: std::cell::RefCell<Option<gtk::CssProvider>> = const { std::cell::RefCell::new(None) };
}
pub fn apply_theme(theme: prefs::Theme) {
    if let Some(settings) = gtk::Settings::default() {
        match theme {
            prefs::Theme::ClassicLight => {
                settings.set_gtk_interface_color_scheme(gtk::InterfaceColorScheme::Light)
            }
            prefs::Theme::ClassicDark | prefs::Theme::FilesDark => {
                settings.set_gtk_interface_color_scheme(gtk::InterfaceColorScheme::Dark)
            }
            prefs::Theme::System => settings.reset_property("gtk-interface-color-scheme"),
        }
    }
    let css = match theme {
        prefs::Theme::ClassicLight => include_str!("classic-light.css"),
        prefs::Theme::ClassicDark => include_str!("classic-dark.css"),
        prefs::Theme::System => include_str!("classic-system.css"),
        prefs::Theme::FilesDark => concat!(
            include_str!("../../../mosaic-files/src/explorer-dark.css"),
            "\n",
            include_str!("files-dark.css"),
        ),
    };
    PALETTE.with_borrow(|p| {
        if let Some(provider) = p {
            provider.load_from_string(css);
        }
    });
}
pub fn tr(ru: &'static str, en: &'static str) -> &'static str {
    if mosaic_archive::dialogs::language_is_english() {
        en
    } else {
        ru
    }
}
pub fn style() {
    if let Some(d) = gtk::gdk::Display::default() {
        let bytes = gtk::glib::Bytes::from_static(include_bytes!("icons/artwork.gresource"));
        let resource =
            gtk::gio::Resource::from_data(&bytes).expect("invalid bundled Archive artwork");
        gtk::gio::resources_register(&resource);
        let icons = gtk::IconTheme::for_display(&d);
        icons.add_resource_path("/org/mosaic/Archive/artwork");
        // Reuse the project-owned Files artwork as a colored fallback for
        // folder, unknown file and archive icons on minimal icon themes.
        let bytes = gtk::glib::Bytes::from_static(include_bytes!(
            "../../../mosaic-files/src/explorer_icons/artwork.gresource"
        ));
        let common = gtk::gio::Resource::from_data(&bytes).expect("invalid bundled Files artwork");
        gtk::gio::resources_register(&common);
        icons.add_resource_path("/org/mosaic/Files/artwork");
        let colors = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(
            &d,
            &colors,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
        );
        PALETTE.with_borrow_mut(|p| *p = Some(colors));
        apply_theme(prefs::Theme::ClassicLight);
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        gtk::style_context_add_provider_for_display(
            &d,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3,
        );
    }
}

mod symbols;

mod sync;

mod drag;
mod member_drag;
