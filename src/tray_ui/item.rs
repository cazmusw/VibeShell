use super::*;

impl Tray {
    pub(super) fn action(
        self: &Rc<Self>,
        key: &str,
        action: &str,
        delta: i32,
        orientation: &str,
        button: &gtk::Button,
    ) {
        let Some(conn) = self.conn.borrow().clone() else {
            return;
        };
        let weak = Rc::downgrade(self);
        let button = button.downgrade();
        let args = (key, action, delta, orientation).to_variant();
        glib::MainContext::default().spawn_local(async move {
            if tray_backend::call(&conn, API, PATH, API, "Action", args)
                .await
                .is_err()
            {
                if let Some(t) = weak.upgrade() {
                    *t.error.borrow_mut() = "Действие трея не выполнено".into();
                }
                if let Some(b) = button.upgrade() {
                    b.set_tooltip_text(Some("Действие недоступно или приложение не отвечает"));
                }
            }
        });
    }
    pub(super) fn create(self: &Rc<Self>, key: &str) -> Rendered {
        let button = gtk::Button::new();
        button.add_css_class("panel-button");
        button.add_css_class("tray-item");
        let weak = Rc::downgrade(&self.menus);
        button.connect_unmap(move |button| {
            if let Some(menus) = weak.upgrade() {
                menus.close_anchor(button);
            }
        });
        let image = gtk::Image::new();
        image.set_pixel_size(20);
        let label = gtk::Label::new(None);
        label.set_xalign(0.);
        label.set_max_width_chars(22);
        label.set_single_line_mode(true);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_hexpand(true);
        label.set_visible(false);
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        content.append(&image);
        content.append(&label);
        button.set_child(Some(&content));
        let weak = Rc::downgrade(self);
        let id = key.to_owned();
        button.connect_clicked(move |b| {
            if let Some(t) = weak.upgrade() {
                let menu = t
                    .items
                    .borrow()
                    .iter()
                    .find(|i| i.key == id)
                    .is_some_and(|i| i.item_is_menu);
                if menu {
                    t.menus.open(&id, b);
                } else {
                    t.action(&id, "activate", 0, "", b);
                }
            }
        });
        let gesture = gtk::GestureClick::new();
        gesture.set_button(0);
        gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        let id = key.to_owned();
        let b = button.downgrade();
        gesture.connect_pressed(move |g, _, _, _| {
            let action = match g.current_button() {
                2 => "secondary",
                3 => "context",
                _ => return,
            };
            g.set_state(gtk::EventSequenceState::Claimed);
            if let Some(t) = weak.upgrade()
                && let Some(b) = b.upgrade()
            {
                if action == "context" {
                    t.menus.open(&id, &b);
                } else {
                    t.action(&id, action, 0, "", &b);
                }
            }
        });
        button.add_controller(gesture);
        let scroll = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::DISCRETE,
        );
        let weak = Rc::downgrade(self);
        let id = key.to_owned();
        let b = button.downgrade();
        scroll.connect_scroll(move |_, x, y| {
            let (v, axis) = if y.abs() >= x.abs() {
                (y, "vertical")
            } else {
                (x, "horizontal")
            };
            if let Some(t) = weak.upgrade()
                && let Some(b) = b.upgrade()
            {
                t.action(
                    &id,
                    "scroll",
                    (-v * 120.).round().clamp(-32768., 32768.) as i32,
                    axis,
                    &b,
                );
            }
            glib::Propagation::Stop
        });
        button.add_controller(scroll);
        Rendered {
            button,
            image,
            label,
            key: key.into(),
            has_icon: false,
            attention: false,
            tooltip: String::new(),
        }
    }
}
