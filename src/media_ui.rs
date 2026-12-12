use crate::media::{self, Action, Player};
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

const COVER_ICON: &str = "audio-x-generic-symbolic";

#[derive(Clone, Debug, PartialEq, Eq)]
struct Artwork {
    path: PathBuf,
    owner: String,
    title: String,
}

pub struct MediaPane {
    pub widget: gtk::Box,
    pub selector: gtk::DropDown,
    compact: bool,
    names: gtk::StringList,
    details: gtk::Box,
    cover: gtk::Image,
    title: gtk::Label,
    artist: gtk::Label,
    previous: gtk::Button,
    playback: gtk::Button,
    next: gtk::Button,
    status: gtk::Label,
    connection: RefCell<Option<gio::DBusConnection>>,
    subscriptions: RefCell<Vec<gio::SignalSubscription>>,
    players: RefCell<Vec<Player>>,
    preferred: RefCell<Option<String>>,
    artwork: RefCell<Option<Artwork>>,
    artwork_busy: Cell<bool>,
    refreshing: Cell<bool>,
    dirty: Cell<bool>,
    updating: Cell<bool>,
    acting: Cell<bool>,
}

impl MediaPane {
    pub fn new() -> Rc<Self> {
        Self::build(false)
    }

    pub fn compact() -> Rc<Self> {
        Self::build(true)
    }

    fn build(compact: bool) -> Rc<Self> {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, if compact { 3 } else { 14 });
        if !compact {
            widget.set_margin_top(16);
            widget.set_margin_bottom(16);
            widget.set_margin_start(20);
            widget.set_margin_end(20);
        }
        let names = gtk::StringList::new(&[]);
        let selector = gtk::DropDown::new(Some(names.clone()), None::<gtk::Expression>);
        selector.update_property(&[gtk::accessible::Property::Label("Медиаплеер")]);
        selector.set_sensitive(false);
        if !compact {
            widget.append(&selector);
        }

        let details = gtk::Box::new(gtk::Orientation::Vertical, 14);
        details.set_visible(false);
        let track = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        let cover = gtk::Image::from_icon_name(COVER_ICON);
        cover.set_pixel_size(72);
        if !compact {
            track.append(&cover);
        }
        let labels = gtk::Box::new(gtk::Orientation::Vertical, 4);
        labels.set_hexpand(true);
        labels.set_valign(gtk::Align::Center);
        let title = gtk::Label::new(None);
        title.add_css_class("heading");
        let artist = gtk::Label::new(None);
        artist.add_css_class("dim-label");
        for label in [&title, &artist] {
            label.set_xalign(0.);
            label.set_wrap(!compact);
            label.set_lines(if compact { 1 } else { 2 });
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.set_max_width_chars(if compact { 12 } else { 36 });
            labels.append(label);
        }
        track.append(&labels);
        details.append(&track);

        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        controls.set_halign(gtk::Align::Center);
        let previous = button("media-skip-backward-symbolic", "Предыдущий трек");
        let playback = button("media-playback-start-symbolic", "Воспроизвести");
        let next = button("media-skip-forward-symbolic", "Следующий трек");
        if compact {
            details.set_orientation(gtk::Orientation::Horizontal);
            details.set_spacing(4);
            controls.set_spacing(2);
            controls.set_valign(gtk::Align::Center);
        } else {
            controls.append(&previous);
        }
        controls.append(&playback);
        controls.append(&next);
        details.append(&controls);
        widget.append(&details);
        let status = gtk::Label::new(Some("Поиск медиаплееров…"));
        status.set_xalign(0.);
        status.set_wrap(true);
        if compact {
            status.add_css_class("shell-style-muted");
        }
        widget.append(&status);

        let pane = Rc::new(Self {
            widget,
            compact,
            selector,
            names,
            details,
            cover,
            title,
            artist,
            previous,
            playback,
            next,
            status,
            connection: RefCell::default(),
            subscriptions: RefCell::default(),
            players: RefCell::default(),
            preferred: RefCell::default(),
            artwork: RefCell::default(),
            artwork_busy: Cell::default(),
            refreshing: Cell::default(),
            dirty: Cell::default(),
            updating: Cell::default(),
            acting: Cell::default(),
        });
        let weak = Rc::downgrade(&pane);
        pane.selector.connect_selected_notify(move |_| {
            if let Some(pane) = weak.upgrade().filter(|pane| !pane.updating.get()) {
                *pane.preferred.borrow_mut() = pane.selected().map(|player| player.name);
                pane.render();
            }
        });
        for (widget, action) in [
            (&pane.previous, Some(Action::Previous)),
            (&pane.playback, None),
            (&pane.next, Some(Action::Next)),
        ] {
            let weak = Rc::downgrade(&pane);
            widget.connect_clicked(move |_| {
                if let Some(pane) = weak.upgrade() {
                    pane.act(action);
                }
            });
        }
        pane.connect();
        pane
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::bus_get_future(gio::BusType::Session).await;
            let Some(pane) = weak.upgrade() else { return };
            let Ok(connection) = result else {
                pane.set_status("Служба D-Bus недоступна");
                return;
            };
            let weak = Rc::downgrade(&pane);
            let owners = connection.subscribe_to_signal(
                Some(media::BUS),
                Some(media::BUS),
                Some("NameOwnerChanged"),
                Some(media::BUS_PATH),
                Some(media::NAMESPACE),
                gio::DBusSignalFlags::MATCH_ARG0_NAMESPACE,
                move |_| {
                    if let Some(pane) = weak.upgrade() {
                        pane.refresh();
                    }
                },
            );
            let weak = Rc::downgrade(&pane);
            let properties = connection.subscribe_to_signal(
                None,
                Some(media::PROPERTIES),
                Some("PropertiesChanged"),
                Some(media::PATH),
                Some(media::PLAYER),
                gio::DBusSignalFlags::NONE,
                move |signal| {
                    if let Some(pane) = weak.upgrade().filter(|pane| {
                        pane.refreshing.get()
                            || pane
                                .players
                                .borrow()
                                .iter()
                                .any(|player| player.owner == signal.sender_name)
                    }) {
                        pane.refresh();
                    }
                },
            );
            *pane.subscriptions.borrow_mut() = vec![owners, properties];
            *pane.connection.borrow_mut() = Some(connection);
            pane.refresh();
        });
    }

    fn refresh(self: &Rc<Self>) {
        if self.refreshing.replace(true) {
            self.dirty.set(true);
            return;
        }
        let Some(connection) = self.connection.borrow().clone() else {
            self.refreshing.set(false);
            return;
        };
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let snapshot = media::snapshot(&connection).await;
            let Some(pane) = weak.upgrade() else { return };
            pane.refreshing.set(false);
            let error = snapshot.is_none();
            pane.receive(snapshot.unwrap_or_default());
            if error {
                pane.set_status("Не удалось получить список медиаплееров");
            }
            if pane.dirty.replace(false) {
                pane.refresh();
            }
        });
    }

    fn selected(&self) -> Option<Player> {
        self.players
            .borrow()
            .get(self.selector.selected() as usize)
            .cloned()
    }

    fn receive(self: &Rc<Self>, players: Vec<Player>) {
        if *self.players.borrow() == players {
            if players.is_empty() {
                self.render();
            }
            return;
        }
        let preference = self.preferred.borrow();
        let index = players
            .iter()
            .position(|p| Some(&p.name) == preference.as_ref())
            .or_else(|| players.iter().position(|p| p.playing))
            .or_else(|| (!players.is_empty()).then_some(0));
        drop(preference);
        self.updating.set(true);
        let names: Vec<_> = players
            .iter()
            .map(|player| player.identity.as_str())
            .collect();
        if self.names.n_items() as usize != names.len()
            || names
                .iter()
                .enumerate()
                .any(|(i, name)| self.names.string(i as u32).as_deref() != Some(name))
        {
            self.names.splice(0, self.names.n_items(), &names);
        }
        drop(names);
        let count = players.len();
        *self.players.borrow_mut() = players;
        self.selector
            .set_selected(index.map_or(gtk::INVALID_LIST_POSITION, |i| i as u32));
        self.selector.set_sensitive(count > 1);
        self.updating.set(false);
        self.render();
    }

    fn set_status(&self, text: &str) {
        self.status.set_text(text);
        self.status.set_visible(!text.is_empty());
    }

    fn render(self: &Rc<Self>) {
        let player = self.selected();
        self.details.set_visible(player.is_some());
        self.selector.set_visible(player.is_some());
        let Some(player) = player else {
            self.set_status("Медиаплееры не найдены");
            self.set_artwork(None);
            return;
        };
        let title = if player.title.is_empty() {
            "Трек не выбран"
        } else {
            &player.title
        };
        self.title.set_text(title);
        self.artist.set_text(&player.artist);
        self.artist.set_visible(!player.artist.is_empty());
        let (icon, label) = if player.playing {
            ("media-playback-pause-symbolic", "Пауза")
        } else {
            ("media-playback-start-symbolic", "Воспроизвести")
        };
        self.playback.set_icon_name(icon);
        self.playback.set_tooltip_text(Some(label));
        self.playback
            .update_property(&[gtk::accessible::Property::Label(label)]);
        for (widget, action) in [
            (&self.previous, Action::Previous),
            (&self.playback, player.playback_action()),
            (&self.next, Action::Next),
        ] {
            widget.set_sensitive(player.allows(action));
        }
        self.set_status("");
        if self.compact {
            return;
        }
        self.set_artwork(player.art.map(|path| Artwork {
            path,
            owner: player.owner,
            title: player.title,
        }));
    }

    fn act(self: &Rc<Self>, action: Option<Action>) {
        let Some(player) = self.selected() else {
            return;
        };
        let action = action.unwrap_or_else(|| player.playback_action());
        let Some(connection) = self
            .connection
            .borrow()
            .clone()
            .filter(|_| player.allows(action) && !self.acting.get())
        else {
            return;
        };
        self.acting.set(true);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let succeeded = media::act(&connection, &player, action).await;
            let Some(pane) = weak.upgrade() else { return };
            pane.acting.set(false);
            if !succeeded {
                pane.set_status("Медиаплеер не выполнил команду");
            }
            pane.refresh();
        });
    }

    fn set_artwork(self: &Rc<Self>, artwork: Option<Artwork>) {
        if *self.artwork.borrow() != artwork {
            *self.artwork.borrow_mut() = artwork;
            self.cover.set_icon_name(Some(COVER_ICON));
            self.load_artwork();
        }
    }

    fn load_artwork(self: &Rc<Self>) {
        if self.artwork_busy.get() {
            return;
        }
        let Some(artwork) = self.artwork.borrow().clone() else {
            return;
        };
        self.artwork_busy.set(true);
        let path = artwork.path.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let image = gio::spawn_blocking(move || media::artwork(&path))
                .await
                .ok()
                .flatten();
            let Some(pane) = weak.upgrade() else { return };
            pane.artwork_busy.set(false);
            if pane.artwork.borrow().as_ref() != Some(&artwork) {
                pane.load_artwork();
                return;
            }
            if let Some(image) = image {
                let (width, height) = image.dimensions();
                let bytes = glib::Bytes::from_owned(image.into_raw());
                let texture = gdk::MemoryTexture::new(
                    width as i32,
                    height as i32,
                    gdk::MemoryFormat::R8g8b8a8,
                    &bytes,
                    width as usize * 4,
                );
                pane.cover.set_paintable(Some(&texture));
            }
        });
    }
}

fn button(icon: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.set_tooltip_text(Some(label));
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button
}
