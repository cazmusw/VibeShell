use super::*;

impl Inner {
    pub(super) fn update(
        self: &Rc<Self>,
        items: Vec<Item>,
        image: impl Fn(&Item, i32) -> gtk::Widget,
        before_rebuild: impl FnOnce(),
    ) {
        let show_utilities = self.config.borrow().show_utilities || items.is_empty();
        let same = !self.icons_changed.replace(false)
            && self.layout_revision.get() > 0
            && self.trash_button.borrow().is_some() == show_utilities
            && self
                .buttons
                .borrow()
                .iter()
                .map(|b| (b.id.as_str(), b.pinned.get(), &b.custom_icon))
                .eq(items
                    .iter()
                    .map(|i| (i.id.as_str(), i.pinned, &i.custom_icon)));
        if !same {
            self.edge_abort();
            self.save_anchor();
            self.hover_id.take();
            // Popovers must be detached while their old anchor is still alive.
            before_rebuild();
            while let Some(child) = self.items.first_child() {
                self.items.remove(&child);
            }
            while let Some(child) = self.tail.first_child() {
                self.tail.remove(&child);
            }
            self.trash_button.borrow_mut().take();
            self.buttons.borrow_mut().clear();
            self.layout_revision.set(self.layout_revision.get() + 1);
            let divider = dock_model::divider_index(items.iter().map(|item| item.pinned));
            for (index, item) in items.iter().enumerate() {
                if divider == Some(index) {
                    self.items.append(&self.divider_slot);
                }
                let button = gtk::Button::new();
                button.add_css_class("dock-item");
                button.set_overflow(gtk::Overflow::Visible);
                let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
                col.set_overflow(gtk::Overflow::Visible);
                let size = self.actual_size.get() as i32;
                let icon = ZoomIcon::new(&image(item, 80), size);
                icon.set_halign(gtk::Align::Center);
                let indicator = Indicator::new();
                col.append(&icon);
                col.append(&indicator.area);
                let overlay = gtk::Overlay::new();
                overlay.set_overflow(gtk::Overflow::Visible);
                overlay.set_child(Some(&col));
                let attention_badge = gtk::Label::builder()
                    .label("!")
                    .accessible_role(gtk::AccessibleRole::Presentation)
                    .can_target(false)
                    .halign(gtk::Align::End)
                    .valign(gtk::Align::Start)
                    .visible(false)
                    .build();
                attention_badge.add_css_class("dock-attention-badge");
                overlay.add_overlay(&attention_badge);
                button.set_child(Some(&overlay));
                let id = item.id.clone();
                let weak = Rc::downgrade(self);
                button.connect_clicked(move |_| {
                    if let Some(i) = weak.upgrade() {
                        i.emit(Action::Activate(id.clone()));
                    }
                });
                let right = gtk::GestureClick::new();
                right.set_button(3);
                let id = item.id.clone();
                let weak = Rc::downgrade(self);
                let b = button.downgrade();
                right.connect_pressed(move |_, _, _, _| {
                    if let (Some(i), Some(b)) = (weak.upgrade(), b.upgrade()) {
                        i.emit(Action::Menu(id.clone(), b));
                    }
                });
                button.add_controller(right);
                let keys = gtk::EventControllerKey::new();
                let id = item.id.clone();
                let weak = Rc::downgrade(self);
                keys.connect_key_pressed(move |keys, key, _, modifiers| {
                    if let Some(i) = weak.upgrade()
                        && i.config.borrow().hover.cards_enabled
                        && key
                            == match i.config.borrow().edge {
                                DockEdge::Bottom => gdk::Key::Up,
                                DockEdge::Left => gdk::Key::Right,
                                DockEdge::Right => gdk::Key::Left,
                            }
                        && let Some(button) = keys.widget().and_downcast::<gtk::Button>()
                    {
                        i.emit(Action::FocusCards(id.clone(), button));
                        return glib::Propagation::Stop;
                    }
                    if (key == gdk::Key::Menu
                        || key == gdk::Key::F10
                            && modifiers.contains(gdk::ModifierType::SHIFT_MASK))
                        && let Some(i) = weak.upgrade()
                        && let Some(button) = keys.widget().and_downcast::<gtk::Button>()
                    {
                        i.emit(Action::Menu(id.clone(), button));
                        return glib::Propagation::Stop;
                    }
                    glib::Propagation::Proceed
                });
                button.add_controller(keys);
                let source = gtk::DragSource::new();
                source.set_actions(gdk::DragAction::MOVE);
                source.set_propagation_phase(gtk::PropagationPhase::Capture);
                let id = item.id.clone();
                let weak = Rc::downgrade(self);
                source.connect_prepare(move |_, _, _| {
                    let i = weak.upgrade()?;
                    if !i.editable.get()
                        || !i
                            .buttons
                            .borrow()
                            .iter()
                            .any(|b| b.id == id && b.pinned.get())
                    {
                        return None;
                    }
                    Some(gdk::ContentProvider::for_value(
                        &format!("mosaic-pin:{id}").to_value(),
                    ))
                });
                let weak = Rc::downgrade(self);
                let icon_widget = icon.downgrade();
                source.connect_drag_begin(move |source, _| {
                    if let Some(icon) = icon_widget.upgrade() {
                        let preview = gtk::WidgetPaintable::new(Some(&icon));
                        source.set_icon(Some(&preview), icon.width() / 2, icon.height() / 2);
                    }
                    if let Some(i) = weak.upgrade() {
                        i.emit(Action::CancelHover);
                        i.event(Event::Drag(true));
                    }
                });
                let weak = Rc::downgrade(self);
                source.connect_drag_end(move |_, _, _| {
                    if let Some(i) = weak.upgrade() {
                        i.event(Event::Drag(false));
                    }
                });
                button.add_controller(source);
                let slot = ZoomIcon::slot(&button);
                self.items.append(&slot);
                let button = Button {
                    attention_badge,
                    attention_since: Cell::new(None),
                    id: item.id.clone(),
                    custom_icon: item.custom_icon.clone(),
                    button,
                    slot,
                    icon,
                    indicator,
                    content: col,
                    pinned: Cell::new(item.pinned),
                };
                button.set_edge(self.config.borrow().edge);
                self.buttons.borrow_mut().push(button);
            }
            if show_utilities {
                self.append_trash_button();
                let grid = gtk::Button::with_label("▦");
                grid.add_css_class("dock-grid");
                grid.set_tooltip_text(Some("Приложения"));
                grid.update_property(&[gtk::accessible::Property::Label("Приложения")]);
                let weak = Rc::downgrade(self);
                grid.connect_clicked(move |_| {
                    if let Some(i) = weak.upgrade() {
                        i.emit(Action::Applications);
                    }
                });
                self.tail.append(&grid);
                self.items.append(&self.tail_slot);
            }
            self.resize();
        }
        let mut attention_changed = false;
        let cards_enabled = self.config.borrow().hover.cards_enabled;
        for (button, item) in self.buttons.borrow().iter().zip(&items) {
            button.pinned.set(item.pinned);
            let mut description = if item.windows == 0 {
                item.name.clone()
            } else {
                format!("{}\nОкон: {}", item.name, item.windows)
            };
            if item.attention {
                description.push_str("\nНовое уведомление");
            }
            if item.attention != button.attention_since.get().is_some() {
                button
                    .attention_since
                    .set(item.attention.then(|| self.now()));
                button.attention_badge.set_visible(item.attention);
                attention_changed = true;
            }
            let show_tooltip = !cards_enabled || item.windows == 0;
            button
                .button
                .set_tooltip_text(show_tooltip.then_some(description.as_str()));
            button
                .button
                .update_property(&[gtk::accessible::Property::Label(&description)]);
            if item.active {
                button.button.add_css_class("active");
            } else {
                button.button.remove_css_class("active");
            }
            button
                .indicator
                .area
                .set_visible(self.config.borrow().show_running_indicators);
            button.indicator.update(item.windows, item.pending);
        }
        if attention_changed || !same {
            self.kick();
        }
    }
}
