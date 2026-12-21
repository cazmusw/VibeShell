mod drops;
mod input;
mod items;
mod layout;
mod motion;
mod visibility;

use crate::{
    dock_model::{self, AutoHide, Event, HoverFrame, HoverMotion, WindowIndicator},
    settings::{self, DockEdge},
    trash::TrashState,
    zoom_icon::ZoomIcon,
};
use gtk::{gdk, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

const EDGE_MARGIN: i32 = 4;

pub struct Item {
    pub id: String,
    pub name: String,
    pub custom_icon: Option<String>,
    pub pinned: bool,
    pub windows: usize,
    pub active: bool,
    pub pending: bool,
}
pub enum Action {
    Activate(String),
    Hover(String, gtk::Button),
    HoverLeave,
    CancelHover,
    Menu(String, gtk::Button),
    Reorder(String, String),
    DesktopDrop(gdk::Drop, String),
    Applications,
    OpenTrash,
    ConfirmEmptyTrash,
}
struct Button {
    id: String,
    custom_icon: Option<String>,
    button: gtk::Button,
    slot: ZoomIcon,
    icon: ZoomIcon,
    indicator: Indicator,
    content: gtk::Box,
    pinned: Cell<bool>,
}
impl Button {
    fn set_edge(&self, edge: DockEdge) {
        self.slot.set_edge(edge);
        self.icon.set_edge(edge);
        self.indicator.set_vertical(edge.vertical());
        self.content.set_orientation(if edge.vertical() {
            gtk::Orientation::Horizontal
        } else {
            gtk::Orientation::Vertical
        });
        self.content.set_halign(match edge {
            DockEdge::Bottom => gtk::Align::Fill,
            DockEdge::Left => gtk::Align::Start,
            DockEdge::Right => gtk::Align::End,
        });
        self.content.set_valign(if edge.vertical() {
            gtk::Align::Center
        } else {
            gtk::Align::End
        });
        if edge == DockEdge::Left {
            self.content
                .reorder_child_after(&self.indicator.area, gtk::Widget::NONE);
        } else {
            self.content
                .reorder_child_after(&self.icon, gtk::Widget::NONE);
        }
    }
}

struct Indicator {
    area: gtk::DrawingArea,
    state: Rc<Cell<WindowIndicator>>,
}

impl Indicator {
    fn new() -> Self {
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
        Self { area, state }
    }

    fn set_vertical(&self, vertical: bool) {
        let (width, height) = if vertical { (8, 32) } else { (32, 8) };
        self.area.set_content_width(width);
        self.area.set_content_height(height);
    }

    fn update(&self, windows: usize, pending: bool) {
        let next = WindowIndicator::new(windows, pending);
        if self.state.replace(next) != next {
            self.area.queue_draw();
        }
    }
}
type Callback = Rc<dyn Fn(Action)>;
pub(crate) const FILE_DROP_MIME: &str = "text/uri-list";
struct Inner {
    window: gtk::ApplicationWindow,
    trigger: gtk::ApplicationWindow,
    root: gtk::Overlay,
    background: gtk::Box,
    spacer: gtk::Box,
    edge_paint: gtk::DrawingArea,
    body: ZoomIcon,
    items: gtk::Box,
    divider: gtk::Separator,
    divider_slot: ZoomIcon,
    tail: gtk::Box,
    tail_slot: ZoomIcon,
    scroll: gtk::ScrolledWindow,
    buttons: RefCell<Vec<Button>>,
    trash_button: RefCell<Option<gtk::Button>>,
    trash_state: Cell<TrashState>,
    callback: RefCell<Option<Callback>>,
    config: RefCell<settings::Dock>,
    reduced: Cell<bool>,
    editable: Cell<bool>,
    available: Cell<bool>,
    model: RefCell<AutoHide>,
    start: Instant,
    timer: RefCell<Option<glib::SourceId>>,
    timer_deadline: Cell<Option<u64>>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
    settle: Cell<u32>,
    pointer: Cell<Option<f64>>,
    hover: RefCell<HoverMotion>,
    frames: Cell<u64>,
    layout_revision: Cell<u64>,
    icons_changed: Cell<bool>,
    actual_size: Cell<u32>,
    monitor_size: Cell<(i32, i32)>,
}
#[derive(Clone)]
pub struct Dock(Rc<Inner>);
impl Dock {
    pub fn new(app: &gtk::Application, monitor: Option<&gdk::Monitor>) -> Self {
        let window = gtk::ApplicationWindow::builder().application(app).build();
        window.add_css_class("mosaic-dock");
        window.init_layer_shell();
        window.set_namespace(Some("mosaic-dock"));
        window.set_layer(Layer::Top);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_anchor(Edge::Bottom, true);
        window.set_margin(Edge::Bottom, EDGE_MARGIN);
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
        allocation.set_hexpand(true);
        allocation.set_vexpand(true);
        allocation.set_can_target(false);
        surface.append(&allocation);
        let body = ZoomIcon::backdrop(&surface);
        body.set_height_request(80);
        body.set_margin_start(16);
        body.set_margin_end(16);
        background.append(&body);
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
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(true)
            .max_content_width((monitor_size.0 - 24).max(1))
            .child(&items)
            .build();
        scroll.add_css_class("dock-scroll");
        root.add_overlay(&scroll);
        root.set_measure_overlay(&scroll, true);
        root.set_clip_overlay(&scroll, false);
        window.set_child(Some(&root));
        let inner = Rc::new(Inner {
            window,
            trigger,
            root,
            background,
            spacer,
            edge_paint,
            body,
            items,
            divider,
            divider_slot,
            tail,
            tail_slot,
            scroll,
            buttons: RefCell::new(Vec::new()),
            trash_button: RefCell::new(None),
            trash_state: Cell::new(TrashState::Unavailable),
            callback: RefCell::new(None),
            config: RefCell::new(settings::Dock::default()),
            reduced: Cell::new(false),
            editable: Cell::new(true),
            available: Cell::new(monitor.is_some()),
            model: RefCell::new(AutoHide::new(false, 150, 700, 0)),
            start: Instant::now(),
            timer: RefCell::new(None),
            timer_deadline: Cell::new(None),
            tick: RefCell::new(None),
            settle: Cell::new(0),
            pointer: Cell::new(None),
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
                i.event(Event::Enter);
                i.pointer.set(Some(i.along_axis(x, y)));
                i.schedule_hover();
            }
        });
        let weak = Rc::downgrade(&inner);
        motion.connect_motion(move |_, x, y| {
            if let Some(i) = weak.upgrade() {
                let axis = Some(i.along_axis(x, y));
                if i.pointer.replace(axis) != axis {
                    i.schedule_hover();
                }
            }
        });
        let weak = Rc::downgrade(&inner);
        motion.connect_leave(move |_| {
            if let Some(i) = weak.upgrade() {
                i.pointer.set(None);
                i.schedule_hover();
                i.event(Event::Leave);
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
                    i.window.set_keyboard_mode(KeyboardMode::None);
                    i.event(Event::Keyboard(false));
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        inner.window.add_controller(keys);
        let click = gtk::GestureClick::new();
        click.set_button(0);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&inner);
        click.connect_released(move |gesture, _, x, y| {
            if let Some(i) = weak.upgrade() {
                i.outside_click(gesture, x, y);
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
                i.pointer.set(None);
                i.reset_hover();
            }
        });
        let weak = Rc::downgrade(&inner);
        allocation.connect_resize(move |_, _, _| {
            if let Some(i) = weak.upgrade() {
                i.kick();
            }
        });
        inner.install_pin_drop();
        inner.install_file_drop();
        Self(inner)
    }
    pub fn window(&self) -> &gtk::ApplicationWindow {
        &self.0.window
    }
    pub fn trigger(&self) -> &gtk::ApplicationWindow {
        &self.0.trigger
    }
    pub fn edge(&self) -> DockEdge {
        self.0.config.borrow().edge
    }
    pub fn popup_position(&self) -> gtk::PositionType {
        match self.edge() {
            DockEdge::Bottom => gtk::PositionType::Top,
            DockEdge::Left => gtk::PositionType::Right,
            DockEdge::Right => gtk::PositionType::Left,
        }
    }
    pub(crate) fn preview_clearance(&self) -> i32 {
        if !self.0.hover_enabled() {
            return 0;
        }
        let config = self.0.config.borrow();
        let growth = self.0.actual_size.get() * config.hover.zoom_percent;
        growth.div_ceil(100) as i32
    }
    pub fn button(&self, id: &str) -> Option<gtk::Button> {
        self.0
            .buttons
            .borrow()
            .iter()
            .find(|b| b.id == id)
            .map(|b| b.button.clone())
    }
    pub fn release_focus(&self) {
        self.0.window.set_keyboard_mode(KeyboardMode::None);
        self.0.event(Event::Keyboard(false));
    }
    pub fn callback(&self, callback: impl Fn(Action) + 'static) {
        *self.0.callback.borrow_mut() = Some(Rc::new(callback));
    }
    pub fn set_monitor(&self, monitor: Option<&gdk::Monitor>) {
        self.release_focus();
        self.0.window.set_visible(false);
        self.0.trigger.set_visible(false);
        self.0.available.set(monitor.is_some());
        self.0.pointer.set(None);
        {
            let mut model = self.0.model.borrow_mut();
            for event in [
                Event::Leave,
                Event::EdgeLeave,
                Event::Menu(false),
                Event::Drag(false),
            ] {
                model.event(event, self.0.now());
            }
        }
        self.0.window.set_monitor(monitor);
        self.0.trigger.set_monitor(monitor);
        if let Some(m) = monitor {
            let geometry = m.geometry();
            self.0
                .monitor_size
                .set((geometry.width(), geometry.height()));
            self.0.resize();
        }
        self.0.schedule_hover();
        self.0.sync();
    }
    pub fn configure(&self, config: &settings::Dock, reduced: bool, editable: bool) {
        let edge_changed = self.0.config.borrow().edge != config.edge;
        *self.0.config.borrow_mut() = config.clone();
        self.0.reduced.set(reduced);
        self.0.editable.set(editable);
        if edge_changed {
            self.0.window.set_keyboard_mode(KeyboardMode::None);
            self.0.window.set_visible(false);
            self.0.trigger.set_visible(false);
            self.0.pointer.set(None);
            let mut model = self.0.model.borrow_mut();
            let now = self.0.now();
            for event in [
                Event::Leave,
                Event::EdgeLeave,
                Event::Drag(false),
                Event::Keyboard(false),
            ] {
                model.event(event, now);
            }
            drop(model);
            self.0.set_edge(config.edge);
        }
        if config.auto_hide {
            self.0.window.set_exclusive_zone(0);
        } else {
            self.0.window.auto_exclusive_zone_enable();
        }
        self.0.model.borrow_mut().configure(
            config.auto_hide,
            config.show_delay_ms,
            config.hide_delay_ms,
            self.0.now(),
        );
        self.0.resize();
        self.0.sync();
        self.0.schedule_hover();
    }
    pub fn fullscreen(&self, value: bool) {
        if self.0.model.borrow().fullscreen != value {
            self.0.event(Event::Fullscreen(value));
            if value {
                self.release_focus();
            }
        }
    }
    pub fn menu(&self, value: bool) {
        self.0.event(Event::Menu(value));
    }
    pub fn show(&self, focus: bool) -> bool {
        if self.0.model.borrow().fullscreen {
            return false;
        }
        self.0.event(Event::Show);
        if focus {
            self.0.window.set_keyboard_mode(KeyboardMode::Exclusive);
            self.0.event(Event::Keyboard(true));
            if let Some(b) = self.0.buttons.borrow().first() {
                b.button.grab_focus();
            }
        }
        true
    }
    pub fn update(
        &self,
        items: Vec<Item>,
        image: impl Fn(&Item, i32) -> gtk::Widget,
        before_rebuild: impl FnOnce(),
    ) {
        self.0.update(items, image, before_rebuild);
    }
    pub fn invalidate_icons(&self) {
        self.0.icons_changed.set(true);
    }
    pub fn set_trash_state(&self, state: TrashState) {
        self.0.trash_state.set(state);
        if let Some(button) = self.0.trash_button.borrow().as_ref() {
            Self::update_trash_button(button, state);
        }
    }
    fn update_trash_button(button: &gtk::Button, state: TrashState) {
        let (icon, text) = match state {
            TrashState::Unavailable => ("user-trash-symbolic", "Корзина недоступна"),
            TrashState::Empty => ("user-trash-symbolic", "Корзина пуста"),
            TrashState::Full => ("user-trash-full-symbolic", "В корзине есть файлы"),
            TrashState::Clearing => ("user-trash-full-symbolic", "Корзина очищается"),
        };
        button.set_icon_name(icon);
        button.set_tooltip_text(Some(text));
        button.update_property(&[gtk::accessible::Property::Label(text)]);
    }
    pub fn info(&self) -> crate::ipc::DockInfo {
        let m = self.0.model.borrow();
        crate::ipc::DockInfo {
            visible: m.visible && self.0.available.get(),
            auto_hide: m.enabled,
            icon_size: self.0.actual_size.get(),
            reduced_motion: self.0.reduced.get(),
            magnification: self.0.config.borrow().magnification,
            animation_active: self.0.tick.borrow().is_some(),
            frames: self.0.frames.get(),
            layout_revision: self.0.layout_revision.get(),
            width: self.0.window.width(),
            height: self.0.window.height(),
            exclusive_zone: self.0.window.exclusive_zone(),
            max_scale: self
                .0
                .buttons
                .borrow()
                .iter()
                .map(|b| b.icon.scale())
                .fold(1., f64::max),
            trigger_mapped: self.0.trigger.is_mapped(),
            trigger_width: self.0.trigger.width(),
            trigger_height: self.0.trigger.height(),
        }
    }
}
