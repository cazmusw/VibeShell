use super::*;

impl Tab {
    pub(super) fn choose_file_application(
        self: &Rc<Self>,
        file: gio::File,
        no_handler: &glib::Error,
    ) {
        let Some(parent) = self.parent_window() else {
            return;
        };
        let local = file.is_native();
        let mut apps: Vec<_> = gio::AppInfo::all()
            .into_iter()
            .filter(|app| {
                app.should_show()
                    && app.id().as_deref() != Some("org.mosaic.Files.desktop")
                    && (local || app.supports_uris())
            })
            .collect();
        apps.sort_by_cached_key(|app| app.display_name().to_lowercase());
        if apps.is_empty() {
            self.file_error(
                "open_file_failed",
                tr("Не удалось открыть файл"),
                no_handler,
            );
            return;
        }

        let dialog = gtk::Window::builder()
            .title(tr("Выбрать приложение"))
            .default_width(420)
            .transient_for(&parent)
            .modal(true)
            .destroy_with_parent(true)
            .build();
        dialog.add_css_class("files-dialog");
        dialog.set_application(parent.application().as_ref());
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.set_margin_top(16);
        body.set_margin_bottom(16);
        body.set_margin_start(16);
        body.set_margin_end(16);
        let name = gtk::Label::new(Some(&file.parse_name()));
        name.set_xalign(0.0);
        name.set_ellipsize(pango::EllipsizeMode::Middle);
        body.append(&name);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some(tr("Найти приложение")));
        body.append(&search);
        let list = gtk::ListBox::builder()
            .activate_on_single_click(false)
            .build();
        let mut rows = Vec::new();
        for app in &apps {
            let name = app.display_name();
            let label = gtk::Label::builder()
                .label(name.as_str())
                .xalign(0.0)
                .margin_top(6)
                .margin_bottom(6)
                .margin_start(8)
                .margin_end(8)
                .build();
            let row = gtk::ListBoxRow::builder().child(&label).build();
            list.append(&row);
            rows.push((name.to_lowercase(), row));
        }
        let scroll = gtk::ScrolledWindow::builder()
            .min_content_height(220)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        body.append(&scroll);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        buttons.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label(tr("Отмена"));
        let open = gtk::Button::with_label(tr("Открыть"));
        open.add_css_class("suggested-action");
        open.set_sensitive(false);
        let weak_open = open.downgrade();
        list.connect_row_selected(move |_, row| {
            if let Some(open) = weak_open.upgrade() {
                open.set_sensitive(row.is_some());
            }
        });
        buttons.append(&cancel);
        buttons.append(&open);
        body.append(&buttons);
        dialog.set_child(Some(&body));
        dialog.set_default_widget(Some(&open));
        let weak_dialog = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(dialog) = weak_dialog.upgrade() {
                dialog.close();
            }
        });
        let keys = gtk::EventControllerKey::new();
        let weak_dialog = dialog.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape
                && let Some(dialog) = weak_dialog.upgrade()
            {
                dialog.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        dialog.add_controller(keys);
        let weak_dialog = dialog.downgrade();
        let tab = Rc::downgrade(self);
        let weak_list = list.downgrade();
        open.connect_clicked(move |_| {
            let (Some(dialog), Some(list)) = (weak_dialog.upgrade(), weak_list.upgrade()) else {
                return;
            };
            if let Some(row) = list.selected_row()
                && let Some(app) = apps.get(row.index() as usize)
            {
                let context = gtk::prelude::WidgetExt::display(&dialog).app_launch_context();
                let result = app.launch(std::slice::from_ref(&file), Some(&context));
                dialog.close();
                if let Err(error) = result
                    && let Some(tab) = tab.upgrade()
                {
                    tab.file_error("open_file_failed", tr("Не удалось открыть файл"), &error);
                }
            }
        });
        let weak_open = open.downgrade();
        list.connect_row_activated(move |list, row| {
            list.select_row(Some(row));
            if let Some(open) = weak_open.upgrade() {
                open.emit_clicked();
            }
        });
        let weak_list = list.downgrade();
        search.connect_changed(move |entry| {
            if let Some(list) = weak_list.upgrade() {
                let query = entry.text();
                let query = query.trim().to_lowercase();
                let mut visible = 0;
                let mut last_match = None;
                for (name, row) in &rows {
                    let matches = name.contains(&query);
                    row.set_visible(matches);
                    if matches {
                        visible += 1;
                        last_match = Some(row);
                    }
                }
                list.select_row(last_match.filter(|_| visible == 1));
            }
        });
        let weak_open = open.downgrade();
        search.connect_activate(move |_| {
            if let Some(open) = weak_open.upgrade().filter(WidgetExt::is_sensitive) {
                open.emit_clicked();
            }
        });
        dialog.present();
        search.grab_focus();
    }
}
