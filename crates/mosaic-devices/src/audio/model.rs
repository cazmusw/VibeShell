use serde::{Deserialize, Serialize};

pub(super) const NORMAL_VOLUME: u32 = 65536;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct AudioState {
    pub available: bool,
    pub revision: u64,
    pub default_sink: String,
    pub default_source: String,
    pub sinks: Vec<Device>,
    pub sources: Vec<Device>,
    #[serde(default)]
    pub playback: Vec<Playback>,
    #[serde(default)]
    pub cards: Vec<AudioCard>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Device {
    #[serde(default)]
    pub index: Option<u32>,
    pub name: String,
    pub description: String,
    pub muted: bool,
    pub volume: Option<u32>,
    #[serde(default)]
    pub balance: Option<u32>,
    #[serde(default)]
    pub active_port: String,
    #[serde(default)]
    pub ports: Vec<AudioChoice>,
    #[serde(default)]
    pub(super) stereo: Option<StereoOrder>,
    pub(super) channels: Vec<u32>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AudioChoice {
    pub name: String,
    pub description: String,
    pub available: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AudioCard {
    pub name: String,
    pub description: String,
    pub active_profile: String,
    pub profiles: Vec<AudioChoice>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) enum StereoOrder {
    LeftRight,
    RightLeft,
}

impl StereoOrder {
    pub(super) fn parse(channel_map: &str) -> Option<Self> {
        let mut channels = channel_map.split(',').map(str::trim);
        match (channels.next(), channels.next(), channels.next()) {
            (Some("front-left"), Some("front-right"), None) => Some(Self::LeftRight),
            (Some("front-right"), Some("front-left"), None) => Some(Self::RightLeft),
            _ => None,
        }
    }

    fn reorder(self, [first, second]: [u32; 2]) -> [u32; 2] {
        match self {
            Self::LeftRight => [first, second],
            Self::RightLeft => [second, first],
        }
    }

    pub(super) fn balance(self, channels: &[u32]) -> Option<u32> {
        let [left, right] = self.reorder(channels.try_into().ok()?);
        let peak = left.max(right);
        if peak == 0 {
            return None;
        }
        // Keep 100 as the wire representation of equal channel levels.
        Some((100. + 100. * (f64::from(right) - f64::from(left)) / f64::from(peak)).round() as u32)
    }

    pub(super) fn set_balance(self, channels: &[u32], balance: u32) -> Option<[u32; 2]> {
        let [left, right]: [u32; 2] = channels.try_into().ok()?;
        let peak = left.max(right);
        if peak == 0 {
            return None;
        }
        let scale = |percent: u32| ((u64::from(peak) * u64::from(percent) + 50) / 100) as u32;
        Some(self.reorder([scale(200 - balance.max(100)), scale(balance.min(100))]))
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Playback {
    pub index: u32,
    pub application: String,
    pub media: String,
    pub output: String,
    pub muted: bool,
    pub volume: Option<u32>,
    pub(super) client: String,
    pub(super) channels: Vec<u32>,
}
