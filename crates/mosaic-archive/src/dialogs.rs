//! Native operation forms; unsupported codec controls are absent rather than simulated.
mod archive;
mod comments;
mod extract;
mod manages;
mod selection;
mod share;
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
static LANGUAGE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub fn set_language(value: Option<bool>) {
    LANGUAGE.store(
        match value {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        },
        std::sync::atomic::Ordering::Release,
    );
}
pub fn language_is_english() -> bool {
    if let Ok(value) = std::env::var("MOSAIC_LANGUAGE") {
        match value.to_ascii_lowercase().as_str() {
            "en" => return true,
            "ru" => return false,
            _ => {}
        }
    }
    match LANGUAGE.load(std::sync::atomic::Ordering::Acquire) {
        1 => false,
        2 => true,
        _ => ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
            .is_none_or(|s| !s.to_ascii_lowercase().starts_with("ru")),
    }
}
fn t<'a>(ru: &'a str, en: &'a str) -> &'a str {
    if language_is_english() { en } else { ru }
}
pub struct SettingsPages<'a> {
    pub notebook: &'a gtk::Notebook,
    pub general: &'a gtk::Box,
    pub file_list: &'a gtk::Box,
    pub viewer: &'a gtk::Box,
    pub integration: &'a gtk::Box,
}
fn key(f: &str) -> Option<Format> {
    Some(match f {
        "zip" => Format::Zip,
        "7z" => Format::SevenZip,
        "rar" => Format::Rar,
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
    let b = gtk::Box::new(gtk::Orientation::Vertical, 5);
    for f in [
        gtk::prelude::WidgetExt::set_margin_top,
        gtk::prelude::WidgetExt::set_margin_bottom,
        gtk::prelude::WidgetExt::set_margin_start,
        gtk::prelude::WidgetExt::set_margin_end,
    ] {
        f(&b, 8)
    }
    b
}
fn field<W: IsA<gtk::Widget>>(p: &gtk::Box, label: &str, w: &W) {
    let row = boxrow();
    let caption = note(label);
    caption.set_hexpand(true);
    row.append(&caption);
    w.as_ref().update_property(&[
        gtk::accessible::Property::Label(label),
        gtk::accessible::Property::Description(label),
    ]);
    w.as_ref()
        .update_relation(&[gtk::accessible::Relation::LabelledBy(&[caption
            .upcast_ref::<gtk::Accessible>(
        )])]);
    w.as_ref().set_hexpand(true);
    row.append(w);
    p.append(&row);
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
    dialog_for(parent.application().as_ref(), Some(parent), title)
}
fn dialog_for(
    app: Option<&gtk::Application>,
    parent: Option<&gtk::Window>,
    title: &str,
) -> (gtk::Window, gtk::Box) {
    let win = gtk::Window::builder()
        .modal(true)
        .title(title)
        .default_width(650)
        .default_height(530)
        .build();
    win.set_application(app);
    win.set_transient_for(parent);
    win.add_css_class("archive-dialog");
    escape_closes(&win);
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
fn group(p: &gtk::Box, title: &str) -> gtk::Box {
    let frame = gtk::Frame::new(Some(title));
    let body = panel();
    frame.set_child(Some(&body));
    p.append(&frame);
    body
}
fn footer(root: &gtk::Box, win: &gtk::Window, help: &str) -> gtk::Button {
    let row = boxrow();
    row.set_halign(gtk::Align::End);
    let ok = action(t("ОК", "OK"));
    let cancel = action(t("Отмена", "Cancel"));
    let guide = action(t("Справка", "Help"));
    for b in [&ok, &cancel, &guide] {
        row.append(b);
    }
    root.append(&row);
    win.set_default_widget(Some(&ok));
    let weak = win.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            w.close();
        }
    });
    let text = help.to_owned();
    let weak = win.downgrade();
    guide.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            gtk::AlertDialog::builder()
                .modal(true)
                .message(t("Справка", "Help"))
                .detail(&text)
                .build()
                .show(Some(&w));
        }
    });
    ok
}
pub(crate) fn escape_closes(win: &gtk::Window) {
    let keys = gtk::EventControllerKey::new();
    let weak = win.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape {
            if let Some(w) = weak.upgrade() {
                w.close();
            }
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    win.add_controller(keys);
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
fn pending_write(kind: Kind, status: Status) -> bool {
    status.active()
        && matches!(
            kind,
            Kind::Create | Kind::Extract | Kind::Convert | Kind::Repair | Kind::Update
        )
}
// Only exact, fixed worker diagnostics may cross into the private job report;
// never echo free-form codec output or credentials back to the user.
fn private_operation_error(e: io::Error, fallback: &'static str) -> io::Error {
    use io::ErrorKind as K;
    let kind = e.kind();
    let message = match kind {
        K::Interrupted => t("Операция отменена.", "Operation cancelled."),
        K::PermissionDenied => t(
            "Нет доступа к файлу или каталогу.",
            "File or directory access denied.",
        ),
        K::StorageFull => t(
            "Недостаточно места для операции.",
            "Not enough free space for this operation.",
        ),
        _ => match e.to_string().as_str() {
            "Password required or not accepted" => t(
                "Требуется пароль или введённый пароль не принят.",
                "A password is required or the supplied password was not accepted.",
            ),
            "ZIP CRC mismatch" => t(
                "Контрольная сумма ZIP не совпадает. Целостность данных не подтверждена.",
                "ZIP checksum mismatch. Data integrity is not verified.",
            ),
            "This encryption method is not supported" => t(
                "Этот метод шифрования не поддерживается.",
                "This encryption method is not supported.",
            ),
            "One or more archive volumes are missing" => t(
                "Не хватает части архива. Предоставьте недостающий том.",
                "Archive volume missing. Provide the missing part.",
            ),
            _ => fallback,
        },
    };
    io::Error::new(kind, message)
}
pub struct Dialogs {
    app: gtk::Application,
    pub scheduler: Scheduler,
    prefs: RefCell<Preferences>,
    config_error: RefCell<Option<String>>,
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    jobs: RefCell<Option<gtk::Window>>,
    close_prompt: RefCell<glib::WeakRef<gtk::Window>>,
    watch: Cell<bool>,
    opened: RefCell<Vec<(u64, PathBuf)>>,
    destination_history: RefCell<Vec<PathBuf>>,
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
            close_prompt: Default::default(),
            watch: Cell::new(false),
            opened: Default::default(),
            destination_history: Default::default(),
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
    pub(crate) fn viewer_options(&self) -> (bool, bool) {
        let p = self.prefs.borrow();
        (p.viewer_wrap, p.viewer_monospace)
    }
    pub(crate) fn viewer_temp(&self) -> Option<PathBuf> {
        self.prefs.borrow().viewer_temp.clone()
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

#[cfg(test)]
mod guarded_jobs_tests {
    use super::*;
    #[test]
    fn protected_archive_failures_keep_known_causes_but_not_raw_diagnostic_text() {
        for kind in [
            io::ErrorKind::Interrupted,
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::StorageFull,
        ] {
            let error = private_operation_error(io::Error::new(kind, "private phrase"), "fallback");
            assert_eq!(error.kind(), kind);
            assert!(!error.to_string().contains("private phrase"));
        }
        let known = private_operation_error(
            io::Error::other("Password required or not accepted"),
            "fallback",
        );
        assert_ne!(known.to_string(), "fallback");
        let damage = private_operation_error(
            io::Error::new(io::ErrorKind::InvalidData, "ZIP CRC mismatch"),
            "fallback",
        );
        assert_ne!(known.to_string(), damage.to_string());
        assert_eq!(
            private_operation_error(io::Error::other("private phrase"), "fallback").to_string(),
            "fallback"
        );
    }
    #[test]
    fn last_window_prompt_only_covers_active_writing_operations() {
        assert!(pending_write(Kind::Extract, Status::Queued));
        assert!(pending_write(Kind::Create, Status::Running));
        assert!(pending_write(Kind::Repair, Status::Cancelling));
        for k in [Kind::Search, Kind::Test, Kind::Benchmark, Kind::Checksum] {
            assert!(!pending_write(k, Status::Running));
        }
        for state in [Status::Cancelled, Status::Failed, Status::Completed] {
            assert!(!pending_write(Kind::Update, state));
        }
    }
}
