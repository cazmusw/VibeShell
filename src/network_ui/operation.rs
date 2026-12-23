use super::*;
use crate::device_settings::t;

pub(super) enum Operation {
    Scan(Option<i64>),
    Connect {
        network: WifiNetwork,
        active: String,
    },
    Disconnect,
}

impl Operation {
    pub(super) fn busy_message(&self) -> &'static str {
        match self {
            Self::Scan(_) => t("Поиск сетей…", "Scanning for networks…"),
            Self::Connect { .. } => t("Подключение…", "Connecting…"),
            Self::Disconnect => t("Отключение…", "Disconnecting…"),
        }
    }

    pub(super) fn outcome(&self, adapter: &WifiAdapter) -> Option<&'static str> {
        match self {
            Self::Scan(Some(previous)) if adapter.last_scan > *previous => {
                Some(t("Список сетей обновлён", "Network list refreshed"))
            }
            Self::Connect {
                active,
                network: target,
            } => {
                if adapter.active_connection == *active
                    && adapter.networks.iter().any(|network| {
                        network.connected
                            && network.ssid == target.ssid
                            && network.protection == target.protection
                    })
                {
                    Some(t("Подключено", "Connected"))
                } else if let Some(failure) = &adapter.activation_failure
                    && failure.active == *active
                {
                    if failure.reason == 7 {
                        Some(t(
                            "NetworkManager не получил пароль. Проверьте агент секретов.",
                            "NetworkManager did not receive a password. Check the secrets agent.",
                        ))
                    } else {
                        Some(t(
                            "NetworkManager не смог подключиться",
                            "NetworkManager could not connect",
                        ))
                    }
                } else {
                    None
                }
            }
            Self::Disconnect if adapter.active_connection.is_empty() => {
                Some(t("Отключено", "Disconnected"))
            }
            _ => None,
        }
    }
}

pub(super) struct PendingOperation {
    pub(super) path: String,
    pub(super) operation: Operation,
    pub(super) started: Instant,
    pub(super) accepted: bool,
}

pub(super) struct ProfileOffer {
    pub(super) path: String,
    pub(super) network: WifiNetwork,
    pub(super) mode: PersonalMode,
}
