use gtk::{glib, prelude::*};

pub(super) fn run() -> glib::ExitCode {
    let app = gtk::Application::builder()
        .application_id("org.mosaic.TaskManager")
        .build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }

        super::window::build(app).present();
    });
    app.run()
}
