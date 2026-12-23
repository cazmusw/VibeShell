use super::*;

pub(super) fn image_preview(texture: &gdk::Texture) -> gtk::Picture {
    let picture = gtk::Picture::for_paintable(texture);
    picture.set_halign(gtk::Align::Start);
    picture.set_can_shrink(true);
    // In a constrained, scrollable history GtkPicture's shrinkable minimum is zero.
    // Keep a small visible preview; larger textures still scale down to fit.
    picture.set_size_request(texture.width().min(96), texture.height().min(56));
    picture.set_content_fit(gtk::ContentFit::Contain);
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
    label.set_width_chars(1);
    label.set_max_width_chars(32);
    label
}

impl Notifications {
    pub(super) fn dismiss(
        self: &Rc<Self>,
        id: u32,
        reason: u32,
        action: Option<(&str, Option<&str>)>,
    ) {
        let entry = {
            let mut state = self.state.borrow_mut();
            let index = state.entries.iter().position(|entry| {
                entry.id == id
                    && action.is_none_or(|(key, _)| entry.actions.iter().any(|(id, _)| id == key))
            });
            index.and_then(|index| state.entries.remove(index))
        };
        if let Some(entry) = entry {
            if let Some((action, token)) = action {
                if let Some(token) = token {
                    self.signal(&entry, "ActivationToken", &(id, token).to_variant());
                }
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
        if let Some(monitor) = &monitor {
            let (width, margin) = banner_geometry(monitor.geometry().width());
            self.window.set_margin(Edge::Right, margin);
            self.window.set_default_size(width, -1);
            self.cards.set_size_request(width, -1);
            state.show(now);
        }
        let entries = state.entries.iter().take(VISIBLE);
        let ids: Vec<_> = entries.clone().map(|entry| entry.id).collect();
        if *self.banner_ids.borrow() != ids {
            while let Some(child) = self.cards.first_child() {
                self.cards.remove(&child);
            }
            for entry in entries.clone() {
                let opens = state.open_target(&entry.key()).is_some();
                self.cards.append(&self.card(entry, opens));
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

    fn card(self: &Rc<Self>, entry: &Notice, opens: bool) -> gtk::Box {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
        card.add_css_class("mosaic-notification");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let id = entry.id;
        let content = gtk::Box::new(gtk::Orientation::Vertical, 4);
        content.add_css_class("mosaic-notice-copy");
        content.set_hexpand(true);
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        if let Some(icon) = &entry.icon {
            let image = gtk::Image::from_icon_name(icon);
            image.set_pixel_size(16);
            heading.append(&image);
        }
        let app = label(
            if entry.app.is_empty() {
                "Уведомление"
            } else {
                &entry.app
            },
            1,
        );
        app.add_css_class("mosaic-notice-meta");
        app.set_hexpand(true);
        heading.append(&app);
        if entry.critical {
            card.add_css_class("critical");
            let urgent = label("Важное", 1);
            urgent.add_css_class("mosaic-notice-urgent");
            heading.append(&urgent);
        }
        content.append(&heading);
        append_message(
            &content,
            &entry.summary,
            &entry.body,
            entry.image.texture.as_ref(),
            4,
        );
        let status = notice_status();
        if opens {
            append_source_hint(&content);
            row.append(&self.source_button(&content, entry.key(), &entry.summary, false, &status));
        } else {
            row.append(&content);
        }
        let close = icon_button("window-close-symbolic", "Закрыть уведомление");
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            if let Some(server) = weak.upgrade() {
                server.dismiss(id, 2, None);
            }
        });
        row.append(&close);
        card.append(&row);
        for (action, name) in entry
            .actions
            .iter()
            .filter(|(action, _)| action != "default")
        {
            let button = gtk::Button::new();
            button.add_css_class("mosaic-notice-action");
            button.set_child(Some(&label(
                if name.is_empty() {
                    "Выполнить"
                } else {
                    name
                },
                2,
            )));
            self.action(&button, id, action);
            card.append(&button);
        }
        card.append(&status);
        card
    }

    fn action(self: &Rc<Self>, button: &gtk::Button, id: u32, key: &str) {
        let key = key.to_owned();
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |button| {
            if let Some(server) = weak.upgrade() {
                let token = super::activation::user_activation_token(button);
                server.dismiss(id, 2, Some((&key, token.as_deref())));
            }
        });
    }
}

pub(super) fn banner_geometry(output: i32) -> (i32, i32) {
    let margin = if output < 360 { 8 } else { 16 };
    ((output - margin * 2).clamp(120, 376), margin)
}

pub(super) fn append_message(
    content: &gtk::Box,
    summary: &str,
    body: &str,
    texture: Option<&gdk::Texture>,
    lines: i32,
) {
    let title = label(summary, 2);
    title.add_css_class("mosaic-notice-title");
    content.append(&title);
    if !body.is_empty() {
        let body = label(body, lines);
        body.add_css_class("mosaic-notice-body");
        content.append(&body);
    }
    if let Some(texture) = texture {
        content.append(&image_preview(texture));
    }
}

pub(super) fn append_source_hint(content: &gtk::Box) {
    let hint = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    hint.add_css_class("mosaic-notice-link");
    hint.append(&label("Открыть источник", 1));
    let arrow = gtk::Image::from_icon_name("go-next-symbolic");
    arrow.set_pixel_size(12);
    hint.append(&arrow);
    content.append(&hint);
}

pub(super) fn icon_button(icon: &str, name: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.add_css_class("mosaic-notice-icon");
    button.set_valign(gtk::Align::Start);
    button.set_tooltip_text(Some(name));
    button.update_property(&[gtk::accessible::Property::Label(name)]);
    button
}

pub(super) fn notice_status() -> gtk::Label {
    let status = gtk::Label::builder()
        .wrap(true)
        .xalign(0.)
        .visible(false)
        .accessible_role(gtk::AccessibleRole::Status)
        .build();
    status.add_css_class("mosaic-notice-meta");
    status
}

#[cfg(test)]
mod tests {
    use super::banner_geometry;

    #[test]
    fn banner_width_keeps_padding_on_narrow_outputs() {
        assert_eq!(banner_geometry(320), (304, 8));
        assert_eq!(banner_geometry(360), (328, 16));
        assert_eq!(banner_geometry(640), (376, 16));
    }
}
