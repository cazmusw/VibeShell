//! Native tools for explicit member previews and bounded archive diagnostics.
mod edit;
mod forms;
mod preview;
use crate::{backend, workflows as w};
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::RefCell,
    io,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tempfile::TempDir;
use zeroize::Zeroizing;
type Nested = Rc<dyn Fn(TempDir, PathBuf, String)>;
thread_local! {static DIALOGS:RefCell<Weak<crate::dialogs::Dialogs>>=const{RefCell::new(Weak::new())};}
pub fn use_dialogs(d: &Rc<crate::dialogs::Dialogs>) {
    DIALOGS.with(|v| *v.borrow_mut() = Rc::downgrade(d));
}
fn t<'a>(ru: &'a str, en: &'a str) -> &'a str {
    let english = mosaic_design::language_override().unwrap_or_else(|| {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
            .is_none_or(|v| !v.starts_with("ru"))
    });
    if english { en } else { ru }
}
fn note(s: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(s)
        .xalign(0.)
        .wrap(true)
        .selectable(true)
        .build()
}
fn field<W: IsA<gtk::Widget>>(p: &gtk::Box, label: &str, w: &W) {
    p.append(&note(label));
    w.as_ref()
        .update_property(&[gtk::accessible::Property::Label(label)]);
    p.append(w);
}
fn entry(p: &gtk::Box, label: &str) -> gtk::Entry {
    let x = gtk::Entry::new();
    field(p, label, &x);
    x
}
fn button(p: &gtk::Box, s: &str) -> gtk::Button {
    let b = gtk::Button::with_label(s);
    p.append(&b);
    b
}
fn report(buff: &gtk::TextBuffer, s: &str) {
    buff.set_text(s);
}
fn secret(entry: &gtk::PasswordEntry) -> Zeroizing<String> {
    Zeroizing::new(entry.text().to_string())
}
fn pw(s: &str) -> Option<&str> {
    (!s.is_empty()).then_some(s)
}
type Cancel = Rc<RefCell<Option<Box<dyn Fn()>>>>;
#[derive(Clone)]
struct Page {
    window: gtk::Window,
    box_: gtk::Box,
    buttons: gtk::Box,
    text: gtk::TextBuffer,
    image: gtk::Picture,
    status: gtk::Label,
    active: Cancel,
    password: gtk::PasswordEntry,
    kind: crate::scheduler::Kind,
}
impl Page {
    fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&AtomicBool) -> io::Result<T> + Send + 'static,
        done: impl FnOnce(T) + 'static,
    ) {
        if self.active.borrow().is_some() {
            self.status.set_label(t(
                "Сначала завершите текущую операцию.",
                "Finish or cancel the current operation first.",
            ));
            return;
        }
        self.status.set_label(t("Выполняется…", "Working…"));
        let (send, recv) = async_channel::bounded(1);
        if let Some(dialogs) = DIALOGS.with(|v| v.borrow().upgrade()) {
            let f = Mutex::new(Some(f));
            let task = Arc::new(move |ctx: &crate::scheduler::Context| {
                let f = f
                    .lock()
                    .map_err(|_| io::Error::other("Worker unavailable"))?
                    .take()
                    .ok_or_else(|| io::Error::other("Already run"))?;
                let result = f(&ctx.cancel);
                let status = result
                    .as_ref()
                    .map(|_| ())
                    .map_err(|e| io::Error::new(e.kind(), e.to_string()));
                let _ = send.send_blocking(result);
                status
            });
            match dialogs.enqueue(
                self.kind,
                self.window.title().as_deref().unwrap_or("Archive"),
                task,
                false,
            ) {
                Ok(id) => {
                    let scheduler = dialogs.scheduler.clone();
                    self.active
                        .replace(Some(Box::new(move || scheduler.cancel(id))));
                }
                Err(e) => {
                    self.status.set_label(&e.to_string());
                    return;
                }
            }
        } else {
            let c = Arc::new(AtomicBool::new(false));
            self.active.replace(Some(Box::new({
                let c = c.clone();
                move || c.store(true, Ordering::Relaxed)
            })));
            std::thread::spawn(move || {
                let _ = send.send_blocking(f(&c));
            });
        }
        let status = self.status.clone();
        let active = self.active.clone();
        glib::spawn_future_local(async move {
            let result = recv.recv().await;
            active.borrow_mut().take();
            match result {
                Ok(Ok(v)) => {
                    status.set_label(t("Завершено.", "Completed."));
                    done(v)
                }
                Ok(Err(e)) => {
                    status.set_label(&format!("{}: {e}", t("Не завершено", "Not completed")))
                }
                Err(_) => status.set_label(t("Отменено.", "Cancelled.")),
            }
        });
    }
}
pub fn show(
    parent: &gtk::Window,
    archive: &Path,
    member: Option<&Path>,
    action: &str,
    depth: usize,
    open_nested: impl Fn(TempDir, PathBuf, String) + 'static,
) {
    let title = match action {
        "preview" => t("Просмотр файла", "File preview"),
        "nested" => t("Вложенный архив", "Nested archive"),
        "edit" => t("Редактирование текста", "Edit text"),
        "find" | "search" => t("Поиск в архиве", "Find in archive"),
        "copy-member" => t("Копирование в архив", "Copy to archive"),
        "checksum" => t("Контрольная сумма", "Checksum"),
        "compare" => t("Сравнение архивов", "Compare archives"),
        "convert" => t("Конвертация архива", "Convert archive"),
        "repair" => t("Восстановление ZIP", "Recover ZIP"),
        "test" => t("Проверка архива", "Test archive"),
        "batch" => t("Пакетное архивирование", "Batch creation"),
        "benchmark" => t("Тест производительности", "Performance benchmark"),
        _ => t("Инструменты архива", "Archive tools"),
    };
    let win = gtk::Window::builder()
        .transient_for(parent)
        .default_width(650)
        .default_height(590)
        .title(title)
        .build();
    if let Some(app) = parent.application() {
        win.set_application(Some(&app))
    }
    win.add_css_class("mosaic-surface");
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    body.set_margin_top(12);
    body.set_margin_bottom(12);
    body.set_margin_start(14);
    body.set_margin_end(14);
    let label = member.unwrap_or(archive).to_string_lossy();
    if !label.is_empty() {
        body.append(&note(&label))
    }
    let inputs = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let top = gtk::ScrolledWindow::builder()
        .max_content_height(280)
        .propagate_natural_height(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&inputs)
        .build();
    body.append(&top);
    let pass = gtk::PasswordEntry::new();
    pass.set_show_peek_icon(true);
    if !matches!(action, "benchmark" | "batch" | "repair" | "edit") {
        let sec = gtk::Expander::new(Some(t(
            "Пароль для чтения (при необходимости)",
            "Password for reading (if needed)",
        )));
        sec.set_child(Some(&pass));
        pass.update_property(&[gtk::accessible::Property::Label(t(
            "Пароль архива",
            "Archive password",
        ))]);
        inputs.append(&sec);
    }
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    body.append(&buttons);
    let out = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let image = gtk::Picture::new();
    image.set_can_shrink(true);
    image.set_visible(false);
    out.append(&image);
    let text = gtk::TextView::builder()
        .editable(false)
        .cursor_visible(true)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .vexpand(true)
        .build();
    text.update_property(&[gtk::accessible::Property::Label(t(
        "Результат операции",
        "Operation result",
    ))]);
    let buffer = text.buffer();
    out.append(&text);
    body.append(
        &gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&out)
            .build(),
    );
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    let status = note("");
    status.set_hexpand(true);
    footer.append(&status);
    let cancel = button(&footer, t("Отменить", "Cancel"));
    let copy = button(&footer, t("Копировать", "Copy"));
    body.append(&footer);
    let active = Rc::new(RefCell::new(None::<Box<dyn Fn()>>));
    let a = active.clone();
    cancel.connect_clicked(move |_| {
        if let Some(c) = a.borrow().as_ref() {
            c()
        }
    });
    let bb = buffer.clone();
    copy.connect_clicked(move |b| {
        b.clipboard()
            .set_text(&bb.text(&bb.start_iter(), &bb.end_iter(), false))
    });
    let kind = match action {
        "benchmark" => crate::scheduler::Kind::Benchmark,
        "checksum" => crate::scheduler::Kind::Checksum,
        "convert" => crate::scheduler::Kind::Convert,
        "repair" => crate::scheduler::Kind::Repair,
        "batch" => crate::scheduler::Kind::Create,
        "find" | "search" => crate::scheduler::Kind::Search,
        "edit" => crate::scheduler::Kind::Update,
        _ => crate::scheduler::Kind::Test,
    };
    let p = Page {
        window: win.clone(),
        box_: inputs,
        buttons,
        text: buffer,
        image,
        status,
        active,
        password: pass,
        kind,
    };
    win.set_child(Some(&body));
    let a = archive.to_path_buf();
    let m = member.map(Path::to_path_buf);
    match action {
        "preview" | "nested" | "edit" => {
            if let Some(m) = m {
                preview::form(&p, a, m, depth, Rc::new(open_nested), action)
            } else {
                p.status
                    .set_label(t("Выберите один файл.", "Select one file."))
            }
        }
        "find" | "search" => forms::search(&p, a),
        "copy-member" => forms::copy_member(&p, a, m),
        "checksum" => forms::sum(&p, a, m),
        "compare" | "convert" | "repair" | "benchmark" | "test" => forms::operation(&p, a, action),
        "batch" => {
            if let Some(d) = DIALOGS.with(|v| v.borrow().upgrade()) {
                d.batch(parent, vec![]);
                return;
            }
            p.status.set_label(t(
                "Менеджер операций недоступен.",
                "Operation manager is unavailable.",
            ))
        }
        _ => p
            .status
            .set_label(t("Неизвестный инструмент.", "Unknown tool.")),
    };
    win.present();
}
