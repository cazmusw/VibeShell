mod anchor;
mod attention;
mod builder;
mod diagnostics;
mod indicator;

use indicator::Indicator;

mod drops;
mod edge_hold;
mod input;
mod items;
mod layout;
mod motion;
mod scroll;
pub(crate) use scroll::install_axis_scroll;
mod preview_bridge;
mod visibility;

use crate::{
    dock_model::{self, AutoHide, Event, HoverFrame, HoverMotion, WindowIndicator},
    settings::{self, DockEdge},
    trash::TrashState,
    zoom_icon::{BOTTOM_ROOM, BottomProfile, BottomTile, ZoomIcon},
};
use gtk::{gdk, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

const SIDE_MARGIN: i32 = 4;

pub struct Item {
    pub id: String,
    pub name: String,
    pub custom_icon: Option<String>,
    pub pinned: bool,
    pub windows: usize,
    pub active: bool,
    pub pending: bool,
    pub attention: bool,
}
pub enum Action {
    Activate(String),
    Hover(String, gtk::Button),
    FocusCards(String, gtk::Button),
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
    attention_badge: gtk::Label,
    attention_since: Cell<Option<u64>>,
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

type Callback = Rc<dyn Fn(Action)>;
pub(crate) const FILE_DROP_MIME: &str = "text/uri-list";
#[derive(PartialEq, Eq)]
enum PointerToken {
    Button(Option<gdk::Device>, u32),
    Touch(gdk::EventSequence),
}
struct Inner {
    window: gtk::ApplicationWindow,
    trigger: gtk::ApplicationWindow,
    root: gtk::Overlay,
    background: gtk::Box,
    spacer: gtk::Box,
    outward_spacer: gtk::Box,
    edge_paint: gtk::DrawingArea,
    body: ZoomIcon,
    items: gtk::Box,
    divider: gtk::Separator,
    divider_slot: ZoomIcon,
    tail: gtk::Box,
    tail_slot: ZoomIcon,
    scroll: gtk::ScrolledWindow,
    viewport: gtk::Viewport,
    leading_hint: gtk::Label,
    trailing_hint: gtk::Label,
    manual_scrolling: Cell<bool>,
    edge_shift: Cell<f64>,
    buttons: RefCell<Vec<Button>>,
    trash_button: RefCell<Option<gtk::Button>>,
    trash_state: Cell<TrashState>,
    callback: RefCell<Option<Callback>>,
    config: RefCell<settings::Dock>,
    reduced: Cell<bool>,
    attention_speed: Cell<u32>,
    attention_layout: RefCell<crate::desktop::attention::TemporaryLayout>,
    deferred_attention: RefCell<Option<Box<dyn FnOnce()>>>,
    attention_wake: RefCell<Option<(u64, glib::SourceId)>>,
    editable: Cell<bool>,
    available: Cell<bool>,
    model: RefCell<AutoHide>,
    start: Instant,
    timer: RefCell<Option<glib::SourceId>>,
    timer_deadline: Cell<Option<u64>>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
    settle: Cell<u32>,
    pointer: Cell<Option<f64>>,
    pointer_xy: Cell<Option<(f64, f64)>>,
    edge_hold: RefCell<edge_hold::EdgeHold>,
    anchor: RefCell<Option<anchor::Anchor>>,
    hover_id: RefCell<Option<String>>,
    press: RefCell<Option<(String, gtk::Button)>>,
    pointer_hold: RefCell<crate::desktop::attention::PointerHold<PointerToken>>,
    preview: RefCell<Option<(glib::WeakRef<gtk::Popover>, String, i32)>>,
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
        self.0.set_keyboard_focus(false);
        self.0.event(Event::Keyboard(false));
    }
    pub fn callback(&self, callback: impl Fn(Action) + 'static) {
        *self.0.callback.borrow_mut() = Some(Rc::new(callback));
    }
    pub fn set_monitor(&self, monitor: Option<&gdk::Monitor>) {
        self.0.edge_abort();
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
    pub fn configure(
        &self,
        config: &settings::Dock,
        reduced: bool,
        editable: bool,
        animation_percent: u32,
    ) {
        self.0.attention_speed.set(animation_percent);
        let edge_changed = self.0.config.borrow().edge != config.edge;
        if *self.0.config.borrow() != *config || self.0.reduced.get() != reduced {
            self.0.edge_abort();
        }
        *self.0.config.borrow_mut() = config.clone();
        self.0.reduced.set(reduced);
        self.0.editable.set(editable);
        if edge_changed {
            self.0.set_keyboard_focus(false);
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
        if config.edge == DockEdge::Bottom {
            self.0
                .window
                .set_margin(Edge::Bottom, config.bottom_margin as i32);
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
        // Colour and theme changes do not necessarily change widget
        // allocation or hover state. Invalidate the custom painted body even
        // while the pointer is outside and its animation clock is stopped.
        self.0.body.queue_draw();
        self.0.resize();
        self.0.sync();
        self.0.schedule_hover();
    }
    pub fn fullscreen(&self, value: bool) {
        if self.0.model.borrow().fullscreen != value {
            if value {
                self.0.edge_abort();
            }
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
        if !self.0.config.borrow().enabled || self.0.model.borrow().fullscreen {
            return false;
        }
        self.0.event(Event::Show);
        if focus {
            self.0.set_keyboard_focus(true);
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
}
