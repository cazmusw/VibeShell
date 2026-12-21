mod profiles;
mod snapshot;
use mosaic_core::network::{ConnectionTarget, connection_target};
pub use mosaic_core::network::{
    EthernetAdapter, EthernetLink, PersonalMode, Protection, WifiActivationFailure, WifiAdapter,
    WifiNetwork, WifiSnapshot, group_networks, personal_mode, ssid_label,
};
pub use snapshot::decode_snapshot;
use snapshot::{Properties, property};

use futures_lite::{StreamExt, future};
pub use profiles::{WifiProfile, WifiProfiles};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use zbus::{
    Connection, Proxy, Task,
    fdo::{DBusProxy, ManagedObjects},
    names::OwnedUniqueName,
    proxy::MethodFlags,
    zvariant::{OwnedObjectPath, Value},
};

const NM: &str = "org.freedesktop.NetworkManager";
const NM_ROOT: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const SCAN_INTERVAL: Duration = Duration::from_secs(8);
const ACTIVATION_WATCH: Duration = Duration::from_secs(125);
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct NetworkService {
    connection: Mutex<Option<Connection>>,
    scans: Mutex<HashMap<(OwnedUniqueName, String), Instant>>,
    connection_actions: Mutex<HashSet<String>>,
    activations: Mutex<HashMap<String, ActivationWatch>>,
    login_user: Option<OsString>,
}

struct ActivationWatch {
    active: String,
    started: Instant,
    reason: Arc<Mutex<Option<u32>>>,
    _task: Task<()>,
}

struct ActionGuard<'a>(&'a Mutex<HashSet<String>>, &'a str);

impl Drop for ActionGuard<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap().remove(self.1);
    }
}

impl NetworkService {
    pub fn with_login_user(user: OsString) -> Self {
        Self {
            login_user: Some(user),
            ..Self::default()
        }
    }

    fn login_user(&self) -> Option<OsString> {
        if let Some(user) = &self.login_user {
            return Some(user.clone());
        }
        #[cfg(feature = "glib-user")]
        {
            Some(glib::user_name())
        }
        #[cfg(not(feature = "glib-user"))]
        {
            None
        }
    }

    async fn connection(&self) -> zbus::Result<Connection> {
        if let Some(connection) = self.connection.lock().unwrap().clone() {
            return Ok(connection);
        }
        let connection = zbus::connection::Builder::system()?
            .method_timeout(Duration::from_secs(45))
            .build()
            .await?;
        let mut cached = self.connection.lock().unwrap();
        Ok(cached.get_or_insert(connection).clone())
    }

    async fn query(
        &self,
        connection: &Connection,
        destination: &str,
    ) -> zbus::Result<WifiSnapshot> {
        let proxy = Proxy::new(
            connection,
            destination,
            "/org/freedesktop",
            "org.freedesktop.DBus.ObjectManager",
        )
        .await?;
        let request = proxy.call_with_flags::<_, _, ManagedObjects>(
            "GetManagedObjects",
            MethodFlags::NoAutoStart.into(),
            &(),
        );
        let reply = future::race(request, async {
            async_io::Timer::after(SNAPSHOT_TIMEOUT).await;
            Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into())
        })
        .await?
        .ok_or(zbus::Error::InvalidReply)?;
        Ok(decode_snapshot(&reply))
    }

    pub async fn snapshot(&self) -> WifiSnapshot {
        let Ok(connection) = self.connection().await else {
            return WifiSnapshot::default();
        };
        match self.query(&connection, NM).await {
            Ok(mut snapshot) => {
                let mut watches = self.activations.lock().unwrap();
                watches.retain(|_, watch| watch.started.elapsed() < ACTIVATION_WATCH);
                for adapter in &mut snapshot.adapters {
                    if let Some(watch) = watches.get(&adapter.path)
                        && let Some(reason) = *watch.reason.lock().unwrap()
                    {
                        adapter.activation_failure = Some(WifiActivationFailure {
                            active: watch.active.clone(),
                            reason,
                        });
                    }
                }
                snapshot
            }
            Err(error) => {
                self.activations.lock().unwrap().clear();
                if !matches!(error, zbus::Error::MethodError(..)) {
                    self.connection.lock().unwrap().take();
                }
                WifiSnapshot::default()
            }
        }
    }

    async fn action_target(
        &self,
        path: &str,
    ) -> Result<(Connection, OwnedUniqueName, WifiAdapter), mosaic_ipc::ApiError> {
        use mosaic_ipc::ApiError;
        if path.len() > 160 || !path.starts_with("/org/freedesktop/NetworkManager/Devices/") {
            return Err(ApiError::InvalidArgument("invalid adapter path".into()));
        }
        let (connection, owner) = self.network_manager().await?;
        let snapshot = self
            .query(&connection, owner.as_str())
            .await
            .map_err(ApiError::ZBus)?;
        if !snapshot.enabled || !snapshot.hardware_enabled {
            return Err(ApiError::Failed("Wi-Fi is disabled or unavailable".into()));
        }
        let adapter = snapshot
            .adapters
            .into_iter()
            .find(|adapter| adapter.path == path && adapter.managed)
            .ok_or_else(|| {
                ApiError::InvalidArgument("unknown or unmanaged Wi-Fi adapter".into())
            })?;
        Ok((connection, owner, adapter))
    }

    async fn network_manager(&self) -> zbus::Result<(Connection, OwnedUniqueName)> {
        let connection = self.connection().await?;
        let dbus = DBusProxy::new(&connection).await?;
        let owner = dbus.get_name_owner(NM.try_into()?).await?;
        Ok((connection, owner))
    }

    fn lock_action<'a>(&'a self, path: &'a str) -> Result<ActionGuard<'a>, mosaic_ipc::ApiError> {
        if path.len() > 160 || !path.starts_with("/org/freedesktop/NetworkManager/Devices/") {
            return Err(mosaic_ipc::ApiError::InvalidArgument(
                "invalid adapter path".into(),
            ));
        }
        self.lock_path(path)
    }

    fn lock_path<'a>(&'a self, path: &'a str) -> Result<ActionGuard<'a>, mosaic_ipc::ApiError> {
        if !self
            .connection_actions
            .lock()
            .unwrap()
            .insert(path.to_owned())
        {
            return Err(mosaic_ipc::ApiError::Conflict(
                "connection action already pending".into(),
            ));
        }
        Ok(ActionGuard(&self.connection_actions, path))
    }

    pub async fn connect_saved(
        &self,
        path: &str,
        ssid: &[u8],
        secured: bool,
    ) -> Result<String, mosaic_ipc::ApiError> {
        self.connect(path, ssid, secured, None).await
    }

    pub async fn join_personal(
        &self,
        path: &str,
        ssid: &[u8],
        mode: &str,
    ) -> Result<String, mosaic_ipc::ApiError> {
        let mode = match mode {
            "wpa-psk" => PersonalMode::WpaPsk,
            "sae" => PersonalMode::Sae,
            _ => {
                return Err(mosaic_ipc::ApiError::InvalidArgument(
                    "unsupported Wi-Fi security".into(),
                ));
            }
        };
        self.connect(path, ssid, true, Some(mode)).await
    }

    async fn connect(
        &self,
        path: &str,
        ssid: &[u8],
        secured: bool,
        new_profile: Option<PersonalMode>,
    ) -> Result<String, mosaic_ipc::ApiError> {
        use mosaic_ipc::ApiError;
        if ssid.is_empty() || ssid.len() > 32 {
            return Err(ApiError::InvalidArgument("invalid SSID length".into()));
        }
        let _guard = self.lock_action(path)?;
        let (connection, owner, adapter) = self.action_target(path).await?;
        let network = match connection_target(&adapter, ssid, secured, new_profile)
            .map_err(|error| ApiError::Conflict(error.message().into()))?
        {
            ConnectionTarget::AlreadyActive(path) => return Ok(path.to_owned()),
            ConnectionTarget::Activate(network) => network,
        };
        let proxy = Proxy::new(&connection, owner.as_str(), NM_ROOT, NM).await?;
        let device = Proxy::new(&connection, owner.as_str(), path, DEVICE).await?;
        let changes = device.receive_signal("StateChanged").await?;
        let default_profile = zbus::zvariant::ObjectPath::try_from("/").unwrap();
        let adapter = zbus::zvariant::ObjectPath::try_from(path).map_err(zbus::Error::from)?;
        let access_point = zbus::zvariant::ObjectPath::try_from(network.access_point.as_str())
            .map_err(zbus::Error::from)?;
        let active = proxy
            .call_with_flags::<_, _, OwnedObjectPath>(
                "ActivateConnection",
                MethodFlags::NoAutoStart | MethodFlags::AllowInteractiveAuth,
                &(default_profile, &adapter, &access_point),
            )
            .await
            .map_err(network_error);
        let active = match (active, new_profile) {
            (Ok(Some(active)), _) => active,
            (Err(ApiError::NoSavedProfile(_)), Some(mode)) => {
                self.create_personal_profile(&proxy, network, mode, adapter, access_point)
                    .await?
            }
            (Err(error), _) => return Err(error),
            (Ok(None), _) => return Err(zbus::Error::InvalidReply.into()),
        };
        let active = active.to_string();
        self.watch_activation(&connection, path, &active, changes);
        Ok(active)
    }

    fn watch_activation(
        &self,
        connection: &Connection,
        path: &str,
        active: &str,
        changes: zbus::proxy::SignalStream<'static>,
    ) {
        let reason = Arc::new(Mutex::new(None));
        let task_reason = reason.clone();
        let task = connection.executor().spawn(
            async move {
                // A failed device state can last less than one snapshot interval.
                let read_changes = async move {
                    let mut changes = changes;
                    while let Some(change) = changes.next().await {
                        let Ok((state, previous, reason)) =
                            change.body().deserialize::<(u32, u32, u32)>()
                        else {
                            continue;
                        };
                        match state {
                            100 => break,
                            120 if (40..=90).contains(&previous) => {
                                *task_reason.lock().unwrap() = Some(reason);
                                break;
                            }
                            _ => (),
                        }
                    }
                };
                future::race(read_changes, async {
                    async_io::Timer::after(ACTIVATION_WATCH).await;
                })
                .await;
            },
            "wifi activation",
        );
        let mut watches = self.activations.lock().unwrap();
        watches.retain(|_, watch| watch.started.elapsed() < ACTIVATION_WATCH);
        watches.insert(
            path.to_owned(),
            ActivationWatch {
                active: active.to_owned(),
                started: Instant::now(),
                reason,
                _task: task,
            },
        );
    }

    pub async fn disconnect(&self, path: &str, expected: &str) -> Result<(), mosaic_ipc::ApiError> {
        use mosaic_ipc::ApiError;
        let _guard = self.lock_action(path)?;
        let (connection, owner, adapter) = self.action_target(path).await?;
        if expected.is_empty() || adapter.active_connection != expected || adapter.state != 100 {
            return Err(ApiError::Conflict("active Wi-Fi connection changed".into()));
        }
        let proxy = Proxy::new(&connection, owner.as_str(), path, DEVICE).await?;
        proxy
            .call_with_flags::<_, _, ()>("Disconnect", MethodFlags::NoAutoStart.into(), &())
            .await
            .map_err(network_error)?;
        Ok(())
    }

    pub async fn scan(&self, path: &str) -> Result<i64, mosaic_ipc::ApiError> {
        use mosaic_ipc::ApiError;
        let (connection, owner, adapter) = self.action_target(path).await?;
        let proxy = Proxy::new(&connection, owner.as_str(), path, WIRELESS).await?;
        let key = (owner.clone(), path.to_owned());
        {
            let now = Instant::now();
            let mut scans = self.scans.lock().unwrap();
            scans.retain(|_, previous| now.saturating_duration_since(*previous) < SCAN_INTERVAL);
            if scans.contains_key(&key) {
                return Err(ApiError::Conflict("scan requested too recently".into()));
            }
            scans.insert(key.clone(), now);
        }
        let options: HashMap<&str, Value<'_>> = HashMap::new();
        match proxy
            .call_with_flags::<_, _, ()>(
                "RequestScan",
                MethodFlags::NoAutoStart.into(),
                &(options,),
            )
            .await
        {
            Ok(_) => Ok(adapter.last_scan),
            Err(error) => {
                self.scans.lock().unwrap().remove(&key);
                Err(network_error(error))
            }
        }
    }
}

fn network_error(error: zbus::Error) -> mosaic_ipc::ApiError {
    use mosaic_ipc::ApiError;
    if let zbus::Error::MethodError(name, _, _) = &error {
        match name.as_str().rsplit('.').next() {
            Some("PermissionDenied" | "AccessDenied") => {
                return ApiError::PermissionDenied("NetworkManager refused the operation".into());
            }
            Some("UnknownConnection") => {
                return ApiError::NoSavedProfile("no compatible saved profile was found".into());
            }
            Some("NoSecrets" | "NoAgents") => {
                return ApiError::SecretsUnavailable(
                    "NetworkManager did not receive credentials".into(),
                );
            }
            _ => (),
        }
    }
    ApiError::ZBus(error)
}
