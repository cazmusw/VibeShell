use crate::device_settings::t;
mod artwork;
mod transport;

use artwork::Artwork;

use crate::media::{self, Action, Player};
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

const COVER_ICON: &str = "audio-x-generic-symbolic";

pub struct MediaPane {
    pub widget: gtk::Box,
    selector: gtk::DropDown,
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
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let names = gtk::StringList::new(&[]);
        let selector = gtk::DropDown::new(Some(names.clone()), None::<gtk::Expression>);
        selector.update_property(&[gtk::accessible::Property::Label(t(
            "Медиаплеер",
            "Media player",
        ))]);
        selector.set_sensitive(false);
        widget.append(&selector);

        let details = gtk::Box::new(gtk::Orientation::Vertical, 14);
        details.add_css_class("mosaic-card");
        details.set_visible(false);
        let track = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        let cover = gtk::Image::from_icon_name(COVER_ICON);
        cover.set_pixel_size(72);
        track.append(&cover);
        let labels = gtk::Box::new(gtk::Orientation::Vertical, 4);
        labels.set_hexpand(true);
        labels.set_valign(gtk::Align::Center);
        let title = gtk::Label::new(None);
        title.add_css_class("mosaic-section-title");
        let artist = gtk::Label::new(None);
        artist.add_css_class("mosaic-muted");
        for label in [&title, &artist] {
            label.set_xalign(0.);
            label.set_wrap(true);
            label.set_lines(2);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.set_max_width_chars(36);
            labels.append(label);
        }
        track.append(&labels);
        details.append(&track);

        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        controls.set_halign(gtk::Align::Center);
        let previous = button(
            "media-skip-backward-symbolic",
            t("Предыдущий трек", "Previous track"),
        );
        let playback = button("media-playback-start-symbolic", t("Воспроизвести", "Play"));
        let next = button(
            "media-skip-forward-symbolic",
            t("Следующий трек", "Next track"),
        );
        controls.append(&previous);
        controls.append(&playback);
        controls.append(&next);
        details.append(&controls);
        widget.append(&details);
        let status = gtk::Label::new(Some(t("Поиск медиаплееров…", "Looking for media players…")));
        status.set_xalign(0.);
        status.set_wrap(true);
        status.add_css_class("mosaic-muted");
        widget.append(&status);

        let pane = Rc::new(Self {
            widget,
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

    fn selected(&self) -> Option<Player> {
        self.players
            .borrow()
            .get(self.selector.selected() as usize)
            .cloned()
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
            self.set_status(t("Медиаплееры не найдены", "No media players found"));
            self.set_artwork(None);
            return;
        };
        let title = if player.title.is_empty() {
            t("Трек не выбран", "No track selected")
        } else {
            &player.title
        };
        self.title.set_text(title);
        self.artist.set_text(&player.artist);
        self.artist.set_visible(!player.artist.is_empty());
        let (icon, label) = if player.playing {
            ("media-playback-pause-symbolic", t("Пауза", "Pause"))
        } else {
            ("media-playback-start-symbolic", t("Воспроизвести", "Play"))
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
        self.set_artwork(player.art.map(|path| Artwork {
            path,
            owner: player.owner,
            title: player.title,
        }));
    }
}

fn button(icon: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.set_tooltip_text(Some(label));
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button
}
