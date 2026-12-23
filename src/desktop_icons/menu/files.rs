use super::*;

impl DesktopMenu {
    pub(in crate::desktop_icons) fn rename_selection(self: &Rc<Self>) {
        let mut selected = self.selected();
        if let Some(target) = selected.next()
            && selected.next().is_none()
        {
            self.prompt(NameAction::Rename(target));
        }
    }

    pub(in crate::desktop_icons) fn trash_selection(self: &Rc<Self>) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let selected: Vec<_> = self.selected().collect();
        if selected.is_empty() || self.busy.replace(true) {
            return;
        }
        let menu = self.clone();
        glib::spawn_future_local(async move {
            let name = (selected.len() == 1).then(|| selected[0].name.as_str());
            if trash::confirm_move(&window, name, selected.len()).await {
                let (_, result) =
                    trash::move_files(selected.into_iter().map(|target| target.file).collect())
                        .await;
                menu.entries.schedule();
                if let Err(error) = result {
                    diagnostics::event("shell", "desktop_trash_failed", 1);
                    show_error(&window, "Не удалось переместить в корзину", &error);
                }
            }
            menu.busy.set(false);
        });
    }

    pub(super) fn prompt(self: &Rc<Self>, action: NameAction) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.busy.replace(true) {
            return;
        }
        let dialog = gtk::Window::builder()
            .title(tr(action.title()))
            .application(window.application().as_ref().expect("shell application"))
            .transient_for(&window)
            .destroy_with_parent(true)
            .default_width(420)
            .resizable(false)
            .modal(true)
            .build();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
        content.set_margin_top(16);
        content.set_margin_bottom(16);
        content.set_margin_start(16);
        content.set_margin_end(16);
        let label = gtk::Label::new(Some(tr("Имя")));
        label.set_xalign(0.0);
        let name = gtk::Entry::builder().activates_default(true).build();
        label.set_mnemonic_widget(Some(&name));
        content.append(&label);
        content.append(&name);
        let picker = matches!(action, NameAction::Create(CreateKind::File))
            .then(|| file_templates::Picker::add(&content, &name));
        let error = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .visible(false)
            .build();
        error.add_css_class("error");
        content.append(&error);

        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        buttons.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label(tr("Отмена"));
        let save = gtk::Button::with_label(tr(if matches!(action, NameAction::Rename(_)) {
            "Сохранить"
        } else {
            "Создать"
        }));
        save.add_css_class("suggested-action");
        buttons.append(&cancel);
        buttons.append(&save);
        content.append(&buttons);
        dialog.set_child(Some(&content));
        dialog.set_default_widget(Some(&save));
        gtk::prelude::GtkWindowExt::set_focus(&dialog, Some(&name));
        if let NameAction::Rename(target) = &action {
            name.set_text(&target.name);
            name.select_region(0, rename_selection_end(&target.name, target.directory));
        }
        save.set_sensitive(valid_name(&name.text()));
        let weak_save = save.downgrade();
        name.connect_changed(move |name| {
            if let Some(save) = weak_save.upgrade() {
                save.set_sensitive(valid_name(&name.text()));
            }
        });
        let keys = gtk::EventControllerKey::new();
        let weak = dialog.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape
                && let Some(dialog) = weak.upgrade()
            {
                dialog.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        dialog.add_controller(keys);
        let weak = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.close();
            }
        });

        let menu = self.clone();
        let pending = Rc::new(Cell::new(false));
        let closing = pending.clone();
        dialog.connect_close_request(move |_| {
            if closing.get() {
                glib::Propagation::Stop
            } else {
                menu.busy.set(false);
                glib::Propagation::Proceed
            }
        });
        let menu = self.clone();
        let weak = dialog.downgrade();
        let name = name.downgrade();
        let content = content.downgrade();
        let action = Rc::new(action);
        save.connect_clicked(move |_| {
            let (Some(dialog), Some(name), Some(content)) =
                (weak.upgrade(), name.upgrade(), content.upgrade())
            else {
                return;
            };
            let text = name.text();
            if !valid_name(&text) || pending.replace(true) {
                return;
            }
            let template = picker.as_ref().and_then(file_templates::Picker::selected);
            let action = action.clone();
            let pending = pending.clone();
            let error = error.clone();
            let menu = menu.clone();
            content.set_sensitive(false);
            glib::spawn_future_local(async move {
                let result = action.apply(&menu.entries.directory, &text, template).await;
                pending.set(false);
                match result {
                    Ok(()) => {
                        menu.entries.watch();
                        menu.entries.reload().await;
                        dialog.close();
                    }
                    Err(failure) => {
                        diagnostics::event("shell", "desktop_name_failed", 1);
                        error.set_label(failure.message());
                        error.set_visible(true);
                        content.set_sensitive(true);
                        name.grab_focus();
                    }
                }
            });
        });
        dialog.present();
    }

    pub(super) fn receive_drop(
        self: &Rc<Self>,
        directory: gio::File,
        sources: Vec<PathBuf>,
    ) -> bool {
        let Some(window) = self.window.upgrade() else {
            return false;
        };
        if self.busy.replace(true) {
            return false;
        }
        let desktop = directory.equal(&self.entries.directory);
        let move_into_folder = !desktop
            && self.entries.directory.path().is_some_and(|path| {
                sources
                    .iter()
                    .all(|source| source.parent() == Some(path.as_path()))
            });
        let kind = if move_into_folder {
            self.entries.remember_positions();
            Kind::Move
        } else {
            Kind::Copy
        };
        let menu = self.clone();
        glib::spawn_future_local(async move {
            let batch = Batch { sources, kind };
            let result = apply_batch(batch, &directory, desktop, None).await;
            menu.entries.schedule();
            menu.busy.set(false);
            if let Err(error) = result {
                diagnostics::event("shell", "desktop_drop_failed", 1);
                let message = if kind == Kind::Move {
                    "Не удалось переместить объекты"
                } else {
                    "Не удалось скопировать объекты"
                };
                show_error(&window, message, &error);
            }
        });
        true
    }

    pub(in crate::desktop_icons) fn clip(&self, kind: Kind) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let sources = self
            .selected()
            .map(|target| target.file.path())
            .collect::<Option<Vec<_>>>();
        if let Some(sources) = sources.filter(|sources| !sources.is_empty())
            && let Err(error) =
                file_clipboard::write(&window.clipboard(), Some(&Batch { sources, kind }))
        {
            show_error(
                &window,
                "Не удалось скопировать файлы в системный буфер",
                &error,
            );
        }
    }

    pub(in crate::desktop_icons) fn paste_selection(self: &Rc<Self>) {
        if let Some(window) = self.window.upgrade()
            && file_clipboard::has_files(&window.clipboard())
        {
            self.paste(&window);
        }
    }

    pub(super) fn paste(self: &Rc<Self>, window: &gtk::ApplicationWindow) {
        if self.busy.replace(true) {
            return;
        }
        let menu = self.clone();
        let window = window.clone();
        let clipboard = window.clipboard();
        let popup = self.popup.borrow().clone();
        glib::spawn_future_local(async move {
            let offer = file_clipboard::Offer::watch(&clipboard, Some(window.upcast_ref()));
            let batch = file_clipboard::read(&clipboard).await;
            if let Some(popup) = popup {
                popup.popdown();
            }
            let result = match batch {
                Ok(batch) => apply_batch(batch, &menu.entries.directory, true, Some(&offer)).await,
                Err(error) => Err(error),
            };
            menu.entries.watch();
            menu.busy.set(false);
            if let Err(error) = result {
                diagnostics::event("shell", "desktop_paste_failed", 1);
                show_error(&window, "Не удалось вставить объекты", &error);
            }
        });
    }
}

pub(super) enum NameAction {
    Create(CreateKind),
    Rename(Target),
}

impl NameAction {
    fn title(&self) -> &'static str {
        match self {
            Self::Create(CreateKind::File) => "Новый файл…",
            Self::Create(CreateKind::Folder) => "Новая папка…",
            Self::Rename(_) => "Переименовать",
        }
    }

    pub(super) async fn apply(
        &self,
        directory: &gio::File,
        name: &str,
        template: Option<file_templates::Source>,
    ) -> Result<(), glib::Error> {
        match self {
            Self::Create(kind) => {
                ensure_directory(directory).await?;
                match template {
                    Some(template) => file_templates::create(directory, name, template).await?,
                    None => create_entry(directory, name, *kind).await?,
                };
            }
            Self::Rename(target) if target.name != name => {
                target
                    .file
                    .set_display_name_future(name, glib::Priority::DEFAULT)
                    .await?;
            }
            Self::Rename(_) => {}
        }
        Ok(())
    }
}

pub(super) async fn ensure_directory(
    directory: &gio::File,
) -> Result<std::path::PathBuf, glib::Error> {
    let path = directory.path().expect("desktop directory is local");
    let path_for_worker = path.clone();
    gio::spawn_blocking(move || std::fs::create_dir_all(path_for_worker))
        .await
        .map_err(|_| error(tr("Не удалось создать папку")))?
        .map_err(|failure| error(&failure.to_string()))?;
    Ok(path)
}

async fn apply_batch(
    batch: Batch,
    directory: &gio::File,
    create_root: bool,
    offer: Option<&file_clipboard::Offer>,
) -> Result<(), glib::Error> {
    let destination = if create_root {
        ensure_directory(directory).await?
    } else {
        directory
            .path()
            .ok_or_else(|| error(tr("Нужен файл или папка")))?
    };
    let sources = batch.sources.clone();
    let kind = batch.kind;
    let (completed, result) = gio::spawn_blocking(move || {
        let mut completed = HashSet::new();
        let mut first_error = None;
        for source in sources {
            match transfer(&source, &destination, kind, false) {
                Ok(_) => {
                    completed.insert(source);
                }
                Err(failure) => {
                    first_error.get_or_insert(failure);
                }
            }
        }
        (completed, first_error)
    })
    .await
    .map_err(|_| error(tr("Не удалось вставить объекты")))?;
    if let Some(offer) = offer
        && offer.finish(batch, &completed).is_err()
    {
        diagnostics::event("shell", "desktop_clipboard_update_failed", 1);
    }
    result.map_or(Ok(()), |failure| Err(error(&failure.to_string())))
}

pub(super) fn error(message: &str) -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::Failed, message)
}
