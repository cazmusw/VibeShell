//! Standalone migration candidate; no Python or foreign callback runtime.
use mosaic_updater_application::{window, BuildPlan, Catalogue};
mod runtime_io;

use gtk::{gio, prelude::*};
use std::path::PathBuf;
impl BuildPlan for runtime_io::Checked {
    fn receipt(&self) -> Option<&mosaic_updater_application::project_preflight::CandidateReceipt> {
        Some(self.receipt())
    }
    fn derivation(&self) -> &str {
        self.derivation()
    }
    fn result_path(&self) -> &str {
        self.result_path()
    }
    fn catalog_count(&self) -> usize {
        self.catalog_count()
    }
    fn build(&mut self, cancel: &std::sync::atomic::AtomicBool) -> Result<String, String> {
        self.build(cancel)
    }
}
fn main() -> std::process::ExitCode {
    let mut list = false;
    let mut argument = None;
    let mut options = true;
    for arg in std::env::args_os().skip(1) {
        if options && arg == "--" {
            options = false;
            continue;
        }
        if options && arg == "--list-json" {
            list = true;
            continue;
        }
        if options && (arg == "--help" || arg == "-h") {
            println!("mosaic-updater [PROJECT] [--list-json]");
            return std::process::ExitCode::SUCCESS;
        }
        if options && arg.to_string_lossy().starts_with('-')
            || argument.replace(PathBuf::from(arg)).is_some()
        {
            eprintln!("Expected one project directory");
            return std::process::ExitCode::from(2);
        }
    }
    let explicit = argument.clone();
    if list {
        let path = argument.unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|p| p.join("NIXOS-CONFIG"))
                .filter(|p| p.is_dir())
                .unwrap_or_else(|| "/etc/nixos".into())
        });
        return match mosaic_updater_application::location::project(&path)
            .and_then(|root| runtime_io::list_json(&root))
        {
            Ok(rows) => {
                println!("{rows}");
                std::process::ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::ExitCode::FAILURE
            }
        };
    }
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("Запустите приложение без прав root. / Run as a regular user.");
        return std::process::ExitCode::FAILURE;
    }
    let io = Catalogue {
        check_prepared: |p, c| Ok(Box::new(runtime_io::Checked::check_prepared(p, c)?)),
        update: runtime_io::release::check,
        stage_release: runtime_io::release::stage_release,
        verify_desktop: runtime_io::verified_desktop,
        recheck_desktop: runtime_io::recheck_desktop,
        check: |p, m, c| Ok(Box::new(runtime_io::Checked::check(p, m, c)?)),
        inventory: runtime_io::inventory,
        page: runtime_io::catalog_page,
        card: runtime_io::catalog_card,
    };
    let app = gtk::Application::builder()
        .application_id("org.mosaic.Updater")
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    let active = std::rc::Rc::new(std::cell::RefCell::new(None::<std::rc::Rc<window::Window>>));
    let state = active.clone();
    app.connect_activate(move |app| {
        if let Some(w) = state.borrow().as_ref() {
            w.present();
            return;
        }
        let w = window::Window::new(app, io);
        w.show_system();
        w.present();
        state.replace(Some(w));
    });
    let state = active;
    app.connect_open(move |app, files, _| {
        let old = state.borrow().clone();
        let w = old.unwrap_or_else(|| window::Window::new(app, io));
        w.present();
        if let Some(path) = files.first().and_then(|f| f.path()) {
            w.show_project("overview");
            w.open(path);
        }
        state.replace(Some(w));
    });
    let args: Vec<_> = std::env::args_os()
        .take(1)
        .chain(explicit.map(|p| {
            mosaic_updater_application::location::project(&p)
                .unwrap_or(p)
                .into_os_string()
        }))
        .collect();
    std::process::ExitCode::from(app.run_with_args_os(&args).get())
}
