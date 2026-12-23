use super::*;
use crate::device_settings::t;

impl BluetoothPane {
    pub(super) fn refresh(self: &Rc<Self>) {
        if self.pending.get() || self.reading.replace(true) {
            return;
        }
        let generation = self.generation.get();
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let snapshot = read_snapshot().await;
            if let Some(pane) = weak.upgrade() {
                pane.reading.set(false);
                if generation == pane.generation.get() {
                    pane.receive(snapshot);
                }
            }
        });
    }

    pub(super) fn receive(self: &Rc<Self>, snapshot: Snapshot) -> bool {
        if self.snapshot.borrow().as_ref() == Some(&snapshot) {
            return false;
        }
        let previous = self.snapshot.replace(Some(snapshot));
        let state = self.snapshot.borrow();
        let snapshot = state.as_ref().unwrap();
        let selected = previous
            .as_ref()
            .and_then(|state| state.adapters.get(self.adapters.selected() as usize))
            .map(|adapter| adapter.path.as_str());
        let model = self
            .adapters
            .model()
            .and_downcast::<gtk::StringList>()
            .unwrap();
        let names = snapshot
            .adapters
            .iter()
            .map(|adapter| {
                let id = adapter.path.rsplit('/').next().unwrap_or_default();
                if id == adapter.name {
                    adapter.name.clone()
                } else {
                    format!("{} ({id})", adapter.name)
                }
            })
            .collect::<Vec<_>>();
        self.syncing.set(true);
        if model.n_items() as usize != names.len()
            || names
                .iter()
                .enumerate()
                .any(|(i, name)| model.string(i as u32).as_deref() != Some(name.as_str()))
        {
            model.splice(
                0,
                model.n_items(),
                &names.iter().map(String::as_str).collect::<Vec<_>>(),
            );
        }
        let next = snapshot
            .adapters
            .iter()
            .position(|adapter| Some(adapter.path.as_str()) == selected)
            .or_else(|| (!snapshot.adapters.is_empty()).then_some(0));
        self.adapters
            .set_selected(next.map_or(gtk::INVALID_LIST_POSITION, |i| i as u32));
        self.syncing.set(false);
        if previous.is_some_and(|previous| previous.owner != snapshot.owner) {
            self.message.set(None);
        }
        drop(state);
        self.render();
        true
    }
}

impl BluetoothPane {
    pub(super) fn action(self: &Rc<Self>, requested: &'static str) {
        if self.pending.get() || self.removal.borrow().is_some() {
            return;
        }
        let state = self.snapshot.borrow();
        let Some(snapshot) = state.as_ref() else {
            return;
        };
        let Some(adapter) = snapshot.adapters.get(self.adapters.selected() as usize) else {
            return;
        };
        let arguments = (snapshot.owner.as_str(), adapter.path.as_str());
        let (method, parameters) = if requested == "SetBluetoothPower" {
            (
                "SetBluetoothPower",
                (arguments.0, arguments.1, !adapter.powered).to_variant(),
            )
        } else if adapter.searching {
            ("StopBluetoothScan", arguments.to_variant())
        } else {
            (requested, arguments.to_variant())
        };
        drop(state);
        self.run_action(method, parameters, 12000);
    }

    pub(super) fn begin_action(self: &Rc<Self>) {
        self.pending.set(true);
        self.generation.set(self.generation.get().wrapping_add(1));
        self.message.set(None);
        self.render();
    }

    pub(super) fn run_action(
        self: &Rc<Self>,
        method: &'static str,
        parameters: glib::Variant,
        timeout: i32,
    ) {
        self.begin_action();
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let reply = call(method, Some(parameters), timeout).await;
            Self::complete_action(weak, reply.err().as_ref().map(action_error)).await;
        });
    }

    pub(super) async fn complete_action(weak: std::rc::Weak<Self>, message: Option<&'static str>) {
        let snapshot = read_snapshot().await;
        if let Some(pane) = weak.upgrade() {
            pane.pending.set(false);
            pane.message.set(message);
            if !pane.receive(snapshot) {
                pane.render();
            }
        }
    }
}

pub(super) fn action_error(error: &glib::Error) -> &'static str {
    let name = gio::DBusError::remote_error(error);
    match name.as_deref().and_then(|name| name.rsplit('.').next()) {
        Some("PermissionDenied") => t("BlueZ запретил действие", "BlueZ denied the operation"),
        Some("Conflict") => t("Состояние Bluetooth изменилось", "Bluetooth state changed"),
        Some("Cancelled") => t("Сопряжение отменено", "Pairing cancelled"),
        Some("Timeout") => t(
            "Истекло время ожидания Bluetooth",
            "Bluetooth request timed out",
        ),
        _ => t(
            "Не удалось выполнить действие Bluetooth",
            "Bluetooth operation failed",
        ),
    }
}

pub(super) async fn read_snapshot() -> Snapshot {
    call("GetBluetooth", None, 7000)
        .await
        .ok()
        .and_then(|reply| reply.get::<(String,)>())
        .and_then(|(text,)| toml::from_str(&text).ok())
        .unwrap_or_default()
}

async fn call(
    method: &str,
    parameters: Option<glib::Variant>,
    timeout: i32,
) -> Result<glib::Variant, glib::Error> {
    let connection = gio::bus_get_future(gio::BusType::Session).await?;
    call_on(&connection, method, parameters, timeout).await
}

pub(super) async fn call_on(
    connection: &gio::DBusConnection,
    method: &str,
    parameters: Option<glib::Variant>,
    timeout: i32,
) -> Result<glib::Variant, glib::Error> {
    connection
        .call_future(
            Some(BUS),
            PATH,
            BUS,
            method,
            parameters.as_ref(),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            timeout,
        )
        .await
}
