use super::{ADAPTER, DEVICE};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use zbus::{
    fdo::ManagedObjects,
    zvariant::{ObjectPath, OwnedValue},
};

const BATTERY: &str = "org.bluez.Battery1";

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Snapshot {
    pub available: bool,
    #[serde(default)]
    pub pairing_enabled: bool,
    pub owner: String,
    pub adapters: Vec<Adapter>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Adapter {
    pub path: String,
    pub name: String,
    pub powered: bool,
    pub discovering: bool,
    pub searching: bool,
    pub devices: Vec<Device>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Device {
    pub path: String,
    pub name: String,
    pub address: String,
    pub paired: bool,
    pub connected: bool,
    pub battery: Option<u8>,
}

type Properties = HashMap<String, OwnedValue>;

fn get<'a, T: TryFrom<&'a OwnedValue>>(properties: &'a Properties, key: &str) -> Option<T> {
    properties.get(key)?.try_into().ok()
}

fn label(properties: &Properties, default: &str) -> String {
    label_with_address(properties, "", default)
}

fn label_with_address(properties: &Properties, address: &str, default: &str) -> String {
    let compact = |text: &str| {
        text.bytes()
            .filter(|byte| !matches!(byte, b':' | b'-' | b'_'))
            .map(|byte| byte.to_ascii_lowercase())
            .collect::<Vec<_>>()
    };
    let address = compact(address);
    let name = ["Alias", "Name"]
        .into_iter()
        .filter_map(|key| get::<&str>(properties, key).map(str::trim))
        .filter(|name| !name.is_empty())
        .find(|name| address.len() != 12 || compact(name) != address)
        .unwrap_or(default);
    crate::network::ssid_label(name.as_bytes())
        .chars()
        .take(96)
        .collect()
}

fn device_kind(properties: &Properties) -> &'static str {
    match get::<&str>(properties, "Icon") {
        Some("audio-headset" | "audio-headphones" | "audio-handsfree") => "Гарнитура Bluetooth",
        Some("audio-speakers" | "audio-card") => "Аудиоустройство Bluetooth",
        Some("input-keyboard") => "Клавиатура Bluetooth",
        Some("input-mouse") => "Мышь Bluetooth",
        Some("input-gaming") => "Геймпад Bluetooth",
        Some("phone") => "Телефон Bluetooth",
        Some("computer") => "Компьютер Bluetooth",
        _ => "Устройство Bluetooth",
    }
}

pub(super) fn decode(owner: &str, objects: &ManagedObjects) -> Snapshot {
    let mut adapters = objects
        .iter()
        .filter_map(|(path, interfaces)| {
            let props = interfaces.get(ADAPTER)?;
            Some(Adapter {
                path: path.to_string(),
                name: label(props, path.rsplit('/').next().unwrap_or("Bluetooth")),
                powered: get(props, "Powered").unwrap_or(false),
                discovering: get(props, "Discovering").unwrap_or(false),
                searching: false,
                devices: Vec::new(),
            })
        })
        .collect::<Vec<_>>();
    adapters.sort_by(|a, b| a.path.cmp(&b.path));
    for (path, interfaces) in objects {
        let Some(device) = interfaces.get(DEVICE) else {
            continue;
        };
        let Some(adapter_path) = get::<&ObjectPath<'_>>(device, "Adapter") else {
            continue;
        };
        let Some(adapter) = adapters
            .iter_mut()
            .find(|adapter| adapter.path == adapter_path.as_str())
        else {
            continue;
        };
        let address = get::<&str>(device, "Address").unwrap_or_default();
        adapter.devices.push(Device {
            path: path.to_string(),
            name: label_with_address(device, address, device_kind(device)),
            address: address.into(),
            paired: get(device, "Paired").unwrap_or(false),
            connected: get(device, "Connected").unwrap_or(false),
            battery: interfaces
                .get(BATTERY)
                .and_then(|props| get::<u8>(props, "Percentage"))
                .filter(|&percent| percent <= 100),
        });
    }
    for adapter in &mut adapters {
        adapter.devices.sort_by(|a, b| {
            b.connected
                .cmp(&a.connected)
                .then_with(|| b.paired.cmp(&a.paired))
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.address.cmp(&b.address))
        });
    }
    Snapshot {
        available: true,
        pairing_enabled: false,
        owner: owner.into(),
        adapters,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::OwnedObjectPath;
    use zbus::zvariant::Value;

    #[test]
    fn a_blank_or_address_alias_does_not_hide_the_remote_name() {
        let address = "A0:B1:C2:D3:E4:F5";
        for alias in ["", "  ", " a0-b1-c2-d3-e4-f5 "] {
            let properties = Properties::from([
                (
                    "Alias".into(),
                    OwnedValue::from(zbus::zvariant::Str::from(alias)),
                ),
                (
                    "Name".into(),
                    OwnedValue::from(zbus::zvariant::Str::from(" Headset ")),
                ),
            ]);
            assert_eq!(
                label_with_address(&properties, address, "Устройство"),
                "Headset"
            );
        }
        let properties = Properties::from([
            (
                "Alias".into(),
                OwnedValue::from(zbus::zvariant::Str::from("a0_b1_c2_d3_e4_f5")),
            ),
            (
                "Icon".into(),
                OwnedValue::from(zbus::zvariant::Str::from("input-mouse")),
            ),
        ]);
        assert_eq!(
            label_with_address(&properties, address, device_kind(&properties)),
            "Мышь Bluetooth"
        );
    }

    #[test]
    fn devices_are_grouped_by_adapter_and_report_zero_battery() {
        let hci0 = "/org/bluez/hci0";
        let hci1 = "/org/bluez/hci1";
        let dev = "/org/bluez/hci0/dev_01";
        let mut managed = ManagedObjects::new();
        let mut put = |path, interface, properties| {
            managed
                .entry(OwnedObjectPath::try_from(path).unwrap())
                .or_default()
                .insert(
                    zbus::names::OwnedInterfaceName::try_from(interface).unwrap(),
                    properties,
                );
        };
        for adapter in [hci0, hci1] {
            put(
                adapter,
                ADAPTER,
                HashMap::from([("Powered".into(), OwnedValue::from(true))]),
            );
        }
        put(
            dev,
            DEVICE,
            HashMap::from([
                (
                    "Adapter".into(),
                    OwnedValue::try_from(Value::from(ObjectPath::try_from(hci0).unwrap())).unwrap(),
                ),
                ("Paired".into(), OwnedValue::from(true)),
            ]),
        );
        put(
            dev,
            BATTERY,
            HashMap::from([("Percentage".into(), OwnedValue::from(0_u8))]),
        );

        let snapshot = decode(":1.2", &managed);
        assert_eq!(snapshot.adapters.len(), 2);
        assert_eq!(snapshot.adapters[0].devices[0].battery, Some(0));
        assert!(snapshot.adapters[0].devices[0].paired);
        assert!(snapshot.adapters[1].devices.is_empty());
    }
}
