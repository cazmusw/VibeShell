//! Native tools for explicit member previews and bounded archive diagnostics.
mod edit_document;
mod forms;
mod paging;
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
    if crate::dialogs::language_is_english() {
        en
    } else {
        ru
    }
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
    let caption = note(label);
    p.append(&caption);
    w.as_ref().update_property(&[
        gtk::accessible::Property::Label(label),
        gtk::accessible::Property::Description(label),
    ]);
    w.as_ref()
        .update_relation(&[gtk::accessible::Relation::LabelledBy(&[caption
            .upcast_ref::<gtk::Accessible>(
        )])]);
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
    cancel_button: gtk::Button,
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
        self.cancel_button.set_sensitive(true);
        let cancel_button = self.cancel_button.clone();
        let status = self.status.clone();
        let active = self.active.clone();
        let window = self.window.downgrade();
        glib::spawn_future_local(async move {
            let result = recv.recv().await;
            active.borrow_mut().take();
            if !window.upgrade().is_some_and(|w| w.is_visible()) {
                return;
            }
            cancel_button.set_sensitive(false);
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
pub fn benchmark(parent: &gtk::Window) {
    show(parent, Path::new(""), None, "benchmark", 0, |_, _, _| {});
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
        "comment" => t("Комментарий к архиву", "Archive comment"),
        "info" => t("Информация об архиве", "Archive information"),
        "edit-document" => t("Редактирование файла", "Edit archived document"),
        "paged" => t("Постраничный индекс", "Paged header index"),
        "preview" => t("Просмотр файла", "File preview"),
        "nested" => t("Вложенный архив", "Nested archive"),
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
        .modal(matches!(action, "info" | "comment"))
        .default_width(650)
        .default_height(590)
        .title(title)
        .build();
    if let Some(app) = parent.application() {
        win.set_application(Some(&app))
    }
    win.add_css_class("archive-dialog");
    crate::dialogs::escape_closes(&win);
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
    if !matches!(action, "benchmark" | "batch" | "repair") {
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
    let (wrap, mono) = DIALOGS
        .with(|v| v.borrow().upgrade())
        .map_or((true, true), |d| d.viewer_options());
    let text = gtk::TextView::builder()
        .editable(false)
        .cursor_visible(true)
        .monospace(mono)
        .wrap_mode(if wrap {
            gtk::WrapMode::WordChar
        } else {
            gtk::WrapMode::None
        })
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
    cancel.set_sensitive(false);
    let copy = button(&footer, t("Копировать", "Copy"));
    let close = button(&footer, t("Закрыть", "Close"));
    let window = win.downgrade();
    close.connect_clicked(move |_| {
        if let Some(window) = window.upgrade() {
            window.close();
        }
    });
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
        "comment" => crate::scheduler::Kind::Update,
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
        cancel_button: cancel,
        password: pass,
        kind,
    };
    win.set_child(Some(&body));
    let cancel_on_close = p.active.clone();
    let secret_on_close = p.password.clone();
    win.connect_close_request(move |window| {
        if let Some(cancel) = cancel_on_close.borrow().as_ref() {
            cancel();
        }
        secret_on_close.set_text("");
        // Drop focused descendants and widget callbacks while the Wayland
        // toplevel is still valid, as the ordinary operation forms do. This
        // breaks the Page -> Window -> widget -> Page reference cycle before
        // the accessibility service is notified about the closed window.
        gtk::prelude::GtkWindowExt::set_focus(window, None::<&gtk::Widget>);
        window.set_child(None::<&gtk::Widget>);
        glib::Propagation::Proceed
    });
    let a = archive.to_path_buf();
    let m = member.map(Path::to_path_buf);
    match action {
        "preview" | "nested" => {
            if let Some(m) = m {
                preview::form(&p, a, m, depth, Rc::new(open_nested), action)
            } else {
                p.status
                    .set_label(t("Выберите один файл.", "Select one file."))
            }
        }
        "paged" => paging::form(&p, a),
        "edit-document" => {
            if let Some(m) = m {
                edit_document::form(&p, a, m);
            }
        }
        "comment" => {
            let read = button(&p.buttons, t("Прочитать", "Read"));
            let save = button(&p.buttons, t("Сохранить комментарий", "Save comment"));
            save.set_sensitive(false);
            let original = Rc::new(RefCell::new(None::<(Option<String>, backend::Stamp)>));
            let q = p.clone();
            let source = a.clone();
            let original_read = original.clone();
            let editor = text.clone();
            let enabled = save.clone();
            read.connect_clicked(move |_| {
                if q.active.borrow().is_some() {
                    return;
                }
                enabled.set_sensitive(false);
                editor.set_editable(false);
                original_read.borrow_mut().take();
                let path = source.clone();
                let credential = secret(&q.password);
                let out = q.text.clone();
                let state = original_read.clone();
                let edit = editor.clone();
                let can_save = enabled.clone();
                let status = q.status.clone();
                q.run(
                    move |c| {
                        let stamp = backend::stamp(&path)?;
                        let cat = backend::inspect(&path, pw(&credential), c)?;
                        if stamp != backend::stamp(&path)? {
                            return Err(io::Error::other(t(
                                "Архив изменился. Прочитайте комментарий ещё раз.",
                                "Archive changed. Read the comment again.",
                            )));
                        }
                        Ok((cat, stamp))
                    },
                    move |(cat, stamp)| {
                        let allowed = backend::opened_availability(
                            &cat.format,
                            cat.capabilities.update,
                            backend::FormatOperation::Comment,
                        ) == backend::Availability::Available
                            && !cat.comment_lossy;
                        report(&out, cat.comment.as_deref().unwrap_or(""));
                        *state.borrow_mut() = Some((cat.comment, stamp));
                        edit.set_editable(allowed);
                        can_save.set_sensitive(allowed);
                        status.set_text(if cat.comment_lossy {
                            t(
                                "Комментарий не UTF-8. Только чтение, байты не заменяются.",
                                "Comment is not UTF-8. Read only; raw bytes are preserved.",
                            )
                        } else if allowed {
                            t(
                                "Изменения вступят в силу после сохранения.",
                                "Changes apply only after Save.",
                            )
                        } else {
                            t(
                                "Формат не поддерживает изменение комментария.",
                                "This format cannot modify the archive comment.",
                            )
                        });
                    },
                );
            });
            let q = p.clone();
            let source = a;
            let editable = text.clone();
            save.connect_clicked(move |button| {
                if q.active.borrow().is_some() {
                    return;
                }
                let Some((old, reviewed)) = original.borrow().clone() else {
                    return;
                };
                let new = q
                    .text
                    .text(&q.text.start_iter(), &q.text.end_iter(), true)
                    .to_string();
                if new.len() > 65535 {
                    q.status.set_text(t(
                        "Комментарий превышает 65535 байт.",
                        "Comment exceeds 65535 bytes.",
                    ));
                    return;
                }
                let path = source.clone();
                let credential = secret(&q.password);
                let state = original.clone();
                let editor = editable.clone();
                let save = button.clone();
                let status = q.status.clone();
                q.run(
                    move |c| {
                        let cat = backend::inspect(&path, pw(&credential), c)?;
                        if backend::stamp(&path)? != reviewed
                            || cat.comment != old
                            || cat.comment_lossy
                            || backend::opened_availability(
                                &cat.format,
                                cat.capabilities.update,
                                backend::FormatOperation::Comment,
                            ) != backend::Availability::Available
                        {
                            return Err(io::Error::other(t(
                                "Архив или права изменились. Прочитайте комментарий ещё раз.",
                                "Archive or permissions changed. Read the comment again.",
                            )));
                        }
                        backend::update_for_snapshot(
                            &path,
                            &backend::Change::SetComment {
                                comment: new.clone(),
                            },
                            pw(&credential),
                            c,
                            &mut |_| {},
                            reviewed,
                        )
                    },
                    move |()| {
                        state.borrow_mut().take();
                        editor.set_editable(false);
                        save.set_sensitive(false);
                        status.set_text(t(
                            "Комментарий сохранён. Для следующей правки нажмите «Прочитать».",
                            "Comment saved. Choose Read before editing again.",
                        ));
                    },
                );
            });
            read.emit_clicked();
        }
        "info" => {
            let read = button(&p.buttons, t("Прочитать", "Read"));
            let q = p.clone();
            read.connect_clicked(move |_| {
                let path = a.clone();
                let password = secret(&q.password);
                let out = q.text.clone();
                q.run(move |c| backend::inspect(&path, pw(&password), c), move |cat| {
                    let count = cat.entries.iter().filter(|e| e.kind == "file").count();
                    let dirs = cat.entries.iter().filter(|e| e.kind == "directory" || e.kind == "dir").count();
                    let size = cat.total_size.map_or_else(|| "—".into(), |n| format!("{n} B"));
                    let ratio = cat.total_size.filter(|n| *n > 0).map_or_else(|| "—".into(), |n| format!("{:.1}%", cat.archive_size as f64 / n as f64 * 100.));
                    let methods = cat.entries.iter().filter_map(|e| e.method.as_deref()).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(", ");
                    let encrypted = if cat.entries.iter().any(|e| e.encrypted == Some(true)) { t("Да", "Yes") } else if cat.entries.iter().all(|e| e.encrypted == Some(false)) && !cat.entries.is_empty() { t("Нет", "No") } else { "—" };
                    report(&out, &format!("{}: {}\n{}: {count}\n{}: {dirs}\n{}: {size}\n{}: {} B\n{}: {ratio}\n{}: {}\n{}: {encrypted}", t("Формат", "Format"), cat.format, t("Файлы", "Files"), t("Папки", "Folders"), t("Размер данных", "Data size"), t("Размер архива", "Archive size"), cat.archive_size, t("Коэффициент сжатия", "Compression ratio"), t("Методы", "Methods"), if methods.is_empty() { "—" } else { &methods }, t("Шифрование", "Encrypted")));
                });
            });
            read.emit_clicked();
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
