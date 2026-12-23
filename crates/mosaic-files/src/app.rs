use crate::tab::Command;
use crate::{
    browser::{Browser, browser_window, home},
    diagnostics, file_manager_bus, locale,
};
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

const APPLICATION_ID: &str = "org.mosaic.Files";

pub(super) fn run() -> glib::ExitCode {
    diagnostics::install_panic_hook("files");
    locale::initialize(&locale::preference_path());
    diagnostics::event("files", "start", 0);
    let app = gtk::Application::builder()
        .application_id(APPLICATION_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    let active: Rc<RefCell<Weak<Browser>>> = Rc::default();
    let bus_active = active.clone();
    app.connect_startup(move |app| {
        if file_manager_bus::register(app, &bus_active).is_err() {
            diagnostics::event("files", "file_manager_bus_failed", 1);
        }
        if let Some(display) = gdk::Display::default() {
            crate::explorer_icons::install(&display);
            if let Some(icons) = option_env!("MOSAIC_GTK_ICON_DIR") {
                gtk::IconTheme::for_display(&display).add_search_path(icons);
            }
            mosaic_design::install(app);
            crate::locale::set_language_override(mosaic_design::language_override());
            mosaic_design::on_language_changed(|| {
                crate::locale::set_language_override(mosaic_design::language_override());
                crate::live_labels::refresh();
            });
            let provider = gtk::CssProvider::new();
            let settings = gtk::Settings::for_display(&display);
            let repaint = {
                let provider = provider.clone();
                move |settings: &gtk::Settings| {
                    let colors = if settings.gtk_interface_color_scheme()
                        == gtk::InterfaceColorScheme::Light
                    {
                        include_str!("explorer-light.css")
                    } else {
                        include_str!("explorer-dark.css")
                    };
                    let rules = concat!(
                        include_str!("style.css"),
                        "\n",
                        include_str!("explorer-sidebar.css"),
                        "\n",
                        include_str!("explorer-content.css"),
                        "\n",
                        include_str!("virtual_pages/home.css")
                    );
                    provider.load_from_string(&format!("{colors}\n{rules}"));
                }
            };
            repaint(&settings);
            settings.connect_gtk_interface_color_scheme_notify(repaint);
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            gtk::Window::set_default_icon_name("folder");
        }
        for (action, keys) in [
            ("new-tab", "<Control>t"),
            ("close-tab", "<Control>w"),
            ("back", "<Alt>Left"),
            ("forward", "<Alt>Right"),
            ("up", "<Alt>Up"),
            ("refresh", "F5"),
            ("location", "<Control>l"),
            ("search", "<Control>f"),
            ("hidden", "<Control>h"),
            ("bookmark", "<Control>d"),
            ("new-folder", "<Control><Shift>n"),
            ("rename", "F2"),
            ("properties", "<Alt>Return"),
            ("copy-path", "<Control><Shift>c"),
            ("view-details", "<Control>1"),
            ("view-icons", "<Control>2"),
        ] {
            app.set_accels_for_action(&format!("win.{action}"), &[keys]);
        }
    });
    let current = active.clone();
    app.connect_activate(move |app| {
        let (browser, window) = browser_window(app, &current);
        if browser.current_tab().is_none() {
            browser
                .add_tab(crate::virtual_pages::Page::Home.location())
                .command(Command::Refresh);
        }
        window.present();
    });
    app.connect_open(move |app, files, _| {
        let (browser, window) = browser_window(app, &active);
        for file in files {
            browser.add_tab(home()).open_request(file.clone());
        }
        window.present();
    });
    let code = app.run();
    diagnostics::event("files", "exit", i32::from(code.get()));
    code
}
