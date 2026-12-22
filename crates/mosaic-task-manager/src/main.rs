mod dashboard;
mod display_values;
mod menu;
mod metrics;
mod proc_stat;
mod processes;

mod actions;
mod app;
mod sampling;
mod table;
mod window;

fn main() -> gtk::glib::ExitCode {
    app::run()
}
