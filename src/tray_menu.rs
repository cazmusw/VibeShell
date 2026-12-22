//! Native DBusMenu presentation; no synchronous IPC or global coordinates.

mod presentation;
mod transport;

use crate::{
    menu_model::{MenuRow, RowWire},
    tray_backend::{API, PATH},
};
use glib::variant::ToVariant;
use gtk::{gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{KeyboardMode, LayerShell};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
type Fallback = Box<dyn Fn(&str, &gtk::Button)>;
struct Active {
    id: u64,
    key: String,
    anchor: glib::WeakRef<gtk::Button>,
    panel: glib::WeakRef<gtk::ApplicationWindow>,
    previous: KeyboardMode,
    popup: gtk::Popover,
    body: gtk::Box,
    token: Cell<u64>,
    revision: Cell<u32>,
    parent: Cell<i32>,
    loading: Cell<bool>,
    error: RefCell<String>,
    rows: RefCell<Vec<MenuRow>>,
    widgets: RefCell<Vec<(MenuRow, gtk::Button)>>,
    announced: Cell<Option<i32>>,
}
#[derive(serde::Serialize)]
pub struct RowInfo {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub toggle_type: String,
    pub toggle_state: i32,
    pub submenu: bool,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub hovered: bool,
    pub mapped: bool,
}
#[derive(serde::Serialize)]
pub struct Info {
    pub open: bool,
    pub key: String,
    pub parent: i32,
    pub token: u64,
    pub revision: u32,
    pub loading: bool,
    pub error: String,
    pub keyboard_grabbed: bool,
    pub rows: Vec<RowInfo>,
}
pub struct Manager {
    conn: RefCell<Option<gio::DBusConnection>>,
    active: RefCell<Option<Rc<Active>>>,
    last_panel: RefCell<glib::WeakRef<gtk::ApplicationWindow>>,
    serial: Rc<Cell<u64>>,
    last_error: Rc<RefCell<String>>,
    pending: Cell<bool>,
    queued: RefCell<Option<(u64, i32, bool)>>,
    fallback: RefCell<Option<Fallback>>,
}
impl Manager {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            conn: RefCell::new(None),
            active: RefCell::new(None),
            last_panel: RefCell::new(glib::WeakRef::new()),
            serial: Rc::new(Cell::new(0)),
            last_error: Rc::new(RefCell::new(String::new())),
            pending: Cell::new(false),
            queued: RefCell::new(None),
            fallback: RefCell::new(None),
        })
    }
    pub fn connect(&self, conn: &gio::DBusConnection) {
        *self.conn.borrow_mut() = Some(conn.clone());
    }
    pub fn fallback(&self, f: impl Fn(&str, &gtk::Button) + 'static) {
        *self.fallback.borrow_mut() = Some(Box::new(f));
    }
    fn current(&self, id: u64) -> Option<Rc<Active>> {
        self.active.borrow().clone().filter(|a| a.id == id)
    }
    pub fn close(&self) {
        self.serial.set(self.serial.get() + 1);
        self.queued.borrow_mut().take();
        let active = self.active.borrow_mut().take();
        if let Some(a) = active {
            if let Some(parent) = a.announced.get() {
                if parent != 0 {
                    self.event(&a, a.token.get(), parent, "closed");
                }
                self.event(&a, a.token.get(), 0, "closed");
            }
            if let Some(panel) = a.panel.upgrade() {
                panel.set_keyboard_mode(a.previous);
            }
            a.popup.popdown();
            a.popup.unparent();
        }
    }
    pub fn close_anchor(&self, button: &gtk::Button) {
        let matches = self
            .active
            .borrow()
            .as_ref()
            .and_then(|active| active.anchor.upgrade())
            .is_some_and(|anchor| anchor == *button);
        if matches {
            self.close();
        }
    }
    pub fn close_container(&self, container: &gtk::Box) {
        let matches = self
            .active
            .borrow()
            .as_ref()
            .and_then(|a| a.anchor.upgrade())
            .is_some_and(|b| b.is_ancestor(container));
        if matches {
            self.close();
        }
    }
    pub fn sync_visible(&self, keys: &[String]) {
        if self.active.borrow().as_ref().is_some_and(|a| {
            !keys.contains(&a.key) || a.anchor.upgrade().is_none_or(|b| !b.is_mapped())
        }) {
            self.close();
        }
    }
    pub fn changed(self: &Rc<Self>, key: &str) {
        let active = self.active.borrow().clone();
        if let Some(a) = active
            && a.key == key
        {
            self.load(a.id, a.parent.get(), false);
        }
    }
    pub fn open(self: &Rc<Self>, key: &str, anchor: &gtk::Button) {
        self.close();
        self.last_error.borrow_mut().clear();
        let Some(panel) = anchor.root().and_downcast::<gtk::ApplicationWindow>() else {
            return;
        };
        if !anchor.is_mapped() {
            return;
        }
        let popup = gtk::Popover::new();
        crate::shell_style::panel_popup(&popup);
        popup.set_position(gtk::PositionType::Bottom);
        popup.set_autohide(true);
        popup.set_focusable(true);
        popup.set_parent(anchor);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 2);
        body.add_css_class("tray-commands");
        let height = gtk::prelude::WidgetExt::display(&panel)
            .monitor_at_surface(&panel.surface().expect("mapped panel surface"))
            .map(|m| (m.geometry().height() - 48).clamp(80, 640))
            .unwrap_or(480);
        let width = gtk::prelude::WidgetExt::display(&panel)
            .monitor_at_surface(&panel.surface().expect("mapped panel surface"))
            .map(|m| (m.geometry().width() - 24).clamp(80, 280))
            .unwrap_or(280);
        let scroll = gtk::ScrolledWindow::builder()
            .width_request(width)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .min_content_width(240)
            .max_content_height(height)
            .propagate_natural_height(true)
            .child(&body)
            .build();
        popup.set_child(Some(&scroll));
        let id = self.serial.get();
        let previous = panel.keyboard_mode();
        *self.last_panel.borrow_mut() = panel.downgrade();
        let active = Rc::new(Active {
            id,
            key: key.into(),
            anchor: anchor.downgrade(),
            panel: panel.downgrade(),
            previous,
            popup: popup.clone(),
            body,
            token: Cell::new(0),
            revision: Cell::new(0),
            parent: Cell::new(0),
            loading: Cell::new(true),
            error: RefCell::new(String::new()),
            rows: RefCell::new(Vec::new()),
            widgets: RefCell::new(Vec::new()),
            announced: Cell::new(None),
        });
        *self.active.borrow_mut() = Some(active.clone());
        let weak = Rc::downgrade(self);
        popup.connect_closed(move |_| {
            if let Some(m) = weak.upgrade()
                && m.current(id).is_some()
            {
                m.close();
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(m) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            m.key(key)
        });
        popup.add_controller(keys);
        self.message(&active, "Загрузка меню…");
        self.load(id, 0, true);
    }
    pub fn info(&self) -> Info {
        let keyboard_grabbed = self
            .last_panel
            .borrow()
            .upgrade()
            .is_some_and(|w| w.keyboard_mode() != KeyboardMode::None);
        let mut info = Info {
            open: false,
            key: String::new(),
            parent: 0,
            token: 0,
            revision: 0,
            loading: false,
            error: self.last_error.borrow().clone(),
            keyboard_grabbed,
            rows: Vec::new(),
        };
        if let Some(a) = self.active.borrow().as_ref() {
            info.open = a.popup.is_visible();
            info.key = a.key.clone();
            info.parent = a.parent.get();
            info.token = a.token.get();
            info.revision = a.revision.get();
            info.loading = a.loading.get();
            info.error = a.error.borrow().clone();
            if let Some(surface) = a.popup.surface().and_downcast::<gdk::Popup>() {
                for (r, b) in a.widgets.borrow().iter() {
                    if let Some(rect) = b.compute_bounds(&a.popup) {
                        info.rows.push(RowInfo {
                            id: r.id,
                            label: r.label.clone(),
                            enabled: r.enabled,
                            toggle_type: r.toggle_type.clone(),
                            toggle_state: r.toggle_state,
                            submenu: r.submenu,
                            x: surface.position_x() as f32 + rect.x(),
                            y: surface.position_y() as f32 + rect.y(),
                            width: rect.width(),
                            height: rect.height(),
                            hovered: b.state_flags().contains(gtk::StateFlags::PRELIGHT),
                            mapped: b.is_mapped(),
                        });
                    }
                }
            }
        }
        info
    }
}
