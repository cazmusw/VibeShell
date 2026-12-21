use super::*;

impl View {
    pub(in crate::ui::dock_interaction) fn dock_icon_key(&self, id: &str) -> Option<String> {
        let app = self.app_entry(id);
        let key = app.as_ref().map_or(id, |entry| &entry.model.id);
        crate::dock_icons::valid_key(key).then(|| key.to_owned())
    }

    pub(super) fn choose_dock_icon(self: &Rc<Self>, parent: gtk::ApplicationWindow, key: String) {
        if self.path.is_symlink() {
            self.show_error(&ApiError::PermissionDenied("managed configuration".into()));
            return;
        }
        self.release_dock_focus();
        if gio::SettingsSchemaSource::default()
            .and_then(|source| source.lookup("org.gtk.gtk4.Settings.FileChooser", true))
            .is_none()
        {
            self.dock_icon_error(&parent, "Для выбора файла нужны схемы настроек GTK 4.");
            return;
        }
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Изображения PNG"));
        filter.add_mime_type("image/png");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let chooser = gtk::FileDialog::builder()
            .title("Выбрать значок Dock")
            .accept_label("Выбрать")
            .filters(&filters)
            .default_filter(&filter)
            .modal(true)
            .build();
        let config = self.path.clone();
        let view = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = chooser.open_future(Some(&parent)).await;
            let imported = match result {
                Ok(file) => {
                    let Some(source) = file.path() else {
                        if let Some(view) = view.upgrade() {
                            view.dock_icon_error(&parent, "Выберите локальный файл PNG.");
                        }
                        return;
                    };
                    gio::spawn_blocking(move || crate::dock_icons::import_png(&config, &source))
                        .await
                }
                Err(error)
                    if error.matches(gtk::DialogError::Dismissed)
                        || error.matches(gtk::DialogError::Cancelled) =>
                {
                    return;
                }
                Err(_) => {
                    if let Some(view) = view.upgrade() {
                        view.dock_icon_error(&parent, "Не удалось открыть окно выбора значка.");
                    }
                    return;
                }
            };
            let Some(view) = view.upgrade() else { return };
            let Ok(Ok(asset)) = imported else {
                view.dock_icon_error(&parent, "Выберите PNG до 8 МиБ с размером до 4096 пикселей по каждой стороне и до 4 194 304 пикселей всего.");
                return;
            };
            let mut next = view.settings.borrow().clone();
            next.dock_icons.insert(key, asset);
            if let Err(error) = view.commit(next) {
                view.show_error(&error);
            }
        });
    }

    fn dock_icon_error(&self, parent: &gtk::ApplicationWindow, message: &str) {
        crate::diagnostics::event("shell", "dock_icon_import_failed", 1);
        self.fail(message);
        gtk::AlertDialog::builder()
            .message("Не удалось назначить значок")
            .detail(message)
            .buttons(["Закрыть"])
            .cancel_button(0)
            .default_button(0)
            .modal(true)
            .build()
            .show(parent.is_visible().then_some(parent));
    }
}
