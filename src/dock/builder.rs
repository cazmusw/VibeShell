use super::*;

impl Dock {
    pub fn new(app: &gtk::Application, monitor: Option<&gdk::Monitor>) -> Self {
        let window = gtk::ApplicationWindow::builder().application(app).build();
        window.add_css_class("mosaic-dock");
        window.init_layer_shell();
        window.set_namespace(Some("mosaic-dock"));
        window.set_layer(Layer::Top);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_anchor(Edge::Bottom, true);
        window.set_margin(Edge::Bottom, settings::Dock::default().bottom_margin as i32);
        window.auto_exclusive_zone_enable();
        let trigger = gtk::ApplicationWindow::builder().application(app).build();
        trigger.add_css_class("dock-trigger");
        trigger.init_layer_shell();
        trigger.set_namespace(Some("mosaic-dock-edge"));
        trigger.set_layer(Layer::Top);
        trigger.set_keyboard_mode(KeyboardMode::None);
        trigger.set_anchor(Edge::Bottom, true);
        trigger.set_exclusive_zone(0);
        // An empty transparent widget has no render node and GTK never attaches
        // a buffer. A transparent Cairo node makes this layer surface map.
        let edge_paint = gtk::DrawingArea::new();
        edge_paint.set_content_height(2);
        edge_paint.set_content_width(1);
        edge_paint.set_draw_func(|_, context, _, _| {
            context.set_source_rgba(0., 0., 0., 0.);
            let _ = context.paint();
        });
        trigger.set_child(Some(&edge_paint));
        trigger.set_default_size(200, 2);
        let monitor_size = monitor.map_or((1280, 720), |monitor| {
            let geometry = monitor.geometry();
            (geometry.width(), geometry.height())
        });
        if let Some(m) = monitor {
            window.set_monitor(Some(m));
            trigger.set_monitor(Some(m));
        }
        let root = gtk::Overlay::new();
        let background = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        spacer.set_vexpand(true);
        background.append(&spacer);
        let surface = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        surface.add_css_class("dock-surface");
        surface.set_can_target(false);
        // React to the GTK allocation, which can arrive after the Wayland resize.
        let allocation = gtk::DrawingArea::new();
        allocation.add_css_class("dock-surface-rim");
        allocation.set_hexpand(true);
        allocation.set_vexpand(true);
        allocation.set_can_target(false);
        surface.append(&allocation);
        let body = ZoomIcon::backdrop(&surface);
        body.set_height_request(80);
        body.set_margin_start(16);
        body.set_margin_end(16);
        background.append(&body);
        // Static room for the lower outline animation. The layer margin and
        // its native edge trigger remain at the configured screen distance.
        let outward_spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        outward_spacer.set_can_target(false);
        background.append(&outward_spacer);
        root.set_child(Some(&background));
        let items = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let divider = gtk::Separator::new(gtk::Orientation::Vertical);
        divider.add_css_class("dock-app-divider");
        divider.set_can_target(false);
        divider.set_valign(gtk::Align::Center);
        divider.set_size_request(1, 32);
        let divider_slot = ZoomIcon::slot(&divider);
        divider_slot.set_can_target(false);
        let tail = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let tail_slot = ZoomIcon::slot(&tail);
        items.set_margin_top(26);
        items.set_margin_bottom(8);
        items.set_margin_start(24);
        items.set_margin_end(24);
        items.set_overflow(gtk::Overflow::Visible);
        let viewport = gtk::Viewport::builder()
            .child(&items)
            .scroll_to_focus(false)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(true)
            .max_content_width((monitor_size.0 - 24).max(1))
            .child(&viewport)
            .build();
        scroll.add_css_class("dock-scroll");
        root.add_overlay(&scroll);
        root.set_measure_overlay(&scroll, true);
        root.set_clip_overlay(&scroll, false);
        let hint = || {
            let label = gtk::Label::new(None);
            label.add_css_class("dock-overflow-hint");
            label.set_can_target(false);
            label.set_focusable(false);
            label.set_direction(gtk::TextDirection::Ltr);
            label.set_visible(false);
            root.add_overlay(&label);
            label
        };
        let leading_hint = hint();
        let trailing_hint = hint();
        window.set_child(Some(&root));
        let inner = Rc::new(Inner {
            window,
            trigger,
            root,
            background,
            spacer,
            outward_spacer,
            edge_paint,
            body,
            items,
            divider,
            divider_slot,
            tail,
            tail_slot,
            scroll,
            viewport,
            leading_hint,
            trailing_hint,
            manual_scrolling: Cell::new(false),
            edge_shift: Cell::new(0.),
            buttons: RefCell::new(Vec::new()),
            trash_button: RefCell::new(None),
            trash_state: Cell::new(TrashState::Unavailable),
            callback: RefCell::new(None),
            config: RefCell::new(settings::Dock::default()),
            reduced: Cell::new(false),
            attention_speed: Cell::new(100),
            attention_layout: RefCell::default(),
            deferred_attention: RefCell::default(),
            attention_wake: RefCell::default(),
            editable: Cell::new(true),
            available: Cell::new(monitor.is_some()),
            model: RefCell::new(AutoHide::new(false, 150, 700, 0)),
            start: Instant::now(),
            timer: RefCell::new(None),
            timer_deadline: Cell::new(None),
            tick: RefCell::new(None),
            settle: Cell::new(0),
            pointer: Cell::new(None),
            pointer_xy: Cell::new(None),
            edge_hold: RefCell::default(),
            anchor: RefCell::default(),
            hover_id: RefCell::default(),
            press: RefCell::default(),
            pointer_hold: RefCell::default(),
            preview: RefCell::default(),
            hover: RefCell::default(),
            frames: Cell::new(0),
            layout_revision: Cell::new(0),
            icons_changed: Cell::new(false),
            actual_size: Cell::new(48),
            monitor_size: Cell::new(monitor_size),
        });
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(&inner);
        motion.connect_enter(move |_, x, y| {
            if let Some(i) = weak.upgrade() {
                i.pointer_at(Some((x, y)));
                i.edge_cancel();
                i.event(Event::Enter);
                i.refresh_hit();
                i.pointer.set(Some(i.along_axis(x, y)));
                i.schedule_hover();
                i.edge_update();
            }
        });
        let weak = Rc::downgrade(&inner);
        motion.connect_motion(move |_, x, y| {
            if let Some(i) = weak.upgrade() {
                i.pointer_at(Some((x, y)));
                i.refresh_hit();
                let axis = Some(i.along_axis(x, y));
                if i.pointer.replace(axis) != axis {
                    i.schedule_hover();
                }
                i.edge_update();
            }
        });
        let weak = Rc::downgrade(&inner);
        motion.connect_leave(move |_| {
            if let Some(i) = weak.upgrade() {
                i.edge_departure();
            }
        });
        inner.root.add_controller(motion);
        let edge = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(&inner);
        edge.connect_enter(move |_, _, _| {
            if let Some(i) = weak.upgrade() {
                i.event(Event::EdgeEnter);
            }
        });
        let weak = Rc::downgrade(&inner);
        edge.connect_leave(move |_| {
            if let Some(i) = weak.upgrade() {
                i.event(Event::EdgeLeave);
            }
        });
        inner.trigger.add_controller(edge);
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&inner);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(i) = weak.upgrade() {
                    i.set_keyboard_focus(false);
                    i.event(Event::Keyboard(false));
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        inner.window.add_controller(keys);
        // A non-claiming native capture controller protects every pointer
        // sequence, including grid/trash and GTK's own scrollbar gesture.
        // The separate GestureClick below still owns only app activation.
        let pointer_hold = gtk::EventControllerLegacy::new();
        pointer_hold.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&inner);
        pointer_hold.connect_event(move |_, event| {
            if let Some(i) = weak.upgrade() {
                i.observe_pointer_hold(event);
            }
            glib::Propagation::Proceed
        });
        inner.window.add_controller(pointer_hold);
        let click = gtk::GestureClick::new();
        click.set_button(0);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&inner);
        click.connect_pressed(move |_, _, x, y| {
            if let Some(i) = weak.upgrade() {
                if i.scrollbar_bounds(&i.root).is_some_and(|r| {
                    r.contains_point(&gtk::graphene::Point::new(x as f32, y as f32))
                }) {
                    i.manual_scroll();
                }
                *i.press.borrow_mut() = i.hit(x, y);
            }
        });
        let weak = Rc::downgrade(&inner);
        click.connect_released(move |gesture, _, x, y| {
            if let Some(i) = weak.upgrade() {
                i.outside_click(gesture, x, y);
                i.resume_attention();
            }
        });
        let weak = Rc::downgrade(&inner);
        click.connect_cancel(move |_, _| {
            if let Some(i) = weak.upgrade() {
                i.press.take();
                i.resume_attention();
            }
        });
        inner.root.add_controller(click);
        let weak = Rc::downgrade(&inner);
        inner.scroll.hadjustment().connect_value_changed(move |_| {
            if let Some(i) = weak.upgrade() {
                i.kick();
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.scroll.vadjustment().connect_value_changed(move |_| {
            if let Some(i) = weak.upgrade() {
                i.kick();
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.root.connect_map(move |_| {
            if let Some(i) = weak.upgrade() {
                i.kick();
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.root.connect_unmap(move |_| {
            if let Some(i) = weak.upgrade() {
                i.edge_cancel();
                i.pointer.set(None);
                i.pointer_at(None);
                i.anchor.take();
                i.press.take();
                i.pointer_hold.borrow_mut().cancel();
                i.resume_attention();
                i.hover_id.take();
                i.reset_hover();
            }
        });
        let weak = Rc::downgrade(&inner);
        allocation.connect_resize(move |_, _, _| {
            if let Some(i) = weak.upgrade() {
                i.kick();
            }
        });
        inner.layout_scroll_hints();
        let edge = Rc::downgrade(&inner);
        let pitch = Rc::downgrade(&inner);
        let manual = Rc::downgrade(&inner);
        install_axis_scroll(
            &inner.root,
            &inner.scroll,
            move || {
                edge.upgrade()
                    .is_some_and(|i| !i.config.borrow().edge.vertical())
            },
            move || pitch.upgrade().map_or(1., |i| i.slot_pitch()),
            move || {
                if let Some(i) = manual.upgrade() {
                    i.manual_scroll();
                    i.kick();
                }
            },
        );
        inner.install_pin_drop();
        inner.install_file_drop();
        Self(inner)
    }
}
