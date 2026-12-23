mod actions;
mod app;
mod display_values;
mod locale;
mod menu;
mod metrics;
mod proc_stat;
mod processes;
mod sampling;
mod table;
mod window;
mod workbench;
fn main() -> gtk::glib::ExitCode {
    app::run()
}
