use super::*;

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
            Self::Scan(_) => "Поиск сетей…",
            Self::Connect { .. } => "Подключение…",
            Self::Disconnect => "Отключение…",
        }
    }

    pub(super) fn outcome(&self, adapter: &WifiAdapter) -> Option<&'static str> {
        match self {
            Self::Scan(Some(previous)) if adapter.last_scan > *previous => {
                Some("Список сетей обновлён")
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
                    Some("Подключено")
                } else if let Some(failure) = &adapter.activation_failure
                    && failure.active == *active
                {
                    if failure.reason == 7 {
                        Some("NetworkManager не получил пароль. Проверьте агент секретов.")
                    } else {
                        Some("NetworkManager не смог подключиться")
                    }
                } else {
                    None
                }
            }
            Self::Disconnect if adapter.active_connection.is_empty() => Some("Отключено"),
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
