mod item;
mod layout;

use crate::{
    tray_backend::{self, API, PATH},
    tray_model::{TrayItem, Wire},
};
use glib::variant::ToVariant;
use gtk::{gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{KeyboardMode, LayerShell};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
// Keep the bottom row whole at the default text size, including 2 px gaps.
fn list_height(monitor: &gdk::Monitor) -> i32 {
    let rows = ((monitor.geometry().height() - 64) / 32).clamp(3, 13);
    rows * 32 - 2
}

struct Target {
    container: glib::WeakRef<gtk::Box>,
    inline: glib::WeakRef<gtk::Box>,
    hidden: glib::WeakRef<gtk::Box>,
    more: glib::WeakRef<gtk::MenuButton>,
    popup: glib::WeakRef<gtk::Popover>,
    monitor: gdk::Monitor,
    buttons: RefCell<Vec<Rendered>>,
    geometry_handler: Option<glib::SignalHandlerId>,
}
impl Drop for Target {
    fn drop(&mut self) {
        if let Some(handler) = self.geometry_handler.take() {
            self.monitor.disconnect(handler);
        }
    }
}
struct Rendered {
    button: gtk::Button,
    image: gtk::Image,
    label: gtk::Label,
    key: String,
    has_icon: bool,
    attention: bool,
    tooltip: String,
}
#[derive(serde::Serialize)]
pub struct ButtonInfo {
    connector: String,
    key: String,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    has_icon: bool,
    attention: bool,
    tooltip: String,
    hovered: bool,
    mapped: bool,
    overflow: bool,
}
#[derive(serde::Serialize)]
struct OverflowInfo {
    connector: String,
    hidden_count: usize,
    open: bool,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}
#[derive(serde::Serialize)]
pub struct Info {
    available: bool,
    revision: u64,
    error: String,
    buttons: Vec<ButtonInfo>,
    overflow: Vec<OverflowInfo>,
    menu: crate::tray_menu::Info,
}
pub struct Tray {
    pub menus: Rc<crate::tray_menu::Manager>,
    conn: RefCell<Option<gio::DBusConnection>>,
    subscriptions: RefCell<Vec<gio::SignalSubscription>>,
    targets: RefCell<Vec<Target>>,
    items: RefCell<Vec<TrayItem>>,
    revision: Cell<u64>,
    generation: Cell<u64>,
    compact: Cell<bool>,
    available: Cell<bool>,
    pending: Cell<bool>,
    again: Cell<bool>,
    error: RefCell<String>,
}
impl Tray {
    pub fn new() -> Rc<Self> {
        let tray = Rc::new(Self {
            menus: crate::tray_menu::Manager::new(),
            conn: RefCell::new(None),
            subscriptions: RefCell::new(Vec::new()),
            targets: RefCell::new(Vec::new()),
            items: RefCell::new(Vec::new()),
            revision: Cell::new(0),
            generation: Cell::new(0),
            compact: Cell::new(true),
            available: Cell::new(false),
            pending: Cell::new(false),
            again: Cell::new(false),
            error: RefCell::new(String::new()),
        });
        let fallback = Rc::downgrade(&tray);
        tray.menus.fallback(move |key, button| {
            if let Some(t) = fallback.upgrade() {
                t.action(key, "context", 0, "", button);
            }
        });
        let weak = Rc::downgrade(&tray);
        glib::MainContext::default().spawn_local(async move {
            let Ok(conn) = gio::bus_get_future(gio::BusType::Session).await else {
                return;
            };
            let Some(tray) = weak.upgrade() else { return };
            let weak = Rc::downgrade(&tray);
            let changed = conn.subscribe_to_signal(
                Some(API),
                Some(API),
                Some("Changed"),
                Some(PATH),
                None,
                gio::DBusSignalFlags::NONE,
                move |_| {
                    if let Some(t) = weak.upgrade() {
                        t.refresh();
                    }
                },
            );
            let weak = Rc::downgrade(&tray);
            let owner = conn.subscribe_to_signal(
                Some("org.freedesktop.DBus"),
                Some("org.freedesktop.DBus"),
                Some("NameOwnerChanged"),
                Some("/org/freedesktop/DBus"),
                Some(API),
                gio::DBusSignalFlags::NONE,
                move |_| {
                    if let Some(t) = weak.upgrade() {
                        t.menus.close();
                        t.generation.set(t.generation.get() + 1);
                        t.items.borrow_mut().clear();
                        t.available.set(false);
                        t.render();
                        t.refresh();
                    }
                },
            );
            let weak = Rc::downgrade(&tray);
            let menus = conn.subscribe_to_signal(
                Some(API),
                Some(API),
                Some("MenuChanged"),
                Some(PATH),
                None,
                gio::DBusSignalFlags::NONE,
                move |signal| {
                    if let Some(t) = weak.upgrade()
                        && let Some((key,)) = signal.parameters.get::<(String,)>()
                    {
                        t.menus.changed(&key);
                    }
                },
            );
            tray.menus.connect(&conn);
            *tray.subscriptions.borrow_mut() = vec![changed, owner, menus];
            *tray.conn.borrow_mut() = Some(conn);
            tray.refresh();
        });
        tray
    }
    pub fn close_popovers(&self) {
        self.menus.close();
        let popovers: Vec<_> = self
            .targets
            .borrow()
            .iter()
            .filter_map(|target| target.popup.upgrade())
            .collect();
        for popover in popovers {
            popover.popdown();
        }
    }
    fn refresh(self: &Rc<Self>) {
        if self.pending.replace(true) {
            self.again.set(true);
            return;
        }
        let Some(conn) = self.conn.borrow().clone() else {
            self.pending.set(false);
            return;
        };
        let weak = Rc::downgrade(self);
        let generation = self.generation.get();
        glib::MainContext::default().spawn_local(async move {
            let result =
                tray_backend::call(&conn, API, PATH, API, "GetSnapshot", ().to_variant()).await;
            let Some(tray) = weak.upgrade() else { return };
            tray.pending.set(false);
            if generation == tray.generation.get() {
                if let Ok(value) = result
                    && value.size() <= 34_000_000
                    && let Some((revision, items)) = value.get::<(u64, Vec<Wire>)>()
                    && items.len() <= 128
                {
                    tray.available.set(true);
                    tray.revision.set(revision);
                    *tray.items.borrow_mut() = items.into_iter().map(TrayItem::from_wire).collect();
                    tray.error.borrow_mut().clear();
                } else {
                    tray.available.set(false);
                    tray.items.borrow_mut().clear();
                    *tray.error.borrow_mut() = "Трей недоступен".into();
                }
                tray.render();
            }
            if tray.again.replace(false) {
                tray.refresh();
            }
        });
    }
    pub fn info(&self) -> Info {
        let mut buttons = Vec::new();
        let mut overflow = Vec::new();
        for t in self.targets.borrow().iter() {
            let Some(hidden) = t.hidden.upgrade() else {
                continue;
            };
            let connector = t
                .monitor
                .connector()
                .map(|v| v.to_string())
                .unwrap_or_default();
            if let Some(more) = t.more.upgrade()
                && let Some(root) = more.root().and_downcast::<gtk::ApplicationWindow>()
                && let Some(rect) = more.compute_bounds(&root)
            {
                overflow.push(OverflowInfo {
                    connector: connector.clone(),
                    hidden_count: t
                        .buttons
                        .borrow()
                        .iter()
                        .filter(|b| b.button.is_ancestor(&hidden))
                        .count(),
                    open: t.popup.upgrade().is_some_and(|popup| popup.is_mapped()),
                    x: rect.x(),
                    y: rect.y(),
                    width: rect.width(),
                    height: rect.height(),
                });
            }
            for b in t.buttons.borrow().iter() {
                let in_overflow = b.button.is_ancestor(&hidden);
                let geometry = if in_overflow {
                    t.popup.upgrade().and_then(|popup| {
                        let surface = popup.surface().and_downcast::<gdk::Popup>()?;
                        let rect = b.button.compute_bounds(&popup)?;
                        Some((
                            rect.x() + surface.position_x() as f32,
                            rect.y() + surface.position_y() as f32,
                            rect.width(),
                            rect.height(),
                        ))
                    })
                } else {
                    b.button
                        .root()
                        .and_downcast::<gtk::ApplicationWindow>()
                        .and_then(|root| b.button.compute_bounds(&root))
                        .map(|rect| (rect.x(), rect.y(), rect.width(), rect.height()))
                };
                if let Some((x, y, width, height)) = geometry {
                    buttons.push(ButtonInfo {
                        connector: connector.clone(),
                        key: b.key.clone(),
                        x,
                        y,
                        width,
                        height,
                        overflow: in_overflow,
                        has_icon: b.has_icon,
                        attention: b.attention,
                        tooltip: b.tooltip.clone(),
                        hovered: b.button.state_flags().contains(gtk::StateFlags::PRELIGHT),
                        mapped: b.button.is_mapped(),
                    });
                }
            }
        }
        Info {
            available: self.available.get(),
            revision: self.revision.get(),
            error: self.error.borrow().clone(),
            buttons,
            overflow,
            menu: self.menus.info(),
        }
    }
}

fn remove_button(button: &gtk::Button) {
    if let Some(parent) = button.parent().and_downcast::<gtk::Box>() {
        parent.remove(button);
    }
}
