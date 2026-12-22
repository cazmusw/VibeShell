#[path = "admin/document.rs"]
mod document;

use document::{Document, query_info, read_document, save_document};

use crate::locale::tr;
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

const MAX_TEXT_BYTES: usize = 1024 * 1024;
const ATTRIBUTES: &str = "standard::type,standard::size,etag::value,id::file";

pub fn target(file: &gio::File) -> Option<gio::File> {
    if !file.has_uri_scheme("file") || file.path().is_none() {
        return None;
    }
    let uri = file.uri();
    let path = uri.strip_prefix("file://")?;
    path.starts_with('/')
        .then(|| gio::File::for_uri(&format!("admin://{path}")))
}

pub async fn open(file: gio::File, parent: &gtk::Window) -> Result<bool, glib::Error> {
    let info = match query_info(&file).await {
        Err(error) if error.matches(gio::IOErrorEnum::NotMounted) => {
            let operation = gtk::MountOperation::new(Some(parent));
            if let Err(error) = file
                .mount_enclosing_volume_future(gio::MountMountFlags::NONE, Some(&operation))
                .await
                && !error.matches(gio::IOErrorEnum::AlreadyMounted)
            {
                return Err(error);
            }
            query_info(&file).await?
        }
        result => result?,
    };
    if info.file_type() == gio::FileType::Directory {
        return Ok(true);
    }
    let document = read_document(&file, &info).await?;
    editor(file, document, parent);
    Ok(false)
}

fn editor(file: gio::File, document: Document, parent: &gtk::Window) {
    let window = gtk::Window::builder()
        .title(tr("Редактор · Доступ администратора"))
        .transient_for(parent)
        .modal(true)
        .default_width(680)
        .default_height(480)
        .build();
    window.add_css_class("files-dialog");
    let heading = gtk::HeaderBar::new();
    let save = gtk::Button::with_label(tr("Сохранить"));
    save.add_css_class("suggested-action");
    save.set_sensitive(false);
    heading.pack_end(&save);
    window.set_titlebar(Some(&heading));
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let path = gtk::Label::new(Some(&file.parse_name()));
    path.set_xalign(0.0);
    path.set_selectable(true);
    path.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    path.set_margin_start(12);
    path.set_margin_end(12);
    body.append(&path);
    let input = gtk::TextView::builder()
        .monospace(true)
        .top_margin(8)
        .bottom_margin(8)
        .left_margin(12)
        .right_margin(12)
        .build();
    let buffer = input.buffer();
    buffer.set_text(&document.text);
    body.append(
        &gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .child(&input)
            .build(),
    );
    let notice = gtk::Label::new(None);
    notice.set_wrap(true);
    notice.set_margin_bottom(8);
    body.append(&notice);
    window.set_child(Some(&body));

    let version = Rc::new(RefCell::new(Some(document.version)));
    let dirty = Rc::new(Cell::new(false));
    let busy = Rc::new(Cell::new(false));
    let changed_button = save.downgrade();
    let dirty_state = dirty.clone();
    let current = version.clone();
    buffer.connect_changed(move |_| {
        dirty_state.set(true);
        if let Some(button) = changed_button.upgrade() {
            button.set_sensitive(current.borrow().is_some());
        }
    });

    let ready = busy.clone();
    let dirty_state = dirty.clone();
    let parent_window = window.downgrade();
    save.connect_clicked(move |button| {
        let Some(current) = version.borrow_mut().take() else {
            return;
        };
        if ready.replace(true) {
            return;
        }
        button.set_sensitive(false);
        input.set_editable(false);
        notice.set_text(tr("Сохранение…"));
        let text = buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .to_string();
        let (file, button, input, notice, ready, dirty, version) = (
            file.clone(),
            button.clone(),
            input.clone(),
            notice.clone(),
            ready.clone(),
            dirty_state.clone(),
            version.clone(),
        );
        glib::spawn_future_local(async move {
            match save_document(&file, text, &current).await {
                Ok(next) => {
                    dirty.set(false);
                    notice.set_text(if next.is_some() {
                        tr("Сохранено")
                    } else {
                        tr("Сохранено. Откройте файл заново, чтобы продолжить редактирование.")
                    });
                    input.set_editable(next.is_some());
                    *version.borrow_mut() = next;
                }
                Err(error) => {
                    mosaic_platform::diagnostics::event("files", "admin_save_failed", -1);
                    notice.set_text(error.message());
                    *version.borrow_mut() = Some(current);
                    input.set_editable(true);
                    button.set_sensitive(true);
                }
            }
            ready.set(false);
        });
    });

    let confirm_pending = Rc::new(Cell::new(false));
    window.connect_close_request(move |_| {
        if busy.get() {
            return glib::Propagation::Stop;
        }
        if !dirty.get() {
            return glib::Propagation::Proceed;
        }
        if !confirm_pending.replace(true)
            && let Some(window) = parent_window.upgrade()
        {
            let pending = confirm_pending.clone();
            let dirty = dirty.clone();
            glib::spawn_future_local(async move {
                let dialog = gtk::AlertDialog::builder()
                    .message(tr("Закрыть без сохранения?"))
                    .buttons([tr("Продолжить редактирование"), tr("Закрыть")])
                    .cancel_button(0)
                    .default_button(0)
                    .modal(true)
                    .build();
                let choice = dialog.choose_future(Some(&window)).await;
                pending.set(false);
                if choice == Ok(1) {
                    dirty.set(false);
                    window.close();
                }
            });
        }
        glib::Propagation::Stop
    });
    window.present();
}
