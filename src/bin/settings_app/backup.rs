use super::{Center, widgets};
use gtk::{glib, prelude::*};
use std::{
    io::{Read, Write},
    rc::Rc,
};
impl Center {
    pub fn backup(self: &Rc<Self>) {
        let row = widgets::card(
            self.t("Копия конфигурации", "Configuration backup"),
            self.t(
                "Экспорт сохраняет текущие параметры Mosaic. Импорт заменяет их после проверки.",
                "Export saves the current Mosaic settings. Import replaces them after validation.",
            ),
        );
        self.items.append(&row);
        let export = widgets::button(self.t("Экспортировать TOML…", "Export TOML…"));
        row.append(&export);
        let weak = Rc::downgrade(self);
        export.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.export();
            }
        });
        let import = widgets::button(self.t("Импортировать TOML…", "Import TOML…"));
        row.append(&import);
        let weak = Rc::downgrade(self);
        import.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.import();
            }
        });
        let row = widgets::card(
            self.t("Сброс параметров", "Reset settings"),
            self.t(
                "Выберите область сброса. Остальные разделы не изменятся.",
                "Select a category to reset. Other categories are preserved.",
            ),
        );
        self.items.append(&row);
        let scopes = [
            ("theme", self.t("Оформление", "Appearance")),
            ("general", self.t("Основные", "General")),
            ("dock", "Dock"),
            ("panel", self.t("Панель", "Taskbar")),
            ("pins", self.t("Закрепления", "Pinned apps")),
            ("dock_icons", self.t("Значки Dock", "Dock icons")),
            ("all", self.t("Все настройки", "All settings")),
        ];
        let choices = scopes.iter().map(|(_, n)| *n).collect::<Vec<_>>();
        let d = gtk::DropDown::from_strings(&choices);
        d.set_halign(gtk::Align::Start);
        row.append(&d);
        let reset = widgets::button(self.t("Сбросить…", "Reset…"));
        row.append(&reset);
        let weak = Rc::downgrade(self);
        reset.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade()
                && let Some(snap) = s.cfg.borrow().clone()
                && let Some((scope, name)) = scopes.get(d.selected() as usize)
            {
                let rev = snap.rev;
                let scope = *scope;
                let weak = Rc::downgrade(&s);
                widgets::confirm(
                    s.window.upcast_ref(),
                    s.t("Вернуть значения по умолчанию?", "Restore defaults?"),
                    name,
                    s.t("Отмена", "Cancel"),
                    s.t("Сбросить", "Reset"),
                    move || {
                        if let Some(s) = weak.upgrade() {
                            s.mutate("ResetConfig", (rev, scope).to_variant());
                        }
                    },
                );
            }
        });
        self.bindings
            .borrow_mut()
            .push(Box::new(move |snap, enabled| {
                export.set_sensitive(snap.is_some());
                import.set_sensitive(enabled);
                reset.set_sensitive(enabled);
            }));
        let restore = widgets::button(self.t(
            "Восстановить последнюю исправную копию…",
            "Restore last known good backup…",
        ));
        row.append(&restore);
        let weak = Rc::downgrade(self);
        restore.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                let weak = Rc::downgrade(&s);
                widgets::confirm(
                    s.window.upcast_ref(),
                    s.t("Восстановить резервную копию?", "Restore backup?"),
                    s.t(
                        "Текущая конфигурация будет заменена сохранённой исправной копией.",
                        "This replaces the current configuration with the last known good backup.",
                    ),
                    s.t("Отмена", "Cancel"),
                    s.t("Восстановить", "Restore"),
                    move || {
                        if let Some(s) = weak.upgrade() {
                            s.mutate("RecoverConfig", ().to_variant());
                        }
                    },
                );
            }
        });
        restore.set_sensitive(!self.managed);
    }
    fn export(self: &Rc<Self>) {
        let Some(snap) = self.cfg.borrow().clone() else {
            return;
        };
        let dlg = gtk::FileDialog::builder()
            .title(self.t("Экспорт конфигурации", "Export configuration"))
            .initial_name("mosaic-settings.toml")
            .build();
        let s = self.clone();
        glib::spawn_future_local(async move {
            let Ok(file) = dlg.save_future(Some(&s.window)).await else {
                return;
            };
            let Some(path) = file.path() else {
                s.status(s.t("Нужен локальный файл.", "Choose a local file."));
                return;
            };
            let result = gtk::gio::spawn_blocking(move || -> Result<(), String> {
                let dir = path.parent().ok_or("Invalid parent directory")?;
                let mut f = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
                let data = toml::to_string_pretty(&snap.cfg).map_err(|e| e.to_string())?;
                f.write_all(data.as_bytes())
                    .and_then(|_| f.as_file().sync_all())
                    .map_err(|e| e.to_string())?;
                f.persist(path).map_err(|e| e.to_string())?;
                Ok(())
            })
            .await;
            if matches!(result, Ok(Ok(()))) {
                s.status(s.t("Копия сохранена.", "Backup saved."));
            } else {
                s.status(s.t(
                    "Не удалось сохранить копию. Проверьте путь и права.",
                    "Could not save backup. Check the destination and permissions.",
                ));
            }
        });
    }
    fn import(self: &Rc<Self>) {
        let Some(rev) = self.cfg.borrow().as_ref().map(|s| s.rev) else {
            return;
        };
        let s = self.clone();
        let dlg = gtk::FileDialog::builder()
            .title(self.t("Импорт конфигурации", "Import configuration"))
            .build();
        glib::spawn_future_local(async move {
            let Ok(file) = dlg.open_future(Some(&s.window)).await else {
                return;
            };
            let Some(path) = file.path() else {
                s.status(s.t("Нужен локальный файл.", "Choose a local file."));
                return;
            };
            let result = gtk::gio::spawn_blocking(move || -> Result<String, String> {
                let f = std::fs::File::from(
                    rustix::fs::open(
                        path,
                        rustix::fs::OFlags::RDONLY
                            | rustix::fs::OFlags::NONBLOCK
                            | rustix::fs::OFlags::CLOEXEC,
                        rustix::fs::Mode::empty(),
                    )
                    .map_err(|e| e.to_string())?,
                );
                if !f.metadata().map_err(|e| e.to_string())?.is_file() {
                    return Err("Expected regular file".into());
                }
                let mut data = String::new();
                f.take(65_537)
                    .read_to_string(&mut data)
                    .map_err(|e| e.to_string())?;
                if data.len() > 65_536 {
                    return Err("File exceeds 64 KiB".into());
                }
                mosaic_core::settings::decode(&data).map_err(|e| e.to_string())?;
                Ok(data)
            })
            .await;
            let data = match result {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => {
                    s.status(&e);
                    return;
                }
                _ => {
                    s.status(s.t("Не удалось прочитать файл.", "Could not read the file."));
                    return;
                }
            };
            let weak = Rc::downgrade(&s);
            widgets::confirm(
                s.window.upcast_ref(),
                s.t("Заменить текущие настройки?", "Replace current settings?"),
                s.t(
                    "Значения были проверены. Изменения применятся в работающей оболочке.",
                    "The file passed validation. Changes will apply to the running shell.",
                ),
                s.t("Отмена", "Cancel"),
                s.t("Импортировать", "Import"),
                move || {
                    if let Some(s) = weak.upgrade() {
                        s.mutate("ReplaceConfig", (rev, data).to_variant());
                    }
                },
            );
        });
    }
}
