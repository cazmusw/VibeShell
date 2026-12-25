#[path = "mutations/batch_transfer.rs"]
mod batch_transfer;

use super::*;

#[derive(Clone, Copy)]
pub(super) enum NamePrompt {
    Create(CreateKind),
    Rename,
}

pub(super) enum Operation {
    Create(glib::GString, CreateKind, Option<templates::Source>),
    Rename(gio::File, glib::GString),
    Trash(Vec<gio::File>),
    DeleteTrashed(Vec<gio::File>),
}

impl Tab {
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
        dialog.add_css_class("files-dialog");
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
            let in_trash = mosaic_files::trash::is_root(&directory);
            let accepted = if in_trash {
                mosaic_files::trash::confirm_delete(&parent, name.as_deref(), files.len()).await
            } else {
                mosaic_files::trash::confirm_move(&parent, name.as_deref(), files.len()).await
            };
            if accepted
                && let Some(tab) = tab.upgrade()
                && tab.directory().equal(&directory)
                && !tab.loading()
                && tab.selected_files() == files
            {
                let operation = if in_trash {
                    Operation::DeleteTrashed(files)
                } else {
                    Operation::Trash(files)
                };
                tab.perform(directory, operation);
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
                Operation::DeleteTrashed(files) => {
                    let total = files.len();
                    let (succeeded, result) = mosaic_files::trash::delete_selected(files).await;
                    trashed = Some((succeeded, total, tr("Удалено")));
                    (
                        result,
                        "delete_trashed_failed",
                        tr("Не удалось удалить из корзины"),
                    )
                }
                Operation::Trash(files) => {
                    let total = files.len();
                    let (succeeded, result) = mosaic_files::trash::move_files(files).await;
                    trashed = Some((succeeded, total, tr("В корзине")));
                    (
                        result,
                        "trash_failed",
                        tr("Не удалось переместить в корзину"),
                    )
                }
            };
            let changed = result.is_ok() || trashed.is_some_and(|(done, _, _)| done > 0);
            let Some(tab) = tab.upgrade() else { return };
            tab.mutating.set(false);
            if changed && tab.directory().equal(&directory) && !tab.loading() {
                tab.navigate_to(Navigation::Reload, false, created.into_iter().collect());
            }
            if let Err(error) = result {
                if let Some((done, total, progress)) = trashed
                    && total > 1
                {
                    tab.file_error(
                        event,
                        &format!("{progress} {done} {} {total}. {message}", tr("из")),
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
