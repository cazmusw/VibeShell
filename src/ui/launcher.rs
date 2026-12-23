use super::*;
use crate::device_settings::t;

impl View {
    pub(super) fn launcher(self: &Rc<Self>, source: Option<&gdk::Monitor>, hint: &str) {
        let Some(monitor) = self.dialog_monitor(source, hint) else {
            return;
        };
        let Some((window, body)) = self.dialog_window(
            DialogKind::Launcher,
            &monitor,
            t("Приложения", "Applications"),
            560,
            600,
        ) else {
            return;
        };
        self.apps.replace(AppCatalog::load());
        window.add_css_class("mosaic-launcher");
        let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
        content.set_margin_top(4);
        content.set_margin_bottom(16);
        content.set_margin_start(16);
        content.set_margin_end(16);
        let search = gtk::SearchEntry::new();
        search.add_css_class("catalog-search");
        let prompt = t("Найти приложение", "Search applications");
        search.set_placeholder_text(Some(prompt));
        search.update_property(&[gtk::accessible::Property::Label(prompt)]);
        content.append(&search);
        let caption = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        caption.add_css_class("catalog-caption");
        let section = label(t("Все приложения", "All applications"));
        section.set_xalign(0.);
        section.set_hexpand(true);
        caption.append(&section);
        let count = label("");
        count.add_css_class("catalog-count");
        caption.append(&count);
        content.append(&caption);
        let list = gtk::ListBox::new();
        list.add_css_class("catalog-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        let mut rows = Vec::new();
        for entry in &self.apps.borrow().entries {
            let b = gtk::Button::new();
            b.add_css_class("catalog-button");
            b.update_property(&[gtk::accessible::Property::Label(&entry.name)]);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.append(&image(
                Some(&entry.info),
                &entry.model.id,
                &entry.name,
                20,
                false,
            ));
            let title = label(&entry.name);
            title.set_ellipsize(gtk::pango::EllipsizeMode::End);
            title.set_xalign(0.);
            row.append(&title);
            b.set_child(Some(&row));
            let weak = Rc::downgrade(self);
            let id = entry.model.id.clone();
            let w = window.downgrade();
            b.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    v.launch(&id);
                }
                if let Some(w) = w.upgrade() {
                    w.close();
                }
            });
            let item = gtk::ListBoxRow::new();
            item.set_focusable(false);
            item.set_activatable(false);
            item.set_selectable(false);
            let actions = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            b.set_hexpand(true);
            actions.append(&b);
            if !entry.info.supported_types().is_empty() {
                actions.append(&Self::default_application_menu(&entry.info, &entry.name));
            }
            item.set_child(Some(&actions));
            list.append(&item);
            rows.push((entry.name.to_lowercase(), item, b));
        }
        let rows = Rc::new(rows);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        scroll.set_focusable(false);
        content.append(&scroll);
        let empty = label(t("Нет доступных приложений", "No applications available"));
        empty.add_css_class("catalog-empty");
        empty.set_wrap(true);
        empty.set_vexpand(true);
        empty.set_visible(rows.is_empty());
        scroll.set_visible(!rows.is_empty());
        content.append(&empty);
        count.set_label(&rows.len().to_string());
        search.connect_search_changed({
            let rows = rows.clone();
            move |entry| {
                let query = entry.text().to_lowercase();
                let mut visible = 0;
                for (name, row, _) in rows.iter() {
                    let matched = name.contains(&query);
                    row.set_visible(matched);
                    visible += usize::from(matched);
                }
                section.set_label(if query.is_empty() {
                    t("Все приложения", "All applications")
                } else {
                    t("Результаты поиска", "Search results")
                });
                count.set_label(&visible.to_string());
                empty.set_label(if query.is_empty() {
                    t("Нет доступных приложений", "No applications available")
                } else {
                    t("Ничего не найдено", "No matching applications")
                });
                empty.set_visible(visible == 0);
                scroll.set_visible(visible != 0);
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed({
            let rows = rows.clone();
            let entry = search.downgrade();
            move |_, key, _, _| {
                if key == gdk::Key::Down
                    && let Some(entry) = entry.upgrade()
                {
                    let query = entry.text().to_lowercase();
                    if let Some((_, _, button)) =
                        rows.iter().find(|(name, _, _)| name.contains(&query))
                        && button.grab_focus()
                    {
                        return glib::Propagation::Stop;
                    }
                }
                glib::Propagation::Proceed
            }
        });
        search.add_controller(keys);
        search.connect_activate(move |entry| {
            let query = entry.text().to_lowercase();
            if !query.is_empty()
                && let Some((_, _, button)) = rows.iter().find(|(name, _, _)| name.contains(&query))
            {
                button.emit_clicked();
            }
        });
        body.append(&content);
        window.present();
        search.grab_focus();
    }

    fn default_application_menu(info: &gio::AppInfo, name: &str) -> gtk::MenuButton {
        let menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .valign(gtk::Align::Center)
            .tooltip_text(format!(
                "{}: {name}",
                t("Назначить по умолчанию", "Set as default")
            ))
            .build();
        menu.add_css_class("catalog-more");
        let info = info.clone();
        menu.set_create_popup_func(move |menu| {
            let popover = gtk::Popover::new();
            let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
            content.append(&label(t(
                "Открывать этим приложением по умолчанию",
                "Open by default with this application",
            )));

            let mut types = info.supported_types().to_vec();
            types.sort_unstable();
            types.dedup();
            let choices = gtk::StringList::new(&[]);
            for mime in &types {
                choices.append(mime);
            }
            let select = gtk::DropDown::builder().model(&choices).build();
            select.set_enable_search(true);
            content.append(&select);

            let status = label("");
            status.set_wrap(true);
            let save = gtk::Button::with_label(t("Назначить", "Set as default"));
            let app = info.clone();
            let feedback = status.clone();
            save.connect_clicked(move |_| {
                let Some(mime) = types.get(select.selected() as usize) else {
                    return;
                };
                match app.set_as_default_for_type(mime) {
                    Ok(())
                        if gio::AppInfo::default_for_type(mime, false)
                            .is_some_and(|current| current.equal(&app)) =>
                    {
                        feedback.set_text(t(
                            "Приложение по умолчанию обновлено",
                            "Default application updated",
                        ));
                    }
                    Ok(()) => feedback.set_text(t(
                        "Действует другая настройка для этого типа",
                        "Another setting applies to this file type",
                    )),
                    Err(error) => feedback.set_text(&format!(
                        "{}: {error}",
                        t("Не удалось сохранить", "Could not save")
                    )),
                }
            });
            content.append(&save);
            content.append(&status);
            popover.set_child(Some(&content));
            menu.set_popover(Some(&popover));
        });
        menu
    }
}
