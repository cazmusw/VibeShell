use super::*;

pub(super) struct Indicator {
    pub(super) area: ZoomIcon,
    drawing: gtk::DrawingArea,
    state: Rc<Cell<WindowIndicator>>,
}

impl Indicator {
    pub(super) fn new() -> Self {
        let area = gtk::DrawingArea::builder()
            .accessible_role(gtk::AccessibleRole::Presentation)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .can_target(false)
            .build();
        area.add_css_class("dock-window-indicator");
        let state = Rc::new(Cell::new(WindowIndicator::Empty));
        let drawn = state.clone();
        area.set_draw_func(move |area, context, width, height| {
            let center_x = f64::from(width) / 2.;
            let center_y = f64::from(height) / 2.;
            let position = |offset| {
                if width < height {
                    (center_x, center_y + offset)
                } else {
                    (center_x + offset, center_y)
                }
            };
            context.set_source_color(&area.color());
            match drawn.get() {
                WindowIndicator::Empty => {}
                WindowIndicator::Pending => {
                    context.arc(center_x, center_y, 2.5, 0., std::f64::consts::TAU);
                    context.set_line_width(1.25);
                    let _ = context.stroke();
                }
                WindowIndicator::Dots { count, overflow } => {
                    let span = f64::from(count + u8::from(overflow) - 1) * 8.;
                    for index in 0..count {
                        let (x, y) = position(f64::from(index) * 8. - span / 2.);
                        context.arc(x, y, 2.5, 0., std::f64::consts::TAU);
                        let _ = context.fill();
                    }
                    if overflow {
                        let (x, y) = position(span / 2.);
                        context.move_to(x - 2.5, y);
                        context.line_to(x + 2.5, y);
                        context.move_to(x, y - 2.5);
                        context.line_to(x, y + 2.5);
                        context.set_line_width(2.);
                        let _ = context.stroke();
                    }
                }
            }
        });
        Self {
            area: ZoomIcon::indicator(&area),
            drawing: area,
            state,
        }
    }

    pub(super) fn set_vertical(&self, vertical: bool) {
        let (width, height) = if vertical { (8, 32) } else { (32, 8) };
        self.drawing.set_content_width(width);
        self.drawing.set_content_height(height);
    }

    pub(super) fn update(&self, windows: usize, pending: bool) {
        let next = WindowIndicator::new(windows, pending);
        if self.state.replace(next) != next {
            self.drawing.queue_draw();
        }
    }
}
