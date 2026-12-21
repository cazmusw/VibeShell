use super::*;

use super::banners::{image_preview, label};

impl Notifications {
    pub(crate) fn history_widget(self: &Rc<Self>) -> gtk::Box {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 10);
        page.set_vexpand(true);
        let clear = gtk::Button::with_label("Очистить историю");
        clear.set_halign(gtk::Align::End);
        page.append(&clear);
        let rows = gtk::ListBox::new();
        rows.set_selection_mode(gtk::SelectionMode::None);
        rows.add_css_class("notification-history");
        let empty = gtk::Label::new(Some("История уведомлений пуста"));
        empty.set_margin_top(24);
        empty.add_css_class("dim-label");
        rows.set_placeholder(Some(&empty));
        self.history_rows.set(Some(&rows));
        self.render_history();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&rows)
            .build();
        page.append(&scroll);
        let weak = Rc::downgrade(self);
        clear.connect_clicked(move |_| {
            if let Some(server) = weak.upgrade() {
                server.state.borrow_mut().history.clear();
                server.render_history();
            }
        });
        page
    }

    pub(super) fn schedule_history_refresh(self: &Rc<Self>) {
        if self.history_rows.upgrade().is_none() || self.history_refresh_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(250), move || {
            if let Some(server) = weak.upgrade() {
                server.history_refresh_pending.set(false);
                server.render_history();
            }
        });
    }

    fn render_history(self: &Rc<Self>) {
        let Some(rows) = self.history_rows.upgrade() else {
            return;
        };
        while let Some(row) = rows.row_at_index(0) {
            rows.remove(&row);
        }
        let state = self.state.borrow();
        let mut group_indices = HashMap::new();
        let mut groups: Vec<(&str, Vec<&HistoryItem>)> = Vec::new();
        for item in &state.history {
            let app = item.app.as_str();
            let index = *group_indices.entry(app).or_insert_with(|| {
                groups.push((app, Vec::new()));
                groups.len() - 1
            });
            groups[index].1.push(item);
        }
        for (app, items) in groups {
            let group = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let title = label(
                if app.is_empty() {
                    "Уведомления"
                } else {
                    app
                },
                1,
            );
            title.set_hexpand(true);
            title.add_css_class("heading");
            let group_app = app.to_owned();
            group.append(&title);
            group.append(&self.history_remove_button(
                "edit-delete-symbolic",
                "Удалить группу",
                move |item| item.app == group_app,
            ));
            rows.append(&group);
            for item in items {
                rows.append(&self.history_card(item));
            }
        }
    }

    fn history_card(self: &Rc<Self>, item: &HistoryItem) -> gtk::Box {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = label(&item.summary, 2);
        title.set_hexpand(true);
        title.add_css_class("heading");
        let time = gtk::Label::new(Some(&item.time));
        time.add_css_class("dim-label");
        header.append(&title);
        header.append(&time);
        let id = item.id;
        header.append(&self.history_remove_button(
            "window-close-symbolic",
            "Удалить запись",
            move |item| item.id == id,
        ));
        card.append(&header);
        if !item.body.is_empty() {
            card.append(&label(&item.body, 6));
        }
        if let Some(texture) = &item.image.texture {
            card.append(&image_preview(texture));
        }
        card
    }

    fn history_remove_button(
        self: &Rc<Self>,
        icon: &str,
        label: &str,
        matches: impl Fn(&HistoryItem) -> bool + 'static,
    ) -> gtk::Button {
        let button = gtk::Button::from_icon_name(icon);
        button.add_css_class("flat");
        button.set_tooltip_text(Some(label));
        button.update_property(&[gtk::accessible::Property::Label(label)]);
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(server) = weak.upgrade() {
                server
                    .state
                    .borrow_mut()
                    .history
                    .retain(|item| !matches(item));
                server.render_history();
            }
        });
        button
    }
}
