//! Network snapshots and selection policy, independent of NetworkManager I/O.
use serde::{Deserialize, Serialize};
use std::{cmp::Reverse, collections::BTreeMap, fmt::Write};

const MAX_NETWORKS: usize = 128;

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct WifiSnapshot {
    pub available: bool,
    pub enabled: bool,
    pub hardware_enabled: bool,
    pub adapters: Vec<WifiAdapter>,
    #[serde(default)]
    pub ethernet: Vec<EthernetAdapter>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct EthernetAdapter {
    pub name: String,
    pub link: EthernetLink,
    pub speed_mbps: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EthernetLink {
    Connected,
    Connecting,
    Disconnecting,
    Disconnected,
    NoCarrier,
    Unmanaged,
    Unavailable,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct WifiAdapter {
    pub path: String,
    pub name: String,
    pub managed: bool,
    pub last_scan: i64,
    pub networks: Vec<WifiNetwork>,
    #[serde(default)]
    pub state: u32,
    #[serde(default)]
    pub active_connection: String,
    #[serde(default)]
    pub activation_failure: Option<WifiActivationFailure>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct WifiActivationFailure {
    pub active: String,
    pub reason: u32,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Protection {
    Open,
    Secured,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PersonalMode {
    WpaPsk,
    Sae,
}

impl PersonalMode {
    pub fn key_mgmt(self) -> &'static str {
        match self {
            Self::WpaPsk => "wpa-psk",
            Self::Sae => "sae",
        }
    }
}

pub fn personal_mode(rsn_flags: u32) -> Option<PersonalMode> {
    if rsn_flags & 0x100 != 0 {
        Some(PersonalMode::WpaPsk)
    } else if rsn_flags & 0x400 != 0 {
        Some(PersonalMode::Sae)
    } else {
        None
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct WifiNetwork {
    pub ssid: Vec<u8>,
    pub name: String,
    pub protection: Protection,
    pub strength: u8,
    pub connected: bool,
    #[serde(default)]
    pub access_point: String,
    #[serde(default)]
    pub personal: Option<PersonalMode>,
}

pub fn ssid_label(raw: &[u8]) -> String {
    if raw.is_empty() {
        return "Скрытая сеть".into();
    }
    let mut label = String::new();
    if let Ok(text) = std::str::from_utf8(raw) {
        for c in text.chars() {
            if c.is_control()
                || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' |
                '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\\')
            {
                label.extend(c.escape_default());
            } else {
                label.push(c);
            }
        }
    } else {
        for &byte in raw {
            if byte.is_ascii_graphic() && byte != b'\\' || byte == b' ' {
                label.push(char::from(byte));
            } else {
                let _ = write!(label, "\\x{byte:02x}");
            }
        }
    }
    label
}

pub fn group_networks(networks: impl IntoIterator<Item = WifiNetwork>) -> Vec<WifiNetwork> {
    let mut groups = BTreeMap::new();
    for network in networks {
        if network.ssid.is_empty() && !network.connected {
            continue;
        }
        let entry = groups
            .entry((network.ssid.clone(), network.protection))
            .or_insert_with(|| network.clone());
        if (network.connected, network.strength) > (entry.connected, entry.strength) {
            *entry = network;
        }
    }
    let mut networks = groups.into_values().collect::<Vec<_>>();
    networks.sort_by(|a, b| {
        Reverse((a.connected, a.strength))
            .cmp(&Reverse((b.connected, b.strength)))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.protection.cmp(&b.protection))
    });
    networks.truncate(MAX_NETWORKS);
    networks
}

#[derive(Debug, PartialEq, Eq)]
pub enum ConnectConflict {
    Pending,
    Disappeared,
    SecurityChanged,
}

impl ConnectConflict {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Pending => "connection action already pending",
            Self::Disappeared => "selected Wi-Fi network disappeared",
            Self::SecurityChanged => "selected WPA-Personal security changed",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ConnectionTarget<'a> {
    AlreadyActive(&'a str),
    Activate(&'a WifiNetwork),
}

pub fn connection_target<'a>(
    adapter: &'a WifiAdapter,
    ssid: &[u8],
    secured: bool,
    new_profile: Option<PersonalMode>,
) -> Result<ConnectionTarget<'a>, ConnectConflict> {
    if (40..100).contains(&adapter.state) || adapter.state == 110 {
        return Err(ConnectConflict::Pending);
    }
    let network = adapter
        .networks
        .iter()
        .find(|network| {
            network.ssid == ssid && (network.protection == Protection::Secured) == secured
        })
        .ok_or(ConnectConflict::Disappeared)?;
    if new_profile.is_some() && network.personal != new_profile {
        return Err(ConnectConflict::SecurityChanged);
    }
    if network.connected && !adapter.active_connection.is_empty() {
        Ok(ConnectionTarget::AlreadyActive(&adapter.active_connection))
    } else {
        Ok(ConnectionTarget::Activate(network))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved_network() -> WifiAdapter {
        WifiAdapter {
            path: "/adapter".to_owned(),
            name: "test".to_owned(),
            managed: true,
            last_scan: 0,
            state: 100,
            active_connection: "/active".to_owned(),
            activation_failure: None,
            networks: vec![WifiNetwork {
                ssid: b"Cafe".to_vec(),
                name: "Cafe".to_owned(),
                protection: Protection::Secured,
                strength: 50,
                connected: true,
                access_point: "/point".to_owned(),
                personal: Some(PersonalMode::Sae),
            }],
        }
    }

    #[test]
    fn uses_raw_ssid_and_security_as_identity_and_retains_active_link() {
        let mut wifi = saved_network();
        assert_eq!(
            connection_target(&wifi, b"Cafe", true, None).unwrap(),
            ConnectionTarget::AlreadyActive("/active")
        );
        assert_eq!(
            connection_target(&wifi, b"Cafe", false, None),
            Err(ConnectConflict::Disappeared)
        );
        assert_eq!(
            connection_target(&wifi, b"CafE", true, None),
            Err(ConnectConflict::Disappeared)
        );
        wifi.active_connection.clear();
        assert_eq!(
            connection_target(&wifi, b"Cafe", true, None).unwrap(),
            ConnectionTarget::Activate(&wifi.networks[0])
        );
    }

    #[test]
    fn a_pending_activation_or_changed_security_does_not_create_a_profile() {
        let mut wifi = saved_network();
        assert_eq!(
            connection_target(&wifi, b"Cafe", true, Some(PersonalMode::WpaPsk)),
            Err(ConnectConflict::SecurityChanged)
        );
        wifi.state = 70;
        assert_eq!(
            connection_target(&wifi, b"Cafe", true, Some(PersonalMode::Sae)),
            Err(ConnectConflict::Pending)
        );
    }
}
