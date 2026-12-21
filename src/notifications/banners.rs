use super::*;

pub(super) fn image_preview(texture: &gdk::Texture) -> gtk::Picture {
    let picture = gtk::Picture::for_paintable(texture);
    picture.set_halign(gtk::Align::Start);
    picture.set_can_shrink(false);
    picture.set_alternative_text(Some("Изображение уведомления"));
    picture
}

pub(super) fn label(text: &str, lines: i32) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_lines(lines);
    label.set_max_width_chars(40);
    label
}

impl Notifications {
    pub(super) fn dismiss(self: &Rc<Self>, id: u32, reason: u32, action: Option<&str>) {
        let entry = {
            let mut state = self.state.borrow_mut();
            let index = state.entries.iter().position(|entry| entry.id == id);
            index.and_then(|index| state.entries.remove(index))
        };
        if let Some(entry) = entry {
            if let Some(action) = action.filter(|key| entry.actions.iter().any(|(id, _)| id == key))
            {
                self.signal(&entry, "ActionInvoked", &(id, action).to_variant());
            }
            self.closed(&entry, reason);
            self.render();
        }
    }

    pub(super) fn repaint(self: &Rc<Self>) {
        self.banner_ids.borrow_mut().clear();
        self.render();
    }

    pub(super) fn render(self: &Rc<Self>) {
        if let Some(timer) = self.timer.borrow_mut().take() {
            timer.remove();
        }
        let now = Instant::now();
        let mut state = self.state.borrow_mut();
        for expired in state.expire(now) {
            self.closed(&expired, 1);
        }
        let monitors = gtk::prelude::WidgetExt::display(&self.window).monitors();
        let monitor = monitors.item(0).and_downcast::<gdk::Monitor>();
        if *self.monitor.borrow() != monitor {
            self.window.set_monitor(monitor.as_ref());
            *self.monitor.borrow_mut() = monitor.clone();
        }
        if monitor.is_some() {
            state.show(now);
        }
        let entries = state.entries.iter().take(VISIBLE);
        let ids: Vec<_> = entries.clone().map(|entry| entry.id).collect();
        if *self.banner_ids.borrow() != ids {
            while let Some(child) = self.cards.first_child() {
                self.cards.remove(&child);
            }
            for entry in entries.clone() {
                self.cards.append(&self.card(entry));
            }
            *self.banner_ids.borrow_mut() = ids;
        }
        self.window
            .set_visible(monitor.is_some() && !state.entries.is_empty());

        if let Some(deadline) = entries.filter_map(|entry| entry.deadline).min() {
            let weak = Rc::downgrade(self);
            let delay = deadline
                .saturating_duration_since(now)
                .max(Duration::from_millis(1));
            let timer = glib::timeout_add_local_once(delay, move || {
                if let Some(server) = weak.upgrade() {
                    server.timer.borrow_mut().take();
                    server.render();
                }
            });
            *self.timer.borrow_mut() = Some(timer);
        }
    }

    fn card(self: &Rc<Self>, entry: &Notice) -> gtk::Box {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 8);
        card.add_css_class("mosaic-notification");
        if entry.critical {
            card.add_css_class("critical");
        }
        let id = entry.id;
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        if let Some(icon) = &entry.icon {
            let image = gtk::Image::from_icon_name(icon);
            image.set_pixel_size(18);
            header.append(&image);
        }
        let app = label(
            if entry.app.is_empty() {
                "Уведомление"
            } else {
                &entry.app
            },
            1,
        );
        app.add_css_class("dim-label");
        app.set_hexpand(true);
        header.append(&app);
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.add_css_class("flat");
        close.set_tooltip_text(Some("Закрыть уведомление"));
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            if let Some(server) = weak.upgrade() {
                server.dismiss(id, 2, None);
            }
        });
        header.append(&close);
        card.append(&header);
        let summary = label(&entry.summary, 2);
        summary.add_css_class("heading");
        if entry.actions.iter().any(|(action, _)| action == "default") {
            let open = gtk::Button::new();
            open.add_css_class("flat");
            open.set_child(Some(&summary));
            self.action(&open, id, "default");
            card.append(&open);
        } else {
            card.append(&summary);
        }
        if !entry.body.is_empty() {
            card.append(&label(&entry.body, 4));
        }
        if let Some(texture) = &entry.image.texture {
            card.append(&image_preview(texture));
        }
        for (action, name) in entry
            .actions
            .iter()
            .filter(|(action, _)| action != "default")
        {
            let button = gtk::Button::new();
            button.set_child(Some(&label(
                if name.is_empty() {
                    "Выполнить"
                } else {
                    name
                },
                1,
            )));
            self.action(&button, id, action);
            card.append(&button);
        }
        card
    }

    fn action(self: &Rc<Self>, button: &gtk::Button, id: u32, key: &str) {
        let key = key.to_owned();
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(server) = weak.upgrade() {
                server.dismiss(id, 2, Some(&key));
            }
        });
    }
}
