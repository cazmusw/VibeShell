use super::*;

impl Tray {
    pub fn attach(self: &Rc<Self>, container: &gtk::Box, monitor: &gdk::Monitor) {
        let inline = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let hidden = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let scroll = gtk::ScrolledWindow::builder()
            .width_request(220)
            .max_content_height(list_height(monitor))
            .propagate_natural_height(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&hidden)
            .build();
        let popup = gtk::Popover::builder()
            .position(gtk::PositionType::Bottom)
            .autohide(true)
            .child(&scroll)
            .build();
        crate::shell_style::panel_popup(&popup);
        hidden.add_css_class("tray-list");
        let more = gtk::MenuButton::builder()
            .icon_name("pan-up-symbolic")
            .tooltip_text("Ещё значки")
            .popover(&popup)
            .visible(false)
            .build();
        more.add_css_class("panel-tray-more");
        more.update_property(&[gtk::accessible::Property::Label("Ещё значки")]);
        popup.connect_map(|popup| {
            if let Some(panel) = popup.root().and_downcast::<gtk::ApplicationWindow>() {
                panel.set_keyboard_mode(KeyboardMode::Exclusive);
            }
        });
        let weak = Rc::downgrade(&self.menus);
        let hidden_ref = hidden.downgrade();
        popup.connect_unmap(move |popup| {
            if let Some(m) = weak.upgrade()
                && let Some(hidden) = hidden_ref.upgrade()
            {
                m.close_container(&hidden);
            }
            if let Some(panel) = popup.root().and_downcast::<gtk::ApplicationWindow>() {
                panel.set_keyboard_mode(KeyboardMode::None);
            }
        });
        let weak = Rc::downgrade(&self.menus);
        container.connect_unmap(move |container| {
            if let Some(m) = weak.upgrade() {
                m.close_container(container);
            }
        });
        container.append(&inline);
        container.append(&more);
        self.targets.borrow_mut().push(Target {
            container: container.downgrade(),
            inline: inline.downgrade(),
            hidden: hidden.downgrade(),
            more: more.downgrade(),
            popup: popup.downgrade(),
            monitor: monitor.clone(),
            buttons: RefCell::new(Vec::new()),
            geometry_handler: None,
        });
        let weak = Rc::downgrade(self);
        let scroll = scroll.downgrade();
        let handler = monitor.connect_geometry_notify(move |monitor| {
            if let Some(scroll) = scroll.upgrade() {
                scroll.set_max_content_height(list_height(monitor));
                if let Some(tray) = weak.upgrade() {
                    tray.render();
                }
            }
        });
        if let Some(target) = self.targets.borrow_mut().last_mut() {
            target.geometry_handler = Some(handler);
        }
        self.render();
    }
}

impl Tray {
    pub fn set_compact(self: &Rc<Self>, compact: bool) {
        if self.compact.replace(compact) != compact {
            self.close_popovers();
            self.render();
        }
    }

    pub(super) fn render(self: &Rc<Self>) {
        let items: Vec<_> = self
            .items
            .borrow()
            .iter()
            .filter(|i| self.available.get() && i.status != "Passive")
            .cloned()
            .collect();
        let keys: Vec<_> = items.iter().map(|i| i.key.clone()).collect();
        self.menus.sync_visible(&keys);
        self.targets
            .borrow_mut()
            .retain(|t| t.container.upgrade().is_some());
        for target in self.targets.borrow().iter() {
            let (Some(inline), Some(hidden), Some(more), Some(popup)) = (
                target.inline.upgrade(),
                target.hidden.upgrade(),
                target.more.upgrade(),
                target.popup.upgrade(),
            ) else {
                continue;
            };
            let mut old: std::collections::HashMap<_, _> =
                std::mem::take(&mut *target.buttons.borrow_mut())
                    .into_iter()
                    .map(|r| (r.key.clone(), r))
                    .collect();
            // Remove disappeared items before replacing metadata on survivors.
            let removed: Vec<_> = old.keys().filter(|k| !keys.contains(k)).cloned().collect();
            for key in removed {
                if let Some(r) = old.remove(&key) {
                    remove_button(&r.button);
                }
            }
            if let Some(note) = inline
                .first_child()
                .filter(|widget| widget.is::<gtk::Label>())
            {
                inline.remove(&note);
            }
            if !self.available.get() {
                popup.popdown();
                more.set_visible(false);
                let note = gtk::Label::new(Some("?"));
                note.set_tooltip_text(Some("Системный трей недоступен"));
                inline.append(&note);
                continue;
            }
            let mut rendered = Vec::with_capacity(items.len());
            for item in &items {
                let mut r = old
                    .remove(&item.key)
                    .unwrap_or_else(|| self.create(&item.key));
                r.attention = item.status == "NeedsAttention";
                if r.attention {
                    r.button.add_css_class("attention");
                } else {
                    r.button.remove_css_class("attention");
                }
                r.tooltip = item.tooltip.clone();
                let title = if !item.title.trim().is_empty() {
                    &item.title
                } else if !item.tooltip.trim().is_empty() {
                    &item.tooltip
                } else {
                    &item.key
                };
                r.label.set_text(title);
                r.button.set_tooltip_text(Some(&item.tooltip));
                r.button
                    .update_property(&[gtk::accessible::Property::Label(title)]);
                r.has_icon = false;
                if let Some(display) = gdk::Display::default()
                    && !item.icon_name.is_empty()
                    && gtk::IconTheme::for_display(&display).has_icon(&item.icon_name)
                {
                    r.image.set_icon_name(Some(&item.icon_name));
                    r.has_icon = true;
                } else if (1..=256).contains(&item.width)
                    && (1..=256).contains(&item.height)
                    && item.pixels.len() == item.width as usize * item.height as usize * 4
                {
                    let bytes = glib::Bytes::from_owned(item.pixels.clone());
                    let texture = gdk::MemoryTexture::new(
                        item.width,
                        item.height,
                        gdk::MemoryFormat::R8g8b8a8,
                        &bytes,
                        item.width as usize * 4,
                    );
                    r.image.set_paintable(Some(&texture));
                    r.has_icon = true;
                } else {
                    r.image
                        .set_icon_name(Some("application-x-executable-symbolic"));
                }
                rendered.push(r);
            }
            // Leave room for the shell menu, clocks, settings and panel spacing.
            let budget = (target.monitor.geometry().width() - 320).max(40);
            let widths: Vec<_> = rendered
                .iter()
                .map(|r| (r.image.measure(gtk::Orientation::Horizontal, -1).1 + 12).max(34) + 2)
                .collect();
            let visible = if widths.iter().sum::<i32>() <= budget {
                widths.len()
            } else {
                let mut remaining = budget - 40;
                widths
                    .iter()
                    .take_while(|width| {
                        remaining -= **width;
                        remaining >= 0
                    })
                    .count()
            };
            let visible = if self.compact.get() {
                visible.min(2)
            } else {
                visible
            };
            if rendered[visible..].iter().any(|row| row.attention) {
                more.add_css_class("attention");
            } else {
                more.remove_css_class("attention");
            }
            let mut after_inline: Option<gtk::Button> = None;
            let mut after_hidden: Option<gtk::Button> = None;
            for (index, row) in rendered.iter().enumerate() {
                let (parent, after) = if index < visible {
                    (&inline, &mut after_inline)
                } else {
                    (&hidden, &mut after_hidden)
                };
                row.label.set_visible(index >= visible);
                if row.button.parent().as_ref() != Some(parent.upcast_ref()) {
                    remove_button(&row.button);
                    parent.append(&row.button);
                }
                parent.reorder_child_after(&row.button, after.as_ref());
                *after = Some(row.button.clone());
            }
            if visible == rendered.len() {
                popup.popdown();
            }
            more.set_visible(visible < rendered.len());
            *target.buttons.borrow_mut() = rendered;
        }
    }
}
