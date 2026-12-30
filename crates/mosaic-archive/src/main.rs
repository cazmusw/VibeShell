mod ui;
use gtk::{gio, glib, prelude::*};
use std::{
    cell::RefCell,
    ffi::{OsStr, OsString},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};
thread_local! {static STATE:RefCell<Option<Rc<ui::App>>>=const{RefCell::new(None)};}
const USAGE: &str = "mosaic-archive [--new-window] [--create|--create-zip|--create-7z|--create-rar|--create-tarzst|--create-batch|--create-share|--extract|--extract-here|--extract-folder|--test|--repair|--convert|--info|--settings|--operations] [--] [PATH …]";
fn args(args: &[OsString]) -> Result<(bool, &str, Vec<&OsStr>), ()> {
    let (mut fresh, mut cmd, mut positional) = (false, "open", false);
    let mut paths = Vec::new();
    for arg in args {
        let key = arg.to_str().unwrap_or("");
        if !positional && key == "--" {
            positional = true;
        } else if !positional && key == "--new-window" {
            fresh = true;
        } else if !positional && key.starts_with('-') {
            if cmd != "open"
                || ![
                    "--help",
                    "--create",
                    "--create-zip",
                    "--create-7z",
                    "--create-rar",
                    "--create-tarzst",
                    "--create-batch",
                    "--create-share",
                    "--extract",
                    "--extract-here",
                    "--extract-folder",
                    "--test",
                    "--convert",
                    "--repair",
                    "--info",
                    "--settings",
                    "--operations",
                ]
                .contains(&key)
            {
                return Err(());
            }
            cmd = &key[2..];
        } else {
            paths.push(arg.as_os_str());
        }
    }
    if matches!(cmd, "convert" | "repair" | "info") && paths.len() != 1
        || matches!(cmd, "test" | "extract" | "extract-here" | "extract-folder") && paths.is_empty()
        || matches!(cmd, "help" | "operations" | "settings") && !paths.is_empty()
    {
        return Err(());
    }
    Ok((fresh, cmd, paths))
}
fn app_state() -> Rc<ui::App> {
    STATE.with_borrow(|x| x.as_ref().unwrap().clone())
}
fn main() -> glib::ExitCode {
    if std::env::args_os().skip(1).eq([OsString::from("--help")]) {
        println!("{USAGE}");
        return glib::ExitCode::SUCCESS;
    }
    if rustix::process::geteuid().is_root() {
        eprintln!("Mosaic Archive Manager: run as a regular user.");
        return glib::ExitCode::FAILURE;
    }
    let app = gtk::Application::builder()
        .application_id("org.mosaic.Archive")
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app.connect_startup(|g| {
        ui::style();
        let app = ui::App::new(g);
        mosaic_archive::tools_ui::use_dialogs(&app.dialogs);
        let public = gio::SimpleAction::new_stateful(
            "archive-jobs",
            None,
            &app.dialogs.public_jobs().to_variant(),
        );
        public.connect_change_state(|_, _| {});
        public.connect_activate(|_, _| {});
        g.add_action(&public);
        for name in ["jobs", "show-job"] {
            let a = gio::SimpleAction::new(
                name,
                if name == "show-job" {
                    Some(glib::VariantTy::UINT64)
                } else {
                    None
                },
            );
            let s = Rc::downgrade(&app);
            a.connect_activate(move |_, v| {
                if let Some(s) = s.upgrade() {
                    let w = s.window(false);
                    s.dialogs
                        .show_job(w.base(), v.and_then(|v| v.get::<u64>()).unwrap_or_default());
                }
            });
            g.add_action(&a);
        }
        let state = Rc::downgrade(&app);
        glib::timeout_add_local(Duration::from_millis(900), move || {
            let Some(app) = state.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let snapshot = app.dialogs.public_jobs().to_variant();
            if public.state().as_ref() != Some(&snapshot) {
                public.set_state(&snapshot);
            }
            let jobs = app.dialogs.scheduler.list();
            for w in app.windows.borrow().iter() {
                w.jobs_state(&jobs);
            }
            glib::ControlFlow::Continue
        });
        STATE.with_borrow_mut(|s| *s = Some(app));
    });
    app.connect_activate(|_| {
        let a = app_state();
        let w = a.window(false);
        a.restore(&w);
        w.win.present();
    });
    app.connect_command_line(|_, c| {
        let v = c.arguments();
        let Ok((new, cmd, inputs)) = args(&v[1..]) else {
            eprintln!("{USAGE}");
            return glib::ExitCode::FAILURE;
        };
        if cmd == "help" {
            println!("{USAGE}");
            return glib::ExitCode::SUCCESS;
        }
        let Some(paths) = inputs
            .iter()
            .map(|arg| c.create_file_for_arg(arg).path())
            .collect::<Option<Vec<PathBuf>>>()
        else {
            eprintln!("Mosaic Archive Manager: local files only.");
            return glib::ExitCode::FAILURE;
        };
        let app = app_state();
        let w = app.window(new || matches!(cmd, "info" | "convert"));
        let d = &app.dialogs;
        match cmd {
            "open" => {
                if paths.is_empty() && !new {
                    app.restore(&w);
                } else {
                    app.restored.set(true);
                    for p in paths {
                        w.open_file(p);
                    }
                }
            }
            "create" => d.create(w.base(), paths),
            "create-rar" if !mosaic_archive::backend::rar_writer_enabled() => {
                let message = if mosaic_archive::dialogs::language_is_english() { "The optional official RARLAB CLI is not configured. RAR creation is unavailable." } else { "Официальный RARLAB CLI не подключён. Создание RAR недоступно." };
                gtk::AlertDialog::builder().message(message).modal(true).build().show(Some(w.base()));
            }
            "create-zip" | "create-7z" | "create-rar" | "create-tarzst" => d.create_preset(
                w.base(),
                paths,
                match cmd {
                    "create-zip" => "zip",
                    "create-7z" => "7z",
                    "create-rar" => "rar",
                    _ => "tar.zst",
                },
            ),
            "create-batch" => d.batch(w.base(), paths),
            "create-share" => d.create_preset(w.base(), paths, "share"),
            "extract" | "extract-here" | "extract-folder" => d.extract_preset(
                w.base(),
                paths,
                vec![],
                match cmd {
                    "extract-here" => "here",
                    "extract-folder" => "folder",
                    _ => "custom",
                },
            ),
            "test" => d.test(w.base(), paths),
            "repair" => d.repair(w.base(), paths[0].clone()),
            "operations" => d.show_jobs(w.base()),
            "settings" => ui::settings(&w, 0),
            "convert" => {
                w.open_file(paths[0].clone());
                w.convert(&paths[0]);
            }
            "info" => {
                w.open_file(paths[0].clone());
                w.open_info();
            }
            _ => unreachable!(),
        }
        glib::ExitCode::SUCCESS
    });
    app.run()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delimit_and_reject_bad_routes() {
        let a = ["--new-window", "--create-zip", "--", "-strange.zip"].map(OsString::from);
        let res = args(&a).unwrap();
        assert!(res.0);
        assert_eq!(res.1, "create-zip");
        assert_eq!(res.2, [OsStr::new("-strange.zip")]);
        assert!(args(&["--info".into()]).is_err());
        assert!(args(&["--unknown".into()]).is_err());
    }
}
