use super::plan::valid_name;
use super::{AudioCard, AudioChoice, AudioState, Device, NORMAL_VOLUME, Playback, StereoOrder};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};

#[derive(Deserialize)]
struct ServerInfo {
    #[serde(default, deserialize_with = "null_as_empty")]
    default_sink_name: String,
    #[serde(default, deserialize_with = "null_as_empty")]
    default_source_name: String,
}

fn null_as_empty<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(de)?.unwrap_or_default())
}

#[derive(Deserialize)]
struct PulseDevice {
    index: Option<u32>,
    name: String,
    description: Option<String>,
    active_port: Option<String>,
    #[serde(default)]
    ports: Vec<PulsePort>,
    #[serde(flatten)]
    level: PulseLevel,
}

#[derive(Deserialize)]
struct PulsePort {
    name: String,
    #[serde(flatten)]
    choice: PulseChoice,
}

#[derive(Deserialize)]
struct PulseChoice {
    description: Option<String>,
    #[serde(default)]
    priority: u32,
    available: Option<bool>,
    availability: Option<String>,
}

#[derive(Deserialize)]
struct PulseCard {
    name: String,
    active_profile: Option<String>,
    #[serde(default)]
    properties: HashMap<String, serde_json::Value>,
    #[serde(default)]
    profiles: BTreeMap<String, PulseChoice>,
}

#[derive(Deserialize)]
struct PulsePlayback {
    index: u32,
    sink: u32,
    client: Option<serde_json::Value>,
    #[serde(default)]
    properties: HashMap<String, serde_json::Value>,
    #[serde(flatten)]
    level: PulseLevel,
}

#[derive(Deserialize)]
struct PulseLevel {
    mute: bool,
    #[serde(default)]
    channel_map: String,
    volume: Option<HashMap<String, Channel>>,
}

#[derive(Deserialize)]
struct Channel {
    value: u32,
}

impl PulseLevel {
    fn volume(&self) -> Option<u32> {
        let max = self
            .volume
            .as_ref()?
            .values()
            .map(|channel| channel.value)
            .max()?;
        Some(
            ((u64::from(max) * 100 + u64::from(NORMAL_VOLUME / 2)) / u64::from(NORMAL_VOLUME))
                as u32,
        )
    }

    fn channels(&self) -> Vec<u32> {
        let Some(raw) = &self.volume else {
            return Vec::new();
        };
        let channels: Vec<_> = self
            .channel_map
            .split(',')
            .filter_map(|id| raw.get(id.trim()).map(|channel| channel.value))
            .collect();
        if channels.len() == raw.len() && channels.len() <= 32 {
            channels
        } else {
            Vec::new()
        }
    }
}

fn display_text(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn choices(input: impl IntoIterator<Item = (String, PulseChoice)>) -> Vec<AudioChoice> {
    let mut entries: Vec<_> = input
        .into_iter()
        .filter(|(name, _)| valid_choice(name))
        .collect();
    entries.sort_unstable_by(|(name_a, a), (name_b, b)| {
        b.priority.cmp(&a.priority).then_with(|| name_a.cmp(name_b))
    });
    entries
        .into_iter()
        .take(64)
        .map(|(name, choice)| {
            let description = display_text(choice.description.as_deref().unwrap_or_default());
            AudioChoice {
                description: if description.is_empty() {
                    name.clone()
                } else {
                    description
                },
                name,
                available: choice
                    .available
                    .unwrap_or(choice.availability.as_deref() != Some("not available")),
            }
        })
        .collect()
}

fn valid_choice(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('-')
        && !name.chars().any(char::is_control)
}

fn cards(text: &str) -> serde_json::Result<Vec<AudioCard>> {
    let mut cards: Vec<_> = serde_json::from_str::<Vec<PulseCard>>(text)?
        .into_iter()
        .filter(|card| valid_name(&card.name))
        .take(64)
        .map(|card| {
            let description = display_text(
                card.properties
                    .get("device.description")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default(),
            );
            AudioCard {
                description: if description.is_empty() {
                    card.name.clone()
                } else {
                    description
                },
                name: card.name,
                active_profile: card
                    .active_profile
                    .filter(|name| valid_choice(name))
                    .unwrap_or_default(),
                profiles: choices(card.profiles),
            }
        })
        .collect();
    cards.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    Ok(cards)
}

fn devices(text: &str) -> serde_json::Result<Vec<Device>> {
    Ok(serde_json::from_str::<Vec<PulseDevice>>(text)?
        .into_iter()
        .filter(|item| valid_name(&item.name))
        .take(128)
        .map(|item| {
            let label = display_text(item.description.as_deref().unwrap_or_default());
            let channels = item.level.channels();
            let stereo = StereoOrder::parse(&item.level.channel_map);
            Device {
                index: item.index,
                description: if label.is_empty() {
                    item.name.clone()
                } else {
                    label
                },
                name: item.name,
                muted: item.level.mute,
                volume: item.level.volume(),
                balance: stereo.and_then(|order| order.balance(&channels)),
                active_port: item
                    .active_port
                    .filter(|name| valid_choice(name))
                    .unwrap_or_default(),
                ports: choices(item.ports.into_iter().map(|port| (port.name, port.choice))),
                stereo,
                channels,
            }
        })
        .collect())
}

fn playback(text: &str, sinks: &[Device]) -> serde_json::Result<Vec<Playback>> {
    let mut streams = serde_json::from_str::<Vec<PulsePlayback>>(text)?;
    streams.sort_unstable_by_key(|stream| stream.index);
    Ok(streams
        .into_iter()
        .take(128)
        .map(|stream| {
            let property = |key| {
                stream
                    .properties
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .map(display_text)
                    .filter(|text| !text.is_empty())
            };
            let application = property("application.name")
                .or_else(|| property("application.process.binary"))
                .or_else(|| property("application.id"))
                .unwrap_or_default();
            Playback {
                index: stream.index,
                application,
                media: property("media.name").unwrap_or_default(),
                output: sinks
                    .iter()
                    .find(|sink| sink.index == Some(stream.sink))
                    .map_or_else(String::new, |sink| sink.name.clone()),
                muted: stream.level.mute,
                volume: stream.level.volume(),
                client: stream
                    .client
                    .as_ref()
                    .map_or_else(String::new, ToString::to_string),
                channels: stream.level.channels(),
            }
        })
        .collect())
}

pub fn parse_snapshot(
    info: &str,
    sinks: &str,
    sources: &str,
    streams: &str,
    card_data: &str,
) -> serde_json::Result<AudioState> {
    let info: ServerInfo = serde_json::from_str(info)?;
    let sinks = devices(sinks)?;
    Ok(AudioState {
        available: true,
        revision: 0,
        default_sink: info.default_sink_name,
        default_source: info.default_source_name,
        playback: playback(streams, &sinks)?,
        cards: cards(card_data).unwrap_or_default(),
        sinks,
        sources: devices(sources)?,
    })
}
