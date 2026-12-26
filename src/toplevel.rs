mod edge;
mod edge_delivery;
mod edge_protocol;
mod protocol;

use crate::desktop::Window;
use gtk::glib;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    os::fd::{AsFd, AsRawFd},
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child,
    protocol::{wl_output, wl_registry, wl_seat},
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1 as image_handle, ext_foreign_toplevel_list_v1 as image_list,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1 as handle, zwlr_foreign_toplevel_manager_v1 as manager,
};
mod force;
use force::mosaic_toplevel_control_v1 as force_control;

pub type Snapshot = (Vec<Window>, bool);
type FocusObserver = Box<dyn Fn(&str)>;

struct Entry {
    focus: crate::desktop::attention::ConfirmedFocus,
    handle: handle::ZwlrForeignToplevelHandleV1,
    window: Window,
    outputs: HashSet<u32>,
    identity_ready: bool,
    capture_id: Option<String>,
    app_id_exact: bool,
    title_exact: bool,
}
struct Output {
    global: u32,
    name: String,
    mode: Option<(i32, i32)>,
    proxy: wl_output::WlOutput,
}
struct State {
    on_enter: Option<FocusObserver>,
    outputs: HashMap<u32, Output>,
    epoch: u64,
    next: u32,
    seat: Option<wl_seat::WlSeat>,
    manager: Option<manager::ZwlrForeignToplevelManagerV1>,
    force_control: Option<(u32, force_control::MosaicToplevelControlV1)>,
    force_denied: bool,
    edge: edge::EdgeWatch,
    entries: HashMap<u32, Entry>,
    preview: PreviewCatalog,
    tx: async_channel::Sender<Snapshot>,
    rx: async_channel::Receiver<Snapshot>,
}
#[derive(Default)]
struct PreviewCatalog {
    list_global: Option<u32>,
    source_global: Option<u32>,
    copy_global: Option<u32>,
    list: Option<image_list::ExtForeignToplevelListV1>,
    windows: HashMap<u32, PreviewWindow>,
}
#[derive(Default)]
struct PreviewWindow {
    app_id: String,
    title: String,
    identifier: String,
    ready: bool,
}
impl PreviewCatalog {
    fn available(&self) -> bool {
        self.list.is_some() && self.source_global.is_some() && self.copy_global.is_some()
    }
}
impl State {
    fn publish(&self, healthy: bool) {
        let mut windows: Vec<_> = self
            .entries
            .values()
            .map(|e| {
                let mut w = e.window.clone();
                w.outputs = e
                    .outputs
                    .iter()
                    .filter_map(|id| self.outputs.get(id))
                    .map(|o| o.name.clone())
                    .filter(|n| !n.is_empty())
                    .collect();
                w.outputs.sort();
                w.outputs.dedup();
                w
            })
            .collect();
        windows.sort_by_key(|w| w.id);
        let value = (windows, healthy);
        if self.tx.is_full() {
            let _ = self.rx.try_recv();
        }
        let _ = self.tx.try_send(value);
    }
}
pub struct Tracker {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
}
pub type TrackerInit = (Rc<RefCell<Tracker>>, async_channel::Receiver<Snapshot>);
impl Tracker {
    pub(crate) fn on_confirmed_entry(&mut self, observer: impl Fn(&str) + 'static) {
        self.state.on_enter = Some(Box::new(observer));
    }
    pub(crate) fn active_app_ids(&self) -> impl Iterator<Item = &str> {
        self.state
            .entries
            .values()
            .filter_map(|entry| entry.focus.current())
    }
    pub fn new(edge_allow_direct: bool) -> Result<TrackerInit, Box<dyn std::error::Error>> {
        let can_open_separate_connection = std::env::var_os("WAYLAND_SOCKET").is_none();
        let connection = Connection::connect_to_env()?;
        let mut queue = connection.new_event_queue();
        let qh = queue.handle();
        let registry = connection.display().get_registry(&qh, ());
        let (tx, rx) = async_channel::bounded(1);
        let mut state = State {
            on_enter: None,
            epoch: SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos() as u64,
            next: 1,
            outputs: HashMap::new(),
            seat: None,
            manager: None,
            force_control: None,
            force_denied: false,
            edge: edge::EdgeWatch::new(edge_allow_direct && can_open_separate_connection),
            entries: HashMap::new(),
            preview: PreviewCatalog::default(),
            tx,
            rx: rx.clone(),
        };
        queue.roundtrip(&mut state)?;
        if can_open_separate_connection
            && state.preview.source_global.is_some()
            && state.preview.copy_global.is_some()
            && let Some(name) = state.preview.list_global
        {
            state.preview.list = Some(registry.bind(name, 1, &qh, ()));
        }
        queue.roundtrip(&mut state)?;
        if state.manager.is_none() || state.seat.is_none() {
            return Err("Labwc requires foreign-toplevel and wl_seat".into());
        }
        state.publish(true);
        let tracker = Rc::new(RefCell::new(Self {
            connection,
            queue,
            state,
        }));
        let fd = tracker.borrow().connection.as_fd().as_raw_fd();
        let weak = Rc::downgrade(&tracker);
        glib_unix::unix_fd_add_local(
            fd,
            glib::IOCondition::IN | glib::IOCondition::HUP | glib::IOCondition::ERR,
            move |_, condition| {
                let Some(tracker) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let mut tracker = tracker.borrow_mut();
                if condition.intersects(glib::IOCondition::HUP | glib::IOCondition::ERR)
                    || tracker.dispatch().is_err()
                {
                    tracker.state.edge.remove();
                    tracker.state.entries.clear();
                    tracker.state.outputs.clear();
                    tracker.state.preview.windows.clear();
                    tracker.state.publish(false);
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            },
        );
        Ok((tracker, rx))
    }
    fn dispatch(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        self.queue.dispatch_pending(&mut self.state)?;
        if let Some(guard) = self.queue.prepare_read() {
            guard.read()?;
        }
        self.queue.dispatch_pending(&mut self.state)?;
        self.connection.flush()?;
        Ok(())
    }
    pub(crate) fn preview_available(&self) -> bool {
        self.state.preview.available()
    }

    pub(crate) fn share_outputs(&self) -> impl Iterator<Item = (&str, Option<(i32, i32)>)> {
        self.state.outputs.values().filter_map(|output| {
            (!output.name.is_empty()).then_some((output.name.as_str(), output.mode))
        })
    }

    pub(crate) fn share_windows(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        self.state.preview.windows.values().filter_map(|window| {
            (self.preview_available() && window.ready && !window.identifier.is_empty()).then_some((
                window.identifier.as_str(),
                window.title.as_str(),
                window.app_id.as_str(),
            ))
        })
    }
    pub(crate) fn force_close_available(&self) -> bool {
        self.state.force_control.is_some()
    }

    pub(crate) fn take_force_denied(&mut self) -> bool {
        std::mem::take(&mut self.state.force_denied)
    }
    pub(crate) fn preview_identifier(&self, key: (u64, u32)) -> Option<&str> {
        let state = &self.state;
        if !state.preview.available() {
            return None;
        }
        let target = state
            .entries
            .values()
            .find(|e| (e.window.epoch, e.window.id) == key)?;
        if state
            .force_control
            .as_ref()
            .is_some_and(|(_, control)| control.version() >= 2)
        {
            let id = target.capture_id.as_deref()?;
            return state
                .preview
                .windows
                .values()
                .any(|e| e.identifier == id)
                .then_some(id);
        }
        if !target.app_id_exact
            || !target.title_exact
            || state.entries.values().any(|entry| !entry.identity_ready)
            || state.preview.windows.values().any(|entry| !entry.ready)
        {
            return None;
        }
        crate::dock_preview::unique_identifier(
            (&target.window.app_id, &target.window.title),
            state
                .entries
                .values()
                .map(|e| (e.window.app_id.as_str(), e.window.title.as_str())),
            state
                .preview
                .windows
                .values()
                .map(|e| ((e.app_id.as_str(), e.title.as_str()), e.identifier.as_str())),
        )
    }
    pub fn request(&self, epoch: u64, id: u32, action: &str) -> Result<(), String> {
        let entry = self
            .state
            .entries
            .values()
            .find(|e| e.window.epoch == epoch && e.window.id == id)
            .ok_or("Окно уже закрыто или устарело")?;
        match action {
            "activate" => {
                entry.handle.unset_minimized();
                entry
                    .handle
                    .activate(self.state.seat.as_ref().ok_or("Нет seat")?);
            }
            "minimize" => entry.handle.set_minimized(),
            "fullscreen" => entry.handle.set_fullscreen(None),
            "unfullscreen" => entry.handle.unset_fullscreen(),
            "close" => entry.handle.close(),
            "force-close" => {
                let (_, control) = self
                    .state
                    .force_control
                    .as_ref()
                    .ok_or("Принудительное закрытие недоступно в этой версии Labwc")?;
                control.force_close(entry.handle.id().protocol_id());
            }
            _ => return Err("Неизвестное действие".into()),
        }
        self.connection
            .flush()
            .map_err(|_| "Wayland отключён".into())
    }
}
