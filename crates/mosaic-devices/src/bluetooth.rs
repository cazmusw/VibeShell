mod pairing;
mod snapshot;
use snapshot::decode;
pub use snapshot::{Adapter, Device, Snapshot};

use futures_lite::future;
use mosaic_ipc::ApiError;
use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    sync::{Arc, Mutex},
    time::Duration,
};
use zbus::{
    Connection, Proxy,
    fdo::{DBusProxy, ManagedObjects},
    names::OwnedUniqueName,
    proxy::MethodFlags,
    zvariant::{ObjectPath, Value},
};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const SEARCH_DURATION: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
pub(crate) enum ScanTransport {
    Auto,
    Classic,
}

impl ScanTransport {
    fn bluez_value(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Classic => "bredr",
        }
    }
}

type ScanKey = (String, String);
type Searches = Arc<Mutex<HashMap<ScanKey, async_channel::Sender<()>>>>;

#[derive(Default)]
pub struct Service {
    system: Mutex<Option<Connection>>,
    searches: Searches,
    pairing_enabled: bool,
    pairing: Mutex<Option<Arc<pairing::Attempt>>>,
    devices: Mutex<HashSet<ScanKey>>,
}

pub struct DeviceTarget<'a> {
    pub owner: &'a str,
    pub adapter: &'a str,
    pub path: &'a str,
    pub address: &'a str,
}

struct DeviceLock<'a> {
    devices: &'a Mutex<HashSet<ScanKey>>,
    key: ScanKey,
}

impl Drop for DeviceLock<'_> {
    fn drop(&mut self) {
        self.devices.lock().unwrap().remove(&self.key);
    }
}

struct SearchLease {
    searches: Searches,
    key: ScanKey,
    stop: async_channel::Sender<()>,
}

impl Drop for SearchLease {
    fn drop(&mut self) {
        let mut searches = self.searches.lock().unwrap();
        if searches
            .get(&self.key)
            .is_some_and(|stop| stop.same_channel(&self.stop))
        {
            searches.remove(&self.key);
        }
    }
}

async fn system_bus() -> zbus::Result<Connection> {
    zbus::connection::Builder::system()?
        .method_timeout(Duration::from_secs(3))
        .build()
        .await
}

async fn owner(connection: &Connection) -> zbus::Result<OwnedUniqueName> {
    Ok(DBusProxy::new(connection)
        .await?
        .get_name_owner(BLUEZ.try_into()?)
        .await?)
}

async fn query(connection: &Connection, owner: &OwnedUniqueName) -> zbus::Result<Snapshot> {
    let proxy = Proxy::new(
        connection,
        owner.as_str(),
        "/",
        "org.freedesktop.DBus.ObjectManager",
    )
    .await?;
    let objects = proxy
        .call_with_flags::<_, _, ManagedObjects>(
            "GetManagedObjects",
            MethodFlags::NoAutoStart.into(),
            &(),
        )
        .await?
        .ok_or(zbus::Error::InvalidReply)?;
    Ok(decode(owner.as_str(), &objects))
}

impl Service {
    pub fn with_pairing(pairing_enabled: bool) -> Self {
        Self {
            pairing_enabled,
            ..Self::default()
        }
    }

    fn lock_device(&self, target: &DeviceTarget<'_>) -> Result<DeviceLock<'_>, ApiError> {
        if target.path.len() > 192 || target.owner.len() > 255 || target.address.is_empty() {
            return Err(ApiError::InvalidArgument(
                "invalid Bluetooth device identity".into(),
            ));
        }
        let key = (target.owner.into(), target.path.into());
        if !self.devices.lock().unwrap().insert(key.clone()) {
            return Err(ApiError::Conflict(
                "operation already pending on this Bluetooth device".into(),
            ));
        }
        Ok(DeviceLock {
            devices: &self.devices,
            key,
        })
    }

    async fn device_target(
        &self,
        bus: &Connection,
        target: &DeviceTarget<'_>,
    ) -> Result<(OwnedUniqueName, Adapter, Device), ApiError> {
        let (owner, adapter) = self.adapter(bus, target.owner, target.adapter).await?;
        let device = adapter
            .devices
            .iter()
            .find(|device| device.path == target.path && device.address == target.address)
            .cloned()
            .ok_or_else(|| ApiError::Conflict("Bluetooth device changed".into()))?;
        Ok((owner, adapter, device))
    }

    pub async fn change_device(
        &self,
        target: DeviceTarget<'_>,
        action: &str,
    ) -> Result<(), ApiError> {
        if !matches!(action, "connect" | "disconnect" | "remove") {
            return Err(ApiError::InvalidArgument(
                "unknown Bluetooth device action".into(),
            ));
        }
        let _lock = self.lock_device(&target)?;
        let state_bus = self.bus().await?;
        let (owner, adapter, device) = self.device_target(&state_bus, &target).await?;
        let bus = zbus::connection::Builder::system()?
            .method_timeout(Duration::from_secs(30))
            .build()
            .await?;
        let flags = MethodFlags::NoAutoStart.into();
        let reply = if action == "remove" {
            if !device.paired && !device.connected {
                return Err(ApiError::Conflict(
                    "Bluetooth device has no saved pairing".into(),
                ));
            }
            let path = ObjectPath::try_from(device.path.as_str()).map_err(zbus::Error::from)?;
            Proxy::new(&bus, owner.as_str(), target.adapter, ADAPTER)
                .await?
                .call_with_flags::<_, _, ()>("RemoveDevice", flags, &(path,))
                .await
        } else {
            if !adapter.powered || (action == "connect" && !device.paired) {
                return Err(ApiError::Conflict("Bluetooth device state changed".into()));
            }
            let connect = action == "connect";
            if device.connected == connect {
                return Ok(());
            }
            let method = if connect { "Connect" } else { "Disconnect" };
            let reply = Proxy::new(&bus, owner.as_str(), device.path.as_str(), DEVICE)
                .await?
                .call_with_flags::<_, _, ()>(method, flags, &())
                .await;
            if connect
                && matches!(&reply, Err(zbus::Error::MethodError(name, _, _))
                    if matches!(name.as_str(),
                        "org.bluez.Error.InProgress" | "org.bluez.Error.AlreadyConnected"))
            {
                return self.wait_for_connection(&state_bus, &target).await;
            }
            reply
        };
        reply
            .map_err(bluez_error)?
            .ok_or_else(|| zbus::Error::InvalidReply.into())
    }

    async fn wait_for_connection(
        &self,
        state_bus: &Connection,
        target: &DeviceTarget<'_>,
    ) -> Result<(), ApiError> {
        future::race(
            async {
                loop {
                    let (_, adapter, device) = self.device_target(state_bus, target).await?;
                    if !adapter.powered || !device.paired {
                        return Err(ApiError::Conflict("Bluetooth device state changed".into()));
                    }
                    if device.connected {
                        return Ok(());
                    }
                    async_io::Timer::after(Duration::from_millis(200)).await;
                }
            },
            async {
                async_io::Timer::after(Duration::from_secs(6)).await;
                Err(ApiError::Timeout(
                    "Bluetooth device still did not connect".into(),
                ))
            },
        )
        .await
    }

    async fn bus(&self) -> zbus::Result<Connection> {
        if let Some(connection) = self.system.lock().unwrap().clone() {
            return Ok(connection);
        }
        let connection = system_bus().await?;
        Ok(self
            .system
            .lock()
            .unwrap()
            .get_or_insert(connection)
            .clone())
    }

    async fn read_snapshot(&self) -> zbus::Result<Snapshot> {
        let before_query = self.searches.lock().unwrap().clone();
        let connection = self.bus().await?;
        let owner = owner(&connection).await?;
        let mut snapshot = query(&connection, &owner).await?;
        let mut searches = self.searches.lock().unwrap();
        searches.retain(|(owner, path), stop| {
            let observed = before_query
                .get(&(owner.clone(), path.clone()))
                .is_some_and(|previous| previous.same_channel(stop));
            let powered = owner == &snapshot.owner
                && snapshot
                    .adapters
                    .iter()
                    .any(|adapter| &adapter.path == path && adapter.powered);
            if observed && !powered {
                let _ = stop.try_send(());
                false
            } else {
                true
            }
        });
        for adapter in &mut snapshot.adapters {
            adapter.searching = adapter.powered
                && searches.contains_key(&(snapshot.owner.clone(), adapter.path.clone()));
        }
        Ok(snapshot)
    }

    pub async fn snapshot(&self) -> Snapshot {
        let mut snapshot = match self.read_snapshot().await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                if matches!(error, zbus::Error::InputOutput(_)) {
                    self.system.lock().unwrap().take();
                }
                Snapshot::default()
            }
        };
        snapshot.pairing_enabled = self.pairing_enabled;
        snapshot
    }

    async fn adapter(
        &self,
        bus: &Connection,
        expected_owner: &str,
        path: &str,
    ) -> Result<(OwnedUniqueName, Adapter), ApiError> {
        let owner = owner(bus).await.map_err(bluez_error)?;
        if owner.as_str() != expected_owner {
            return Err(ApiError::Conflict("BlueZ restarted".into()));
        }
        let adapter = query(bus, &owner)
            .await
            .map_err(bluez_error)?
            .adapters
            .into_iter()
            .find(|adapter| adapter.path == path)
            .ok_or_else(|| ApiError::InvalidArgument("unknown Bluetooth adapter".into()))?;
        Ok((owner, adapter))
    }

    pub async fn set_power(
        &self,
        expected_owner: &str,
        path: &str,
        powered: bool,
    ) -> Result<(), ApiError> {
        let bus = self.bus().await.map_err(bluez_error)?;
        let (owner, adapter) = self.adapter(&bus, expected_owner, path).await?;
        if adapter.powered == powered {
            return Ok(());
        }
        let proxy = Proxy::new(
            &bus,
            owner.as_str(),
            path,
            "org.freedesktop.DBus.Properties",
        )
        .await?;
        proxy
            .call_with_flags::<_, _, ()>(
                "Set",
                MethodFlags::NoAutoStart.into(),
                &(ADAPTER, "Powered", Value::from(powered)),
            )
            .await
            .map_err(bluez_error)?
            .ok_or(zbus::Error::InvalidReply)?;
        if !powered {
            self.cancel_scan(expected_owner, path);
        }
        Ok(())
    }

    pub(crate) async fn scan(
        &self,
        expected_owner: &str,
        path: &str,
        transport: ScanTransport,
    ) -> Result<(), ApiError> {
        // This connection owns only this scan. Closing it releases the lease even if StopDiscovery fails.
        let bus = system_bus().await.map_err(bluez_error)?;
        let (owner, adapter) = self.adapter(&bus, expected_owner, path).await?;
        if !adapter.powered {
            return Err(ApiError::Conflict("Bluetooth adapter is off".into()));
        }
        let key = (owner.to_string(), path.to_owned());
        let (stop, cancelled) = async_channel::bounded(1);
        {
            let mut searches = self.searches.lock().unwrap();
            match searches.entry(key.clone()) {
                Entry::Vacant(entry) => {
                    entry.insert(stop.clone());
                }
                Entry::Occupied(_) => {
                    return Err(ApiError::Conflict(
                        "Bluetooth search is already running".into(),
                    ));
                }
            }
        }
        let lease = SearchLease {
            searches: self.searches.clone(),
            key,
            stop,
        };
        let proxy = Proxy::new_owned(bus.clone(), owner, path.to_owned(), ADAPTER).await?;
        // BlueZ binds both the filter and discovery to the caller's connection.
        let filter = HashMap::from([("Transport", Value::from(transport.bluez_value()))]);
        proxy
            .call_with_flags::<_, _, ()>(
                "SetDiscoveryFilter",
                MethodFlags::NoAutoStart.into(),
                &(filter,),
            )
            .await
            .map_err(bluez_error)?
            .ok_or(zbus::Error::InvalidReply)?;
        proxy
            .call_with_flags::<_, _, ()>("StartDiscovery", MethodFlags::NoAutoStart.into(), &())
            .await
            .map_err(bluez_error)?
            .ok_or(zbus::Error::InvalidReply)?;
        let executor = bus.executor().clone();
        executor
            .spawn(
                async move {
                    futures_lite::future::race(
                        async {
                            let _ = cancelled.recv().await;
                        },
                        async {
                            async_io::Timer::after(SEARCH_DURATION).await;
                        },
                    )
                    .await;
                    let _ = proxy
                        .call_with_flags::<_, _, ()>(
                            "StopDiscovery",
                            MethodFlags::NoAutoStart.into(),
                            &(),
                        )
                        .await;
                    drop(proxy);
                    let _ = bus.close().await;
                    drop(lease);
                    drop(cancelled);
                },
                "bluetooth discovery",
            )
            .detach();
        Ok(())
    }

    fn cancel_scan(&self, owner: &str, path: &str) -> Option<async_channel::Sender<()>> {
        let stop = self
            .searches
            .lock()
            .unwrap()
            .get(&(owner.into(), path.into()))?
            .clone();
        let _ = stop.try_send(());
        Some(stop)
    }

    pub async fn stop_scan(&self, owner: &str, path: &str) {
        if let Some(stop) = self.cancel_scan(owner, path) {
            stop.closed().await;
        }
    }
}

fn bluez_error(error: zbus::Error) -> ApiError {
    if let zbus::Error::MethodError(name, _, _) = &error {
        match name.as_str().rsplit('.').next() {
            Some("AccessDenied" | "NotAuthorized" | "NotPermitted") => {
                return ApiError::PermissionDenied("BlueZ refused the request".into());
            }
            Some("Blocked") => return ApiError::Failed("Bluetooth adapter is blocked".into()),
            Some("NotReady" | "InProgress") => {
                return ApiError::Conflict("Bluetooth adapter is not ready".into());
            }
            Some("AuthenticationCanceled" | "AuthenticationRejected") => {
                return ApiError::Cancelled("Bluetooth pairing cancelled or rejected".into());
            }
            Some("AuthenticationTimeout") => {
                return ApiError::Timeout("Bluetooth pairing timed out".into());
            }
            _ => (),
        }
    }
    ApiError::ZBus(error)
}
