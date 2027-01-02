#![allow(dead_code, deprecated)]

mod actions;
mod i18n;
mod metrics;
mod model;
mod pages;
mod theme;
mod widgets;
mod app;

fn main() -> gtk::glib::ExitCode {
    app::run()
}
