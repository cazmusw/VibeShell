use super::*;

impl View {
    pub(super) fn launcher(self: &Rc<Self>, source: Option<&gdk::Monitor>, hint: &str) {
        let Some(monitor) = self.dialog_monitor(source, hint) else {
            return;
        };
        let Some((window, body)) =
            self.dialog_window(DialogKind::Launcher, &monitor, "Приложения", 560, 600)
        else {
            return;
        };
        self.apps.replace(AppCatalog::load());
        let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
        content.set_margin_top(16);
        content.set_margin_bottom(16);
        content.set_margin_start(16);
        content.set_margin_end(16);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Найти приложение"));
        content.append(&search);
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        let mut rows = Vec::new();
        for entry in &self.apps.borrow().entries {
            let b = gtk::Button::new();
            b.add_css_class("catalog-button");
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.append(&image(
                Some(&entry.info),
                &entry.model.id,
                &entry.name,
                32,
                false,
            ));
            row.append(&label(&entry.name));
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
            let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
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
        search.connect_search_changed({
            let rows = rows.clone();
            move |entry| {
                let query = entry.text().to_lowercase();
                for (name, row, _) in rows.iter() {
                    row.set_visible(name.contains(&query));
                }
            }
        });
        search.connect_activate(move |entry| {
            let query = entry.text().to_lowercase();
            if !query.is_empty()
                && let Some((_, _, button)) = rows.iter().find(|(name, _, _)| name.contains(&query))
            {
                button.emit_clicked();
            }
        });
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&list)
            .build();
        content.append(&scroll);
        body.append(&content);
        window.present();
        search.grab_focus();
    }

    fn default_application_menu(info: &gio::AppInfo, name: &str) -> gtk::MenuButton {
        let menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .valign(gtk::Align::Center)
            .tooltip_text(format!("Назначить по умолчанию: {name}"))
            .build();
        let info = info.clone();
        menu.set_create_popup_func(move |menu| {
            let popover = gtk::Popover::new();
            let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
            content.append(&label("Открывать этим приложением по умолчанию"));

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
            let save = gtk::Button::with_label("Назначить");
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
                        feedback.set_text("Приложение по умолчанию обновлено");
                    }
                    Ok(()) => feedback.set_text("Действует другая настройка для этого типа"),
                    Err(error) => feedback.set_text(&format!("Не удалось сохранить: {error}")),
                }
            });
            content.append(&save);
            content.append(&status);
            popover.set_child(Some(&content));
            menu.set_popover(Some(&popover));
        });
        menu
    }
    pub(super) fn settings_row(name: &str, widget: &impl IsA<gtk::Widget>) -> gtk::Box {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        let l = label(name);
        l.set_xalign(0.);
        l.set_hexpand(true);
        row.append(&l);
        row.append(widget);
        widget
            .as_ref()
            .update_property(&[gtk::accessible::Property::Label(name)]);
        row
    }
    pub(super) fn appearance(self: &Rc<Self>) -> Appearance {
        let theme = gtk::DropDown::from_strings(&["Тёмная", "Светлая", "Как в системе"]);
        let weak = Rc::downgrade(self);
        theme.connect_selected_notify(move |theme| {
            if let Some(view) = weak.upgrade() {
                let mode = match theme.selected() {
                    0 => "dark",
                    1 => "light",
                    2 => "system",
                    _ => return,
                };
                view.change(&format!("theme.mode='{mode}'"));
            }
        });
        let symbolic_weight =
            gtk::DropDown::from_strings(&SYMBOLIC_WEIGHTS.map(|(_, _, label)| label));
        let weak = Rc::downgrade(self);
        symbolic_weight.connect_selected_notify(move |widget| {
            if let Some(view) = weak.upgrade()
                && let Some((_, key, _)) = SYMBOLIC_WEIGHTS.get(widget.selected() as usize)
            {
                view.change(&format!("theme.symbolic_icon_weight='{key}'"));
            }
        });
        let reduced = gtk::Switch::new();
        let weak = Rc::downgrade(self);
        reduced.connect_active_notify(move |toggle| {
            if let Some(view) = weak.upgrade() {
                view.change(&format!("general.reduced_motion={}", toggle.is_active()));
            }
        });
        Appearance {
            theme,
            symbolic_weight,
            reduced,
        }
    }
}
