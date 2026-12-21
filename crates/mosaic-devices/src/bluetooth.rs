mod connection;
mod discovery;

pub(crate) use discovery::ScanTransport;
use discovery::{ScanKey, Searches};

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
