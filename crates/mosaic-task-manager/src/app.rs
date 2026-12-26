use crate::workbench::navigation::Page;
use gtk::{gio, glib, prelude::*};
pub(super) fn run() -> glib::ExitCode {
    // Bounded local preference reads precede the GTK event loop.
    super::window::preload();
    let app = gtk::Application::builder()
        .application_id("org.mosaic.TaskManager")
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app.connect_startup(|app| {
        mosaic_design::install(app);
        super::locale::reload();
        super::window::install_style();
        let weak = app.downgrade();
        mosaic_design::on_language_changed(move || {
            if !super::locale::reload() {
                return;
            }
            let Some(app) = weak.upgrade() else { return };
            let Some(old) = app
                .windows()
                .into_iter()
                .find_map(|w| w.downcast::<gtk::ApplicationWindow>().ok())
            else {
                return;
            };
            let page = old
                .lookup_action("page")
                .and_then(|a| a.state())
                .and_then(|v| v.get::<String>());
            let query = old
                .titlebar()
                .and_downcast::<gtk::HeaderBar>()
                .and_then(|h| h.title_widget())
                .and_downcast::<gtk::SearchEntry>()
                .map(|s| s.text());
            let paused = old
                .lookup_action("paused")
                .and_then(|a| a.state())
                .and_then(|v| v.get::<bool>())
                .unwrap_or(false);
            let fresh = super::window::build(&app);
            fresh.set_default_size(old.width().max(400), old.height().max(300));
            if old.is_maximized() {
                fresh.maximize();
            }
            if let Some(page) = page {
                gio::prelude::ActionGroupExt::activate_action(
                    &fresh,
                    "page",
                    Some(&page.to_variant()),
                );
            }
            if let Some(q) = query
                && let Some(s) = fresh
                    .titlebar()
                    .and_downcast::<gtk::HeaderBar>()
                    .and_then(|h| h.title_widget())
                    .and_downcast::<gtk::SearchEntry>()
            {
                s.set_text(&q);
            }
            if paused {
                gio::prelude::ActionGroupExt::activate_action(&fresh, "paused", None);
            }
            fresh.present();
            old.close();
        });
    });
    app.connect_activate(|app| {
        if let Some(w) = app.active_window() {
            w.present();
        } else {
            super::window::build(app).present();
        }
    });
    app.connect_command_line(|app, cmd| {
        let args = cmd.arguments();
        let mut args = args.iter().skip(1);
        let mut page = None;
        while let Some(arg) = args.next() {
            let Some(s) = arg.to_str() else {
                return glib::ExitCode::FAILURE;
            };
            let key = if s == "--page" {
                args.next().and_then(|v| v.to_str())
            } else {
                s.strip_prefix("--page=")
            };
            match key {
                Some(k) if Page::ALL.iter().any(|p| p.meta().0 == k) => page = Some(k),
                _ => {
                    eprintln!("Usage: mosaic-task-manager [--page <page-id>]");
                    return glib::ExitCode::FAILURE;
                }
            }
        }
        app.activate();
        if let (Some(k), Some(win)) = (
            page,
            app.active_window().and_downcast::<gtk::ApplicationWindow>(),
        ) {
            gio::prelude::ActionGroupExt::activate_action(&win, "page", Some(&k.to_variant()));
        }
        glib::ExitCode::SUCCESS
    });
    app.run()
}
