use super::*;

async fn conflict_choice(tab: &Weak<Tab>, source: &Path, group: bool) -> Option<i32> {
    let window = tab.upgrade()?.parent_window()?;
    let name = source.file_name().map(glib::filename_display_name);
    let detail = name.map_or_else(
        || tr("Можно вставить объект под новым именем.").to_owned(),
        |name| format!("«{name}» {}", tr("можно вставить под новым именем.")),
    );
    let buttons: &[&str] = if group {
        &[tr("Отмена"), tr("Сохранить оба"), tr("Пропустить")]
    } else {
        &[tr("Отмена"), tr("Сохранить оба")]
    };
    gtk::AlertDialog::builder()
        .message(tr("Объект с таким именем уже существует"))
        .detail(detail)
        .buttons(buttons)
        .cancel_button(0)
        .default_button(0)
        .modal(true)
        .build()
        .choose_future(Some(&window))
        .await
        .ok()
}

fn finish_paste(clipboard: &Clipboard, tab: &Weak<Tab>) {
    clipboard.busy.set(false);
    if let Some(tab) = tab.upgrade() {
        tab.mutating.set(false);
        tab.update_status();
    }
    clipboard.sync();
}

async fn transfer_job(
    source: PathBuf,
    directory: PathBuf,
    kind: Kind,
    keep_both: bool,
) -> Result<PathBuf, TransferError> {
    gio::spawn_blocking(move || transfer::transfer(&source, &directory, kind, keep_both))
        .await
        .unwrap_or_else(|_| {
            Err(std::io::Error::other(tr("Фоновая операция завершилась ошибкой")).into())
        })
}

#[derive(Clone, Copy)]
pub(super) enum NamePrompt {
    Create(CreateKind),
    Rename,
}

pub(super) enum Operation {
    Create(glib::GString, CreateKind, Option<templates::Source>),
    Rename(gio::File, glib::GString),
    Trash(Vec<gio::File>),
}

impl Tab {
    pub(super) fn transfer_batch(self: &Rc<Self>, dropped: Option<Batch>) {
        let Some(directory) = self.directory().path() else {
            return;
        };
        let system_clipboard = self.page.clipboard();
        let parent = self.parent_window();
        if self.clipboard.busy.replace(true) {
            return;
        }
        self.mutating.set(true);
        self.notice.set_visible(false);
        self.clipboard.sync();
        self.update_status();
        let tab = Rc::downgrade(self);
        let clipboard = self.clipboard.clone();
        let browser = self.browser.clone();
        let hold = self
            .parent_window()
            .and_then(|window| window.application())
            .map(|app| app.hold());
        glib::spawn_future_local(async move {
            let _hold = hold;
            let offer = dropped
                .is_none()
                .then(|| file_clipboard::Offer::watch(&system_clipboard, parent.as_ref()));
            let incoming = match dropped {
                Some(batch) => Ok(batch),
                None => file_clipboard::read(&system_clipboard).await,
            };
            let batch = match incoming {
                Ok(batch) => batch,
                Err(error) => {
                    finish_paste(&clipboard, &tab);
                    if let Some(tab) = tab.upgrade() {
                        tab.file_error("paste_failed", tr("Не удалось вставить объекты"), &error);
                    }
                    return;
                }
            };
            let total = batch.sources.len();
            let kind = batch.kind;
            let mut completed = HashSet::new();
            let mut errors = 0;
            let mut first_error = None;
            for source in &batch.sources {
                let mut result = transfer_job(source.clone(), directory.clone(), kind, false).await;
                if matches!(result, Err(TransferError::Conflict)) {
                    match conflict_choice(&tab, source, total > 1).await {
                        Some(1) => {
                            result =
                                transfer_job(source.clone(), directory.clone(), kind, true).await;
                        }
                        Some(2) => continue,
                        _ => break,
                    }
                }
                match result {
                    Ok(_) => {
                        completed.insert(source.clone());
                    }
                    Err(error) => {
                        errors += 1;
                        first_error.get_or_insert(error);
                    }
                }
            }
            let affected: HashSet<_> = completed.iter().filter_map(|path| path.parent()).collect();
            let inserted = completed.len();
            if let Some(offer) = offer
                && let Err(error) = offer.finish(batch, &completed)
                && let Some(tab) = tab.upgrade()
            {
                tab.file_error(
                    "clipboard_update_failed",
                    tr("Не удалось обновить буфер обмена"),
                    &error,
                );
            }
            finish_paste(&clipboard, &tab);
            if inserted > 0 {
                let browser = browser.upgrade();
                if let Some(browser) = &browser {
                    browser.folder_sizes.invalidate(
                        std::iter::once(directory.clone()).chain(
                            affected
                                .iter()
                                .filter(|_| kind == Kind::Move)
                                .map(|path| path.to_path_buf()),
                        ),
                    );
                }
                for open in clipboard.tabs() {
                    let current = open.directory().path();
                    if !open.loading()
                        && current.as_deref().is_some_and(|current| {
                            current == directory
                                || (kind == Kind::Move && affected.contains(current))
                        })
                    {
                        open.navigate(Navigation::Reload);
                    }
                }
                if let Some(browser) = browser {
                    browser.refresh_folder_sizes();
                }
            }
            if let Some(error) = first_error {
                let code = match &error {
                    TransferError::Conflict => -(gio::IOErrorEnum::Exists.into_glib()),
                    TransferError::Io(error) => -error.raw_os_error().unwrap_or(1),
                    TransferError::Gio(error) => error
                        .kind::<gio::IOErrorEnum>()
                        .map_or(-1, IntoGlib::into_glib),
                };
                mosaic_shell_tools::diagnostics::event("files", "paste_failed", code);
                if let Some(tab) = tab.upgrade() {
                    tab.show_error(
                        &format!(
                            "{}: {inserted}. {}: {errors}.",
                            tr("Вставлено"),
                            tr("Ошибок")
                        ),
                        &error,
                    );
                }
            } else if total > 1
                && inserted < total
                && let Some(tab) = tab.upgrade()
            {
                tab.notice.set_text(&format!(
                    "{}: {inserted} {} {total}.",
                    tr("Вставлено"),
                    tr("из")
                ));
                tab.notice.set_visible(true);
            }
        });
    }

    pub(super) fn prompt_name(self: &Rc<Self>, action: NamePrompt, directory: gio::File) {
        let Some(parent) = self.parent_window() else {
            return;
        };
        let target = if matches!(action, NamePrompt::Rename) {
            let Some(selected) = self.selected_row() else {
                return;
            };
            let entry = selected.borrow::<FileEntry>();
            Some((entry.file.clone(), entry.name.clone(), entry.is_directory))
        } else {
            None
        };
        let label = match action {
            NamePrompt::Rename => tr("Переименовать"),
            NamePrompt::Create(CreateKind::File) => tr("Новый файл"),
            NamePrompt::Create(CreateKind::Folder) => tr("Новая папка"),
        };
        let dialog = gtk::Window::builder()
            .title(label)
            .transient_for(&parent)
            .destroy_with_parent(true)
            .modal(true)
            .default_width(360)
            .resizable(false)
            .build();
        dialog.set_application(parent.application().as_ref());
        let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
        content.set_margin_top(16);
        content.set_margin_bottom(16);
        content.set_margin_start(16);
        content.set_margin_end(16);
        let caption = gtk::Label::new(Some(tr("Имя")));
        caption.set_xalign(0.0);
        let entry = gtk::Entry::builder().activates_default(true).build();
        if let Some((_, original, _)) = &target {
            entry.set_text(original);
        }
        let picker = if matches!(action, NamePrompt::Create(CreateKind::File))
            && directory.path().is_some()
        {
            Some(templates::Picker::add(&content, &entry))
        } else {
            None
        };
        caption.set_mnemonic_widget(Some(&entry));
        content.append(&caption);
        content.append(&entry);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        buttons.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label(tr("Отмена"));
        let save = gtk::Button::with_label(if matches!(action, NamePrompt::Rename) {
            tr("Сохранить")
        } else {
            tr("Создать")
        });
        save.add_css_class("suggested-action");
        save.set_sensitive(valid_name(&entry.text()));
        buttons.append(&cancel);
        buttons.append(&save);
        content.append(&buttons);
        let keyboard = gtk::EventControllerKey::new();
        let weak_dialog = dialog.downgrade();
        keyboard.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape
                && let Some(dialog) = weak_dialog.upgrade()
            {
                dialog.close();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        dialog.add_controller(keyboard);
        dialog.set_child(Some(&content));
        dialog.set_default_widget(Some(&save));
        GtkWindowExt::set_focus(&dialog, Some(&entry));
        let selection_end = target.as_ref().map_or(-1, |(_, name, is_directory)| {
            rename_selection_end(name, *is_directory)
        });
        entry.select_region(0, selection_end);

        let weak_save = save.downgrade();
        entry.connect_changed(move |entry| {
            if let Some(save) = weak_save.upgrade() {
                save.set_sensitive(valid_name(&entry.text()));
            }
        });
        let weak_dialog = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(dialog) = weak_dialog.upgrade() {
                dialog.close();
            }
        });
        let weak_dialog = dialog.downgrade();
        let weak_entry = entry.downgrade();
        let tab = Rc::downgrade(self);
        save.connect_clicked(move |_| {
            let (Some(tab), Some(entry), Some(dialog)) =
                (tab.upgrade(), weak_entry.upgrade(), weak_dialog.upgrade())
            else {
                return;
            };
            let name = entry.text();
            if !valid_name(&name) {
                return;
            }
            dialog.close();
            let action = match (action, &target) {
                (NamePrompt::Create(kind), _) => Operation::Create(
                    name,
                    kind,
                    picker.as_ref().and_then(templates::Picker::selected),
                ),
                (NamePrompt::Rename, Some((file, original, _))) if *original != name => {
                    Operation::Rename(file.clone(), name)
                }
                _ => return,
            };
            tab.perform(directory.clone(), action);
        });
        dialog.present();
    }

    pub(super) fn confirm_trash(self: &Rc<Self>) {
        let files = self.selected_files();
        let Some(parent) = self.parent_window().filter(|_| !files.is_empty()) else {
            return;
        };
        let directory = self.directory();
        let name = self.selected().map(|(_, name)| name);
        let tab = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if mosaic_shell_tools::trash::confirm_move(&parent, name.as_deref(), files.len()).await
                && let Some(tab) = tab.upgrade()
            {
                tab.perform(directory, Operation::Trash(files));
            }
        });
    }

    fn perform(self: &Rc<Self>, directory: gio::File, operation: Operation) {
        if self.mutating.replace(true) {
            return;
        }
        self.notice.set_visible(false);
        self.update_controls();
        self.update_status();
        let tab = Rc::downgrade(self);
        let browser = self.browser.clone();
        let hold = self
            .parent_window()
            .and_then(|window| window.application())
            .map(|app| app.hold());
        glib::spawn_future_local(async move {
            let _hold = hold;
            let mut trashed = None;
            let mut created = None;
            let (result, event, message) = match operation {
                Operation::Create(name, kind, template) => {
                    let from_template = template.is_some();
                    let result = match template {
                        Some(path) => templates::create(&directory, &name, path).await,
                        None => create_entry(&directory, &name, kind).await,
                    }
                    .map(|file| created = Some(file));
                    match kind {
                        CreateKind::File if from_template => (
                            result,
                            "create_from_template_failed",
                            tr("Не удалось создать файл из шаблона"),
                        ),
                        CreateKind::File => {
                            (result, "create_file_failed", tr("Не удалось создать файл"))
                        }
                        CreateKind::Folder => (
                            result,
                            "create_folder_failed",
                            tr("Не удалось создать папку"),
                        ),
                    }
                }
                Operation::Rename(file, name) => (
                    file.set_display_name_future(&name, glib::Priority::DEFAULT)
                        .await
                        .map(|_| ()),
                    "rename_failed",
                    tr("Не удалось переименовать объект"),
                ),
                Operation::Trash(files) => {
                    let total = files.len();
                    let (succeeded, result) = mosaic_shell_tools::trash::move_files(files).await;
                    trashed = Some((succeeded, total));
                    (
                        result,
                        "trash_failed",
                        tr("Не удалось переместить в корзину"),
                    )
                }
            };
            let changed = result.is_ok() || trashed.is_some_and(|(done, _)| done > 0);
            let browser = browser.upgrade().filter(|_| changed);
            if let Some(browser) = &browser {
                browser.folder_sizes.invalidate(directory.path());
            }
            let Some(tab) = tab.upgrade() else {
                if let Some(browser) = browser {
                    browser.refresh_folder_sizes();
                }
                return;
            };
            tab.mutating.set(false);
            if changed && tab.directory().equal(&directory) && !tab.loading() {
                tab.navigate_to(Navigation::Reload, false, created.into_iter().collect());
            }
            if let Some(browser) = browser {
                browser.refresh_folder_sizes();
            }
            if let Err(error) = result {
                if let Some((done, total)) = trashed
                    && total > 1
                {
                    tab.file_error(
                        event,
                        &format!("{} {done} {} {total}. {message}", tr("В корзине"), tr("из")),
                        &error,
                    );
                } else {
                    tab.file_error(event, message, &error);
                }
            }
            tab.update_controls();
            tab.update_status();
        });
    }
}
