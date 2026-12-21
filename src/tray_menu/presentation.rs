use super::*;

impl Manager {
    pub(super) fn key(self: &Rc<Self>, key: gdk::Key) -> glib::Propagation {
        let Some(a) = self.active.borrow().clone() else {
            return glib::Propagation::Proceed;
        };
        match key {
            gdk::Key::Escape => {
                self.close();
            }
            gdk::Key::Left if a.parent.get() != 0 => {
                let parent = a
                    .rows
                    .borrow()
                    .iter()
                    .find(|r| r.id == a.parent.get())
                    .map(|r| r.parent)
                    .unwrap_or(0);
                a.parent.set(parent);
                if self.pending.get() {
                    self.load(a.id, parent, false);
                }
                self.render(&a);
            }
            gdk::Key::Up | gdk::Key::Down => {
                let widgets: Vec<_> = a
                    .widgets
                    .borrow()
                    .iter()
                    .filter(|(_, b)| b.is_sensitive())
                    .map(|(_, b)| b.clone())
                    .collect();
                if !widgets.is_empty() {
                    let focused = widgets.iter().position(|b| b.has_focus());
                    let next = match focused {
                        Some(i) if key == gdk::Key::Down => (i + 1) % widgets.len(),
                        Some(i) => (i + widgets.len() - 1) % widgets.len(),
                        None => 0,
                    };
                    widgets[next].grab_focus();
                }
            }
            gdk::Key::Right => {
                let selected = a
                    .widgets
                    .borrow()
                    .iter()
                    .find(|(r, b)| r.submenu && b.has_focus())
                    .map(|(r, _)| r.id);
                if let Some(id) = selected {
                    a.parent.set(id);
                    self.load(a.id, id, true);
                }
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }
    pub(super) fn message(&self, a: &Active, text: &str) {
        while let Some(child) = a.body.first_child() {
            a.body.remove(&child);
        }
        a.widgets.borrow_mut().clear();
        let label = gtk::Label::new(Some(text));
        label.set_margin_top(10);
        label.set_margin_bottom(10);
        a.body.append(&label);
    }
}

impl Manager {
    pub(super) fn render(self: &Rc<Self>, a: &Rc<Active>) {
        if a.anchor.upgrade().is_none_or(|b| !b.is_mapped()) {
            self.close();
            return;
        }
        if a.parent.get() != 0
            && !a
                .rows
                .borrow()
                .iter()
                .any(|r| r.id == a.parent.get() && r.enabled && r.visible && r.submenu)
        {
            a.parent.set(0);
        }
        if !a.popup.is_visible() {
            if let Some(panel) = a.panel.upgrade() {
                panel.set_keyboard_mode(KeyboardMode::Exclusive);
            }
            a.popup.popup();
        }
        let focus = a
            .widgets
            .borrow()
            .iter()
            .find(|(_, b)| b.has_focus())
            .map(|(r, _)| r.id);
        while let Some(child) = a.body.first_child() {
            a.body.remove(&child);
        }
        a.widgets.borrow_mut().clear();
        let parent = a.parent.get();
        if parent != 0 {
            let back = gtk::Button::with_label("‹ Назад");
            let weak = Rc::downgrade(self);
            let id = a.id;
            back.connect_clicked(move |_| {
                if let Some(m) = weak.upgrade()
                    && let Some(a) = m.current(id)
                {
                    let parent = a
                        .rows
                        .borrow()
                        .iter()
                        .find(|r| r.id == a.parent.get())
                        .map(|r| r.parent)
                        .unwrap_or(0);
                    a.parent.set(parent);
                    if m.pending.get() {
                        m.load(a.id, parent, false);
                    }
                    m.render(&a);
                }
            });
            a.body.append(&back);
        }
        for row in a
            .rows
            .borrow()
            .iter()
            .filter(|r| r.id != 0 && r.parent == parent && r.visible)
        {
            if row.kind == "separator" {
                a.body
                    .append(&gtk::Separator::new(gtk::Orientation::Horizontal));
                continue;
            }
            let role = match row.toggle_type.as_str() {
                "checkmark" => gtk::AccessibleRole::MenuItemCheckbox,
                "radio" => gtk::AccessibleRole::MenuItemRadio,
                _ => gtk::AccessibleRole::MenuItem,
            };
            let button = gtk::Button::builder()
                .accessible_role(role)
                .sensitive(row.enabled)
                .build();
            button.set_tooltip_text(Some(&row.label));
            button.update_property(&[gtk::accessible::Property::Label(&row.label)]);
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let indicator = gtk::Box::new(gtk::Orientation::Horizontal, 3);
            indicator.set_width_request(18);
            content.append(&indicator);
            if !row.toggle_type.is_empty() {
                let mark = if row.toggle_state == 1 {
                    if row.toggle_type == "radio" {
                        "●"
                    } else {
                        "✓"
                    }
                } else if row.toggle_state == 0 {
                    " "
                } else {
                    "−"
                };
                indicator.append(&gtk::Label::new(Some(mark)));
                button.update_state(&[gtk::accessible::State::Checked(match row.toggle_state {
                    1 => gtk::AccessibleTristate::True,
                    0 => gtk::AccessibleTristate::False,
                    _ => gtk::AccessibleTristate::Mixed,
                })]);
            }
            if !row.icon_name.is_empty()
                && gtk::IconTheme::for_display(&button.display()).has_icon(&row.icon_name)
            {
                let image = gtk::Image::from_icon_name(&row.icon_name);
                image.set_pixel_size(16);
                indicator.append(&image);
            }
            let label = gtk::Label::new(Some(&row.label));
            label.set_xalign(0.);
            label.set_hexpand(true);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.set_max_width_chars(36);
            content.append(&label);
            if row.submenu {
                content.append(&gtk::Image::from_icon_name("pan-end-symbolic"));
            }
            button.set_child(Some(&content));
            let weak = Rc::downgrade(self);
            let id = a.id;
            let row = row.clone();
            let token = a.token.get();
            let r = row.clone();
            button.connect_clicked(move |_| {
                if let Some(m) = weak.upgrade()
                    && let Some(a) = m.current(id)
                {
                    if r.submenu {
                        if a.token.get() == token {
                            a.parent.set(r.id);
                            m.load(id, r.id, true);
                        }
                    } else {
                        m.event(&a, token, r.id, "clicked");
                        m.close();
                    }
                }
            });
            a.body.append(&button);
            a.widgets.borrow_mut().push((row, button));
        }
        if a.widgets.borrow().is_empty() {
            a.body
                .append(&gtk::Label::new(Some("Нет доступных пунктов")));
        }
        let previous = a.announced.replace(Some(parent));
        if previous != Some(parent) {
            if let Some(old) = previous
                && old != 0
            {
                self.event(a, a.token.get(), old, "closed");
            }
            if previous.is_none() {
                self.event(a, a.token.get(), 0, "opened");
            }
            if parent != 0 {
                self.event(a, a.token.get(), parent, "opened");
            }
        }
        let target = {
            let widgets = a.widgets.borrow();
            widgets
                .iter()
                .find(|(r, b)| Some(r.id) == focus && b.is_sensitive())
                .or_else(|| widgets.iter().find(|(_, b)| b.is_sensitive()))
                .map(|(_, b)| b.downgrade())
        };
        if let Some(target) = target {
            glib::idle_add_local_once(move || {
                if let Some(b) = target.upgrade()
                    && b.is_mapped()
                {
                    b.grab_focus();
                }
            });
        }
    }
}
