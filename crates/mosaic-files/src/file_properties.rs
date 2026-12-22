mod permissions;

use permissions::{Error, Target};

use crate::diagnostics;
use crate::files_locale::tr;
use gtk::{gdk, gio, glib, pango, prelude::*};
use rustix::{
    fd::{AsRawFd, OwnedFd},
    fs::{AtFlags, CWD, FileType, Mode, OFlags, chmodat, fstat, open, statat},
    io::Errno,
};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

const ACCESS_BITS: [u32; 9] = [
    0o400, 0o200, 0o100, 0o040, 0o020, 0o010, 0o004, 0o002, 0o001,
];

pub fn show(parent: &gtk::Window, file: &gio::File, name: &str, details: &str) {
    let window = gtk::Window::builder()
        .title(tr("Свойства · {name}").replace("{name}", name))
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .default_width(560)
        .build();
    window.add_css_class("files-dialog");
    window.set_application(parent.application().as_ref());
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 12);
    panel.set_margin_top(16);
    panel.set_margin_bottom(16);
    panel.set_margin_start(16);
    panel.set_margin_end(16);
    window.set_child(Some(&panel));

    let overview = gtk::Label::builder()
        .label(details)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .max_width_chars(65)
        .selectable(true)
        .build();
    panel.append(&overview);
    panel.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let title = gtk::Label::new(Some(tr("Права доступа")));
    title.set_xalign(0.0);
    title.add_css_class("heading");
    panel.append(&title);

    let grid = gtk::Grid::builder()
        .column_spacing(20)
        .row_spacing(8)
        .build();
    let columns = [tr("Чтение"), tr("Запись"), tr("Выполнение")];
    let rows = [tr("Владелец"), tr("Группа"), tr("Остальные")];
    for (index, name) in columns.iter().enumerate() {
        let header = gtk::Label::new(Some(name));
        if index == 2 {
            header.set_tooltip_text(Some(tr("Для папки — вход и доступ к её содержимому")));
        }
        grid.attach(&header, index as i32 + 1, 0, 1, 1);
    }
    for (index, name) in rows.iter().enumerate() {
        let label = gtk::Label::new(Some(name));
        label.set_xalign(0.0);
        grid.attach(&label, 0, index as i32 + 1, 1, 1);
    }
    let checks = std::array::from_fn(|index| {
        let row = index / columns.len();
        let column = index % columns.len();
        let check = gtk::CheckButton::new();
        check.set_halign(gtk::Align::Center);
        check.set_sensitive(false);
        let name = format!("{} · {}", rows[row], columns[column]);
        check.update_property(&[gtk::accessible::Property::Label(&name)]);
        grid.attach(&check, column as i32 + 1, row as i32 + 1, 1, 1);
        check
    });
    panel.append(&grid);

    let actual = gtk::Label::builder().xalign(0.0).build();
    actual.add_css_class("dim-label");
    panel.append(&actual);
    let message = gtk::Label::builder().xalign(0.0).wrap(true).build();
    panel.append(&message);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let apply = gtk::Button::with_label(tr("Применить"));
    apply.add_css_class("suggested-action");
    apply.set_tooltip_text(Some(tr("Применить права доступа (Ctrl+S)")));
    apply.set_sensitive(false);
    let close = gtk::Button::with_label(tr("Закрыть"));
    buttons.append(&close);
    buttons.append(&apply);
    panel.append(&buttons);

    let editor = Rc::new(Editor {
        target: RefCell::new(None),
        saving: Cell::new(false),
        checks,
        apply,
        actual,
        message,
    });
    let keep_alive = editor.clone();
    window.connect_close_request(move |_| {
        let _ = &keep_alive;
        glib::Propagation::Proceed
    });
    let weak_window = window.downgrade();
    close.connect_clicked(move |_| {
        if let Some(window) = weak_window.upgrade() {
            window.close();
        }
    });
    for check in &editor.checks {
        let weak = Rc::downgrade(&editor);
        check.connect_toggled(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.update_apply();
            }
        });
    }
    let weak = Rc::downgrade(&editor);
    editor.apply.connect_clicked(move |_| {
        if let Some(editor) = weak.upgrade() {
            editor.save();
        }
    });
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak_window = window.downgrade();
    let weak_apply = editor.apply.downgrade();
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        if key == gdk::Key::Escape
            && let Some(window) = weak_window.upgrade()
        {
            window.close();
        } else if key == gdk::Key::s && modifiers.contains(gdk::ModifierType::CONTROL_MASK) {
            if let Some(button) = weak_apply.upgrade().filter(|button| button.is_sensitive()) {
                button.emit_clicked();
            }
        } else {
            return glib::Propagation::Proceed;
        }
        glib::Propagation::Stop
    });
    window.add_controller(keys);
    gtk::prelude::GtkWindowExt::set_focus(&window, Some(&close));
    window.present();

    let Some(path) = file.path() else {
        editor.message.set_text(tr(
            "Редактирование прав доступно для локальных файлов и папок.",
        ));
        return;
    };
    editor.message.set_text(tr("Чтение прав доступа…"));
    let weak = Rc::downgrade(&editor);
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || Target::open(path)).await;
        let Some(editor) = weak.upgrade() else {
            return;
        };
        match result.unwrap_or(Err(Error::System(Errno::IO))) {
            Ok((target, mode)) => {
                editor.target.replace(Some((Arc::new(target), mode)));
                editor.show_mode(mode);
                editor.set_editable(true);
                editor.message.set_text("");
                editor.checks[0].grab_focus();
            }
            Err(error) => editor.report(error),
        }
    });
}

struct Editor {
    target: RefCell<Option<(Arc<Target>, u32)>>,
    saving: Cell<bool>,
    checks: [gtk::CheckButton; 9],
    apply: gtk::Button,
    actual: gtk::Label,
    message: gtk::Label,
}

impl Editor {
    fn selected(&self) -> u32 {
        self.checks
            .iter()
            .zip(ACCESS_BITS)
            .filter(|(check, _)| check.is_active())
            .map(|(_, bit)| bit)
            .sum()
    }

    fn update_apply(&self) {
        self.apply.set_sensitive(
            !self.saving.get()
                && self
                    .target
                    .borrow()
                    .as_ref()
                    .is_some_and(|(_, mode)| mode & 0o777 != self.selected()),
        );
    }

    fn set_editable(&self, editable: bool) {
        for check in &self.checks {
            check.set_sensitive(editable);
        }
        self.update_apply();
    }

    fn show_mode(&self, mode: u32) {
        if let Some((_, baseline)) = self.target.borrow_mut().as_mut() {
            *baseline = mode;
        }
        for (check, bit) in self.checks.iter().zip(ACCESS_BITS) {
            check.set_active(mode & bit != 0);
        }
        self.actual
            .set_text(&tr("Фактические права: {mode}").replace("{mode}", &format!("{mode:04o}")));
        self.update_apply();
    }

    fn save(self: &Rc<Self>) {
        if self.saving.get() {
            return;
        }
        let Some((target, baseline)) = self.target.borrow().clone() else {
            return;
        };
        let selected = self.selected();
        if baseline & 0o777 == selected {
            return;
        }
        self.saving.set(true);
        self.set_editable(false);
        self.message.set_text(tr("Сохранение прав доступа…"));

        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                let result = target.apply(baseline, selected);
                let actual = if result.is_err() {
                    target.mode().ok()
                } else {
                    None
                };
                (result, actual)
            })
            .await;
            let Some(editor) = weak.upgrade() else {
                return;
            };
            editor.saving.set(false);
            match result.unwrap_or((Err(Error::System(Errno::IO)), None)) {
                (Ok(mode), _) => {
                    editor.show_mode(mode);
                    editor.message.remove_css_class("error");
                    editor.message.set_text(tr("Права доступа сохранены."));
                }
                (Err(error), actual) => {
                    if error == Error::Changed {
                        editor.target.take();
                        editor.actual.set_text("");
                    } else if let Some(mode) = actual {
                        editor.show_mode(mode);
                    }
                    editor.report(error);
                }
            }
            let editable = editor.target.borrow().is_some();
            editor.set_editable(editable);
        });
    }

    fn report(&self, error: Error) {
        let (event, text) = match error {
            Error::Link => (
                None,
                tr("Это символическая ссылка. Чтобы изменить права, откройте свойства её цели."),
            ),
            Error::Unsupported => (
                None,
                tr("Редактирование прав доступно для обычных файлов и папок."),
            ),
            Error::Changed => (
                Some(("permissions_target_changed", 0)),
                tr("Объект перемещён или заменён. Откройте его свойства заново."),
            ),
            Error::System(error) => {
                let text = match error {
                    Errno::ACCESS | Errno::PERM => {
                        tr("Доступ запрещён. У вас недостаточно прав для этой операции.")
                    }
                    Errno::ROFS => tr("Файловая система доступна только для чтения."),
                    Errno::NOENT => tr("Файл или папка больше не существует."),
                    _ => tr("Не удалось прочитать или изменить права доступа."),
                };
                (Some(("permissions_failed", error.raw_os_error())), text)
            }
        };
        if let Some((event, code)) = event {
            diagnostics::event("files", event, code);
            self.message.add_css_class("error");
        }
        self.message.set_text(text);
    }
}
