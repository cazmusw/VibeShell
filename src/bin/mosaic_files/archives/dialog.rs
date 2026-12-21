use super::*;

pub(super) fn dialog(parent: &gtk::Window, title: &str, width: i32) -> gtk::Window {
    let window = gtk::Window::builder()
        .title(title)
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .default_width(width)
        .build();
    window.add_css_class("mosaic-files");
    window.add_css_class("archive-window");
    let header = gtk::HeaderBar::new();
    header.add_css_class("archive-header");
    let icon = gtk::Image::from_icon_name("package-x-generic-symbolic");
    header.pack_start(&icon);
    let name = gtk::Label::builder()
        .label(title)
        .ellipsize(pango::EllipsizeMode::Middle)
        .build();
    name.add_css_class("heading");
    name.set_tooltip_text(Some(title));
    header.set_title_widget(Some(&name));
    window.set_titlebar(Some(&header));
    window.set_application(parent.application().as_ref());
    let keys = gtk::EventControllerKey::new();
    let weak = window.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape
            && let Some(window) = weak.upgrade()
        {
            window.close();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    window.add_controller(keys);
    window
}

pub(super) fn content() -> gtk::Box {
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 12);
    panel.set_margin_top(14);
    panel.set_margin_bottom(14);
    panel.set_margin_start(14);
    panel.set_margin_end(14);
    panel
}

pub(super) fn error_dialog(parent: &gtk::Window, error: Error) {
    let (event, message) = match error {
        Error::Cancelled => return,
        Error::Conflict => (
            "archive_conflict",
            tr("Такое имя уже существует. Выберите другое место или имя."),
        ),
        Error::Changed => (
            "archive_changed",
            tr("Файл изменился во время операции. Откройте архив заново."),
        ),
        Error::Io => (
            "archive_io_failed",
            tr("Не удалось прочитать или записать файл. Проверьте права и свободное место."),
        ),
        Error::Invalid => (
            "archive_invalid",
            tr("Архив повреждён или не является ZIP."),
        ),
        Error::NoSpace => (
            "archive_no_space",
            tr("Недостаточно свободного места для операции с архивом."),
        ),
        Error::UnsafePath => (
            "archive_unsafe_path",
            tr("Путь, ссылка или специальный файл не подходит для этой операции."),
        ),
        Error::Unsupported => (
            "archive_unsupported",
            tr("Формат записи, имя файла или шифрование не поддерживается."),
        ),
    };
    diagnostics::event("files", event, 0);
    gtk::AlertDialog::builder()
        .message(tr("Не удалось выполнить операцию с архивом"))
        .detail(message)
        .buttons([tr("Закрыть")])
        .cancel_button(0)
        .modal(true)
        .build()
        .show(Some(parent));
}

pub(super) fn job<T: Send + 'static>(
    parent: &gtk::Window,
    title: &str,
    work: impl FnOnce(&AtomicBool) -> Result<T, Error> + Send + 'static,
    ready: impl FnOnce(&gtk::Window, Result<T, Error>) + 'static,
) {
    let window = dialog(parent, title, 350);
    window.set_resizable(false);
    let panel = content();
    let spinner = gtk::Spinner::builder()
        .spinning(true)
        .width_request(26)
        .height_request(26)
        .build();
    panel.append(&spinner);
    let button = gtk::Button::with_label(tr("Отмена"));
    panel.append(&button);
    window.set_child(Some(&panel));
    let weak = window.downgrade();
    button.connect_clicked(move |_| {
        if let Some(window) = weak.upgrade() {
            window.close();
        }
    });
    let cancel = Arc::new(AtomicBool::new(false));
    let on_close = cancel.clone();
    window.connect_close_request(move |_| {
        on_close.store(true, Ordering::Relaxed);
        glib::Propagation::Proceed
    });
    let on_destroy = cancel.clone();
    window.connect_destroy(move |_| on_destroy.store(true, Ordering::Relaxed));
    // Avoid flashing a modal window for small archives.
    let waiting = window.clone();
    let owner = parent.downgrade();
    let pending = cancel.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(180), move || {
        if !pending.load(Ordering::Relaxed) && owner.upgrade().is_some() {
            waiting.present();
        }
    });

    let window = window.downgrade();
    let parent = parent.downgrade();
    glib::spawn_future_local(async move {
        let token = cancel.clone();
        let result = gio::spawn_blocking(move || work(&token)).await;
        let cancelled = cancel.swap(true, Ordering::Relaxed);
        if let Some(window) = window.upgrade() {
            window.destroy();
        }
        if !cancelled && let Some(parent) = parent.upgrade() {
            ready(&parent, result.unwrap_or(Err(Error::Io)));
        }
    });
}

pub(super) fn prompt(
    parent: &gtk::Window,
    title: &str,
    label: &str,
    initial: &Path,
    folder: bool,
    accept: impl Fn(&gtk::Window, PathBuf) + 'static,
) {
    let window = dialog(parent, title, 550);
    window.set_resizable(false);
    let panel = content();
    let caption = gtk::Label::new(Some(label));
    caption.set_xalign(0.0);
    panel.append(&caption);

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let entry = gtk::Entry::builder()
        .hexpand(true)
        .activates_default(true)
        .build();
    let initial_display = initial.to_string_lossy().into_owned();
    entry.set_text(&initial_display);
    caption.set_mnemonic_widget(Some(&entry));
    row.append(&entry);
    let browse = gtk::Button::with_label(tr("Выбрать…"));
    row.append(&browse);
    panel.append(&row);
    let hint = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .label(if folder {
            tr("Файлы будут извлечены в отдельную папку с именем архива.")
        } else {
            tr("Расширение .zip добавится автоматически.")
        })
        .build();
    hint.add_css_class("dim-label");
    panel.append(&hint);
    entry.add_css_class("archive-path");

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label(tr("Отмена"));
    let proceed = gtk::Button::with_label(if folder {
        tr("Распаковать")
    } else {
        tr("Создать ZIP")
    });
    proceed.add_css_class("suggested-action");
    actions.append(&cancel);
    actions.append(&proceed);
    panel.append(&actions);
    window.set_child(Some(&panel));
    window.set_default_widget(Some(&proceed));
    gtk::prelude::GtkWindowExt::set_focus(&window, Some(&entry));

    let weak = window.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(window) = weak.upgrade() {
            window.close();
        }
    });
    let weak = window.downgrade();
    let field = entry.downgrade();
    browse.connect_clicked(move |_| {
        let (Some(window), Some(field)) = (weak.upgrade(), field.upgrade()) else {
            return;
        };
        let picker = gtk::FileDialog::builder().modal(true).build();
        let current = PathBuf::from(field.text().as_str());
        let directory = if folder {
            Some(current.as_path())
        } else {
            current.parent()
        };
        if let Some(directory) = directory.filter(|path| path.is_absolute()) {
            picker.set_initial_folder(Some(&gio::File::for_path(directory)));
        }
        if !folder {
            picker.set_initial_name(current.file_name().and_then(|name| name.to_str()));
        }
        let field = field.downgrade();
        glib::spawn_future_local(async move {
            let selected = if folder {
                picker.select_folder_future(Some(&window)).await
            } else {
                picker.save_future(Some(&window)).await
            };
            if let Ok(file) = selected
                && let Some(path) = file.path()
                && let Some(field) = field.upgrade()
            {
                field.set_text(&path.to_string_lossy());
            }
        });
    });
    let weak = window.downgrade();
    let parent = parent.downgrade();
    let suggested = initial.to_owned();
    let name_field = entry.clone();
    proceed.connect_clicked(move |_| {
        let (Some(window), Some(parent)) = (weak.upgrade(), parent.upgrade()) else {
            return;
        };
        let text = entry.text();
        let path = if text == initial_display {
            suggested.clone()
        } else {
            PathBuf::from(text.as_str())
        };
        if !path.is_absolute() {
            error_dialog(&window, Error::UnsafePath);
            return;
        }
        window.close();
        accept(&parent, path);
    });
    window.present();
    if !folder {
        // GTK selection offsets count characters, not UTF-8 bytes.
        let text = name_field.text();
        let start = text
            .rsplit_once('/')
            .map_or(0, |(dir, _)| dir.chars().count() + 1);
        let end = text.chars().count().saturating_sub(".zip".len());
        name_field.select_region(start as i32, end as i32);
    }
}
