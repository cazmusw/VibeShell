//! Event-driven SNI adapter. Confined to a dedicated GLib context, never GTK.

mod item;
mod watcher;
mod export;

use export::register_objects;
use item::refresh;
use watcher::{WatchToken, import, owner, register, setup_watcher, unregister};

#[path = "menu_backend.rs"]
mod menu;
use crate::tray_model::{self, TrayItem, Wire};
use glib::variant::ToVariant;
use gtk::{gio, glib};
pub use mosaic_ipc::{TRAY_BUS as API, TRAY_PATH as PATH};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
};
pub const WATCH_PATH: &str = "/StatusNotifierWatcher";
pub const WATCHERS: [&str; 2] = [
    "org.kde.StatusNotifierWatcher",
    "org.freedesktop.StatusNotifierWatcher",
];
pub const XML: &str = r#"<node><interface name="org.mosaic.Tray1"><method name="GetSnapshot"><arg type="t" direction="out"/><arg type="a(sssssiiayb)" direction="out"/></method><method name="Action"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="i" direction="in"/><arg type="s" direction="in"/></method><method name="GetMenu"><arg type="s" direction="in"/><arg type="i" direction="in"/><arg type="b" direction="in"/><arg type="b" direction="out"/><arg type="t" direction="out"/><arg type="u" direction="out"/><arg type="a(iisbbssisb)" direction="out"/></method><method name="MenuEvent"><arg type="s" direction="in"/><arg type="t" direction="in"/><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="u" direction="in"/></method><signal name="MenuChanged"><arg type="s"/></signal><signal name="Changed"><arg type="t"/></signal></interface></node>"#;
pub fn watcher_xml(interface: &str) -> String {
    format!(
        r#"<node><interface name="{interface}"><method name="RegisterStatusNotifierItem"><arg type="s" direction="in"/></method><method name="RegisterStatusNotifierHost"><arg type="s" direction="in"/></method><property name="RegisteredStatusNotifierItems" type="as" access="read"/><property name="IsStatusNotifierHostRegistered" type="b" access="read"/><property name="ProtocolVersion" type="i" access="read"/><signal name="StatusNotifierItemRegistered"><arg type="s"/></signal><signal name="StatusNotifierItemUnregistered"><arg type="s"/></signal><signal name="StatusNotifierHostRegistered"/></interface></node>"#
    )
}
pub async fn call(
    conn: &gio::DBusConnection,
    dest: &str,
    path: &str,
    iface: &str,
    method: &str,
    args: glib::Variant,
) -> Result<glib::Variant, glib::Error> {
    conn.call_future(
        Some(dest),
        path,
        iface,
        method,
        Some(&args),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        1500,
    )
    .await
}
fn fail(inv: gio::DBusMethodInvocation, message: &str) {
    inv.return_dbus_error("org.mosaic.Error1.Failed", message);
}

fn spawn(f: impl std::future::Future<Output = ()> + 'static) {
    glib::MainContext::ref_thread_default().spawn_local(f);
}
struct Entry {
    owner: String,
    path: String,
    iface: String,
    item: TrayItem,
    ready: bool,
    pending: bool,
    again: bool,
    origins: HashSet<(String, String)>,
    serial: u64,
    menu: menu::EntryMenu,
}
struct State {
    conn: gio::DBusConnection,
    revision: u64,
    items: BTreeMap<String, Entry>,
    hosts: HashSet<String>,
    owned: HashSet<String>,
    external: HashMap<String, String>,
    watcher_versions: HashMap<String, u64>,
    owner_leases: HashMap<String, (u64, u32)>,
    next_entry: u64,
    next_menu_token: u64,
}
type Shared = Rc<RefCell<State>>;
impl State {
    fn lease(&mut self, name: &str) -> u64 {
        let v = self.owner_leases.entry(name.into()).or_insert((0, 0));
        v.1 += 1;
        v.0
    }
    fn unlease(&mut self, name: &str) {
        if let Some(v) = self.owner_leases.get_mut(name) {
            v.1 -= 1;
            if v.1 == 0 {
                self.owner_leases.remove(name);
            }
        }
    }

    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        let _ = self.conn.emit_signal(
            None,
            PATH,
            API,
            "Changed",
            Some(&(self.revision,).to_variant()),
        );
    }
    fn watcher_signal(&self, name: &str, args: &glib::Variant) {
        for iface in &self.owned {
            let _ = self
                .conn
                .emit_signal(None, WATCH_PATH, iface, name, Some(args));
        }
    }
    fn remove(&mut self, key: &str) {
        if self.items.remove(key).is_some() {
            self.watcher_signal("StatusNotifierItemUnregistered", &(key,).to_variant());
            self.changed();
        }
    }
}
pub struct Runtime {
    loop_: glib::MainLoop,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Runtime {
    pub fn start() -> Result<Self, Box<dyn std::error::Error>> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let thread = std::thread::spawn(move || {
            let context = glib::MainContext::new();
            let _ = context.with_thread_default(|| -> Result<(), glib::Error> {
                let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
                let state = Rc::new(RefCell::new(State {
                    conn: conn.clone(),
                    revision: 0,
                    items: BTreeMap::new(),
                    hosts: HashSet::from([conn.unique_name().unwrap_or_default().to_string()]),
                    owned: HashSet::new(),
                    external: HashMap::new(),
                    watcher_versions: HashMap::new(),
                    owner_leases: HashMap::new(),
                    next_entry: 0,
                    next_menu_token: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos() as u64,
                }));
                let _registrations = register_objects(&state)?;
                // Startup calls run only on this worker, never on the GTK thread.
                for name in [
                    API.to_string(),
                    format!("org.kde.StatusNotifierHost-{}", std::process::id()),
                ] {
                    let result = conn.call_sync(
                        Some("org.freedesktop.DBus"),
                        "/org/freedesktop/DBus",
                        "org.freedesktop.DBus",
                        "RequestName",
                        Some(&(name, 4u32).to_variant()),
                        None,
                        gio::DBusCallFlags::NONE,
                        1500,
                        gio::Cancellable::NONE,
                    )?;
                    if !matches!(result.child_value(0).get::<u32>(), Some(1 | 4)) {
                        return Err(glib::Error::new(
                            gio::IOErrorEnum::Exists,
                            "tray name already owned",
                        ));
                    }
                }
                let changed_state = state.clone();
                let _signals = conn.subscribe_to_signal(
                    None,
                    None,
                    None,
                    None,
                    None,
                    gio::DBusSignalFlags::NONE,
                    move |signal| {
                        let s = &changed_state;
                        if signal.sender_name == "org.freedesktop.DBus"
                            && signal.object_path == "/org/freedesktop/DBus"
                            && signal.interface_name == "org.freedesktop.DBus"
                            && signal.signal_name == "NameOwnerChanged"
                        {
                            if let Some((name, old, new)) =
                                signal.parameters.get::<(String, String, String)>()
                            {
                                {
                                    let mut state = s.borrow_mut();
                                    if let Some(v) = state.owner_leases.get_mut(&name) {
                                        v.0 += 1;
                                    }
                                    if WATCHERS.contains(&name.as_str()) {
                                        *state.watcher_versions.entry(name.clone()).or_default() +=
                                            1;
                                        state.external.remove(&name);
                                        state.owned.remove(&name);
                                    }
                                    let mut removed = Vec::new();
                                    for (key, e) in state.items.iter_mut() {
                                        e.origins.retain(|(source, alias)| {
                                            source != &name && !(e.owner == old && alias == &name)
                                        });
                                        if (e.owner == name && new.is_empty())
                                            || e.origins.is_empty()
                                        {
                                            removed.push(key.clone());
                                        }
                                    }
                                    for key in removed {
                                        state.remove(&key);
                                    }
                                    state.hosts.remove(&name);
                                }
                                if WATCHERS.contains(&name.as_str()) {
                                    let ours = s.borrow().conn.unique_name().as_deref()
                                        == Some(new.as_str());
                                    if ours {
                                        s.borrow_mut().owned.insert(name);
                                    } else {
                                        setup_watcher(s, &name);
                                    }
                                }
                            }
                        } else if WATCHERS.contains(&signal.interface_name)
                            && s.borrow()
                                .external
                                .get(signal.interface_name)
                                .is_some_and(|v| v == signal.sender_name)
                        {
                            if let Some((item,)) = signal.parameters.get::<(String,)>() {
                                let token = WatchToken {
                                    name: signal.interface_name.into(),
                                    owner: signal.sender_name.into(),
                                    version: *s
                                        .borrow()
                                        .watcher_versions
                                        .get(signal.interface_name)
                                        .unwrap_or(&0),
                                };
                                if signal.signal_name == "StatusNotifierItemRegistered" {
                                    let state = s.clone();
                                    spawn(async move {
                                        import(&state, &token, &item).await;
                                    });
                                } else if signal.signal_name == "StatusNotifierItemUnregistered" {
                                    unregister(s, signal.interface_name, &item);
                                }
                            }
                        } else if signal.interface_name == crate::menu_model::INTERFACE
                            && ["LayoutUpdated", "ItemsPropertiesUpdated"]
                                .contains(&signal.signal_name)
                        {
                            menu::signal(s, signal.sender_name, signal.object_path);
                        } else if signal.interface_name == "org.freedesktop.DBus.Properties"
                            || signal.interface_name.ends_with("StatusNotifierItem")
                        {
                            let keys: Vec<_> = s
                                .borrow()
                                .items
                                .iter()
                                .filter(|(_, e)| {
                                    e.owner == signal.sender_name && e.path == signal.object_path
                                })
                                .map(|(k, _)| k.clone())
                                .collect();
                            for key in keys {
                                refresh(s, &key);
                            }
                        }
                    },
                );
                for name in WATCHERS {
                    setup_watcher(&state, name);
                }
                let loop_ = glib::MainLoop::new(Some(&context), false);
                let _ = tx.send(loop_.clone());
                loop_.run();
                let _ = conn.close_sync(gio::Cancellable::NONE);
                Ok(())
            });
        });
        let loop_ = rx.recv_timeout(std::time::Duration::from_secs(5))?;
        Ok(Self {
            loop_,
            thread: Some(thread),
        })
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.loop_.quit();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
