use super::*;

impl Inner {
    pub(super) fn append_trash_button(self: &Rc<Self>) {
        let button = gtk::Button::new();
        button.add_css_class("dock-grid");
        button.add_css_class("dock-trash");
        button.add_css_class("mosaic-symbolic");
        Dock::update_trash_button(&button, self.trash_state.get());
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(dock) = weak.upgrade() {
                dock.emit(Action::OpenTrash);
            }
        });
        let right = gtk::GestureClick::new();
        right.set_button(3);
        let weak = Rc::downgrade(self);
        right.connect_released(move |_, _, _, _| {
            if let Some(dock) = weak.upgrade() {
                dock.emit(Action::ConfirmEmptyTrash);
            }
        });
        button.add_controller(right);
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            if (key == gdk::Key::Menu
                || (key == gdk::Key::F10 && modifiers.contains(gdk::ModifierType::SHIFT_MASK)))
                && let Some(dock) = weak.upgrade()
            {
                dock.emit(Action::ConfirmEmptyTrash);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        button.add_controller(keys);
        self.tail.append(&button);
        *self.trash_button.borrow_mut() = Some(button);
    }
    pub(super) fn install_file_drop(self: &Rc<Self>) {
        let format = gdk::ContentFormats::new(&[FILE_DROP_MIME]);
        let target = gtk::DropTargetAsync::new(Some(format), gdk::DragAction::COPY);
        let weak = Rc::downgrade(self);
        target.connect_accept(move |_, drop| {
            weak.upgrade().is_some_and(|i| i.editable.get())
                && drop.actions().contains(gdk::DragAction::COPY)
                && drop.formats().contain_mime_type(FILE_DROP_MIME)
        });
        let weak = Rc::downgrade(self);
        target.connect_drag_enter(move |_, _, _, _| {
            if let Some(i) = weak.upgrade() {
                i.emit(Action::CancelHover);
                i.event(Event::Drag(true));
            }
            gdk::DragAction::COPY
        });
        let weak = Rc::downgrade(self);
        target.connect_drag_leave(move |_, _| {
            if let Some(i) = weak.upgrade() {
                i.event(Event::Drag(false));
            }
        });
        let weak = Rc::downgrade(self);
        target.connect_drop(move |_, drop, x, y| {
            let Some(i) = weak.upgrade() else {
                return false;
            };
            i.event(Event::Drag(false));
            if !i.editable.get() {
                return false;
            }
            let point = gtk::graphene::Point::new(x as f32, y as f32);
            let before = i
                .buttons
                .borrow()
                .iter()
                .find(|b| {
                    b.pinned.get()
                        && b.button
                            .compute_bounds(&i.root)
                            .is_some_and(|rect| rect.contains_point(&point))
                })
                .map(|b| b.id.clone())
                .unwrap_or_default();
            i.emit(Action::DesktopDrop(drop.clone(), before));
            true
        });
        self.root.add_controller(target);

        let edge_motion = gtk::DropControllerMotion::new();
        let weak = Rc::downgrade(self);
        edge_motion.connect_enter(move |motion, _, _| {
            if let Some(i) = weak.upgrade()
                && i.editable.get()
                && motion.drop().is_some_and(|drop| {
                    drop.actions().contains(gdk::DragAction::COPY)
                        && drop.formats().contain_mime_type(FILE_DROP_MIME)
                })
            {
                i.event(Event::EdgeEnter);
            }
        });
        let weak = Rc::downgrade(self);
        edge_motion.connect_leave(move |_| {
            if let Some(i) = weak.upgrade() {
                i.event(Event::EdgeLeave);
            }
        });
        self.trigger.add_controller(edge_motion);
    }

    pub(super) fn install_pin_drop(self: &Rc<Self>) {
        let target = gtk::DropTarget::new(String::static_type(), gdk::DragAction::MOVE);
        let weak = Rc::downgrade(self);
        target.connect_accept(move |_, drop| {
            weak.upgrade().is_some_and(|i| i.editable.get())
                && drop.drag().is_some()
                && drop.actions().contains(gdk::DragAction::MOVE)
                && drop.formats().contains_type(String::static_type())
        });
        let weak = Rc::downgrade(self);
        target.connect_drop(move |_, value, x, y| {
            let Some(i) = weak.upgrade() else {
                return false;
            };
            if !i.editable.get() {
                return false;
            }
            let Ok(payload) = value.get::<String>() else {
                return false;
            };
            let Some(source) = payload.strip_prefix("mosaic-pin:") else {
                return false;
            };
            let before = {
                let buttons = i.buttons.borrow();
                let pins = || buttons.iter().filter(|b| b.pinned.get());
                if !pins().any(|b| b.id == source) {
                    return false;
                }
                let slots = pins().filter_map(|b| {
                    let bounds = b.button.compute_bounds(&i.root)?;
                    Some((
                        b.id.as_str(),
                        i.along_axis(
                            f64::from(bounds.x() + bounds.width() / 2.),
                            f64::from(bounds.y() + bounds.height() / 2.),
                        ),
                    ))
                });
                dock_model::pin_before_at(slots, i.along_axis(x, y)).to_owned()
            };
            let source = source.to_owned();
            let owner = Rc::downgrade(&i);
            // Keep the drag source alive until GTK finishes dispatching the drop.
            glib::idle_add_local_once(move || {
                if let Some(i) = owner.upgrade() {
                    i.event(Event::Drag(false));
                    i.emit(Action::Reorder(source, before));
                }
            });
            true
        });
        self.root.add_controller(target);
    }
}
