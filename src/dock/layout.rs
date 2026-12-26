use super::*;

impl Inner {
    pub(super) fn along_axis(&self, x: f64, y: f64) -> f64 {
        if self.config.borrow().edge.vertical() {
            y
        } else {
            x
        }
    }
    pub(super) fn set_edge(&self, edge: DockEdge) {
        for (choice, anchor) in [
            (DockEdge::Bottom, Edge::Bottom),
            (DockEdge::Left, Edge::Left),
            (DockEdge::Right, Edge::Right),
        ] {
            self.window.set_anchor(anchor, choice == edge);
            self.window.set_margin(
                anchor,
                if choice != edge {
                    0
                } else if edge.vertical() {
                    SIDE_MARGIN
                } else {
                    self.config.borrow().bottom_margin as i32
                },
            );
            self.trigger.set_anchor(anchor, choice == edge);
        }
        let side = edge.vertical();
        let axis = if side {
            gtk::Orientation::Vertical
        } else {
            gtk::Orientation::Horizontal
        };
        let cross = if side {
            gtk::Orientation::Horizontal
        } else {
            gtk::Orientation::Vertical
        };
        self.items.set_orientation(axis);
        self.tail.set_orientation(axis);
        self.divider_slot.set_edge(edge);
        self.tail_slot.set_edge(edge);
        self.divider.set_orientation(cross);
        self.divider.set_halign(if side {
            gtk::Align::Center
        } else {
            gtk::Align::Fill
        });
        self.divider.set_valign(if side {
            gtk::Align::Fill
        } else {
            gtk::Align::Center
        });
        self.divider
            .set_size_request(if side { 32 } else { 1 }, if side { 1 } else { 32 });
        self.background.set_orientation(cross);
        self.body.set_edge(edge);
        let direction = if side {
            gtk::TextDirection::Ltr
        } else {
            gtk::TextDirection::None
        };
        self.items.set_direction(direction);
        self.background.set_direction(direction);
        self.spacer.set_hexpand(side);
        self.spacer.set_vexpand(!side);
        if edge == DockEdge::Left {
            self.background
                .reorder_child_after(&self.body, gtk::Widget::NONE);
        } else {
            self.background
                .reorder_child_after(&self.spacer, gtk::Widget::NONE);
        }
        self.edge_paint.set_content_width(if side { 2 } else { 1 });
        self.edge_paint.set_content_height(if side { 1 } else { 2 });
        self.scroll.set_hscrollbar_policy(if side {
            gtk::PolicyType::Never
        } else {
            gtk::PolicyType::Automatic
        });
        self.scroll.set_vscrollbar_policy(if side {
            gtk::PolicyType::Automatic
        } else {
            gtk::PolicyType::Never
        });
        self.scroll.set_propagate_natural_width(!side);
        self.scroll.set_propagate_natural_height(side);
        self.layout_scroll_hints();
        self.edge_shift.set(0.);
        for button in self.buttons.borrow().iter() {
            button.set_edge(edge);
        }
    }

    pub(super) fn resize(self: &Rc<Self>) {
        let edge = self.config.borrow().edge;
        let side = edge.vertical();
        let (width, height) = self.monitor_size.get();
        let limit = (if side { height - 32 } else { width } - 24).max(1);
        let divider_space = if self.divider_slot.parent().is_some() {
            12
        } else {
            0
        };
        let size = dock_model::fitting_icon_size(
            self.config.borrow().icon_size,
            self.buttons.borrow().len(),
            (limit - divider_space).max(1) as u32,
        );
        self.actual_size.set(size);
        let strength = f64::from(self.config.borrow().hover.zoom_percent) / 100.;
        let x = ((f64::from(size) * strength / 2.).ceil() as i32) + 4;
        let zoom = (f64::from(size) * strength).ceil() as i32 + 4;
        let config = self.config.borrow();
        let extra = config.padding as i32;
        self.body.set_bottom_radius(config.corner_radius as f32);
        let lower_room = if !side
            && !self.reduced.get()
            && config.magnification
            && (config.hover.zoom_percent > 0 || config.hover.background_percent > 0)
        {
            BOTTOM_ROOM
        } else {
            0
        };
        drop(config);
        self.outward_spacer.set_visible(lower_room > 0);
        self.outward_spacer.set_size_request(-1, lower_room);
        let padding = x + 8 + extra;
        let (left, top, right, bottom) = match edge {
            DockEdge::Bottom => (padding, zoom + extra, padding, 8 + extra + lower_room),
            DockEdge::Left => (8 + extra, padding, zoom + extra, padding),
            DockEdge::Right => (zoom + extra, padding, 8 + extra, padding),
        };
        self.items.set_margin_start(left);
        self.items.set_margin_top(top);
        self.items.set_margin_end(right);
        self.items.set_margin_bottom(bottom);
        self.items.set_spacing(
            self.config.borrow().spacing as i32 + 3 + (size as i32 / 4 + 2 - 14).max(0),
        );
        self.body.set_margin_start(if side { 0 } else { x });
        self.body.set_margin_end(if side { 0 } else { x });
        self.body.set_margin_top(if side { x } else { 0 });
        self.body.set_margin_bottom(if side { x } else { 0 });
        let thickness = size as i32 + 28 + 2 * extra;
        let backdrop_percent = self.config.borrow().hover.background_percent;
        let backdrop_room = (thickness * backdrop_percent as i32 + 99) / 100;
        self.spacer.set_size_request(
            if side { backdrop_room } else { -1 },
            if side { -1 } else { backdrop_room },
        );
        self.body.set_size_request(
            if side { thickness } else { -1 },
            if side { -1 } else { thickness },
        );
        let config = self.config.borrow();
        // The transparent zoom headroom belongs to the layer surface only.
        // The compositor already adds the configured screen margin.
        if config.auto_hide {
            self.window.set_exclusive_zone(0);
        } else if side {
            self.window.auto_exclusive_zone_enable();
        } else {
            self.window
                .set_exclusive_zone(thickness + lower_room + config.window_gap as i32);
        }
        let visual = dock_model::visual_icon_size(size, config.icon_visual_percent);
        for button in self.buttons.borrow().iter() {
            button.icon.set_sizes(size as i32, visual as i32);
            button.icon.set_filter(config.icon_filter);
        }
        drop(config);
        self.scroll.set_min_content_width(-1);
        self.scroll.set_min_content_height(-1);
        self.scroll
            .set_max_content_width(if side { -1 } else { limit });
        self.scroll
            .set_max_content_height(if side { limit } else { -1 });
        let axis = self.items.orientation();
        let length = self.items.measure(axis, -1).1.min(limit).max(1);
        if side {
            self.scroll.set_min_content_height(length);
            let width = self.root.measure(gtk::Orientation::Horizontal, -1).1;
            self.window.set_default_size(width, length);
            self.trigger.set_default_size(2, length);
        } else {
            self.scroll.set_min_content_width(length);
            let height = self.root.measure(gtk::Orientation::Vertical, -1).1;
            self.window.set_default_size(length, height);
            self.trigger.set_default_size(length, 2);
        }
        self.kick();
    }
}
