mod contract;
mod downloads;
mod installer;
mod manager;
mod native;
mod service;
mod ui;
use std::ffi::OsStr;
use std::path::Path;
fn main() {
    let mut args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let mut english = !std::env::var("LANG").unwrap_or_default().starts_with("ru");
    if args.first().is_some_and(|s| s == "--en" || s == "--ru") {
        english = args.remove(0) == "--en";
    }
    let ui = ui::Ui { en: english };
    if args.first().is_some_and(|s| s == "--") {
        args.remove(0);
    }
    let r = match args.as_slice() {
        [] => manager::open(ui),
        [a] if a == OsStr::new("--manage") => manager::open(ui),
        [a] if a == OsStr::new("--downloads") => downloads::open(ui),
        [a] if a == OsStr::new("--native-manage") => native::open(ui),
        [a] => installer::file(ui, Path::new(a), None, false),
        _ => Err(
            "Usage: mosaic-windows [--en|--ru] [--manage|--native-manage|--downloads|-- FILE]"
                .to_string(),
        ),
    };
    if let Err(e) = r {
        ui.show(&e, true);
        std::process::exit(1);
    }
}
