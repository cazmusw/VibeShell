use gtk::{gio, glib, prelude::*};
use std::{
    collections::HashMap,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

pub(crate) const BUS: &str = "org.freedesktop.DBus";
pub(crate) const BUS_PATH: &str = "/org/freedesktop/DBus";
pub(crate) const NAMESPACE: &str = "org.mpris.MediaPlayer2";
pub(crate) const PATH: &str = "/org/mpris/MediaPlayer2";
pub(crate) const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
pub(crate) const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const PLAYER_LIMIT: usize = 12;
const CALL_TIMEOUT_MS: i32 = 750;
const ART_BYTES: u64 = 4 * 1024 * 1024;
const ART_SIDE: u32 = 2048;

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

fn art_path(uri: &str) -> Option<PathBuf> {
    if uri.len() > 4096 || !uri.starts_with("file:///") {
        return None;
    }
    gio::File::for_uri(uri)
        .path()
        .filter(|path| path.is_absolute())
}

pub(crate) fn artwork(path: &Path) -> Option<image::RgbaImage> {
    let formats = [
        image::ImageFormat::Jpeg,
        image::ImageFormat::Png,
        image::ImageFormat::WebP,
    ];
    Some(
        decode_local_image(path, &formats)?
            .thumbnail(144, 144)
            .into_rgba8(),
    )
}

pub(crate) fn decode_local_image(
    path: &Path,
    formats: &[image::ImageFormat],
) -> Option<image::DynamicImage> {
    use rustix::fs::{Mode, OFlags};
    use std::os::fd::AsRawFd;

    let fd = rustix::fs::open(
        path,
        OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .ok()?;
    let handle = std::fs::File::from(fd);
    let info = handle.metadata().ok()?;
    if !info.is_file() || info.len() == 0 || info.len() > ART_BYTES {
        return None;
    }
    // Reopen the checked inode so a path replacement cannot open a FIFO or device.
    let file = std::fs::File::from(
        rustix::fs::open(
            format!("/proc/self/fd/{}", handle.as_raw_fd()),
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .ok()?,
    );
    let mut bytes = Vec::new();
    file.take(ART_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > ART_BYTES {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !formats.contains(&reader.format()?) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(ART_SIDE);
    limits.max_image_height = Some(ART_SIDE);
    limits.max_alloc = Some(24 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artwork_only_reads_bounded_regular_local_images() {
        assert!(art_path("https://example.com/cover.jpg").is_none());
        assert!(art_path("file://server/share/cover.png").is_none());
        let dir = tempfile::tempdir().unwrap();
        let cover = dir.path().join("cover image.png");
        image::RgbaImage::new(180, 90).save(&cover).unwrap();
        let uri = gio::File::for_path(&cover).uri();
        assert_eq!(art_path(&uri).unwrap(), cover);
        assert_eq!(artwork(&cover).unwrap().dimensions(), (144, 72));
        let link = dir.path().join("link.png");
        std::os::unix::fs::symlink(&cover, &link).unwrap();
        assert!(artwork(&link).is_none());
        std::fs::File::options()
            .write(true)
            .open(&cover)
            .unwrap()
            .set_len(ART_BYTES + 1)
            .unwrap();
        assert!(artwork(&cover).is_none());
    }
}
