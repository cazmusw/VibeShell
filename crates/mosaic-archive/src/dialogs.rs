//! Native operation forms; unsupported codec controls are absent rather than simulated.
mod archive;
mod extract;
mod manages;
use crate::{
    backend::{self, Format},
    profiles::{self, Preferences, Preset},
    scheduler::{Context, Kind, Scheduler, Status, Task},
};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};
use zeroize::Zeroizing;
fn t<'a>(ru: &'a str, en: &'a str) -> &'a str {
    let english = mosaic_design::language_override().unwrap_or_else(|| {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
            .is_some_and(|s| !s.to_ascii_lowercase().starts_with("ru"))
    });
    if english { en } else { ru }
}
fn key(f: &str) -> Option<Format> {
    Some(match f {
        "zip" => Format::Zip,
        "7z" => Format::SevenZip,
        "tar" => Format::Tar,
        "tar.gz" => Format::TarGz,
        "tar.xz" => Format::TarXz,
        "tar.zst" => Format::TarZst,
        "tar.bz2" => Format::TarBz2,
        "tar.lz4" => Format::TarLz4,
        _ => return None,
    })
}
fn action(label: &str) -> gtk::Button {
    gtk::Button::with_label(label)
}
fn note(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_wrap(true);
    l.set_xalign(0.);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}
fn panel() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 7);
    for f in [
        gtk::prelude::WidgetExt::set_margin_top,
        gtk::prelude::WidgetExt::set_margin_bottom,
        gtk::prelude::WidgetExt::set_margin_start,
        gtk::prelude::WidgetExt::set_margin_end,
    ] {
        f(&b, 12)
    }
    b
}
fn field<W: IsA<gtk::Widget>>(p: &gtk::Box, label: &str, w: &W) {
    p.append(&note(label));
    w.as_ref()
        .update_property(&[gtk::accessible::Property::Label(label)]);
    p.append(w);
}
fn page(n: &gtk::Notebook, label: &str) -> gtk::Box {
    let b = panel();
    let sw = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .min_content_height(180)
        .child(&b)
        .build();
    n.append_page(&sw, Some(&gtk::Label::new(Some(label))));
    b
}
fn boxrow() -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, 6)
}
fn dialog(parent: &gtk::Window, title: &str) -> (gtk::Window, gtk::Box) {
    let win = gtk::Window::builder()
        .transient_for(parent)
        .title(title)
        .default_width(650)
        .default_height(530)
        .build();
    if let Some(app) = parent.application() {
        win.set_application(Some(&app));
    }
    win.add_css_class("mosaic-surface");
    let b = panel();
    win.set_child(Some(&b));
    win.connect_close_request(|w| {
        fn clear(node: &gtk::Widget) {
            if let Some(password) = node.downcast_ref::<gtk::PasswordEntry>() {
                password.set_text("");
            }
            let mut child = node.first_child();
            while let Some(v) = child {
                clear(&v);
                child = v.next_sibling();
            }
        }
        if let Some(child) = w.child() {
            clear(&child);
        }
        w.set_child(None::<&gtk::Widget>);
        glib::Propagation::Proceed
    });
    (win, b)
}
fn notify_error<W: IsA<gtk::Window>>(parent: &W, message: &str) {
    gtk::AlertDialog::builder()
        .message(t("Операция недоступна", "Operation unavailable"))
        .detail(message)
        .build()
        .show(Some(parent));
}
fn display_name(p: &Path) -> String {
    p.file_name()
        .unwrap_or(p.as_os_str())
        .to_string_lossy()
        .into_owned()
}
fn cfg_path() -> PathBuf {
    glib::user_config_dir().join("mosaic-archive/preferences.toml")
}
fn guarded_secret(
    pass: &gtk::PasswordEntry,
    confirm: Option<&gtk::PasswordEntry>,
) -> io::Result<Zeroizing<String>> {
    let s = Zeroizing::new(pass.text().to_string());
    if s.is_empty() || s.len() > 4096 || s.contains(['\n', '\r', '\0']) {
        return Err(io::Error::other(t(
            "Введите непустой пароль без перевода строки.",
            "Enter a nonempty password without a newline.",
        )));
    }
    if confirm.is_some_and(|w| w.text().as_str() != s.as_str()) {
        return Err(io::Error::other(t(
            "Пароли не совпадают.",
            "Passwords do not match.",
        )));
    }
    Ok(s)
}
fn passentry() -> gtk::PasswordEntry {
    let p = gtk::PasswordEntry::new();
    p.set_show_peek_icon(true);
    p
}
pub struct Dialogs {
    app: gtk::Application,
    pub scheduler: Scheduler,
    prefs: RefCell<Preferences>,
    config_error: RefCell<Option<String>>,
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    jobs: RefCell<Option<gtk::Window>>,
    watch: Cell<bool>,
    opened: RefCell<Vec<(u64, PathBuf)>>,
    done: Cell<u64>,
}
impl Dialogs {
    pub fn new(app: &gtk::Application) -> Rc<Self> {
        let (prefs, err) = match Preferences::load(&cfg_path()) {
            Ok(p) => (p, None),
            Err(e) => (Preferences::default(), Some(e.to_string())),
        };
        Rc::new(Self {
            app: app.clone(),
            scheduler: Scheduler::new(prefs.parallel),
            prefs: RefCell::new(prefs),
            config_error: RefCell::new(err),
            hold: Default::default(),
            jobs: Default::default(),
            watch: Cell::new(false),
            opened: Default::default(),
            done: Cell::new(0),
        })
    }
    fn save(&self, p: Preferences) -> io::Result<()> {
        if let Some(e) = self.config_error.borrow().as_ref() {
            return Err(io::Error::other(format!(
                "{}: {e}",
                t(
                    "Исправьте повреждённый файл настроек перед перезаписью",
                    "Repair the invalid preferences file before overwriting it"
                )
            )));
        }
        p.save(&cfg_path())?;
        self.scheduler.set_capacity(p.parallel);
        self.prefs.replace(p);
        Ok(())
    }
    pub fn public_jobs(&self) -> String {
        self.scheduler.public_json()
    }
    pub fn enqueue(
        self: &Rc<Self>,
        kind: Kind,
        name: &str,
        work: Task,
        retryable: bool,
    ) -> io::Result<u64> {
        self.submit(kind, name, work, retryable)
    }
    fn submit(
        self: &Rc<Self>,
        kind: Kind,
        name: &str,
        work: Task,
        retryable: bool,
    ) -> io::Result<u64> {
        self.submit_serial(kind, name, work, retryable, None)
    }
    fn submit_serial(
        self: &Rc<Self>,
        kind: Kind,
        name: &str,
        work: Task,
        retryable: bool,
        dest: Option<PathBuf>,
    ) -> io::Result<u64> {
        let id = self
            .scheduler
            .submit_serial(kind, name, work, retryable, dest)?;
        self.watch();
        Ok(id)
    }
    fn watch(self: &Rc<Self>) {
        if self.watch.replace(true) {
            return;
        }
        self.hold.replace(Some(self.app.hold()));
        let s = self.clone();
        let seen = Rc::new(RefCell::new(std::collections::BTreeSet::new()));
        let already = s.done.get();
        glib::timeout_add_local(Duration::from_millis(300), move || {
            let jobs = s.scheduler.list();
            let mut active = false;
            for j in &jobs {
                if j.status.active() {
                    active = true;
                    continue;
                }
                if j.id <= already || !seen.borrow_mut().insert(j.id) {
                    continue;
                }
                let idx = { s.opened.borrow().iter().position(|(id, _)| *id == j.id) };
                if let Some(i) = idx {
                    let path = s.opened.borrow_mut().remove(i).1;
                    if j.status == Status::Completed {
                        let f = gio::File::for_path(path);
                        let uri = f.uri();
                        glib::spawn_future_local(async move {
                            let _ = gio::AppInfo::launch_default_for_uri_future(
                                &uri,
                                None::<&gio::AppLaunchContext>,
                            )
                            .await;
                        });
                    }
                }
                if s.prefs.borrow().notifications {
                    let status = match j.status {
                        Status::Completed => t("Операция завершена", "Operation completed"),
                        Status::Cancelled => t("Операция отменена", "Operation cancelled"),
                        _ => t("Ошибка архивной операции", "Archive operation failed"),
                    };
                    let n = gio::Notification::new(status);
                    n.set_default_action("app.jobs");
                    s.app
                        .send_notification(Some(&format!("archive-{}", j.id)), &n);
                }
            }
            if active {
                glib::ControlFlow::Continue
            } else {
                s.done
                    .set(jobs.iter().map(|j| j.id).max().unwrap_or(already));
                s.hold.take();
                s.watch.set(false);
                glib::ControlFlow::Break
            }
        });
    }
    pub fn create(self: &Rc<Self>, p: &gtk::Window, inputs: Vec<PathBuf>) {
        self.create_preset(p, inputs, "");
    }
    pub fn extract(self: &Rc<Self>, p: &gtk::Window, a: Vec<PathBuf>, selected: Vec<u64>) {
        self.extract_preset(p, a, selected, "custom");
    }
    pub fn batch(self: &Rc<Self>, p: &gtk::Window, inputs: Vec<PathBuf>) {
        self.create_preset(p, inputs, "batch");
    }
    pub fn test(self: &Rc<Self>, p: &gtk::Window, archives: Vec<PathBuf>) {
        self.test_or_repair(p, archives, false);
    }
    pub fn repair(self: &Rc<Self>, p: &gtk::Window, src: PathBuf) {
        self.test_or_repair(p, vec![src], true);
    }
    pub fn show_jobs(self: &Rc<Self>, p: &gtk::Window) {
        self.show_job(p, 0);
    }
}
fn picks(parent: &gtk::Window, kind: bool, done: impl FnOnce(Vec<PathBuf>) + 'static) {
    let dlg = gtk::FileDialog::new();
    let win = parent.clone();
    glib::spawn_future_local(async move {
        let res = if kind {
            dlg.select_multiple_folders_future(Some(&win)).await
        } else {
            dlg.open_multiple_future(Some(&win)).await
        };
        if let Ok(list) = res {
            let paths = list
                .iter::<gio::File>()
                .flatten()
                .filter_map(|f| f.path())
                .take(4097)
                .collect::<Vec<_>>();
            if paths.len() > 4096 {
                notify_error(&win, t("Слишком много входов.", "Too many inputs."));
            } else {
                done(paths);
            }
        }
    });
}
fn browse_dir(win: &gtk::Window, entry: &gtk::Entry) {
    let win = win.clone();
    let x = entry.clone();
    glib::spawn_future_local(async move {
        if let Ok(f) = gtk::FileDialog::new()
            .select_folder_future(Some(&win))
            .await
            && let Some(p) = f.path()
        {
            if let Some(path) = p.to_str() {
                x.set_text(path)
            } else {
                notify_error(
                    &win,
                    t("Введите путь в UTF-8.", "Choose a UTF-8 destination."),
                );
            }
        }
    });
}
fn scroll(p: &gtk::Box, b: &gtk::Box) {
    p.append(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(b)
            .build(),
    );
}
