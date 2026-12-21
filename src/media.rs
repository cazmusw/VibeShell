mod images;

use images::art_path;
pub(crate) use images::{artwork, decode_local_image};

use gtk::{gio, glib, prelude::*};
use std::{
    collections::HashMap,
    path::PathBuf,
};

pub(crate) const BUS: &str = "org.freedesktop.DBus";
pub(crate) const BUS_PATH: &str = "/org/freedesktop/DBus";
pub(crate) const NAMESPACE: &str = "org.mpris.MediaPlayer2";
pub(crate) const PATH: &str = "/org/mpris/MediaPlayer2";
pub(crate) const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
pub(crate) const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const PLAYER_LIMIT: usize = 12;
const CALL_TIMEOUT_MS: i32 = 750;

type Properties = HashMap<String, glib::Variant>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Play,
    Pause,
    Previous,
    Next,
}

impl Action {
    fn method(self) -> &'static str {
        match self {
            Self::Play => "Play",
            Self::Pause => "Pause",
            Self::Previous => "Previous",
            Self::Next => "Next",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Player {
    pub name: String,
    pub owner: String,
    pub identity: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub(crate) art: Option<PathBuf>,
    can_control: bool,
    can_play: bool,
    can_pause: bool,
    can_previous: bool,
    can_next: bool,
}

impl Player {
    pub fn from_properties(
        name: String,
        owner: String,
        identity: &str,
        properties: &Properties,
    ) -> Self {
        let metadata = properties
            .get("Metadata")
            .and_then(glib::Variant::get::<Properties>)
            .unwrap_or_default();
        let string = |key| {
            metadata
                .get(key)
                .and_then(glib::Variant::str)
                .unwrap_or_default()
        };
        let boolean = |key| {
            properties
                .get(key)
                .and_then(glib::Variant::get::<bool>)
                .unwrap_or(false)
        };
        let artist = metadata
            .get("xesam:artist")
            .filter(|value| value.type_() == glib::VariantTy::STRING_ARRAY)
            .map(|value| {
                (0..value.n_children().min(6))
                    .map(|index| clean(value.child_value(index).str().unwrap_or_default(), 72))
                    .filter(|name| !name.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let identity = clean(identity, 100);
        Self {
            identity: if identity.is_empty() {
                clean(
                    name.strip_prefix("org.mpris.MediaPlayer2.")
                        .unwrap_or(&name),
                    100,
                )
            } else {
                identity
            },
            name,
            owner,
            title: clean(string("xesam:title"), 200),
            artist,
            playing: properties
                .get("PlaybackStatus")
                .and_then(glib::Variant::str)
                == Some("Playing"),
            art: art_path(string("mpris:artUrl")),
            can_control: boolean("CanControl"),
            can_play: boolean("CanPlay"),
            can_pause: boolean("CanPause"),
            can_previous: boolean("CanGoPrevious"),
            can_next: boolean("CanGoNext"),
        }
    }

    pub fn allows(&self, action: Action) -> bool {
        self.can_control
            && match action {
                Action::Play => self.can_play,
                Action::Pause => self.can_pause,
                Action::Previous => self.can_previous,
                Action::Next => self.can_next,
            }
    }

    pub(crate) fn playback_action(&self) -> Action {
        if self.playing {
            Action::Pause
        } else {
            Action::Play
        }
    }
}

fn clean(text: &str, limit: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control() && !matches!(*c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .take(limit)
        .collect::<String>()
        .trim()
        .to_owned()
}

async fn call(
    connection: &gio::DBusConnection,
    destination: &str,
    target: (&str, &str),
    method: &str,
    parameters: Option<&glib::Variant>,
) -> Result<glib::Variant, glib::Error> {
    connection
        .call_future(
            Some(destination),
            target.0,
            target.1,
            method,
            parameters,
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            CALL_TIMEOUT_MS,
        )
        .await
}

async fn owner(connection: &gio::DBusConnection, name: &str) -> Option<String> {
    let reply = call(
        connection,
        BUS,
        (BUS_PATH, BUS),
        "GetNameOwner",
        Some(&(name,).to_variant()),
    )
    .await
    .ok()?;
    reply.get::<(String,)>().map(|(owner,)| owner)
}

async fn load_player(connection: &gio::DBusConnection, name: String) -> Option<Player> {
    let owner = owner(connection, &name).await?;
    let player_args = (PLAYER,).to_variant();
    let identity_args = (NAMESPACE, "Identity").to_variant();
    let (properties, identity) = futures_lite::future::zip(
        call(
            connection,
            &owner,
            (PATH, PROPERTIES),
            "GetAll",
            Some(&player_args),
        ),
        call(
            connection,
            &owner,
            (PATH, PROPERTIES),
            "Get",
            Some(&identity_args),
        ),
    )
    .await;
    let (properties,) = properties.ok()?.get::<(Properties,)>()?;
    if !matches!(
        properties
            .get("PlaybackStatus")
            .and_then(glib::Variant::str),
        Some("Playing" | "Paused" | "Stopped")
    ) {
        return None;
    }
    let identity = identity
        .ok()
        .and_then(|reply| reply.get::<(glib::Variant,)>())
        .map(|(value,)| value);
    Some(Player::from_properties(
        name,
        owner,
        identity
            .as_ref()
            .and_then(glib::Variant::str)
            .unwrap_or_default(),
        &properties,
    ))
}

pub(crate) async fn snapshot(connection: &gio::DBusConnection) -> Option<Vec<Player>> {
    let (mut names,) = call(connection, BUS, (BUS_PATH, BUS), "ListNames", None)
        .await
        .ok()?
        .get::<(Vec<String>,)>()?;
    names.retain(|name| name.starts_with("org.mpris.MediaPlayer2."));
    names.sort_unstable();
    let mut players = Vec::new();
    for name in names.into_iter().take(PLAYER_LIMIT) {
        if let Some(player) = load_player(connection, name).await {
            players.push(player);
        }
    }
    players.sort_by(|a, b| {
        a.identity
            .cmp(&b.identity)
            .then_with(|| a.name.cmp(&b.name))
    });
    Some(players)
}

pub(crate) async fn act(connection: &gio::DBusConnection, player: &Player, action: Action) -> bool {
    if owner(connection, &player.name).await.as_deref() != Some(&player.owner) {
        return false;
    }
    call(
        connection,
        &player.owner,
        (PATH, PLAYER),
        action.method(),
        None,
    )
    .await
    .is_ok()
}
