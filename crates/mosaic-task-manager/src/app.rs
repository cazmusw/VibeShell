use crate::workbench::navigation::Page;
use gtk::{gio, glib, prelude::*};
pub(super) fn run() -> glib::ExitCode {
    let app = gtk::Application::builder()
        .application_id("org.mosaic.TaskManager")
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app.connect_startup(mosaic_design::install);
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
