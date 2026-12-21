use super::{
    DEVICE, EthernetAdapter, EthernetLink, NM, NM_ROOT, Protection, WIRELESS, WifiAdapter,
    WifiNetwork, WifiSnapshot, group_networks, personal_mode, ssid_label,
};
use std::collections::HashMap;
use zbus::{
    fdo::ManagedObjects,
    zvariant::{OwnedObjectPath, OwnedValue},
};

const WIRED: &str = "org.freedesktop.NetworkManager.Device.Wired";

const ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const MAX_ADAPTERS: usize = 16;

pub(super) type Properties = HashMap<String, OwnedValue>;

fn props<'a>(objects: &'a ManagedObjects, path: &str, interface: &str) -> Option<&'a Properties> {
    // The object keys are D-Bus paths, and names are validated by zvariant.
    let path = zbus::zvariant::ObjectPath::try_from(path).ok()?;
    let path = OwnedObjectPath::from(path);
    objects
        .get(&path)?
        .iter()
        .find(|(name, _)| name.as_str() == interface)
        .map(|(_, p)| p)
}

pub(super) fn property<'a, T: TryFrom<&'a OwnedValue>>(
    properties: &'a Properties,
    name: &str,
) -> Option<T> {
    T::try_from(properties.get(name)?).ok()
}

fn array<T: TryFrom<OwnedValue>>(properties: &Properties, name: &str) -> Option<T> {
    T::try_from(properties.get(name)?.try_clone().ok()?).ok()
}

pub fn decode_snapshot(objects: &ManagedObjects) -> WifiSnapshot {
    let Some(manager) = props(objects, NM_ROOT, NM) else {
        return WifiSnapshot::default();
    };
    let enabled = property(manager, "WirelessEnabled").unwrap_or(false);
    let hardware_enabled = property(manager, "WirelessHardwareEnabled").unwrap_or(false);
    let mut adapters = Vec::new();
    let mut ethernet = Vec::new();
    for path in array::<Vec<OwnedObjectPath>>(manager, "Devices")
        .unwrap_or_default()
        .into_iter()
        .take(64)
    {
        let Some(device) = props(objects, path.as_str(), DEVICE) else {
            continue;
        };
        // NM_DEVICE_TYPE_ETHERNET excludes Wi-Fi, bridges and veth devices.
        if property::<u32>(device, "DeviceType") == Some(1)
            && let Some(wired) = props(objects, path.as_str(), WIRED)
        {
            ethernet.push(decode_ethernet(device, wired));
        }
        let Some(wifi) = props(objects, path.as_str(), WIRELESS) else {
            continue;
        };
        let active = property::<&zbus::zvariant::ObjectPath<'_>>(wifi, "ActiveAccessPoint");
        let state = property::<u32>(device, "State").unwrap_or(0);
        let mut points = array::<Vec<OwnedObjectPath>>(wifi, "AccessPoints").unwrap_or_default();
        points.truncate(512);
        if let Some(active) = active
            && active.as_str() != "/"
            && !points.iter().any(|path| path.as_str() == active.as_str())
        {
            points.push(OwnedObjectPath::from(active.clone()));
        }
        let networks = group_networks(points.into_iter().filter_map(|point| {
            if !enabled || !hardware_enabled {
                return None;
            }
            let access = props(objects, point.as_str(), ACCESS_POINT)?;
            let ssid = array::<Vec<u8>>(access, "Ssid")?;
            if ssid.len() > 32 {
                return None;
            }
            let rsn = property::<u32>(access, "RsnFlags").unwrap_or(0);
            let private = property::<u32>(access, "Flags").unwrap_or(0) & 1 != 0
                || property::<u32>(access, "WpaFlags").unwrap_or(0) != 0
                || rsn != 0;
            Some(WifiNetwork {
                name: ssid_label(&ssid),
                ssid,
                protection: if private {
                    Protection::Secured
                } else {
                    Protection::Open
                },
                strength: property::<u8>(access, "Strength").unwrap_or(0).min(100),
                connected: state == 100
                    && active.is_some_and(|active| active.as_str() == point.as_str()),
                access_point: point.to_string(),
                personal: personal_mode(rsn),
            })
        }));
        adapters.push(WifiAdapter {
            path: path.to_string(),
            name: interface_name(device, "Wi-Fi"),
            managed: property(device, "Managed").unwrap_or(false),
            last_scan: property(wifi, "LastScan").unwrap_or(-1),
            networks,
            state,
            activation_failure: None,
            active_connection: property::<&zbus::zvariant::ObjectPath<'_>>(
                device,
                "ActiveConnection",
            )
            .filter(|path| path.as_str() != "/")
            .map(ToString::to_string)
            .unwrap_or_default(),
        });
    }
    adapters.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.path.cmp(&b.path)));
    adapters.truncate(MAX_ADAPTERS);
    ethernet.sort_by(|a, b| a.name.cmp(&b.name));
    ethernet.truncate(MAX_ADAPTERS);
    WifiSnapshot {
        available: true,
        enabled,
        hardware_enabled,
        adapters,
        ethernet,
    }
}

fn interface_name(device: &Properties, fallback: &str) -> String {
    property::<&str>(device, "Interface")
        .unwrap_or(fallback)
        .chars()
        .filter(|c| !c.is_control())
        .take(48)
        .collect()
}

fn decode_ethernet(device: &Properties, wired: &Properties) -> EthernetAdapter {
    let carrier = property::<bool>(wired, "Carrier");
    let state = property::<u32>(device, "State").unwrap_or(0);
    let link = if property::<bool>(device, "Managed") == Some(false) || state == 10 {
        EthernetLink::Unmanaged
    } else if carrier == Some(false) {
        EthernetLink::NoCarrier
    } else {
        match state {
            30 => EthernetLink::Disconnected,
            40..=99 => EthernetLink::Connecting,
            100 => EthernetLink::Connected,
            110 => EthernetLink::Disconnecting,
            120 => EthernetLink::Failed,
            _ => EthernetLink::Unavailable,
        }
    };
    EthernetAdapter {
        name: interface_name(device, "Ethernet"),
        link,
        speed_mbps: if carrier == Some(true) {
            property(wired, "Speed").unwrap_or(0)
        } else {
            0
        },
    }
}
